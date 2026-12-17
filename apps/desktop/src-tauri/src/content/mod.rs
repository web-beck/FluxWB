//! Installed content (mods, resource packs, shader packs) in an instance: listing,
//! hashing, identifying with Modrinth, enabling/disabling and moving to the trash.

pub mod hash;
pub mod jar;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::instances::{self, Loader};
use crate::jobs::Job;
use crate::sources::{self, curseforge, github, modrinth};
use crate::util;
use jar::JarMeta;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Mod,
    ResourcePack,
    Shader,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Mod, Kind::ResourcePack, Kind::Shader];

    pub fn dir(self) -> &'static str {
        match self {
            Kind::Mod => "mods",
            Kind::ResourcePack => "resourcepacks",
            Kind::Shader => "shaderpacks",
        }
    }

    pub fn ext(self) -> &'static str {
        if self == Kind::Mod { ".jar" } else { ".zip" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Modrinth,
    CurseForge,
    GitHub,
}

/// Where a file came from, as far as a content source knows.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Remote {
    pub source: Source,
    pub project_id: String,
    pub version_id: String,
    pub slug: Option<String>,
    pub title: String,
    pub author: Option<String>,
    pub icon_url: Option<String>,
    pub version_number: String,
    /// release | beta | alpha
    pub version_type: String,
    pub date_published: String,
    pub url: String,
    pub client_side: Option<String>,
    pub server_side: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub file_name: String,
    pub kind: Kind,
    pub enabled: bool,
    pub size: u64,
    pub sha1: String,
    pub sha512: String,
    pub fingerprint: u32,
    pub jar: Option<JarMeta>,
    pub remote: Option<Remote>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentList {
    pub items: Vec<Item>,
    /// Identification used cached data only, with the reason.
    pub warning: Option<String>,
    pub offline: bool,
}

struct LocalFile {
    file_name: String,
    kind: Kind,
    enabled: bool,
    path: PathBuf,
    size: u64,
    mtime: i64,
}

fn list_files(root: &Path) -> Vec<LocalFile> {
    let mut out = Vec::new();
    for kind in Kind::ALL {
        let disabled_ext = format!("{}.disabled", kind.ext());
        for e in fs::read_dir(root.join(kind.dir())).into_iter().flatten().flatten() {
            let Ok(meta) = e.metadata() else { continue };
            let file_name = e.file_name().to_string_lossy().into_owned();
            let lower = file_name.to_ascii_lowercase();
            let enabled = lower.ends_with(kind.ext());
            if !meta.is_file() || !(enabled || lower.ends_with(&disabled_ext)) {
                continue;
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            out.push(LocalFile { file_name, kind, enabled, path: e.path(), size: meta.len(), mtime });
        }
    }
    out
}

type CachedHash = (i64, i64, String, String, u32, Option<String>);

/// Hashes and jar metadata for each file, reusing the cache when size and mtime match.
fn scan_local(conn: &std::sync::Mutex<Connection>, root: &Path, job: &Job) -> AppResult<Vec<Item>> {
    let files = list_files(root);
    let cached: HashMap<String, CachedHash> = {
        let conn = conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT size, mtime, sha1, sha512, fingerprint, jar FROM file_cache WHERE path = ?1")?;
        files
            .iter()
            .filter_map(|f| {
                let key = f.path.to_string_lossy().into_owned();
                let row = stmt
                    .query_row([&key], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
                    })
                    .optional()
                    .ok()??;
                Some((key, row))
            })
            .collect()
    };

    let mut items = Vec::with_capacity(files.len());
    let mut fresh = Vec::new();
    for (i, f) in files.iter().enumerate() {
        job.check()?;
        job.progress(i, files.len(), &f.file_name);
        let key = f.path.to_string_lossy().into_owned();
        let (sha1, sha512, fingerprint, jar) = match cached.get(&key) {
            Some((size, mtime, sha1, sha512, fp, jar)) if *size == f.size as i64 && *mtime == f.mtime => {
                (sha1.clone(), sha512.clone(), *fp, jar.as_deref().and_then(|j| serde_json::from_str(j).ok()))
            }
            _ => {
                let bytes = fs::read(&f.path)?;
                let h = hash::hash(&bytes);
                let jar = if f.kind == Kind::Mod { jar::read(&bytes) } else { None };
                fresh.push((
                    key,
                    f.size,
                    f.mtime,
                    h.sha1.clone(),
                    h.sha512.clone(),
                    h.fingerprint,
                    jar.clone(),
                ));
                (h.sha1, h.sha512, h.fingerprint, jar)
            }
        };
        items.push(Item {
            file_name: f.file_name.clone(),
            kind: f.kind,
            enabled: f.enabled,
            size: f.size,
            sha1,
            sha512,
            fingerprint,
            jar,
            remote: None,
        });
    }

    if !fresh.is_empty() {
        let conn = conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "INSERT OR REPLACE INTO file_cache (path, size, mtime, sha1, sha512, fingerprint, jar)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for (path, size, mtime, sha1, sha512, fp, jar) in fresh {
            let jar = jar.map(|j| serde_json::to_string(&j)).transpose()?;
            stmt.execute(rusqlite::params![path, size as i64, mtime, sha1, sha512, fp, jar])?;
        }
    }
    items.sort_by_key(|i| display_name(i).to_lowercase());
    Ok(items)
}

pub fn display_name(i: &Item) -> String {
    i.remote
        .as_ref()
        .map(|r| r.title.clone())
        .or_else(|| i.jar.as_ref().and_then(|j| j.name.clone()))
        .unwrap_or_else(|| i.file_name.clone())
}

/// Looks up hashes on Modrinth. Unknown hashes are cached too, so they're only asked
/// about again after a day or on an explicit refresh.
async fn fetch_remotes(sha1s: &[String]) -> AppResult<HashMap<String, Remote>> {
    let versions = modrinth::versions_by_hash(sha1s).await?;
    if versions.is_empty() {
        return Ok(HashMap::new());
    }
    let ids: Vec<String> =
        versions.values().map(|v| v.project_id.clone()).collect::<HashSet<_>>().into_iter().collect();
    let projects: HashMap<String, modrinth::Project> =
        modrinth::projects(&ids).await?.into_iter().map(|p| (p.id.clone(), p)).collect();
    let teams: Vec<String> = projects.values().map(|p| p.team.clone()).collect();
    let owners = modrinth::team_owners(&teams).await.unwrap_or_default();
    Ok(versions
        .into_iter()
        .filter_map(|(sha1, v)| {
            let p = projects.get(&v.project_id)?;
            Some((sha1, remote_from(p, &v, owners.get(&p.team).cloned())))
        })
        .collect())
}

/// Looks up files on CurseForge by fingerprint. Keyed by SHA-1 like `fetch_remotes`.
async fn fetch_curseforge(files: &[(String, u32)]) -> AppResult<HashMap<String, Remote>> {
    if files.is_empty() {
        return Ok(HashMap::new());
    }
    let fps: Vec<u32> = files.iter().map(|(_, f)| *f).collect();
    let matches = curseforge::fingerprints(&fps).await?;
    let ids: Vec<u64> = matches.iter().map(|m| m.id).collect::<HashSet<_>>().into_iter().collect();
    let mods: HashMap<u64, curseforge::Mod> =
        curseforge::mods(&ids).await?.into_iter().map(|m| (m.id, m)).collect();
    let by_fp: HashMap<u64, &curseforge::FingerprintMatch> =
        matches.iter().map(|m| (m.file.file_fingerprint, m)).collect();
    Ok(files
        .iter()
        .filter_map(|(sha1, fp)| {
            let m = by_fp.get(&u64::from(*fp))?;
            Some((sha1.clone(), sources::remote_from_curseforge(mods.get(&m.id)?, &m.file)))
        })
        .collect())
}

pub fn remote_from(p: &modrinth::Project, v: &modrinth::Version, author: Option<String>) -> Remote {
    Remote {
        source: Source::Modrinth,
        project_id: p.id.clone(),
        version_id: v.id.clone(),
        slug: Some(p.slug.clone()),
        title: p.title.clone(),
        author,
        icon_url: p.icon_url.clone(),
        version_number: v.version_number.clone(),
        version_type: v.version_type.clone(),
        date_published: v.date_published.clone(),
        url: format!("https://modrinth.com/{}/{}", p.project_type, p.slug),
        client_side: Some(p.client_side.clone()),
        server_side: Some(p.server_side.clone()),
        categories: p.categories.clone(),
        game_versions: v.game_versions.clone(),
        loaders: v.loaders.clone(),
    }
}

const RECHECK_UNKNOWN_SECS: i64 = 24 * 60 * 60;

fn cached_remotes(conn: &Connection, sha1s: &[String]) -> AppResult<HashMap<String, (Option<Remote>, i64)>> {
    let mut stmt = conn.prepare("SELECT remote, checked_at FROM remote_cache WHERE sha1 = ?1")?;
    let mut out = HashMap::new();
    for sha1 in sha1s {
        let row: Option<(Option<String>, i64)> =
            stmt.query_row([sha1], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        if let Some((remote, at)) = row {
            out.insert(sha1.clone(), (remote.and_then(|r| serde_json::from_str(&r).ok()), at));
        }
    }
    Ok(out)
}

pub fn cache_remote(conn: &Connection, sha1: &str, remote: Option<&Remote>) -> AppResult<()> {
    let json = remote.map(serde_json::to_string).transpose()?;
    conn.execute(
        "INSERT OR REPLACE INTO remote_cache (sha1, remote, checked_at) VALUES (?1, ?2, ?3)",
        rusqlite::params![sha1, json, util::now()],
    )?;
    Ok(())
}

/// Fills `remote` on each item. Returns a warning when the network lookup failed and
/// only cached data was used, plus whether that was because we're offline.
async fn identify(app: &AppHandle, items: &mut [Item], refresh: bool) -> AppResult<(Option<String>, bool)> {
    let sha1s: Vec<String> = items.iter().map(|i| i.sha1.clone()).collect();
    let mut cache = db::with(app, |c| cached_remotes(c, &sha1s))?;
    let now = util::now();
    let need: Vec<String> = sha1s
        .iter()
        .filter(|s| match cache.get(*s) {
            None => true,
            Some((None, at)) => refresh || now - at > RECHECK_UNKNOWN_SECS,
            Some(_) => refresh,
        })
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    let mut warning = (None, false);
    if !need.is_empty() {
        match fetch_remotes(&need).await {
            Ok(mut found) => {
                // Second source: CurseForge fingerprints for what Modrinth doesn't know.
                let mut checked_all = true;
                if curseforge::has_key() {
                    let rest: Vec<(String, u32)> = items
                        .iter()
                        .filter(|i| need.contains(&i.sha1) && !found.contains_key(&i.sha1))
                        .map(|i| (i.sha1.clone(), i.fingerprint))
                        .collect();
                    match fetch_curseforge(&rest).await {
                        Ok(cf) => found.extend(cf),
                        Err(e) => {
                            checked_all = false;
                            warning = (Some(e.to_string()), e.is_offline());
                        }
                    }
                }
                db::with(app, |conn| {
                    // A hash is only cached as unknown once every source has been asked.
                    for sha1 in need.iter().filter(|s| checked_all || found.contains_key(*s)) {
                        let r = found.get(sha1);
                        cache_remote(conn, sha1, r)?;
                        cache.insert(sha1.clone(), (r.cloned(), now));
                    }
                    AppResult::Ok(())
                })?
            }
            Err(e) => warning = (Some(e.to_string()), e.is_offline()),
        }
    }
    for i in items.iter_mut() {
        i.remote = cache.get(&i.sha1).and_then(|(r, _)| r.clone());
    }
    // Last: files the user linked to a GitHub repo.
    let unknown: Vec<&str> = items.iter().filter(|i| i.remote.is_none()).map(|i| i.sha1.as_str()).collect();
    let links = db::with(app, |c| github::links(c, &unknown))?;
    for i in items.iter_mut().filter(|i| i.remote.is_none()) {
        i.remote = links.get(&i.sha1).map(github::Link::remote);
    }
    Ok(warning)
}

/// Fills in an unknown Minecraft version or loader from the mods themselves: the loader
/// most jars are built for, and the game version when every identified mod agrees on one.
fn infer(items: &[Item]) -> (Option<String>, Option<Loader>) {
    let mods: Vec<&Item> = items.iter().filter(|i| i.kind == Kind::Mod && i.enabled).collect();
    let mut counts: HashMap<Loader, usize> = HashMap::new();
    for l in mods.iter().filter_map(|i| i.jar.as_ref()).flat_map(|j| &j.loaders) {
        *counts.entry(*l).or_default() += 1;
    }
    let loader = counts.into_iter().max_by_key(|(l, n)| (*n, *l == Loader::Fabric)).map(|(l, _)| l);

    let mut common: Option<HashSet<&String>> = None;
    for r in mods.iter().filter_map(|i| i.remote.as_ref()) {
        let set: HashSet<&String> = r.game_versions.iter().collect();
        common = Some(match common {
            None => set,
            Some(c) => c.intersection(&set).copied().collect(),
        });
    }
    let mc = common.filter(|c| c.len() == 1).and_then(|c| c.into_iter().next().cloned());
    (mc, loader)
}

#[tauri::command]
pub async fn list_content(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    refresh: bool,
) -> AppResult<ContentList> {
    load(&app, instance_id, &Job::start(&app, job_id), refresh).await
}

/// Scans, hashes and identifies an instance's content, and fills in an unknown
/// Minecraft version or loader from what it finds.
pub async fn load(app: &AppHandle, instance_id: i64, job: &Job, refresh: bool) -> AppResult<ContentList> {
    let root = db::with(app, |c| instances::path_of(c, instance_id))?;
    let (app2, job2, dir) = (app.clone(), job.clone(), root.clone());
    let mut items =
        tauri::async_runtime::spawn_blocking(move || scan_local(&app2.state::<Db>().0, &dir, &job2))
            .await
            .map_err(|e| AppError::Invalid(format!("scan failed: {e}")))??;
    job.progress(items.len(), items.len(), "");

    let (warning, offline) = identify(app, &mut items, refresh).await?;
    if let Err(e) = instances::lock::write(&root, &items) {
        crate::logs::error(format!("couldn't write content.lock.json: {e}"));
    }
    let (mc, loader) = infer(&items);
    db::with(app, |c| instances::fill_missing(c, instance_id, mc, loader))?;
    Ok(ContentList { items, warning, offline })
}

#[tauri::command]
pub fn set_content_enabled(
    db: State<Db>,
    instance_id: i64,
    kind: Kind,
    file_names: Vec<String>,
    enabled: bool,
) -> AppResult<()> {
    let conn = db.0.lock().unwrap();
    let root = instances::path_of(&conn, instance_id)?;
    util::ensure_minecraft_closed(&root)?;
    let dir = root.join(kind.dir());
    for name in file_names {
        // `.disabled` suffix, as used by the Modrinth App and Prism Launcher.
        let target = match (enabled, name.strip_suffix(".disabled")) {
            (true, Some(base)) => base.to_string(),
            (false, None) => format!("{name}.disabled"),
            _ => continue,
        };
        let from = util::child(&dir, &name)?;
        let to = util::child(&dir, &target)?;
        if to.exists() {
            return Err(AppError::Invalid(format!("Can't rename {name}: {target} already exists")));
        }
        fs::rename(&from, &to)?;
        // The rename keeps size and mtime, so move the cache entry with it.
        conn.execute(
            "UPDATE OR REPLACE file_cache SET path = ?1 WHERE path = ?2",
            (to.to_string_lossy(), from.to_string_lossy()),
        )?;
    }
    Ok(())
}

/// Forgets cached hashes and source lookups (not links, preferences or snapshots), so the
/// next scan re-reads every file and asks the sources again.
#[tauri::command]
pub fn clear_cache(db: State<Db>) -> AppResult<()> {
    db.0.lock().unwrap().execute_batch("DELETE FROM file_cache; DELETE FROM remote_cache;")?;
    github::clear_cache();
    crate::logs::info("cache cleared");
    Ok(())
}

/// Changes whenever a content file is added, removed, renamed or rewritten, so the UI
/// can notice changes made outside FluxWB by polling this cheaply.
#[tauri::command]
pub fn content_stamp(db: State<Db>, instance_id: i64) -> AppResult<String> {
    let root = instances::path_of(&db.0.lock().unwrap(), instance_id)?;
    let mut files: Vec<String> =
        list_files(&root).into_iter().map(|f| format!("{}|{}|{}", f.file_name, f.size, f.mtime)).collect();
    files.sort();
    Ok(hash::hash(files.join("\n").as_bytes()).sha1)
}

/// Moves files to the OS trash (recoverable), never deletes outright.
#[tauri::command]
pub fn trash_content(db: State<Db>, instance_id: i64, kind: Kind, file_names: Vec<String>) -> AppResult<()> {
    let root = instances::path_of(&db.0.lock().unwrap(), instance_id)?;
    util::ensure_minecraft_closed(&root)?;
    let dir = root.join(kind.dir());
    let paths = file_names.iter().map(|n| util::child(&dir, n)).collect::<AppResult<Vec<_>>>()?;
    if let Some(p) = paths.iter().find(|p| !p.is_file()) {
        return Err(AppError::Invalid(format!("{} no longer exists", p.display())));
    }
    trash::delete_all(&paths).map_err(|e| AppError::Invalid(format!("Couldn't move to the trash: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: Kind, enabled: bool, loaders: &[Loader], versions: Option<&[&str]>) -> Item {
        Item {
            file_name: "x.jar".into(),
            kind,
            enabled,
            size: 0,
            sha1: String::new(),
            sha512: String::new(),
            fingerprint: 0,
            jar: Some(JarMeta { loaders: loaders.to_vec(), ..Default::default() }),
            remote: versions.map(|v| Remote {
                source: Source::Modrinth,
                project_id: String::new(),
                version_id: String::new(),
                slug: None,
                title: String::new(),
                author: None,
                icon_url: None,
                version_number: String::new(),
                version_type: "release".into(),
                date_published: String::new(),
                url: String::new(),
                client_side: None,
                server_side: None,
                categories: vec![],
                game_versions: v.iter().map(|s| s.to_string()).collect(),
                loaders: vec![],
            }),
        }
    }

    #[test]
    fn infers_loader_majority_and_single_common_version() {
        let items = [
            item(Kind::Mod, true, &[Loader::Fabric], Some(&["26.3", "26.4"])),
            item(Kind::Mod, true, &[Loader::Fabric, Loader::Quilt], Some(&["26.4"])),
            item(Kind::Mod, true, &[Loader::NeoForge], None),
            item(Kind::Mod, false, &[Loader::Forge], Some(&["1.20.1"])),
        ];
        assert_eq!(infer(&items), (Some("26.4".into()), Some(Loader::Fabric)));
    }

    /// Live check against Modrinth with real jars:
    /// `FLUXWB_MODS=<mods folder> cargo test identify_real_mods -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn identify_real_mods() {
        let dir = std::env::var("FLUXWB_MODS").expect("set FLUXWB_MODS to a mods folder");
        let files: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "jar"))
            .collect();
        let local: Vec<(String, Option<JarMeta>)> = files
            .iter()
            .map(|p| {
                let bytes = fs::read(p).unwrap();
                (hash::hash(&bytes).sha1, jar::read(&bytes))
            })
            .collect();
        let sha1s: Vec<String> = local.iter().map(|(s, _)| s.clone()).collect();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let found = rt.block_on(fetch_remotes(&sha1s)).unwrap();
        for (p, (sha1, jar)) in files.iter().zip(&local) {
            let r = found.get(sha1);
            println!(
                "{:45} jar={:?} remote={:?}",
                p.file_name().unwrap().to_string_lossy(),
                jar.as_ref().map(|j| (&j.id, &j.version, &j.loaders, j.icon.is_some())),
                r.map(|r| (&r.title, &r.version_number, &r.author, &r.version_type))
            );
        }
        println!("identified {}/{}", found.len(), files.len());
    }

    /// Identification and the bulk update lookup against a mocked Modrinth API.
    #[test]
    fn identifies_and_finds_updates_with_mocked_modrinth() {
        let version = |id: &str, number: &str| {
            serde_json::json!({
                "id": id, "project_id": "P1", "name": number, "version_number": number,
                "version_type": "release", "date_published": "2026-12-01T00:00:00Z",
                "game_versions": ["26.4"], "loaders": ["fabric"], "dependencies": [],
                "files": [{"url": format!("https://cdn.modrinth.com/{id}.jar"), "filename": format!("{id}.jar"),
                           "primary": true, "size": 3, "hashes": {"sha1": "aaa", "sha512": "bbb"}}]
            })
        };
        let server = crate::mock_http::serve(vec![
            ("/version_files/update", serde_json::json!({ "aaa": version("V2", "2.0") }).to_string()),
            ("/version_files", serde_json::json!({ "aaa": version("V1", "1.0") }).to_string()),
            (
                "/projects",
                serde_json::json!([{
                    "id": "P1", "slug": "mymod", "title": "My Mod", "description": "", "icon_url": null,
                    "client_side": "required", "server_side": "unsupported", "project_type": "mod",
                    "categories": ["utility"], "team": "T1"
                }])
                .to_string(),
            ),
            (
                "/teams",
                serde_json::json!([[{"team_id": "T1", "role": "Owner", "user": {"username": "maker"}}]])
                    .to_string(),
            ),
        ]);
        modrinth::TEST_BASE.with(|b| *b.borrow_mut() = Some(server.base.clone()));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

        let found = rt.block_on(fetch_remotes(&["aaa".into(), "zzz".into()])).unwrap();
        let r = &found["aaa"];
        assert_eq!(
            (r.title.as_str(), r.author.as_deref(), r.version_number.as_str(), r.server_side.as_deref()),
            ("My Mod", Some("maker"), "1.0", Some("unsupported"))
        );
        assert!(!found.contains_key("zzz"));

        let latest = rt
            .block_on(modrinth::latest_by_hash(&["aaa".into()], &["fabric".into()], &["26.4".into()]))
            .unwrap();
        assert_eq!(latest["aaa"].version_number, "2.0");
        let sent = server.requests.lock().unwrap().clone();
        let update = sent.iter().find(|r| r.path == "/version_files/update").expect("update request");
        assert_eq!(update.method, "POST");
        let body: serde_json::Value = serde_json::from_str(&update.body).unwrap();
        assert_eq!(
            (body["loaders"][0].as_str(), body["game_versions"][0].as_str()),
            (Some("fabric"), Some("26.4"))
        );
        modrinth::TEST_BASE.with(|b| *b.borrow_mut() = None);
    }

    #[test]
    fn ambiguous_version_is_not_guessed() {
        let items = [item(Kind::Mod, true, &[Loader::Fabric], Some(&["26.3", "26.4"]))];
        assert_eq!(infer(&items).0, None);
    }

    #[test]
    fn lists_only_content_files() {
        let root = std::env::temp_dir().join(format!("fluxwb-list-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (dir, name) in [
            ("mods", "a.jar"),
            ("mods", "b.jar.disabled"),
            ("mods", "notes.txt"),
            ("resourcepacks", "p.zip"),
            ("shaderpacks", "s.zip.disabled"),
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
            fs::write(root.join(dir).join(name), b"x").unwrap();
        }
        let mut got: Vec<(String, Kind, bool)> =
            list_files(&root).into_iter().map(|f| (f.file_name, f.kind, f.enabled)).collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            got,
            vec![
                ("a.jar".into(), Kind::Mod, true),
                ("b.jar.disabled".into(), Kind::Mod, false),
                ("p.zip".into(), Kind::ResourcePack, true),
                ("s.zip.disabled".into(), Kind::Shader, false),
            ]
        );
    }
}
