//! FluxWB's own instances: created and owned by FluxWB under `<data dir>/instances/`,
//! each with an `instance.json` (as opposed to linked instances from other launchers).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use super::{Instance, Launcher, Loader, Meta};
use crate::datadir::DataDir;
use crate::db;
use crate::error::{AppError, AppResult};
use crate::jobs::Job;
use crate::launch::options::LaunchOptions;
use crate::{logs, util};

const FILE: &str = "instance.json";
// ATLauncher also writes an instance.json, so ours is told apart by this marker.
const FORMAT: &str = "fluxwb-instance";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstanceFile {
    format: String,
    /// Bumped when the layout changes, so older files can be migrated.
    schema: u32,
    name: String,
    mc_version: Option<String>,
    loader: Option<Loader>,
    loader_version: Option<String>,
    created_at: i64,
    /// blank, modpack, converted
    source: String,
    #[serde(default)]
    options: LaunchOptions,
    /// Seconds played in FluxWB.
    #[serde(default)]
    playtime: i64,
    #[serde(default)]
    last_played: Option<i64>,
}

pub fn root(app: &AppHandle) -> PathBuf {
    app.state::<DataDir>().current.join("instances")
}

/// A new folder under `root` named after `name`, e.g. "Fabric 26.4" → `fabric-26-4`, `-2` if taken.
pub fn unique_dir(root: &Path, name: &str) -> PathBuf {
    let mut slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    slug.truncate(40);
    if slug.is_empty() {
        slug = "instance".into();
    }
    let mut dir = root.join(&slug);
    for n in 2.. {
        if !dir.exists() {
            break;
        }
        dir = root.join(format!("{slug}-{n}"));
    }
    dir
}

/// Writes (or rewrites) the folder's `instance.json`, atomically.
pub fn write(dir: &Path, meta: &Meta, source: Option<&str>) -> AppResult<()> {
    let old = read_file(dir);
    let created_at = old.as_ref().map_or_else(util::now, |f| f.created_at);
    let (options, playtime, last_played) =
        old.as_ref().map(|f| (f.options.clone(), f.playtime, f.last_played)).unwrap_or_default();
    let source = source.map(String::from).or(old.map(|f| f.source)).unwrap_or_else(|| "blank".into());
    let file = InstanceFile {
        options,
        playtime,
        last_played,
        format: FORMAT.into(),
        schema: 1,
        name: meta.name.clone(),
        mc_version: meta.mc_version.clone(),
        loader: meta.loader,
        loader_version: meta.loader_version.clone(),
        created_at,
        source,
    };
    save_file(dir, &file)
}

fn save_file(dir: &Path, file: &InstanceFile) -> AppResult<()> {
    let tmp = dir.join(format!("{FILE}.fluxwb-part"));
    fs::write(&tmp, serde_json::to_vec_pretty(file)?)?;
    fs::rename(&tmp, dir.join(FILE))?;
    Ok(())
}

/// Copies launch options and playtime into the folder's `instance.json`, if it's a FluxWB instance.
pub fn record(dir: &Path, options: &LaunchOptions, playtime: i64, last_played: Option<i64>) -> AppResult<()> {
    let Some(mut file) = read_file(dir) else { return Ok(()) };
    file.options = options.clone();
    file.playtime = playtime;
    file.last_played = last_played;
    save_file(dir, &file)
}

fn read_file(dir: &Path) -> Option<InstanceFile> {
    let f: InstanceFile = serde_json::from_slice(&fs::read(dir.join(FILE)).ok()?).ok()?;
    (f.format == FORMAT).then_some(f)
}

/// The instance's details, if `dir` is a FluxWB instance.
pub fn detect(dir: &Path) -> Option<Meta> {
    let f = read_file(dir)?;
    Some(Meta {
        name: f.name,
        launcher: Launcher::FluxWb,
        mc_version: f.mc_version,
        loader: f.loader,
        loader_version: f.loader_version,
        icon: None,
    })
}

fn check_loader(loader: Option<Loader>) -> AppResult<()> {
    match loader {
        Some(Loader::Forge | Loader::NeoForge) => {
            Err(AppError::Invalid("Forge and NeoForge instances are coming in a later update.".into()))
        }
        _ => Ok(()),
    }
}

fn add(app: &AppHandle, dir: &Path, meta: &Meta) -> AppResult<Instance> {
    db::with(app, |c| {
        let id = super::create(c, dir, meta)?;
        super::all(c)?
            .into_iter()
            .find(|i| i.id == id)
            .ok_or_else(|| AppError::Invalid("Instance vanished".into()))
    })
}

/// Creates an empty FluxWB instance. Game files download on first Play (or right after,
/// with `prepare_instance`).
#[tauri::command]
pub fn create_instance(
    app: AppHandle,
    name: String,
    mc_version: String,
    loader: Option<Loader>,
    loader_version: Option<String>,
) -> AppResult<Instance> {
    let name = name.trim().to_string();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::Invalid("Give the instance a name (up to 64 characters)".into()));
    }
    if mc_version.trim().is_empty() {
        return Err(AppError::Invalid("Pick a Minecraft version".into()));
    }
    check_loader(loader)?;
    let dir = unique_dir(&root(&app), &name);
    fs::create_dir_all(dir.join("mods"))?;
    let meta = Meta {
        name,
        launcher: Launcher::FluxWb,
        mc_version: Some(mc_version.trim().to_string()),
        loader: loader.or(Some(Loader::Vanilla)),
        loader_version: loader_version.filter(|v| !v.trim().is_empty()),
        icon: None,
    };
    let made = write(&dir, &meta, Some("blank")).and_then(|_| add(&app, &dir, &meta));
    if made.is_err() {
        // Nothing points at the folder yet, so don't leave it behind.
        let _ = fs::remove_dir_all(&dir);
    }
    logs::info(format!("created FluxWB instance {}", dir.display()));
    made
}

/// Copies a linked instance into a new FluxWB instance. The original is never changed.
#[tauri::command]
pub async fn convert_instance(app: AppHandle, instance_id: i64, job_id: String) -> AppResult<Instance> {
    let job = Job::start(&app, job_id);
    let (from, meta) = db::with(&app, |c| {
        AppResult::Ok((super::path_of(c, instance_id)?, super::meta_of(c, instance_id)?))
    })?;
    if meta.launcher == Launcher::FluxWb {
        return Err(AppError::Invalid("This is already a FluxWB instance".into()));
    }
    check_loader(meta.loader)?;
    let dir = unique_dir(&root(&app), &meta.name);
    job.progress(0, 0, "Copying files");
    let (src, dest) = (from.clone(), dir.clone());
    let copied = tauri::async_runtime::spawn_blocking(move || util::copy_tree(&src, &dest))
        .await
        .map_err(|e| AppError::Invalid(format!("Copy failed: {e}")))?;
    let meta = Meta { launcher: Launcher::FluxWb, icon: None, ..meta };
    let made = copied
        .map_err(AppError::from)
        .and_then(|_| {
            // Another launcher's own instance file would be misleading in the copy.
            let _ = fs::remove_file(dir.join(FILE));
            write(&dir, &meta, Some("converted"))
        })
        .and_then(|_| add(&app, &dir, &meta));
    if made.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_slugs_and_unique() {
        let root = std::env::temp_dir().join(format!("fluxwb-managed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(unique_dir(&root, "Fabric 26.4 (mods!)"), root.join("fabric-26-4-mods"));
        fs::create_dir_all(root.join("fabric-26-4-mods")).unwrap();
        assert_eq!(unique_dir(&root, "Fabric 26.4 (mods!)"), root.join("fabric-26-4-mods-2"));
        assert_eq!(unique_dir(&root, "..//"), root.join("instance"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn instance_file_round_trips_and_ignores_atlauncher() {
        let dir = std::env::temp_dir().join(format!("fluxwb-instfile-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // ATLauncher's instance.json has no FluxWB marker.
        fs::write(dir.join(FILE), r#"{"launcher":{"name":"x"}}"#).unwrap();
        assert!(detect(&dir).is_none());
        let meta = Meta {
            name: "My pack".into(),
            launcher: Launcher::FluxWb,
            mc_version: Some("26.4".into()),
            loader: Some(Loader::Fabric),
            loader_version: None,
            icon: None,
        };
        write(&dir, &meta, Some("blank")).unwrap();
        let got = detect(&dir).unwrap();
        assert_eq!(
            (got.name.as_str(), got.loader, got.launcher),
            ("My pack", Some(Loader::Fabric), Launcher::FluxWb)
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
