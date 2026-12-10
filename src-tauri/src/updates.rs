//! Checking for and installing newer versions of installed content from Modrinth,
//! CurseForge and linked GitHub repos. Every batch is snapshotted first so it can be rolled back from History.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::content::{self, Item, Kind, Remote, Source};
use crate::datadir::DataDir;
use crate::db::{self, Db};
use crate::downloads::{self, BatchResult, Failure, Fetch};
use crate::error::{AppError, AppResult};
use crate::instances::{self, Loader};
use crate::jobs::Job;
use crate::settings::{self, Channel};
use crate::snapshots::{Entry, Recorder};
use crate::sources::{self, VersionInfo, curseforge, github, modrinth};
use crate::util;

/// Per-mod update preferences, keyed by project.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pref {
    /// Never offer updates.
    pub pinned: bool,
    /// The least stable channel allowed for this mod; None follows the global setting.
    pub channel: Option<Channel>,
}

fn prefs(conn: &Connection, instance_id: i64) -> AppResult<HashMap<String, Pref>> {
    let mut stmt =
        conn.prepare("SELECT project_id, pinned, channel FROM content_prefs WHERE instance_id = ?1")?;
    let rows = stmt.query_map([instance_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, Option<String>>(2)?))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (project, pinned, channel) = row?;
        let channel = channel.and_then(|c| Channel::ALL.into_iter().find(|x| x.as_str() == c));
        out.insert(project, Pref { pinned, channel });
    }
    Ok(out)
}

/// Release types an item may update to.
fn allowed(global: &[Channel], pref: Option<Channel>) -> Vec<&'static str> {
    match pref {
        Some(c) => Channel::ALL[..=c as usize].iter().map(|c| c.as_str()).collect(),
        None => global.iter().map(|c| c.as_str()).collect(),
    }
}

/// The newest allowed candidate published after the installed version. Mod version
/// strings are too messy to compare, so this goes by publish date.
fn newer<'a>(current: &Remote, candidates: &'a [VersionInfo], allowed: &[&str]) -> Option<&'a VersionInfo> {
    candidates
        .iter()
        .filter(|v| allowed.contains(&v.version_type.as_str()))
        .filter(|v| v.id != current.version_id && v.date_published > current.date_published)
        .max_by(|a, b| a.date_published.cmp(&b.date_published))
}

/// Modrinth loader names to look for: the instance's for mods, otherwise what the
/// installed version was published for (e.g. `minecraft` for resource packs, `iris` for shaders).
fn loaders_for(kind: Kind, instance: Option<Loader>, remote: &Remote) -> Vec<String> {
    let own = instance.filter(|_| kind == Kind::Mod).map(|l| l.mod_loaders()).unwrap_or_default();
    if own.is_empty() { remote.loaders.clone() } else { own.iter().map(|s| s.to_string()).collect() }
}

fn from_source(items: &[Item], source: Source) -> Vec<(&Item, &Remote)> {
    items.iter().filter_map(|i| i.remote.as_ref().filter(|r| r.source == source).map(|r| (i, r))).collect()
}

/// The newest version for `mc` of each item's project, keyed by the item's SHA-1.
async fn latest_for(
    items: &[(&Item, &Remote)],
    loader: Option<Loader>,
    mc: &str,
    job: &Job,
) -> AppResult<HashMap<String, modrinth::Version>> {
    let mut groups: HashMap<Vec<String>, Vec<String>> = HashMap::new();
    for (i, r) in items {
        groups.entry(loaders_for(i.kind, loader, r)).or_default().push(i.sha1.clone());
    }
    let mut out = HashMap::new();
    for (loaders, sha1s) in groups {
        job.check()?;
        out.extend(modrinth::latest_by_hash(&sha1s, &loaders, &[mc.to_string()]).await?);
    }
    Ok(out)
}

fn require_mc(meta: &instances::Meta) -> AppResult<String> {
    meta.mc_version.clone().ok_or_else(|| {
        AppError::Invalid("Set this instance's Minecraft version first (Edit instance)".into())
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    source: Source,
    file_name: String,
    kind: Kind,
    project_id: String,
    title: String,
    icon_url: Option<String>,
    /// The project page, for updates that must be downloaded by hand.
    url: String,
    current_version: String,
    version_id: String,
    version_number: String,
    version_type: String,
    date_published: String,
    changelog: Option<String>,
    /// The author only allows downloads on the source's website.
    blocked: bool,
    pinned: bool,
    channel: Option<Channel>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheck {
    updates: Vec<Update>,
    /// How many items were checked (identified on a source).
    checked: usize,
    /// CurseForge items skipped because no API key is set.
    skipped: usize,
    checked_at: i64,
}

fn update(item: &Item, current: &Remote, v: &VersionInfo, pref: &Pref) -> Update {
    Update {
        source: current.source,
        file_name: item.file_name.clone(),
        kind: item.kind,
        project_id: current.project_id.clone(),
        title: current.title.clone(),
        icon_url: current.icon_url.clone(),
        url: current.url.clone(),
        current_version: current.version_number.clone(),
        version_id: v.id.clone(),
        version_number: v.version_number.clone(),
        version_type: v.version_type.clone(),
        date_published: v.date_published.clone(),
        changelog: v.changelog.clone(),
        blocked: v.download_url.is_none(),
        pinned: pref.pinned,
        channel: pref.channel,
    }
}

#[tauri::command]
pub async fn check_updates(app: AppHandle, instance_id: i64, job_id: String) -> AppResult<UpdateCheck> {
    let job = Job::start(&app, job_id);
    let list = content::load(&app, instance_id, &job, false).await?;
    let (meta, global, prefs) = db::with(&app, |c| {
        AppResult::Ok((instances::meta_of(c, instance_id)?, settings::load(c)?, prefs(c, instance_id)?))
    })?;
    let mc = require_mc(&meta)?;
    let mr = from_source(&list.items, Source::Modrinth);
    let cf = from_source(&list.items, Source::CurseForge);
    let gh = from_source(&list.items, Source::GitHub);
    let cf_key = curseforge::has_key();
    let total = mr.len() + if cf_key { cf.len() } else { 0 } + gh.len();
    let latest = latest_for(&mr, meta.loader, &mc, &job).await?;

    let mut updates = Vec::new();
    for (n, (item, current)) in mr.iter().chain(if cf_key { &cf[..] } else { &[] }).enumerate() {
        job.check()?;
        job.progress(n, total, &current.title);
        let pref = prefs.get(&current.project_id).cloned().unwrap_or_default();
        let allowed = allowed(&global.allowed_channels, pref.channel);
        let top = latest.get(&item.sha1).and_then(VersionInfo::from_modrinth);
        // Modrinth's bulk endpoint ignores channels, so look further only when its pick
        // isn't allowed. CurseForge has no bulk endpoint, so each project is asked.
        let candidates = match top {
            Some(v) if allowed.contains(&v.version_type.as_str()) => vec![v],
            _ if current.source == Source::Modrinth && !latest.contains_key(&item.sha1) => continue,
            _ => {
                sources::project_versions(
                    current.source,
                    &current.project_id,
                    item.kind,
                    Some(&mc),
                    meta.loader,
                )
                .await?
            }
        };
        if let Some(v) = newer(current, &candidates, &allowed) {
            updates.push(update(item, current, v, &pref));
        }
    }
    // GitHub: the release asset the saved pattern (or the heuristics) picks.
    for (n, (item, current)) in gh.iter().enumerate() {
        job.check()?;
        job.progress(total - gh.len() + n, total, &current.title);
        let pref = prefs.get(&current.project_id).cloned().unwrap_or_default();
        let allowed = allowed(&global.allowed_channels, pref.channel);
        let pattern = db::with(&app, |c| github::pattern(c, instance_id, &current.project_id))?;
        let re = github::compile(pattern.as_deref())?;
        let releases = github::releases(&current.project_id).await?;
        let candidates =
            sources::github_versions(&current.project_id, &releases, Some(&mc), meta.loader, re.as_ref());
        if let Some(v) = newer(current, &candidates, &allowed) {
            updates.push(update(item, current, v, &pref));
        }
    }
    let skipped = if cf_key { 0 } else { cf.len() };
    Ok(UpdateCheck { updates, checked: total, skipped, checked_at: util::now() })
}

#[tauri::command]
pub fn set_content_pref(db: State<Db>, instance_id: i64, project_id: String, pref: Pref) -> AppResult<()> {
    db.0.lock().unwrap().execute(
        "INSERT INTO content_prefs (instance_id, project_id, pinned, channel) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (instance_id, project_id) DO UPDATE SET pinned = excluded.pinned, channel = excluded.channel",
        (instance_id, project_id, pref.pinned, pref.channel.map(Channel::as_str)),
    )?;
    Ok(())
}

/// What the UI asks to install. Title and current version are only shown in History;
/// the download itself is looked up on the source by version id.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRequest {
    source: Source,
    kind: Kind,
    file_name: String,
    version_id: String,
    title: String,
    current_version: String,
}

struct Plan {
    req: UpdateRequest,
    to_version: String,
    link: Option<github::Link>,
    fetch: Fetch,
    old: PathBuf,
    new: PathBuf,
    new_name: String,
}

fn plan(
    root: &Path,
    versions: &HashMap<(Source, String), VersionInfo>,
    req: UpdateRequest,
) -> Result<Plan, Failure> {
    let checks = || -> AppResult<(String, Option<github::Link>, Fetch, PathBuf, PathBuf, String)> {
        let dir = root.join(req.kind.dir());
        let old = util::child(&dir, &req.file_name)?;
        if !old.is_file() {
            return Err(AppError::Invalid(format!("{} no longer exists", req.file_name)));
        }
        let v = versions
            .get(&(req.source, req.version_id.clone()))
            .ok_or_else(|| AppError::Invalid("The source no longer has that version".into()))?;
        // A disabled mod stays disabled after updating.
        let disabled = req.file_name.ends_with(".disabled");
        let new_name = if disabled { format!("{}.disabled", v.file_name) } else { v.file_name.clone() };
        let new = util::child(&dir, &new_name)?;
        if new != old && new.exists() {
            return Err(AppError::Invalid(format!("{new_name} is already installed")));
        }
        let link = (v.source == Source::GitHub).then(|| github::Link::from_version(v));
        Ok((v.version_number.clone(), link, Fetch::from_version(&req.title, &dir, v)?, old, new, new_name))
    };
    match checks() {
        Ok((to_version, link, fetch, old, new, new_name)) => {
            Ok(Plan { req, to_version, link, fetch, old, new, new_name })
        }
        Err(e) => Err(Failure { file_name: req.file_name, error: e.to_string() }),
    }
}

#[tauri::command]
pub async fn apply_updates(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    updates: Vec<UpdateRequest>,
) -> AppResult<BatchResult> {
    let job = Job::start(&app, job_id);
    let (root, concurrency) = db::with(&app, |c| {
        AppResult::Ok((instances::path_of(c, instance_id)?, settings::load(c)?.download_concurrency))
    })?;
    util::ensure_minecraft_closed(&root)?;
    let mut versions = HashMap::new();
    for source in [Source::Modrinth, Source::CurseForge, Source::GitHub] {
        let ids: Vec<String> =
            updates.iter().filter(|u| u.source == source).map(|u| u.version_id.clone()).collect();
        let found = sources::versions_by_id(source, &ids).await?;
        versions.extend(found.into_iter().map(|v| ((source, v.id.clone()), v)));
    }

    let mut failed = Vec::new();
    let mut plans = Vec::new();
    for req in updates {
        match plan(&root, &versions, req) {
            Ok(p) => plans.push(p),
            Err(f) => failed.push(f),
        }
    }

    // Download everything first; nothing in the instance changes until a file is verified.
    let (fetches, plans): (Vec<Fetch>, Vec<_>) =
        plans.into_iter().map(|p| (p.fetch, (p.req, p.to_version, p.link, p.old, p.new, p.new_name))).unzip();
    let results = downloads::fetch_all(&job, concurrency, &fetches).await?;
    // Minecraft may have started while downloading.
    if let Err(e) = util::ensure_minecraft_closed(&root) {
        downloads::discard(&fetches, &results);
        return Err(e);
    }

    let data = app.state::<DataDir>();
    let mut rec = db::with(&app, |c| Recorder::start(c, &data, instance_id, "update"))?;
    let mut done = 0;
    for ((fetch, result), (req, to_version, link, old, new, new_name)) in
        fetches.iter().zip(results).zip(plans)
    {
        if let Err(e) = result {
            failed.push(Failure { file_name: req.file_name, error: e.to_string() });
            continue;
        }
        let dir = req.kind.dir();
        let old_rel = format!("{dir}/{}", req.file_name);
        if let Err(e) =
            rec.save(&root, &old_rel).and_then(|_| fs::rename(&fetch.tmp, &new).map_err(AppError::from))
        {
            let _ = fs::remove_file(&fetch.tmp);
            failed.push(Failure { file_name: req.file_name, error: e.to_string() });
            continue;
        }
        let entry = Entry {
            title: req.title,
            old: Some(old_rel),
            new: Some(format!("{dir}/{new_name}")),
            from_version: Some(req.current_version),
            to_version: Some(to_version),
            rolled_back: false,
        };
        db::with(&app, |c| rec.record(c, entry))?;
        if let Some(link) = link
            && let Err(e) = github::remember(&app, &new, &link)
        {
            failed.push(Failure {
                file_name: new_name.clone(),
                error: format!("Updated, but couldn't keep the GitHub link: {e}"),
            });
        }
        // Only now that the new file is in place does the old one go (it's in the snapshot).
        if new != old
            && let Err(e) = fs::remove_file(&old)
        {
            failed.push(Failure {
                file_name: req.file_name,
                error: format!("Couldn't remove the old file: {e}"),
            });
        }
        done += 1;
    }
    let snapshot_id = db::with(&app, |c| rec.finish(c))?;
    Ok(BatchResult { snapshot_id, done, failed })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpgradeRow {
    file_name: String,
    kind: Kind,
    title: String,
    enabled: bool,
    /// Known on Modrinth; false means it can't be checked.
    identified: bool,
    current_version: Option<String>,
    target_version: Option<String>,
    target_type: Option<String>,
}

/// Dry run for moving an instance to another Minecraft version: which content has a
/// compatible version there and which would be left behind. Changes nothing.
#[tauri::command]
pub async fn upgrade_preview(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    mc_version: String,
) -> AppResult<Vec<UpgradeRow>> {
    let job = Job::start(&app, job_id);
    let list = content::load(&app, instance_id, &job, false).await?;
    let meta = db::with(&app, |c| instances::meta_of(c, instance_id))?;
    let mut targets: HashMap<String, VersionInfo> =
        latest_for(&from_source(&list.items, Source::Modrinth), meta.loader, &mc_version, &job)
            .await?
            .iter()
            .filter_map(|(sha1, v)| Some((sha1.clone(), VersionInfo::from_modrinth(v)?)))
            .collect();
    let cf_key = curseforge::has_key();
    if cf_key {
        for (item, r) in from_source(&list.items, Source::CurseForge) {
            job.check()?;
            let vs =
                sources::project_versions(r.source, &r.project_id, item.kind, Some(&mc_version), meta.loader)
                    .await?;
            if let Some(v) = sources::pick_best(&vs, &["release", "beta", "alpha"]) {
                targets.insert(item.sha1.clone(), v);
            }
        }
    }
    Ok(list
        .items
        .iter()
        .map(|i| {
            let target = targets.get(&i.sha1);
            UpgradeRow {
                file_name: i.file_name.clone(),
                kind: i.kind,
                title: content::display_name(i),
                enabled: i.enabled,
                // Without a key, CurseForge items can't be checked.
                identified: i.remote.as_ref().is_some_and(|r| {
                    r.source == Source::Modrinth || (r.source == Source::CurseForge && cf_key)
                }),
                current_version: i.remote.as_ref().map(|r| r.version_number.clone()),
                target_version: target.map(|v| v.version_number.clone()),
                target_type: target.map(|v| v.version_type.clone()),
            }
        })
        .collect())
}

/// Minecraft release versions, newest first.
#[tauri::command]
pub async fn list_game_versions() -> AppResult<Vec<String>> {
    Ok(modrinth::game_versions()
        .await?
        .into_iter()
        .filter(|v| v.version_type == "release")
        .map(|v| v.version)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(id: &str, kind: &str, date: &str) -> VersionInfo {
        let v: modrinth::Version = serde_json::from_value(serde_json::json!({
            "id": id, "project_id": "p", "name": id, "version_number": id, "version_type": kind,
            "date_published": date, "game_versions": ["26.4"], "loaders": ["fabric"],
            "files": [{"url": "https://x/a.jar", "filename": "a.jar", "primary": true, "size": 1,
                       "hashes": {"sha1": "s", "sha512": "t"}}]
        }))
        .unwrap();
        VersionInfo::from_modrinth(&v).unwrap()
    }

    fn installed(id: &str, date: &str) -> Remote {
        serde_json::from_value(serde_json::json!({
            "source": "modrinth", "projectId": "p", "versionId": id, "title": "P", "versionNumber": id,
            "versionType": "release", "datePublished": date, "url": ""
        }))
        .unwrap()
    }

    #[test]
    fn channel_preference_overrides_global() {
        assert_eq!(allowed(&[Channel::Release], None), ["release"]);
        assert_eq!(allowed(&[Channel::Release], Some(Channel::Beta)), ["release", "beta"]);
        assert_eq!(allowed(&[Channel::Release, Channel::Alpha], None), ["release", "alpha"]);
        assert_eq!(allowed(&[Channel::Beta], Some(Channel::Release)), ["release"]);
    }

    #[test]
    fn picks_newest_allowed_by_date() {
        let cur = installed("a", "2026-03-01T00:00:00Z");
        let vs = [
            version("old", "release", "2026-01-01T00:00:00Z"),
            version("a", "release", "2026-03-01T00:00:00Z"),
            version("r2", "release", "2026-04-01T00:00:00Z"),
            version("b3", "beta", "2026-05-01T00:00:00Z"),
        ];
        assert_eq!(newer(&cur, &vs, &["release"]).unwrap().id, "r2");
        assert_eq!(newer(&cur, &vs, &["release", "beta"]).unwrap().id, "b3");
        // Installed a beta newer than every release: nothing to offer.
        let beta = installed("b3", "2026-05-01T00:00:00Z");
        assert!(newer(&beta, &vs, &["release"]).is_none());
    }

    #[test]
    fn loaders_follow_instance_for_mods_only() {
        let mut r = installed("a", "");
        r.loaders = vec!["iris".into()];
        assert_eq!(loaders_for(Kind::Mod, Some(Loader::Quilt), &r), ["quilt", "fabric"]);
        assert_eq!(loaders_for(Kind::Shader, Some(Loader::Fabric), &r), ["iris"]);
        assert_eq!(loaders_for(Kind::Mod, None, &r), ["iris"]);
    }
}
