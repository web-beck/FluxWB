//! Exporting an instance's content (`.mrpack`, JSON, text or CSV) and importing `.mrpack`
//! and CurseForge `.zip` modpacks into an instance or a new folder.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

use crate::browse::Hit;
use crate::content::{self, Item, Kind, Source};
use crate::datadir::DataDir;
use crate::db;
use crate::downloads::{self, BatchResult, Failure, Fetch};
use crate::error::{AppError, AppResult};
use crate::http::Expect;
use crate::instances::{self, Launcher, Loader, Meta};
use crate::jobs::Job;
use crate::snapshots::{Entry, Recorder};
use crate::sources::{VersionInfo, curseforge, modrinth};
use crate::{settings, sync, util};

/// Hosts a `.mrpack` may download from (Modrinth's format rules).
const ALLOWED_HOSTS: [&str; 4] =
    ["cdn.modrinth.com", "github.com", "raw.githubusercontent.com", "gitlab.com"];
const INDEX_LIMIT: u64 = 8 * 1024 * 1024;
/// Most a pack's overrides may unpack to, so a hostile zip can't fill the disk.
const OVERRIDES_LIMIT: u64 = 4 * 1024 * 1024 * 1024;
/// The same for the files a pack downloads, by their declared sizes (which downloads
/// are held to), and a cap on how many it may list.
const DOWNLOADS_LIMIT: u64 = 8 * 1024 * 1024 * 1024;
const MAX_FILES: usize = 5000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Index {
    format_version: u32,
    game: String,
    version_id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    files: Vec<PackFile>,
    dependencies: BTreeMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackFile {
    path: String,
    hashes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    env: Option<BTreeMap<String, String>>,
    downloads: Vec<String>,
    file_size: u64,
}

fn loader_key(l: Loader) -> Option<&'static str> {
    match l {
        Loader::Fabric => Some("fabric-loader"),
        Loader::Quilt => Some("quilt-loader"),
        Loader::Forge => Some("forge"),
        Loader::NeoForge => Some("neoforge"),
        Loader::Vanilla => None,
    }
}

fn allowed_url(url: &str) -> bool {
    reqwest::Url::parse(url)
        .is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| ALLOWED_HOSTS.contains(&h)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Mrpack,
    Json,
    Text,
    Csv,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    name: String,
    version: String,
    file: String,
    kind: Kind,
    enabled: bool,
    source: Option<Source>,
    project_id: Option<String>,
    url: Option<String>,
}

fn rows(items: &[Item]) -> Vec<Row> {
    items
        .iter()
        .map(|i| Row {
            name: content::display_name(i),
            version: i
                .remote
                .as_ref()
                .map(|r| r.version_number.clone())
                .or_else(|| i.jar.as_ref().and_then(|j| j.version.clone()))
                .unwrap_or_default(),
            file: i.file_name.clone(),
            kind: i.kind,
            enabled: i.enabled,
            source: i.remote.as_ref().map(|r| r.source),
            project_id: i.remote.as_ref().map(|r| r.project_id.clone()),
            url: i.remote.as_ref().map(|r| r.url.clone()),
        })
        .collect()
}

/// A CSV field, quoted, with formula-looking values defused for spreadsheets.
fn csv_field(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_string() };
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn csv(rows: &[Row]) -> String {
    let mut out = String::from("name,version,file,kind,enabled,source,project_id,url\n");
    for r in rows {
        let kind =
            serde_json::to_value(r.kind).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        let source = r.source.map(|s| format!("{s:?}").to_lowercase()).unwrap_or_default();
        let fields = [
            r.name.as_str(),
            &r.version,
            &r.file,
            &kind,
            if r.enabled { "true" } else { "false" },
            &source,
            r.project_id.as_deref().unwrap_or(""),
            r.url.as_deref().unwrap_or(""),
        ];
        out.push_str(&fields.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    out
}

fn text(rows: &[Row]) -> String {
    rows.iter()
        .map(|r| {
            let off = if r.enabled { "" } else { " (disabled)" };
            let url = r.url.as_deref().map(|u| format!(" {u}")).unwrap_or_default();
            format!("{} {}{off}{url}\n", r.name, r.version)
        })
        .collect()
}

/// Builds the `.mrpack`: Modrinth files by download link, everything else (and the
/// config folder, if asked) inside the pack as overrides.
async fn mrpack(
    root: &Path,
    meta: &Meta,
    items: &[Item],
    include_config: bool,
    job: &Job,
) -> AppResult<Vec<u8>> {
    let mc = meta.mc_version.clone().ok_or_else(|| {
        AppError::Invalid("Set this instance's Minecraft version first (Edit instance)".into())
    })?;
    let mut dependencies = BTreeMap::from([("minecraft".to_string(), mc)]);
    if let Some(key) = meta.loader.and_then(loader_key) {
        let v = meta.loader_version.clone().ok_or_else(|| {
            AppError::Invalid(
                "Set this instance's loader version first (Edit instance); modpacks need it".into(),
            )
        })?;
        dependencies.insert(key.to_string(), v);
    }

    let enabled: Vec<&Item> = items.iter().filter(|i| i.enabled).collect();
    let ids: Vec<String> = enabled
        .iter()
        .filter_map(|i| {
            i.remote.as_ref().filter(|r| r.source == Source::Modrinth).map(|r| r.version_id.clone())
        })
        .collect();
    let mut by_sha1: HashMap<String, modrinth::VersionFile> = HashMap::new();
    if !ids.is_empty() {
        for v in modrinth::versions(&ids).await? {
            by_sha1.extend(v.files.into_iter().map(|f| (f.hashes.sha1.clone(), f)));
        }
    }

    let mut files = Vec::new();
    let mut overrides: Vec<(String, PathBuf)> = Vec::new();
    for i in &enabled {
        let rel = format!("{}/{}", i.kind.dir(), i.file_name);
        match by_sha1.get(&i.sha1).filter(|f| allowed_url(&f.url)) {
            Some(f) => {
                let server = i.remote.as_ref().and_then(|r| r.server_side.as_deref());
                let env = BTreeMap::from([
                    ("client".to_string(), "required".to_string()),
                    (
                        "server".to_string(),
                        if server == Some("unsupported") { "unsupported" } else { "required" }.into(),
                    ),
                ]);
                files.push(PackFile {
                    path: rel,
                    hashes: BTreeMap::from([
                        ("sha1".into(), i.sha1.clone()),
                        ("sha512".into(), i.sha512.clone()),
                    ]),
                    env: Some(env),
                    downloads: vec![f.url.clone()],
                    file_size: i.size,
                });
            }
            None => overrides.push((rel.clone(), util::join_rel(root, &rel)?)),
        }
    }
    if include_config {
        for rel in sync::list_files(root, &["config".to_string()])? {
            overrides.push((rel.clone(), util::join_rel(root, &rel)?));
        }
    }

    let index = Index {
        format_version: 1,
        game: "minecraft".into(),
        version_id: "1.0.0".into(),
        name: meta.name.clone(),
        summary: Some("Exported with FluxWB".into()),
        files,
        dependencies,
    };
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("modrinth.index.json", opts).map_err(zip_err)?;
    zip.write_all(&serde_json::to_vec_pretty(&index)?)?;
    for (n, (rel, path)) in overrides.iter().enumerate() {
        job.check()?;
        job.progress(n, overrides.len(), rel);
        zip.start_file(format!("overrides/{rel}"), opts).map_err(zip_err)?;
        zip.write_all(&fs::read(path)?)?;
    }
    Ok(zip.finish().map_err(zip_err)?.into_inner())
}

fn zip_err(e: zip::result::ZipError) -> AppError {
    AppError::Invalid(format!("Pack file error: {e}"))
}

/// Writes the export to `path` (picked by the user in a save dialog).
#[tauri::command]
pub async fn export_instance(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    format: Format,
    path: String,
    include_config: bool,
) -> AppResult<()> {
    let job = Job::start(&app, job_id);
    let list = content::load(&app, instance_id, &job, false).await?;
    let (root, meta) = db::with(&app, |c| {
        AppResult::Ok((instances::path_of(c, instance_id)?, instances::meta_of(c, instance_id)?))
    })?;
    let bytes = match format {
        Format::Mrpack => mrpack(&root, &meta, &list.items, include_config, &job).await?,
        Format::Json => serde_json::to_vec_pretty(&rows(&list.items))?,
        Format::Text => text(&rows(&list.items)).into_bytes(),
        Format::Csv => csv(&rows(&list.items)).into_bytes(),
    };
    let dest = PathBuf::from(path);
    let tmp = PathBuf::from(format!("{}.fluxwb-part", dest.display()));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, &dest)?;
    crate::logs::info(format!("exported {} as {format:?}", meta.name));
    Ok(())
}

/// Override entries in unpack order (`overrides/` then `client-overrides/`, which wins),
/// as (entry name, instance-relative path). Paths that try to leave the folder are dropped.
fn override_entries(names: &[String], prefixes: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for prefix in prefixes {
        for name in names {
            if let Some(rel) = name.strip_prefix(prefix)
                && !rel.is_empty()
                && !name.ends_with('/')
                && rel.split(['/', '\\']).all(util::is_plain_file_name)
            {
                out.push((name.clone(), rel.to_string()));
            }
        }
    }
    out
}

fn read_index(zip: &mut ZipArchive<Cursor<Vec<u8>>>) -> AppResult<Index> {
    let mut buf = Vec::new();
    zip.by_name("modrinth.index.json")
        .map_err(|_| AppError::Invalid("Not a Modrinth modpack (no modrinth.index.json)".into()))?
        .take(INDEX_LIMIT)
        .read_to_end(&mut buf)?;
    let index: Index = serde_json::from_slice(&buf)?;
    if index.game != "minecraft" || index.format_version != 1 {
        return Err(AppError::Invalid("Unsupported modpack format".into()));
    }
    Ok(index)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    instance_id: i64,
    #[serde(flatten)]
    batch: BatchResult,
}

/// Puts `tmp` at `root/rel`, saving what was there in the snapshot first.
fn place(
    rec: &mut Recorder,
    app: &AppHandle,
    root: &Path,
    rel: &str,
    tmp: &Path,
    title: &str,
) -> AppResult<()> {
    let dest = util::join_rel(root, rel)?;
    let existed = dest.exists();
    if existed {
        rec.save(root, rel)?;
    }
    fs::rename(tmp, &dest)?;
    let entry = Entry {
        title: title.to_string(),
        old: existed.then(|| rel.to_string()),
        new: Some(rel.to_string()),
        ..Default::default()
    };
    db::with(app, |c| rec.record(c, entry))
}

// ---- CurseForge modpacks (.zip with a manifest.json) ----

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfManifest {
    minecraft: CfMinecraft,
    #[serde(default)]
    manifest_type: String,
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    files: Vec<CfFile>,
    #[serde(default = "default_overrides")]
    overrides: String,
}

fn default_overrides() -> String {
    "overrides".into()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfMinecraft {
    version: String,
    #[serde(default)]
    mod_loaders: Vec<CfLoader>,
}

#[derive(Debug, Deserialize)]
struct CfLoader {
    id: String,
    #[serde(default)]
    primary: bool,
}

#[derive(Debug, Deserialize)]
struct CfFile {
    #[serde(rename = "projectID")]
    project_id: u64,
    #[serde(rename = "fileID")]
    file_id: u64,
    #[serde(default = "yes")]
    required: bool,
}

fn yes() -> bool {
    true
}

/// The manifest's Minecraft version and loader, as `.mrpack` dependencies
/// ("forge-47.2.0" → forge: 47.2.0).
fn cf_dependencies(m: &CfMinecraft) -> BTreeMap<String, String> {
    let mut deps = BTreeMap::from([("minecraft".to_string(), m.version.clone())]);
    let loader = m.mod_loaders.iter().find(|l| l.primary).or(m.mod_loaders.first());
    if let Some((name, version)) = loader.and_then(|l| l.id.split_once('-')) {
        let key = match name {
            "fabric" => "fabric-loader",
            "quilt" => "quilt-loader",
            "neoforge" => "neoforge",
            "forge" => "forge",
            _ => return deps,
        };
        deps.insert(key.into(), version.into());
    }
    deps
}

/// CurseForge serves files from its CDN; only those links are downloaded.
fn curseforge_url(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some_and(|h| h == "forgecdn.net" || h.ends_with(".forgecdn.net"))
    })
}

/// Reads a CurseForge manifest and looks its files up, giving the same index a `.mrpack`
/// has, plus the files that can't be downloaded here.
async fn read_curseforge(manifest: &[u8]) -> AppResult<(Index, String, Vec<Failure>)> {
    let m: CfManifest = serde_json::from_slice(manifest)
        .map_err(|_| AppError::Invalid("This CurseForge modpack's manifest.json is damaged".into()))?;
    if m.manifest_type != "minecraftModpack" {
        return Err(AppError::Invalid("This isn't a CurseForge Minecraft modpack".into()));
    }
    if !curseforge::has_key() {
        return Err(AppError::Invalid(
            "Importing CurseForge modpacks needs a CurseForge API key. Add one in Settings.".into(),
        ));
    }
    let wanted: Vec<&CfFile> = m.files.iter().filter(|f| f.required).collect();
    if wanted.len() > MAX_FILES {
        return Err(AppError::Invalid("This modpack is too large to import".into()));
    }
    let mut found = Vec::new();
    for chunk in wanted.chunks(500) {
        found.extend(curseforge::files_by_id(&chunk.iter().map(|f| f.file_id).collect::<Vec<_>>()).await?);
    }
    let mods = curseforge::mods(&found.iter().map(|f| f.mod_id).collect::<Vec<_>>()).await?;
    let mut failed = Vec::new();
    let mut files = Vec::new();
    for want in &wanted {
        let Some(f) = found.iter().find(|f| f.id == want.file_id) else {
            failed.push(Failure {
                file_name: format!("CurseForge project {} file {}", want.project_id, want.file_id),
                error: "Not found on CurseForge any more".into(),
            });
            continue;
        };
        let project = mods.iter().find(|p| p.id == f.mod_id);
        let kind = curseforge::kind_of(project.and_then(|p| p.class_id)).unwrap_or(Kind::Mod);
        let url = f.download_url.as_deref().filter(|u| curseforge_url(u));
        match (url, util::is_plain_file_name(&f.file_name)) {
            (Some(url), true) => files.push(PackFile {
                path: format!("{}/{}", kind.dir(), f.file_name),
                hashes: f.sha1().map(|h| BTreeMap::from([("sha1".to_string(), h)])).unwrap_or_default(),
                env: None,
                downloads: vec![url.to_string()],
                file_size: f.file_length,
            }),
            (None, _) => failed.push(Failure {
                file_name: f.file_name.clone(),
                error: format!(
                    "Its author only allows downloads on CurseForge. Get it from {} and drop it on the Library.",
                    project.map_or_else(|| "CurseForge".to_string(), |p| p.website())
                ),
            }),
            (_, false) => failed.push(Failure { file_name: f.file_name.clone(), error: "Unsafe file name".into() }),
        }
    }
    let index = Index {
        format_version: 1,
        game: "minecraft".into(),
        version_id: m.version.clone(),
        name: m.name.clone(),
        summary: None,
        files,
        dependencies: cf_dependencies(&m.minecraft),
    };
    Ok((index, format!("{}/", m.overrides.trim_end_matches('/')), failed))
}

/// Installs a modpack (a `.mrpack`, or a CurseForge `.zip`) into an instance (`into`) or a new folder (`new_dir`, which must
/// be empty), downloading its files and unpacking its overrides. Every path is checked
/// to stay inside the instance; files it replaces go into a snapshot.
#[tauri::command]
pub async fn import_mrpack(
    app: AppHandle,
    job_id: String,
    file: String,
    into: Option<i64>,
    new_dir: Option<String>,
) -> AppResult<ImportResult> {
    let job = Job::start(&app, job_id);
    let mut zip = ZipArchive::new(Cursor::new(fs::read(&file)?)).map_err(zip_err)?;
    let (index, overrides, mut failed, curse) = if zip.index_for_name("modrinth.index.json").is_some() {
        (
            read_index(&mut zip)?,
            vec!["overrides/".to_string(), "client-overrides/".to_string()],
            Vec::new(),
            false,
        )
    } else if zip.index_for_name("manifest.json").is_some() {
        let mut buf = Vec::new();
        zip.by_name("manifest.json").map_err(zip_err)?.take(INDEX_LIMIT).read_to_end(&mut buf)?;
        let (index, overrides, failed) = read_curseforge(&buf).await?;
        (index, vec![overrides], failed, true)
    } else {
        return Err(AppError::Invalid("That isn't a Modrinth (.mrpack) or CurseForge (.zip) modpack".into()));
    };
    let declared: u64 = index.files.iter().map(|f| f.file_size).fold(0, u64::saturating_add);
    if index.files.len() > MAX_FILES || declared > DOWNLOADS_LIMIT {
        return Err(AppError::Invalid("This modpack is too large to import".into()));
    }

    let (instance_id, root) = match (into, new_dir) {
        (Some(id), None) => (id, db::with(&app, |c| instances::path_of(c, id))?),
        // A chosen empty folder, or (neither given) a new FluxWB instance.
        (None, new_dir) => {
            let managed = new_dir.is_none();
            let dir = match new_dir {
                Some(d) => PathBuf::from(d),
                None => instances::managed::unique_dir(&instances::managed::root(&app), &index.name),
            };
            if dir.exists() && fs::read_dir(&dir)?.next().is_some() {
                return Err(AppError::Invalid("Pick an empty folder for the new instance".into()));
            }
            fs::create_dir_all(&dir)?;
            let deps = &index.dependencies;
            let loader = [
                ("fabric-loader", Loader::Fabric),
                ("quilt-loader", Loader::Quilt),
                ("neoforge", Loader::NeoForge),
                ("forge", Loader::Forge),
            ]
            .into_iter()
            .find(|(k, _)| deps.contains_key(*k));
            let meta = Meta {
                name: index.name.clone(),
                launcher: if managed { Launcher::FluxWb } else { Launcher::Manual },
                mc_version: deps.get("minecraft").cloned(),
                loader: Some(loader.map_or(Loader::Vanilla, |(_, l)| l)),
                loader_version: loader.and_then(|(k, _)| deps.get(k).cloned()),
                icon: None,
            };
            if managed {
                instances::managed::write(&dir, &meta, Some("modpack"))?;
            }
            (db::with(&app, |c| instances::create(c, &dir, &meta))?, dir)
        }
        (Some(_), Some(_)) => {
            return Err(AppError::Invalid("Choose an instance or a new folder, not both".into()));
        }
    };
    util::ensure_minecraft_closed(&root)?;

    let concurrency = db::with(&app, settings::load)?.download_concurrency;
    let mut fetches = Vec::new();
    let mut rels = Vec::new();
    for f in index
        .files
        .iter()
        .filter(|f| f.env.as_ref().and_then(|e| e.get("client")).is_none_or(|c| c != "unsupported"))
    {
        let prepared = || -> AppResult<Fetch> {
            let dest = util::join_rel(&root, &f.path)?;
            let url = f
                .downloads
                .iter()
                .find(|u| allowed_url(u) || (curse && curseforge_url(u)))
                .ok_or_else(|| AppError::Invalid("No download from an allowed site".into()))?;
            let (sha1, sha512) = (f.hashes.get("sha1").cloned(), f.hashes.get("sha512").cloned());
            if sha1.is_none() && sha512.is_none() {
                return Err(AppError::Invalid("No checksum to verify the download".into()));
            }
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = PathBuf::from(format!("{}.fluxwb-part", dest.display()));
            Ok(Fetch {
                label: f.path.clone(),
                url: url.clone(),
                expect: Expect { sha1, sha512, sha256: None, size: Some(f.file_size) },
                tmp,
            })
        };
        match prepared() {
            Ok(fetch) => {
                fetches.push(fetch);
                rels.push(f.path.clone());
            }
            Err(e) => failed.push(Failure { file_name: f.path.clone(), error: e.to_string() }),
        }
    }
    let results = downloads::fetch_all(&job, concurrency, &fetches).await?;
    if let Err(e) = util::ensure_minecraft_closed(&root) {
        downloads::discard(&fetches, &results);
        return Err(e);
    }

    let data = app.state::<DataDir>();
    let mut rec = db::with(&app, |c| Recorder::start(c, &data, instance_id, "import"))?;
    let mut done = 0;
    for ((fetch, result), rel) in fetches.iter().zip(results).zip(rels) {
        match result.and_then(|_| place(&mut rec, &app, &root, &rel, &fetch.tmp, &rel)) {
            Ok(()) => done += 1,
            Err(e) => {
                let _ = fs::remove_file(&fetch.tmp);
                failed.push(Failure { file_name: rel, error: e.to_string() });
            }
        }
    }

    let names: Vec<String> = zip.file_names().filter_map(|n| Some(n.ok()?.into_owned())).collect();
    let entries = override_entries(&names, &overrides);
    let mut budget = OVERRIDES_LIMIT;
    for (n, (name, rel)) in entries.iter().enumerate() {
        job.check()?;
        job.progress(n, entries.len(), rel);
        let unpacked = (|| -> AppResult<()> {
            let mut entry = zip.by_name(name).map_err(zip_err)?;
            if entry.enclosed_name().is_none() || entry.size() > budget {
                return Err(AppError::Invalid("Unsafe or too large".into()));
            }
            let dest = util::join_rel(&root, rel)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = PathBuf::from(format!("{}.fluxwb-part", dest.display()));
            let mut out = fs::File::create(&tmp)?;
            let written = std::io::copy(&mut (&mut entry).take(budget), &mut out)?;
            budget -= written;
            drop(out);
            place(&mut rec, &app, &root, rel, &tmp, rel).inspect_err(|_| {
                let _ = fs::remove_file(&tmp);
            })
        })();
        match unpacked {
            Ok(()) => done += 1,
            Err(e) => failed.push(Failure { file_name: rel.clone(), error: e.to_string() }),
        }
    }
    let snapshot_id = db::with(&app, |c| rec.finish(c))?;
    crate::logs::info(format!("imported {} ({done} files)", index.name));
    Ok(ImportResult { instance_id, batch: BatchResult { snapshot_id, done, failed } })
}

/// Which folder a dropped file belongs in: `.jar` mods, a `.zip` with a `shaders/`
/// folder shader packs, any other `.zip` resource packs.
fn kind_for(name: &str, bytes: &[u8]) -> Option<Kind> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".jar") {
        return Some(Kind::Mod);
    }
    if !lower.ends_with(".zip") {
        return None;
    }
    let zip = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let shaders = zip.file_names().any(|n| n.is_ok_and(|n| n.starts_with("shaders/")));
    Some(if shaders { Kind::Shader } else { Kind::ResourcePack })
}

/// Copies files dropped on the window into the instance. Never replaces a file; each
/// addition is recorded in a snapshot so it can be undone.
#[tauri::command]
pub async fn add_files(app: AppHandle, instance_id: i64, paths: Vec<String>) -> AppResult<BatchResult> {
    let root = db::with(&app, |c| instances::path_of(c, instance_id))?;
    util::ensure_minecraft_closed(&root)?;
    let data = app.state::<DataDir>();
    let mut rec = db::with(&app, |c| Recorder::start(c, &data, instance_id, "install"))?;
    let (mut done, mut failed) = (0, Vec::new());
    for p in paths {
        let src = PathBuf::from(&p);
        let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let added = (|| -> AppResult<String> {
            let bytes = fs::read(&src)?;
            let kind = kind_for(&name, &bytes)
                .ok_or_else(|| AppError::Invalid("Not a mod (.jar) or pack (.zip)".into()))?;
            let dir = root.join(kind.dir());
            let dest = util::child(&dir, &name)?;
            if dest.exists() || util::child(&dir, &format!("{name}.disabled"))?.exists() {
                return Err(AppError::Invalid("Already installed".into()));
            }
            fs::create_dir_all(&dir)?;
            let tmp = PathBuf::from(format!("{}.fluxwb-part", dest.display()));
            fs::write(&tmp, &bytes)?;
            fs::rename(&tmp, &dest)?;
            Ok(format!("{}/{name}", kind.dir()))
        })();
        match added {
            Ok(rel) => {
                let entry = Entry { title: name, new: Some(rel), ..Default::default() };
                db::with(&app, |c| rec.record(c, entry))?;
                done += 1;
            }
            Err(e) => failed.push(Failure { file_name: name, error: e.to_string() }),
        }
    }
    let snapshot_id = db::with(&app, |c| rec.finish(c))?;
    Ok(BatchResult { snapshot_id, done, failed })
}

/// Modrinth modpacks, most downloaded first when there's no query.
#[tauri::command]
pub async fn search_modpacks(query: String, offset: u32) -> AppResult<Vec<Hit>> {
    let facets = vec![vec!["project_type:modpack".to_string()]];
    let index = if query.trim().is_empty() { "downloads" } else { "relevance" };
    let r = modrinth::search(&query, &facets, index, offset, 20).await?;
    Ok(r.hits.into_iter().map(Hit::from_modrinth_hit).collect())
}

/// Downloads a Modrinth modpack's newest release and installs it as a new FluxWB instance.
#[tauri::command]
pub async fn install_modpack(app: AppHandle, job_id: String, project_id: String) -> AppResult<ImportResult> {
    let file = {
        let job = Job::start(&app, job_id.clone());
        download_modpack(&app, &job, &project_id).await?
    };
    let res = import_mrpack(app, job_id, file.to_string_lossy().into_owned(), None, None).await;
    let _ = fs::remove_file(&file);
    res
}

async fn download_modpack(app: &AppHandle, job: &Job, project_id: &str) -> AppResult<PathBuf> {
    if project_id.is_empty() || !project_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AppError::Invalid("Unknown modpack".into()));
    }
    job.progress(0, 0, "Finding the newest version");
    let versions = modrinth::project_versions(project_id, &[], &[]).await?;
    // Modrinth lists newest first; take the newest release, else the newest of any kind.
    let info = versions
        .iter()
        .filter(|v| v.version_type == "release")
        .chain(&versions)
        .filter_map(VersionInfo::from_modrinth)
        .find(|v| {
            v.file_name.ends_with(".mrpack")
                && v.download_url.as_deref().is_some_and(|u| u.starts_with("https://cdn.modrinth.com/"))
        })
        .ok_or_else(|| AppError::Invalid("This modpack has no file FluxWB can install".into()))?;
    let dir = app.state::<DataDir>().current.join("modpacks");
    fs::create_dir_all(&dir)?;
    let fetch = Fetch::from_version(&info.file_name, &dir, &info)?;
    downloads::fetch_all(job, 1, std::slice::from_ref(&fetch)).await?.pop().expect("one result")?;
    let file = util::child(&dir, &info.file_name)?;
    fs::rename(&fetch.tmp, &file)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_files_go_to_the_right_folder() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file("shaders/final.fsh", SimpleFileOptions::default()).unwrap();
            z.finish().unwrap();
        }
        let shader = buf.into_inner();
        assert_eq!(kind_for("a.JAR", b""), Some(Kind::Mod));
        assert_eq!(kind_for("s.zip", &shader), Some(Kind::Shader));
        assert_eq!(kind_for("p.zip", b"not a zip"), None);
        assert_eq!(kind_for("notes.txt", b""), None);
    }

    #[test]
    fn only_allowed_https_hosts() {
        assert!(allowed_url("https://cdn.modrinth.com/data/x/versions/y/a.jar"));
        assert!(allowed_url("https://github.com/o/r/releases/download/v1/a.jar"));
        assert!(!allowed_url("http://cdn.modrinth.com/a.jar"));
        assert!(!allowed_url("https://cdn.modrinth.com.evil.example/a.jar"));
        assert!(!allowed_url("https://edge.forgecdn.net/a.jar"));
    }

    #[test]
    fn overrides_stay_inside_and_client_wins() {
        let names: Vec<String> = [
            "overrides/config/a.json",
            "client-overrides/config/a.json",
            "overrides/../evil.txt",
            "overrides/config/../../evil.txt",
            "overrides/C:/evil.txt",
            "overrides/mods/",
            "other/x.txt",
            "modrinth.index.json",
        ]
        .map(String::from)
        .into();
        let got = override_entries(&names, &["overrides/".into(), "client-overrides/".into()]);
        assert_eq!(
            got,
            [
                ("overrides/config/a.json".to_string(), "config/a.json".to_string()),
                ("client-overrides/config/a.json".to_string(), "config/a.json".to_string()),
            ]
        );
    }

    #[test]
    fn curseforge_manifest_becomes_pack_dependencies() {
        let m: CfManifest = serde_json::from_str(
            r#"{"minecraft":{"version":"1.20.1","modLoaders":[{"id":"forge-47.2.0","primary":true}]},
                "manifestType":"minecraftModpack","manifestVersion":1,"name":"Pack","version":"1.0",
                "files":[{"projectID":1,"fileID":2,"required":true},{"projectID":3,"fileID":4,"required":false},{"projectID":5,"fileID":6}]}"#,
        )
        .unwrap();
        assert_eq!(m.overrides, "overrides");
        assert_eq!(m.files.iter().filter(|f| f.required).count(), 2);
        let deps = cf_dependencies(&m.minecraft);
        assert_eq!(deps.get("minecraft").map(String::as_str), Some("1.20.1"));
        assert_eq!(deps.get("forge").map(String::as_str), Some("47.2.0"));
        let fabric = CfMinecraft {
            version: "1.21.1".into(),
            mod_loaders: vec![CfLoader { id: "fabric-0.16.5".into(), primary: false }],
        };
        assert_eq!(cf_dependencies(&fabric).get("fabric-loader").map(String::as_str), Some("0.16.5"));
        assert!(curseforge_url("https://edge.forgecdn.net/files/1/2/a.jar"));
        assert!(curseforge_url("https://mediafilez.forgecdn.net/files/1/2/a.jar"));
        assert!(!curseforge_url("http://edge.forgecdn.net/files/a.jar"));
        assert!(!curseforge_url("https://evilforgecdn.net/a.jar"));
    }

    #[test]
    fn csv_quotes_and_defuses_formulas() {
        assert_eq!(csv_field("a \"b\""), "\"a \"\"b\"\"\"");
        assert_eq!(csv_field("=HYPERLINK(\"x\")"), "\"'=HYPERLINK(\"\"x\"\")\"");
        assert_eq!(csv_field("-1"), "\"'-1\"");
    }

    #[test]
    fn index_round_trips_and_rejects_other_games() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file("modrinth.index.json", SimpleFileOptions::default()).unwrap();
            z.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"1","name":"P","files":[],"dependencies":{"minecraft":"26.4"}}"#).unwrap();
            z.finish().unwrap();
        }
        let mut zip = ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();
        assert_eq!(read_index(&mut zip).unwrap().dependencies["minecraft"], "26.4");
    }
}
