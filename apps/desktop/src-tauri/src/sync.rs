//! Copying and syncing files between instances: a diff preview first, then the chosen
//! changes, each target snapshotted so the sync can be rolled back from History.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use regex::Regex;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::content::{self, Kind, Source};
use crate::datadir::DataDir;
use crate::db::{self, Db};
use crate::downloads::{self, Failure, Fetch};
use crate::error::{AppError, AppResult};
use crate::instances::{self, Meta};
use crate::jobs::Job;
use crate::settings;
use crate::snapshots::{Entry, Recorder};
use crate::sources::{self, VersionInfo, curseforge};
use crate::util;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Add and update; leave extra files in the target alone.
    Copy,
    /// Make the target match the source, deleting extra files.
    Mirror,
    /// Mods by project instead of by file, fetching versions for the target's game.
    Smart,
}

/// What to do with a file that differs between source and target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Conflict {
    /// Overwrite only when the source copy is newer.
    Newer,
    /// Always overwrite.
    Source,
    /// Never overwrite.
    Skip,
    /// Overwrite when the source is newer; the user decides for each target-newer file.
    Ask,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spec {
    pub source_id: i64,
    pub target_ids: Vec<i64>,
    /// Instance-relative files or folders, e.g. `mods`, `options.txt`, `config/sodium`.
    pub paths: Vec<String>,
    /// Glob patterns. Without a `/` they match the file name, otherwise the whole path.
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    pub mode: Mode,
    pub conflict: Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Added,
    /// Differs, and the source copy is newer.
    Updated,
    /// Differs, and the target copy is newer.
    Conflict,
    Deleted,
    Unchanged,
    /// Smart sync found no version of this mod for the target.
    Incompatible,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    path: String,
    status: Status,
    title: Option<String>,
    size: u64,
    source_mtime: Option<i64>,
    target_mtime: Option<i64>,
    note: Option<String>,
    /// Smart sync: download this instead of copying.
    #[serde(skip)]
    fetch: Option<VersionInfo>,
    /// Smart sync: the version that will be downloaded.
    version: Option<String>,
}

impl Change {
    fn new(path: String, status: Status) -> Self {
        Self {
            path,
            status,
            title: None,
            size: 0,
            source_mtime: None,
            target_mtime: None,
            note: None,
            fetch: None,
            version: None,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetDiff {
    target_id: i64,
    changes: Vec<Change>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct FileInfo {
    size: u64,
    mtime: i64,
}

/// `*` (not across `/`), `**` (anything) and `?` to a regex anchored at both ends.
fn glob(pattern: &str) -> AppResult<Regex> {
    let mut re = String::from("^");
    let mut chars = pattern.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
                re.push_str(".*");
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    re.push('$');
    Regex::new(&re).map_err(|e| AppError::Invalid(format!("Bad pattern {pattern}: {e}")))
}

struct Filter {
    include: Vec<(bool, Regex)>,
    exclude: Vec<(bool, Regex)>,
}

impl Filter {
    fn new(include: &[String], exclude: &[String]) -> AppResult<Self> {
        let compile = |ps: &[String]| {
            ps.iter()
                .filter(|p| !p.trim().is_empty())
                .map(|p| Ok((p.contains('/'), glob(p)?)))
                .collect::<AppResult<Vec<_>>>()
        };
        Ok(Self { include: compile(include)?, exclude: compile(exclude)? })
    }

    fn allows(&self, rel: &str) -> bool {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let hit = |list: &[(bool, Regex)]| {
            list.iter().any(|(full, re)| re.is_match(if *full { rel } else { name }))
        };
        (self.include.is_empty() || hit(&self.include)) && !hit(&self.exclude)
    }
}

/// Files under each of `paths` in `root`, keyed by instance-relative path with `/`.
/// Links are skipped so a sync never follows them out of the instance.
fn walk(root: &Path, paths: &[String], filter: &Filter) -> AppResult<BTreeMap<String, FileInfo>> {
    fn visit(dir: &Path, rel: &str, filter: &Filter, out: &mut BTreeMap<String, FileInfo>) {
        let Ok(meta) = fs::symlink_metadata(dir) else { return };
        if meta.file_type().is_symlink() {
            return;
        }
        if meta.is_file() {
            if filter.allows(rel) && !rel.ends_with(".fluxwb-part") {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs() as i64);
                out.insert(rel.to_string(), FileInfo { size: meta.len(), mtime });
            }
            return;
        }
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            visit(&e.path(), &format!("{rel}/{name}"), filter, out);
        }
    }
    let mut out = BTreeMap::new();
    for p in paths {
        let rel = p.trim().trim_matches(|c| c == '/' || c == '\\').replace('\\', "/");
        visit(&util::join_rel(root, &rel)?, &rel, filter, &mut out);
    }
    Ok(out)
}

/// Every file under `paths` in `root`, instance-relative, never following links.
pub fn list_files(root: &Path, paths: &[String]) -> AppResult<Vec<String>> {
    Ok(walk(root, paths, &Filter::new(&[], &[])?)?.into_keys().collect())
}

/// Compares two file lists. `same` checks contents when sizes match but times differ.
fn diff_files(
    src: &BTreeMap<String, FileInfo>,
    dst: &BTreeMap<String, FileInfo>,
    mirror: bool,
    same: impl Fn(&str) -> bool,
) -> Vec<Change> {
    let mut out = Vec::new();
    for (rel, s) in src {
        let mut c = Change::new(rel.clone(), Status::Added);
        c.size = s.size;
        c.source_mtime = Some(s.mtime);
        if let Some(d) = dst.get(rel) {
            c.target_mtime = Some(d.mtime);
            c.status = if s.size == d.size && (s.mtime == d.mtime || same(rel)) {
                Status::Unchanged
            } else if s.mtime >= d.mtime {
                Status::Updated
            } else {
                Status::Conflict
            };
        }
        out.push(c);
    }
    if mirror {
        for (rel, d) in dst.iter().filter(|(rel, _)| !src.contains_key(*rel)) {
            let mut c = Change::new(rel.clone(), Status::Deleted);
            c.size = d.size;
            c.target_mtime = Some(d.mtime);
            out.push(c);
        }
    }
    out
}

/// Whether a change is carried out. `overwrite` lists the conflicts the user chose to
/// overwrite when the policy is Ask.
fn applies(c: &Change, policy: Conflict, overwrite: &HashSet<String>) -> bool {
    match c.status {
        Status::Added | Status::Deleted => true,
        Status::Updated => policy != Conflict::Skip,
        Status::Conflict => match policy {
            Conflict::Source => true,
            Conflict::Ask => overwrite.contains(&c.path),
            Conflict::Newer | Conflict::Skip => false,
        },
        Status::Unchanged | Status::Incompatible => false,
    }
}

fn same_content(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Mods by project: what the target lacks, copied when it runs the same game and loader,
/// otherwise the best version for the target fetched from the mod's source.
async fn smart_mods(
    app: &AppHandle,
    job: &Job,
    spec: &Spec,
    target_id: i64,
    filter: &Filter,
) -> AppResult<Vec<Change>> {
    let src = content::load(app, spec.source_id, job, false).await?;
    let dst = content::load(app, target_id, job, false).await?;
    let (sm, dm, global): (Meta, Meta, _) = db::with(app, |c| {
        AppResult::Ok((
            instances::meta_of(c, spec.source_id)?,
            instances::meta_of(c, target_id)?,
            settings::load(c)?,
        ))
    })?;
    let same_game = sm.mc_version == dm.mc_version && sm.loader == dm.loader;
    let mc = dm.mc_version.clone();
    if !same_game && mc.is_none() {
        return Err(AppError::Invalid(
            "Set the target's Minecraft version first (Edit instance) for smart sync".into(),
        ));
    }
    let allowed: Vec<&str> = global.allowed_channels.iter().map(|c| c.as_str()).collect();
    let have: HashSet<(Source, &str)> = dst
        .items
        .iter()
        .filter_map(|i| i.remote.as_ref().map(|r| (r.source, r.project_id.as_str())))
        .collect();
    let names: HashSet<&str> = dst.items.iter().map(|i| i.file_name.as_str()).collect();

    let mut out = Vec::new();
    for item in src.items.iter().filter(|i| i.kind == Kind::Mod && i.enabled) {
        job.check()?;
        let rel = format!("mods/{}", item.file_name);
        if !filter.allows(&rel) {
            continue;
        }
        let mut c = Change::new(rel, Status::Unchanged);
        c.title = Some(content::display_name(item));
        c.size = item.size;
        let r = item.remote.as_ref();
        if r.is_some_and(|r| have.contains(&(r.source, r.project_id.as_str())))
            || names.contains(item.file_name.as_str())
        {
            out.push(c);
            continue;
        }
        if same_game {
            c.status = Status::Added;
            out.push(c);
            continue;
        }
        c.status = Status::Incompatible;
        let fetchable = |r: &&content::Remote| {
            r.source == Source::Modrinth || (r.source == Source::CurseForge && curseforge::has_key())
        };
        match r.filter(fetchable) {
            None => {
                c.note =
                    Some("Not found on Modrinth or CurseForge, so no other version can be looked up".into())
            }
            Some(r) => {
                let vs =
                    sources::project_versions(r.source, &r.project_id, Kind::Mod, mc.as_deref(), dm.loader)
                        .await?;
                match sources::pick_best(&vs, &allowed) {
                    None => c.note = Some("No version for the target's Minecraft version and loader".into()),
                    Some(v) if v.download_url.is_none() => {
                        c.note = Some("Only downloadable from its website".into())
                    }
                    Some(v) => {
                        c.status = if names.contains(v.file_name.as_str()) {
                            Status::Unchanged
                        } else {
                            Status::Added
                        };
                        c.path = format!("mods/{}", v.file_name);
                        c.version = Some(v.version_number.clone());
                        c.fetch = Some(v);
                    }
                }
            }
        }
        out.push(c);
    }
    Ok(out)
}

fn roots(conn: &Connection, spec: &Spec, target: i64) -> AppResult<(PathBuf, PathBuf)> {
    Ok((instances::path_of(conn, spec.source_id)?, instances::path_of(conn, target)?))
}

async fn diff_target(app: &AppHandle, job: &Job, spec: &Spec, target_id: i64) -> AppResult<Vec<Change>> {
    let (src_root, dst_root) = db::with(app, |c| roots(c, spec, target_id))?;
    let filter = Filter::new(&spec.include, &spec.exclude)?;
    // Smart sync handles mods itself; everything else is synced as files.
    let smart = spec.mode == Mode::Smart;
    let paths: Vec<String> =
        spec.paths.iter().filter(|p| !(smart && p.trim_matches('/') == "mods")).cloned().collect();
    let src = walk(&src_root, &paths, &filter)?;
    let dst = walk(&dst_root, &paths, &filter)?;
    let same = |rel: &str| match (util::join_rel(&src_root, rel), util::join_rel(&dst_root, rel)) {
        (Ok(a), Ok(b)) => same_content(&a, &b),
        _ => false,
    };
    let mut changes = diff_files(&src, &dst, spec.mode == Mode::Mirror, same);
    if smart && spec.paths.iter().any(|p| p.trim_matches('/') == "mods") {
        changes.extend(smart_mods(app, job, spec, target_id, &filter).await?);
    }
    Ok(changes)
}

fn validate(spec: &Spec) -> AppResult<()> {
    if spec.target_ids.is_empty() {
        return Err(AppError::Invalid("Pick at least one target instance".into()));
    }
    if spec.target_ids.contains(&spec.source_id) {
        return Err(AppError::Invalid("An instance can't sync with itself".into()));
    }
    if spec.paths.iter().all(|p| p.trim().is_empty()) {
        return Err(AppError::Invalid("Pick something to sync".into()));
    }
    Ok(())
}

/// The diff for every target. Changes nothing.
#[tauri::command]
pub async fn sync_preview(app: AppHandle, job_id: String, spec: Spec) -> AppResult<Vec<TargetDiff>> {
    validate(&spec)?;
    let job = Job::start(&app, job_id);
    let mut out = Vec::new();
    for &target_id in &spec.target_ids {
        job.check()?;
        out.push(TargetDiff { target_id, changes: diff_target(&app, &job, &spec, target_id).await? });
    }
    Ok(out)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetResult {
    target_id: i64,
    snapshot_id: Option<i64>,
    done: usize,
    failed: Vec<Failure>,
}

/// Copies `src_root/rel` over `dst_root/rel` through a temp file.
fn copy_file(src_root: &Path, dst_root: &Path, rel: &str) -> AppResult<()> {
    let from = util::join_rel(src_root, rel)?;
    let to = util::join_rel(dst_root, rel)?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = PathBuf::from(format!("{}.fluxwb-part", to.display()));
    fs::copy(&from, &tmp)?;
    fs::rename(&tmp, &to).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// Recomputes each target's diff (the preview isn't trusted) and carries out the changes
/// the conflict policy allows. `overwrite` holds, per target, the conflicts to overwrite.
#[tauri::command]
pub async fn sync_apply(
    app: AppHandle,
    job_id: String,
    spec: Spec,
    overwrite: HashMap<i64, Vec<String>>,
) -> AppResult<Vec<TargetResult>> {
    validate(&spec)?;
    let job = Job::start(&app, job_id);
    let concurrency = db::with(&app, settings::load)?.download_concurrency;
    let mut results = Vec::new();
    for &target_id in &spec.target_ids {
        let (src_root, dst_root) = db::with(&app, |c| roots(c, &spec, target_id))?;
        util::ensure_minecraft_closed(&src_root)?;
        util::ensure_minecraft_closed(&dst_root)?;
        let chosen: HashSet<String> = overwrite.get(&target_id).into_iter().flatten().cloned().collect();
        let changes: Vec<Change> = diff_target(&app, &job, &spec, target_id)
            .await?
            .into_iter()
            .filter(|c| applies(c, spec.conflict, &chosen))
            .collect();

        // Smart sync downloads first, so nothing changes until they're verified.
        let mods_dir = dst_root.join(Kind::Mod.dir());
        let mut fetches = Vec::new();
        let mut failed = Vec::new();
        for c in changes.iter().filter(|c| c.fetch.is_some()) {
            let v = c.fetch.as_ref().expect("filtered");
            fs::create_dir_all(&mods_dir)?;
            match Fetch::from_version(c.title.as_deref().unwrap_or(&c.path), &mods_dir, v) {
                Ok(f) => fetches.push((c.path.clone(), f)),
                Err(e) => failed.push(Failure { file_name: c.path.clone(), error: e.to_string() }),
            }
        }
        let (fetch_paths, fetch_list): (Vec<String>, Vec<Fetch>) = fetches.into_iter().unzip();
        let fetched = downloads::fetch_all(&job, concurrency, &fetch_list).await?;
        let mut downloaded: HashMap<String, (&Fetch, AppResult<()>)> = HashMap::new();
        for ((p, f), r) in fetch_paths.into_iter().zip(&fetch_list).zip(fetched) {
            downloaded.insert(p, (f, r));
        }

        let data = app.state::<DataDir>();
        let mut rec = db::with(&app, |c| Recorder::start(c, &data, target_id, "sync"))?;
        let mut done = 0;
        for (n, c) in changes.iter().enumerate() {
            job.progress(n, changes.len(), &c.path);
            let existed = util::join_rel(&dst_root, &c.path)?.exists();
            let result = (|| -> AppResult<Entry> {
                let title = c.title.clone().unwrap_or_else(|| c.path.clone());
                if c.status == Status::Deleted {
                    rec.save(&dst_root, &c.path)?;
                    fs::remove_file(util::join_rel(&dst_root, &c.path)?)?;
                    return Ok(Entry { title, old: Some(c.path.clone()), new: None, ..Default::default() });
                }
                if existed {
                    rec.save(&dst_root, &c.path)?;
                }
                match downloaded.remove(&c.path) {
                    Some((f, r)) => {
                        let placed =
                            r.and_then(|_| Ok(fs::rename(&f.tmp, util::join_rel(&dst_root, &c.path)?)?));
                        if placed.is_err() {
                            let _ = fs::remove_file(&f.tmp);
                        }
                        placed?;
                    }
                    None if c.fetch.is_some() => return Err(AppError::Invalid("Not downloaded".into())),
                    None => copy_file(&src_root, &dst_root, &c.path)?,
                }
                Ok(Entry {
                    title,
                    old: existed.then(|| c.path.clone()),
                    new: Some(c.path.clone()),
                    to_version: c.version.clone(),
                    ..Default::default()
                })
            })();
            match result {
                Ok(entry) => {
                    db::with(&app, |conn| rec.record(conn, entry))?;
                    done += 1;
                }
                Err(e) => failed.push(Failure { file_name: c.path.clone(), error: e.to_string() }),
            }
        }
        // Downloads that weren't used (an earlier step failed) are removed.
        for (f, _) in downloaded.into_values() {
            let _ = fs::remove_file(&f.tmp);
        }
        let snapshot_id = db::with(&app, |c| rec.finish(c))?;
        results.push(TargetResult { target_id, snapshot_id, done, failed });
    }
    Ok(results)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    id: i64,
    name: String,
    spec: Spec,
}

#[tauri::command]
pub fn list_sync_profiles(db: State<Db>) -> AppResult<Vec<Profile>> {
    let conn = db.0.lock().unwrap();
    let mut stmt = conn.prepare("SELECT id, name, spec FROM sync_profiles ORDER BY name COLLATE NOCASE")?;
    let rows =
        stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (id, name, spec) = row?;
        // A profile saved by an older version that no longer parses is skipped.
        if let Ok(spec) = serde_json::from_str(&spec) {
            out.push(Profile { id, name, spec });
        }
    }
    Ok(out)
}

/// Saves under `name`, replacing a profile of the same name.
#[tauri::command]
pub fn save_sync_profile(db: State<Db>, name: String, spec: Spec) -> AppResult<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::Invalid("Give the profile a name".into()));
    }
    db.0.lock().unwrap().execute(
        "INSERT INTO sync_profiles (name, spec) VALUES (?1, ?2)
         ON CONFLICT (name) DO UPDATE SET spec = excluded.spec",
        (name, serde_json::to_string(&spec)?),
    )?;
    Ok(())
}

#[tauri::command]
pub fn delete_sync_profile(db: State<Db>, id: i64) -> AppResult<()> {
    db.0.lock().unwrap().execute("DELETE FROM sync_profiles WHERE id = ?1", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, u64, i64)]) -> BTreeMap<String, FileInfo> {
        list.iter().map(|(p, size, mtime)| (p.to_string(), FileInfo { size: *size, mtime: *mtime })).collect()
    }

    fn statuses(changes: &[Change]) -> Vec<(&str, Status)> {
        changes.iter().map(|c| (c.path.as_str(), c.status)).collect()
    }

    #[test]
    fn diff_classifies_files() {
        let src = files(&[("a", 1, 10), ("b", 2, 10), ("c", 3, 20), ("d", 3, 5), ("e", 4, 10)]);
        let dst = files(&[("b", 2, 10), ("c", 3, 10), ("d", 3, 9), ("e", 5, 99), ("x", 1, 1)]);
        // "c" and "d" have equal sizes but different times; only "c" has equal contents.
        let same = |rel: &str| rel == "c";
        let got = diff_files(&src, &dst, true, same);
        assert_eq!(
            statuses(&got),
            [
                ("a", Status::Added),
                ("b", Status::Unchanged),
                ("c", Status::Unchanged),
                ("d", Status::Conflict),
                ("e", Status::Conflict),
                ("x", Status::Deleted),
            ]
        );
        // Copy mode never deletes.
        assert!(diff_files(&src, &dst, false, same).iter().all(|c| c.status != Status::Deleted));
        let newer = diff_files(&files(&[("f", 1, 50)]), &files(&[("f", 2, 40)]), false, |_| false);
        assert_eq!(statuses(&newer), [("f", Status::Updated)]);
    }

    #[test]
    fn conflict_policies() {
        let c = |status| Change::new("p".into(), status);
        let none = HashSet::new();
        let ask_yes: HashSet<String> = ["p".to_string()].into();
        let cases = [
            (Status::Updated, Conflict::Newer, &none, true),
            (Status::Updated, Conflict::Skip, &none, false),
            (Status::Conflict, Conflict::Newer, &none, false),
            (Status::Conflict, Conflict::Source, &none, true),
            (Status::Conflict, Conflict::Ask, &none, false),
            (Status::Conflict, Conflict::Ask, &ask_yes, true),
            (Status::Added, Conflict::Skip, &none, true),
            (Status::Unchanged, Conflict::Source, &none, false),
            (Status::Incompatible, Conflict::Source, &none, false),
        ];
        for (status, policy, chosen, want) in cases {
            assert_eq!(applies(&c(status), policy, chosen), want, "{status:?} {policy:?}");
        }
    }

    #[test]
    fn globs_match_names_or_paths() {
        let f = Filter::new(&[], &["*.log".into(), "config/secret/**".into()]).unwrap();
        assert!(f.allows("config/a.json"));
        assert!(!f.allows("logs/latest.log"));
        assert!(!f.allows("config/secret/x/y.txt"));
        let only = Filter::new(&["config/*.json".into()], &[]).unwrap();
        assert!(only.allows("config/a.json"));
        assert!(!only.allows("config/sub/a.json"));
        assert!(glob("a.b").unwrap().is_match("a.b") && !glob("a.b").unwrap().is_match("axb"));
    }

    #[test]
    fn walk_lists_files_and_refuses_escapes() {
        let root = std::env::temp_dir().join(format!("fluxwb-sync-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config/sub")).unwrap();
        fs::write(root.join("config/a.json"), "1").unwrap();
        fs::write(root.join("config/sub/b.txt"), "22").unwrap();
        fs::write(root.join("config/c.fluxwb-part"), "x").unwrap();
        fs::write(root.join("options.txt"), "o").unwrap();
        let all = Filter::new(&[], &[]).unwrap();
        let got = walk(&root, &["config".into(), "options.txt".into(), "missing".into()], &all).unwrap();
        assert_eq!(got.keys().collect::<Vec<_>>(), ["config/a.json", "config/sub/b.txt", "options.txt"]);
        assert!(walk(&root, &["../x".into()], &all).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
