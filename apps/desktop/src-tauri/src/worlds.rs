//! Singleplayer worlds in an instance's `saves/` folder: listing them from `level.dat`,
//! zip backups under `<data dir>/backups/<instance>/<world>/`, export/import, duplicating,
//! and each world's datapacks.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

use crate::browse::Hit;
use crate::datadir::DataDir;
use crate::db;
use crate::downloads::{self, Fetch};
use crate::error::{AppError, AppResult};
use crate::jobs::Job;
use crate::nbt::{self, Tag};
use crate::sources::{VersionInfo, modrinth};
use crate::{instances, settings, util};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct World {
    /// The folder name in `saves/`, which identifies the world.
    folder: String,
    name: String,
    /// survival | creative | adventure | spectator
    game_mode: Option<&'static str>,
    hardcore: bool,
    /// Milliseconds since the epoch.
    last_played: Option<i64>,
    version: Option<String>,
    /// A string: JavaScript numbers can't hold every 64-bit seed.
    seed: Option<String>,
    size: u64,
    icon: Option<String>,
    backups: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupSchedule {
    #[default]
    Off,
    /// After every game session that changed the world.
    Exit,
    /// After a session that changed the world, at most once a day.
    Daily,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupSettings {
    pub schedule: BackupSchedule,
    /// Scheduled backups kept per world; older ones are deleted. Manual backups are kept.
    pub keep: u32,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self { schedule: BackupSchedule::Off, keep: 5 }
    }
}

fn saves(app: &AppHandle, instance_id: i64) -> AppResult<PathBuf> {
    Ok(db::with(app, |c| instances::path_of(c, instance_id))?.join("saves"))
}

fn world_dir(app: &AppHandle, instance_id: i64, folder: &str) -> AppResult<PathBuf> {
    let dir = util::child(&saves(app, instance_id)?, folder)?;
    if dir.join("level.dat").is_file() {
        Ok(dir)
    } else {
        Err(AppError::Invalid(format!("There's no world '{folder}' in this instance")))
    }
}

pub fn backups_root(data: &DataDir) -> PathBuf {
    data.current.join("backups")
}

/// Limits for unpacking a world zip, against zip bombs. Real worlds stay far below these.
const MAX_WORLD_BYTES: u64 = 32 * 1024 * 1024 * 1024;
const MAX_WORLD_FILES: usize = 500_000;

fn backup_dir(app: &AppHandle, instance_id: i64, folder: &str) -> AppResult<PathBuf> {
    util::child(&backups_root(&app.state::<DataDir>()).join(instance_id.to_string()), folder)
}

fn read_level(dir: &Path) -> AppResult<Tag> {
    nbt::read(&fs::read(dir.join("level.dat"))?)
}

fn dir_size(dir: &Path) -> u64 {
    fs::read_dir(dir).into_iter().flatten().flatten().fold(0, |sum, e| match e.file_type() {
        Ok(t) if t.is_dir() => sum + dir_size(&e.path()),
        Ok(_) => sum + e.metadata().map_or(0, |m| m.len()),
        Err(_) => sum,
    })
}

fn world(dir: &Path, folder: String, backups: usize) -> AppResult<World> {
    let level = read_level(dir)?;
    let data = level.get("Data").ok_or_else(|| AppError::Invalid("level.dat has no Data".into()))?;
    let int = |path: &[&str]| data.at(path).and_then(Tag::as_i64);
    let game_mode = int(&["GameType"]).map(|m| match m {
        1 => "creative",
        2 => "adventure",
        3 => "spectator",
        _ => "survival",
    });
    let icon = fs::read(dir.join("icon.png")).ok().and_then(|b| util::image_data_url(&b, "icon.png"));
    Ok(World {
        name: data.at(&["LevelName"]).and_then(Tag::as_str).unwrap_or(&folder).to_string(),
        folder,
        game_mode,
        hardcore: int(&["hardcore"]).is_some_and(|h| h != 0),
        last_played: int(&["LastPlayed"]),
        version: data.at(&["Version", "Name"]).and_then(Tag::as_str).map(str::to_string),
        // 1.16+ keeps it in WorldGenSettings; older worlds have RandomSeed.
        seed: int(&["WorldGenSettings", "seed"]).or(int(&["RandomSeed"])).map(|s| s.to_string()),
        size: dir_size(dir),
        icon,
        backups,
    })
}

fn list_backup_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "zip"))
        .collect();
    files.sort();
    files
}

#[tauri::command]
pub async fn list_worlds(app: AppHandle, instance_id: i64) -> AppResult<Vec<World>> {
    let saves = saves(&app, instance_id)?;
    let backups = backups_root(&app.state::<DataDir>()).join(instance_id.to_string());
    tauri::async_runtime::spawn_blocking(move || {
        let mut out = Vec::new();
        for e in fs::read_dir(&saves).into_iter().flatten().flatten() {
            let folder = e.file_name().to_string_lossy().into_owned();
            let dir = e.path();
            if !dir.join("level.dat").is_file() {
                continue;
            }
            let count = list_backup_files(&backups.join(&folder)).len();
            match world(&dir, folder.clone(), count) {
                Ok(w) => out.push(w),
                Err(e) => crate::logs::error(format!("couldn't read world {folder}: {e}")),
            }
        }
        out.sort_by_key(|w| std::cmp::Reverse(w.last_played));
        out
    })
    .await
    .map_err(|e| AppError::Invalid(e.to_string()))
}

/// Zips `dir` into `dest` (through a temp file), with entries relative to `dir`.
/// `session.lock` is skipped: the game holds it open while the world is loaded.
fn zip_dir(dir: &Path, dest: &Path, job: Option<&Job>) -> AppResult<()> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
        for e in fs::read_dir(dir)?.flatten() {
            let path = e.path();
            if e.file_type()?.is_dir() {
                walk(base, &path, out)?;
            } else if e.file_name() != "session.lock" {
                let rel = path.strip_prefix(base).expect("under base");
                let rel: Vec<_> = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect();
                out.push((rel.join("/"), path));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(dir, dir, &mut files)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = PathBuf::from(format!("{}.fluxwb-part", dest.display()));
    let result = (|| {
        let mut zip = zip::ZipWriter::new(File::create(&tmp)?);
        let opts = SimpleFileOptions::default().large_file(true);
        for (n, (rel, path)) in files.iter().enumerate() {
            if let Some(job) = job {
                job.check()?;
                job.progress(n, files.len(), rel);
            }
            zip.start_file(rel.as_str(), opts).map_err(zip_err)?;
            io::copy(&mut File::open(path)?, &mut zip)?;
        }
        zip.finish().map_err(zip_err)?.sync_all()?;
        AppResult::Ok(())
    })();
    match result {
        Ok(()) => Ok(fs::rename(&tmp, dest)?),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn zip_err(e: zip::result::ZipError) -> AppError {
    AppError::Invalid(format!("Zip file error: {e}"))
}

/// A backup's file name: when it was made, and whether the schedule made it (only those are
/// pruned).
fn backup_name(auto: bool) -> String {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    format!("{ms}{}.zip", if auto { "-auto" } else { "" })
}

/// Deletes the oldest scheduled backups beyond `keep`.
fn prune(dir: &Path, keep: u32) {
    let autos: Vec<PathBuf> = list_backup_files(dir)
        .into_iter()
        .filter(|p| p.file_stem().is_some_and(|s| s.to_string_lossy().ends_with("-auto")))
        .collect();
    for old in autos.iter().take(autos.len().saturating_sub(keep as usize)) {
        let _ = fs::remove_file(old);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    file: String,
    created_at: i64,
    auto: bool,
    size: u64,
}

#[tauri::command]
pub fn list_backups(app: AppHandle, instance_id: i64, folder: String) -> AppResult<Vec<Backup>> {
    let dir = backup_dir(&app, instance_id, &folder)?;
    let mut out: Vec<Backup> = list_backup_files(&dir)
        .into_iter()
        .filter_map(|p| {
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            Some(Backup {
                created_at: stem.trim_end_matches("-auto").parse().ok()?,
                auto: stem.ends_with("-auto"),
                size: p.metadata().map_or(0, |m| m.len()),
                file: p.file_name()?.to_string_lossy().into_owned(),
            })
        })
        .collect();
    out.reverse();
    Ok(out)
}

#[tauri::command]
pub async fn backup_world(app: AppHandle, instance_id: i64, folder: String, job_id: String) -> AppResult<()> {
    let src = world_dir(&app, instance_id, &folder)?;
    let dest = backup_dir(&app, instance_id, &folder)?.join(backup_name(false));
    let job = Job::start(&app, job_id);
    blocking(move || zip_dir(&src, &dest, Some(&job))).await
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> AppResult<T> + Send + 'static) -> AppResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| AppError::Invalid(e.to_string()))?
}

#[tauri::command]
pub fn delete_backup(app: AppHandle, instance_id: i64, folder: String, file: String) -> AppResult<()> {
    Ok(fs::remove_file(util::child(&backup_dir(&app, instance_id, &folder)?, &file)?)?)
}

/// Unpacks a world zip into a new folder `dest`. The world may sit at the zip's top level or
/// in one folder inside it (how most people zip a world). Refuses paths that leave `dest`.
fn unzip_world(zip_path: &Path, dest: &Path, job: Option<&Job>) -> AppResult<()> {
    let mut zip = ZipArchive::new(File::open(zip_path)?).map_err(zip_err)?;
    let names: Vec<String> = zip.file_names().filter_map(|n| Some(n.ok()?.into_owned())).collect();
    let prefix = names
        .iter()
        .filter_map(|n| n.strip_suffix("level.dat"))
        .filter(|p| p.is_empty() || (p.ends_with('/') && p.matches('/').count() == 1))
        .min_by_key(|p| p.len())
        .ok_or_else(|| AppError::Invalid("That zip has no Minecraft world in it (no level.dat)".into()))?
        .to_string();
    if zip.len() > MAX_WORLD_FILES {
        return Err(AppError::Invalid("That zip has too many files to be a world".into()));
    }
    let tmp = PathBuf::from(format!("{}.fluxwb-part", dest.display()));
    let mut budget = MAX_WORLD_BYTES;
    let result = (|| {
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(zip_err)?;
            let name = entry.name().map_err(zip_err)?.into_owned();
            let Some(rel) = name.strip_prefix(&prefix).map(str::to_string) else { continue };
            if rel.is_empty() || entry.is_dir() {
                continue;
            }
            if let Some(job) = job {
                job.check()?;
                job.progress(i, names.len(), &rel);
            }
            let out = util::join_rel(&tmp, &rel)?;
            fs::create_dir_all(out.parent().expect("has a parent"))?;
            if entry.size() > budget {
                return Err(AppError::Invalid("That zip unpacks to more than a world could be".into()));
            }
            budget -= io::copy(&mut (&mut entry).take(budget), &mut File::create(out)?)?;
        }
        AppResult::Ok(())
    })();
    match result.and_then(|()| Ok(fs::rename(&tmp, dest)?)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

/// Replaces the world with a backup. The current world is backed up first, so a restore can
/// itself be undone.
#[tauri::command]
pub async fn restore_backup(
    app: AppHandle,
    instance_id: i64,
    folder: String,
    file: String,
    job_id: String,
) -> AppResult<()> {
    let dir = world_dir(&app, instance_id, &folder)?;
    util::ensure_minecraft_closed(dir.parent().and_then(Path::parent).expect("instance/saves/world"))?;
    let backups = backup_dir(&app, instance_id, &folder)?;
    let zip = util::child(&backups, &file)?;
    if !zip.is_file() {
        return Err(AppError::Invalid("That backup is gone".into()));
    }
    let job = Job::start(&app, job_id);
    blocking(move || {
        zip_dir(&dir, &backups.join(backup_name(false)), Some(&job))?;
        let incoming = dir.with_file_name(format!("{folder}.fluxwb-restore"));
        let _ = fs::remove_dir_all(&incoming);
        unzip_world(&zip, &incoming, Some(&job))?;
        let old = dir.with_file_name(format!("{folder}.fluxwb-old"));
        let _ = fs::remove_dir_all(&old);
        fs::rename(&dir, &old)?;
        if let Err(e) = fs::rename(&incoming, &dir) {
            fs::rename(&old, &dir)?;
            return Err(e.into());
        }
        let _ = fs::remove_dir_all(&old);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn export_world(
    app: AppHandle,
    instance_id: i64,
    folder: String,
    path: String,
    job_id: String,
) -> AppResult<()> {
    let src = world_dir(&app, instance_id, &folder)?;
    let job = Job::start(&app, job_id);
    blocking(move || zip_dir(&src, Path::new(&path), Some(&job))).await
}

/// A folder name in `saves/` that isn't taken, based on `name`.
fn free_folder(saves: &Path, name: &str) -> PathBuf {
    let base: String =
        name.chars().map(|c| if c.is_alphanumeric() || " -_()".contains(c) { c } else { '_' }).collect();
    let base = match base.trim() {
        "" => "World",
        b => b,
    };
    (1..)
        .map(|n| saves.join(if n == 1 { base.to_string() } else { format!("{base} ({n})") }))
        .find(|p| !p.exists())
        .expect("some name is free")
}

#[tauri::command]
pub async fn import_world(
    app: AppHandle,
    instance_id: i64,
    path: String,
    job_id: String,
) -> AppResult<String> {
    let saves = saves(&app, instance_id)?;
    let src = PathBuf::from(&path);
    let name = src.file_stem().map_or("World".into(), |s| s.to_string_lossy().into_owned());
    let job = Job::start(&app, job_id);
    blocking(move || {
        fs::create_dir_all(&saves)?;
        let dest = free_folder(&saves, &name);
        unzip_world(&src, &dest, Some(&job))?;
        Ok(dest.file_name().expect("named").to_string_lossy().into_owned())
    })
    .await
}

/// Sets the world's display name in its `level.dat`.
fn rename_level(dir: &Path, name: &str) -> AppResult<()> {
    let mut level = read_level(dir)?;
    if let Some(data) = level.get_mut("Data") {
        data.set("LevelName", Tag::String(name.to_string()));
    }
    let tmp = dir.join("level.dat.fluxwb-part");
    fs::write(&tmp, nbt::write_gzip(&level)?)?;
    Ok(fs::rename(tmp, dir.join("level.dat"))?)
}

#[tauri::command]
pub async fn duplicate_world(app: AppHandle, instance_id: i64, folder: String) -> AppResult<String> {
    let src = world_dir(&app, instance_id, &folder)?;
    let saves = saves(&app, instance_id)?;
    blocking(move || {
        let name = read_level(&src)?
            .at(&["Data", "LevelName"])
            .and_then(Tag::as_str)
            .map_or_else(|| folder.clone(), str::to_string);
        let copy_name = format!("{name} (copy)");
        let dest = free_folder(&saves, &copy_name);
        let tmp = PathBuf::from(format!("{}.fluxwb-part", dest.display()));
        let result = util::copy_tree(&src, &tmp).map_err(AppError::from).and_then(|()| {
            let _ = fs::remove_file(tmp.join("session.lock"));
            rename_level(&tmp, &copy_name)?;
            Ok(fs::rename(&tmp, &dest)?)
        });
        if result.is_err() {
            let _ = fs::remove_dir_all(&tmp);
        }
        result?;
        Ok(dest.file_name().expect("named").to_string_lossy().into_owned())
    })
    .await
}

#[tauri::command]
pub async fn delete_world(app: AppHandle, instance_id: i64, folder: String) -> AppResult<()> {
    let dir = world_dir(&app, instance_id, &folder)?;
    util::ensure_minecraft_closed(dir.parent().and_then(Path::parent).expect("instance/saves/world"))?;
    blocking(move || trash::delete(&dir).map_err(|e| AppError::Invalid(e.to_string()))).await
}

/// Scheduled backups for every world the session just played: those whose `level.dat`
/// changed since `since`. Runs on the game's exit thread.
pub fn backup_after_session(app: &AppHandle, instance_id: i64, since: std::time::SystemTime) {
    let Ok(cfg) = db::with(app, settings::load).map(|s| s.world_backups) else { return };
    if cfg.schedule == BackupSchedule::Off {
        return;
    }
    let Ok(saves) = saves(app, instance_id) else { return };
    for e in fs::read_dir(&saves).into_iter().flatten().flatten() {
        let dir = e.path();
        let changed = dir.join("level.dat").metadata().and_then(|m| m.modified()).is_ok_and(|t| t > since);
        let folder = e.file_name().to_string_lossy().into_owned();
        let Ok(backups) = backup_dir(app, instance_id, &folder) else { continue };
        if !changed {
            continue;
        }
        if cfg.schedule == BackupSchedule::Daily
            && list_backup_files(&backups)
                .last()
                .and_then(|p| p.metadata().ok()?.modified().ok()?.elapsed().ok())
                .is_some_and(|age| age.as_secs() < 24 * 3600)
        {
            continue;
        }
        match zip_dir(&dir, &backups.join(backup_name(true)), None) {
            Ok(()) => prune(&backups, cfg.keep),
            Err(e) => crate::logs::error(format!("scheduled backup of {folder} failed: {e}")),
        }
    }
}

// --- Datapacks ---

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Datapack {
    /// The file or folder name in `datapacks/`, without `.disabled`.
    file: String,
    enabled: bool,
    description: Option<String>,
    icon: Option<String>,
}

/// `pack.mcmeta`'s description and `pack.png`, from a zip or a folder.
fn pack_info(path: &Path) -> (Option<String>, Option<String>) {
    let read = |name: &str| -> Option<Vec<u8>> {
        if path.is_dir() {
            return fs::read(path.join(name)).ok();
        }
        let mut zip = ZipArchive::new(File::open(path).ok()?).ok()?;
        let mut buf = Vec::new();
        zip.by_name(name).ok()?.take(512 * 1024).read_to_end(&mut buf).ok()?;
        Some(buf)
    };
    let description = read("pack.mcmeta")
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("pack")?.get("description").cloned())
        .map(|d| crate::servers::plain_text(&d));
    let icon = read("pack.png").and_then(|b| util::image_data_url(&b, "pack.png"));
    (description, icon)
}

fn datapacks_dir(app: &AppHandle, instance_id: i64, folder: &str) -> AppResult<PathBuf> {
    Ok(world_dir(app, instance_id, folder)?.join("datapacks"))
}

#[tauri::command]
pub async fn list_datapacks(app: AppHandle, instance_id: i64, folder: String) -> AppResult<Vec<Datapack>> {
    let dir = datapacks_dir(&app, instance_id, &folder)?;
    blocking(move || {
        let mut out: Vec<Datapack> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let (file, enabled) = match name.strip_suffix(".disabled") {
                    Some(f) => (f.to_string(), false),
                    None => (name, true),
                };
                let path = e.path();
                (path.is_dir() || file.ends_with(".zip")).then(|| {
                    let (description, icon) = pack_info(&path);
                    Datapack { file, enabled, description, icon }
                })
            })
            .collect();
        out.sort_by_key(|d| d.file.to_lowercase());
        Ok(out)
    })
    .await
}

#[tauri::command]
pub fn set_datapack_enabled(
    app: AppHandle,
    instance_id: i64,
    folder: String,
    file: String,
    enabled: bool,
) -> AppResult<()> {
    let dir = datapacks_dir(&app, instance_id, &folder)?;
    let on = util::child(&dir, &file)?;
    let off = util::child(&dir, &format!("{file}.disabled"))?;
    let (from, to) = if enabled { (off, on) } else { (on, off) };
    if to.exists() {
        return Err(AppError::Invalid(format!("{file} is already {}", if enabled { "on" } else { "off" })));
    }
    Ok(fs::rename(from, to)?)
}

#[tauri::command]
pub fn remove_datapack(app: AppHandle, instance_id: i64, folder: String, file: String) -> AppResult<()> {
    let dir = datapacks_dir(&app, instance_id, &folder)?;
    let path = [file.clone(), format!("{file}.disabled")]
        .iter()
        .map(|f| util::child(&dir, f))
        .collect::<AppResult<Vec<_>>>()?
        .into_iter()
        .find(|p| p.exists())
        .ok_or_else(|| AppError::Invalid(format!("{file} is already gone")))?;
    trash::delete(path).map_err(|e| AppError::Invalid(e.to_string()))
}

/// Copies datapack zips the user picked into the world.
#[tauri::command]
pub fn add_datapacks(app: AppHandle, instance_id: i64, folder: String, paths: Vec<String>) -> AppResult<()> {
    let dir = datapacks_dir(&app, instance_id, &folder)?;
    fs::create_dir_all(&dir)?;
    for p in paths {
        let src = PathBuf::from(&p);
        let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !name.to_lowercase().ends_with(".zip") {
            return Err(AppError::Invalid(format!("{name} isn't a datapack zip")));
        }
        fs::copy(&src, util::child(&dir, &name)?)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn search_datapacks(query: String, mc_version: Option<String>, offset: u32) -> AppResult<Vec<Hit>> {
    let mut facets = vec![vec!["project_type:datapack".to_string()]];
    if let Some(v) = mc_version {
        facets.push(vec![format!("versions:{v}")]);
    }
    let index = if query.trim().is_empty() { "downloads" } else { "relevance" };
    let r = modrinth::search(&query, &facets, index, offset, 20).await?;
    Ok(r.hits.into_iter().map(Hit::from_modrinth_hit).collect())
}

/// Downloads a Modrinth datapack's newest version for the instance's Minecraft version into
/// the world. Returns the file name.
#[tauri::command]
pub async fn install_datapack(
    app: AppHandle,
    instance_id: i64,
    folder: String,
    project_id: String,
    job_id: String,
) -> AppResult<String> {
    let dir = datapacks_dir(&app, instance_id, &folder)?;
    let mc = db::with(&app, |c| instances::meta_of(c, instance_id))?.mc_version;
    let versions =
        modrinth::project_versions(&project_id, &["datapack".into()], &mc.into_iter().collect::<Vec<_>>())
            .await?;
    let info = versions.iter().find_map(VersionInfo::from_modrinth).ok_or_else(|| {
        AppError::Invalid("No version of that datapack fits this world's Minecraft version".into())
    })?;
    fs::create_dir_all(&dir)?;
    let fetch = Fetch::from_version(&info.file_name, &dir, &info)?;
    let job = Job::start(&app, job_id);
    let mut results = downloads::fetch_all(&job, 1, std::slice::from_ref(&fetch)).await?;
    results.pop().expect("one result")?;
    fs::rename(&fetch.tmp, util::child(&dir, &info.file_name)?)?;
    Ok(info.file_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("fluxwb-test-worlds-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn level(name: &str) -> Tag {
        Tag::Compound(vec![(
            "Data".into(),
            Tag::Compound(vec![
                ("LevelName".into(), Tag::String(name.into())),
                ("GameType".into(), Tag::Int(1)),
                ("LastPlayed".into(), Tag::Long(1_700_000_000_000)),
                ("Version".into(), Tag::Compound(vec![("Name".into(), Tag::String("1.21.4".into()))])),
                (
                    "WorldGenSettings".into(),
                    Tag::Compound(vec![("seed".into(), Tag::Long(-9_007_199_254_740_993))]),
                ),
            ]),
        )])
    }

    #[test]
    fn reads_level_dat_and_survives_backup_restore_and_rename() {
        let root = temp("roundtrip");
        let w = root.join("saves").join("My World");
        fs::create_dir_all(w.join("region")).unwrap();
        fs::write(w.join("level.dat"), nbt::write_gzip(&level("Hello")).unwrap()).unwrap();
        fs::write(w.join("region").join("r.0.0.mca"), b"chunks").unwrap();
        fs::write(w.join("session.lock"), b"x").unwrap();

        let info = world(&w, "My World".into(), 0).unwrap();
        assert_eq!(info.name, "Hello");
        assert_eq!(info.game_mode, Some("creative"));
        assert_eq!(info.version.as_deref(), Some("1.21.4"));
        assert_eq!(info.seed.as_deref(), Some("-9007199254740993"), "exact past 2^53");

        let zip = root.join("b").join("1-auto.zip");
        zip_dir(&w, &zip, None).unwrap();
        let back = root.join("restored");
        unzip_world(&zip, &back, None).unwrap();
        assert_eq!(fs::read(back.join("region").join("r.0.0.mca")).unwrap(), b"chunks");
        assert!(!back.join("session.lock").exists());

        rename_level(&back, "Copy").unwrap();
        assert_eq!(world(&back, "x".into(), 0).unwrap().name, "Copy");
        assert_eq!(world(&back, "x".into(), 0).unwrap().seed, info.seed, "the rest is kept");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn imports_find_the_world_inside_one_folder_and_refuse_escapes() {
        let root = temp("import");
        let zip_path = root.join("w.zip");
        let mut z = zip::ZipWriter::new(File::create(&zip_path).unwrap());
        let o = SimpleFileOptions::default();
        z.start_file("Cool World/level.dat", o).unwrap();
        z.write_all(&nbt::write_gzip(&level("Cool")).unwrap()).unwrap();
        z.start_file("Cool World/data/raids.dat", o).unwrap();
        z.write_all(b"r").unwrap();
        z.finish().unwrap();
        let dest = root.join("out");
        unzip_world(&zip_path, &dest, None).unwrap();
        assert!(dest.join("level.dat").is_file() && dest.join("data").join("raids.dat").is_file());

        let bad = root.join("bad.zip");
        let mut z = zip::ZipWriter::new(File::create(&bad).unwrap());
        z.start_file("level.dat", o).unwrap();
        z.start_file("../evil.txt", o).unwrap();
        z.finish().unwrap();
        assert!(unzip_world(&bad, &root.join("out2"), None).is_err());
        assert!(!root.join("evil.txt").exists() && !root.join("out2").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn prune_keeps_manual_backups_and_the_newest_scheduled_ones() {
        let dir = temp("prune");
        for f in ["1-auto.zip", "2.zip", "3-auto.zip", "4-auto.zip"] {
            fs::write(dir.join(f), b"").unwrap();
        }
        prune(&dir, 2);
        let left: Vec<_> = list_backup_files(&dir)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["2.zip", "3-auto.zip", "4-auto.zip"]);
        assert_eq!(free_folder(&dir, "a/b:c").file_name().unwrap(), "a_b_c");
        let _ = fs::remove_dir_all(dir);
    }
}
