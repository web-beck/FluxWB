//! Checking for and installing newer versions of installed content from Modrinth. Every
//! batch is snapshotted first so it can be rolled back from History.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use tokio::sync::Semaphore;

use crate::content::{self, Item, Kind, Remote, Source};
use crate::datadir::DataDir;
use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::http::{self, Expect};
use crate::instances::{self, Loader};
use crate::jobs::Job;
use crate::settings::{self, Channel};
use crate::snapshots::{Entry, Recorder};
use crate::sources::modrinth::{self, Version};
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
fn newer<'a>(current: &Remote, candidates: &'a [Version], allowed: &[&str]) -> Option<&'a Version> {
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

fn modrinth_items(items: &[Item]) -> Vec<(&Item, &Remote)> {
    items
        .iter()
        .filter_map(|i| i.remote.as_ref().filter(|r| r.source == Source::Modrinth).map(|r| (i, r)))
        .collect()
}

/// The newest version for `mc` of each item's project, keyed by the item's SHA-1.
async fn latest_for(
    items: &[(&Item, &Remote)],
    loader: Option<Loader>,
    mc: &str,
    job: &Job,
) -> AppResult<HashMap<String, Version>> {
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
    file_name: String,
    kind: Kind,
    project_id: String,
    title: String,
    icon_url: Option<String>,
    current_version: String,
    version_id: String,
    version_number: String,
    version_type: String,
    date_published: String,
    changelog: Option<String>,
    pinned: bool,
    channel: Option<Channel>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheck {
    updates: Vec<Update>,
    /// How many items were checked (identified on Modrinth).
    checked: usize,
    checked_at: i64,
}

#[tauri::command]
pub async fn check_updates(app: AppHandle, instance_id: i64, job_id: String) -> AppResult<UpdateCheck> {
    let job = Job::start(&app, job_id);
    let list = content::load(&app, instance_id, &job, false).await?;
    let (meta, global, prefs) = db::with(&app, |c| {
        AppResult::Ok((instances::meta_of(c, instance_id)?, settings::load(c)?, prefs(c, instance_id)?))
    })?;
    let mc = require_mc(&meta)?;
    let items = modrinth_items(&list.items);
    let latest = latest_for(&items, meta.loader, &mc, &job).await?;

    let mut updates = Vec::new();
    for (n, (item, current)) in items.iter().enumerate() {
        let Some(top) = latest.get(&item.sha1) else { continue };
        job.check()?;
        job.progress(n, items.len(), &current.title);
        let pref = prefs.get(&current.project_id).cloned().unwrap_or_default();
        let allowed = allowed(&global.allowed_channels, pref.channel);
        // The bulk endpoint ignores channels, so look further only when its pick isn't allowed.
        let fallback;
        let candidates = if allowed.contains(&top.version_type.as_str()) {
            std::slice::from_ref(top)
        } else {
            let loaders = loaders_for(item.kind, meta.loader, current);
            fallback =
                modrinth::project_versions(&current.project_id, &loaders, std::slice::from_ref(&mc)).await?;
            &fallback[..]
        };
        if let Some(v) = newer(current, candidates, &allowed) {
            updates.push(Update {
                file_name: item.file_name.clone(),
                kind: item.kind,
                project_id: current.project_id.clone(),
                title: current.title.clone(),
                icon_url: current.icon_url.clone(),
                current_version: current.version_number.clone(),
                version_id: v.id.clone(),
                version_number: v.version_number.clone(),
                version_type: v.version_type.clone(),
                date_published: v.date_published.clone(),
                changelog: v.changelog.clone(),
                pinned: pref.pinned,
                channel: pref.channel,
            });
        }
    }
    Ok(UpdateCheck { updates, checked: items.len(), checked_at: util::now() })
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
/// the download itself comes from Modrinth by version id.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRequest {
    kind: Kind,
    file_name: String,
    version_id: String,
    title: String,
    current_version: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    file_name: String,
    error: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    snapshot_id: Option<i64>,
    updated: usize,
    failed: Vec<Failure>,
}

struct Plan {
    req: UpdateRequest,
    to_version: String,
    url: String,
    expect: Expect,
    old: PathBuf,
    new: PathBuf,
    tmp: PathBuf,
    new_name: String,
}

fn plan(root: &Path, versions: &HashMap<String, Version>, req: UpdateRequest) -> Result<Plan, Failure> {
    let fail =
        |file_name: &str, e: AppError| Failure { file_name: file_name.to_string(), error: e.to_string() };
    let dir = root.join(req.kind.dir());
    let old = util::child(&dir, &req.file_name).map_err(|e| fail(&req.file_name, e))?;
    let checks = || -> AppResult<(String, String, Expect, PathBuf, PathBuf, String)> {
        if !old.is_file() {
            return Err(AppError::Invalid(format!("{} no longer exists", req.file_name)));
        }
        let v = versions
            .get(&req.version_id)
            .ok_or_else(|| AppError::Invalid("Modrinth no longer has that version".into()))?;
        let f = v.primary_file().ok_or_else(|| AppError::Invalid("That version has no file".into()))?;
        // A disabled mod stays disabled after updating.
        let disabled = req.file_name.ends_with(".disabled");
        let new_name = if disabled { format!("{}.disabled", f.filename) } else { f.filename.clone() };
        let new = util::child(&dir, &new_name)?;
        if new != old && new.exists() {
            return Err(AppError::Invalid(format!("{new_name} is already installed")));
        }
        let tmp = util::child(&dir, &format!("{}.fluxwb-part", f.filename))?;
        let expect =
            Expect { sha1: Some(f.hashes.sha1.clone()), sha512: Some(f.hashes.sha512.clone()), sha256: None };
        Ok((v.version_number.clone(), f.url.clone(), expect, new, tmp, new_name))
    };
    match checks() {
        Ok((to_version, url, expect, new, tmp, new_name)) => {
            Ok(Plan { req, to_version, url, expect, old, new, tmp, new_name })
        }
        Err(e) => Err(fail(&req.file_name, e)),
    }
}

#[tauri::command]
pub async fn apply_updates(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    updates: Vec<UpdateRequest>,
) -> AppResult<ApplyResult> {
    let job = Job::start(&app, job_id);
    let (root, concurrency) = db::with(&app, |c| {
        AppResult::Ok((instances::path_of(c, instance_id)?, settings::load(c)?.download_concurrency))
    })?;
    util::ensure_minecraft_closed(&root)?;
    let ids: Vec<String> = updates.iter().map(|u| u.version_id.clone()).collect();
    let versions: HashMap<String, Version> =
        modrinth::versions(&ids).await?.into_iter().map(|v| (v.id.clone(), v)).collect();

    let mut failed = Vec::new();
    let mut plans = Vec::new();
    for req in updates {
        match plan(&root, &versions, req) {
            Ok(p) => plans.push(p),
            Err(f) => failed.push(f),
        }
    }

    // Download everything first; nothing in the instance changes until a file is verified.
    let sem = Arc::new(Semaphore::new(concurrency.into()));
    let handles: Vec<_> = plans
        .iter()
        .map(|p| {
            let (sem, job, url, tmp, expect) =
                (sem.clone(), job.clone(), p.url.clone(), p.tmp.clone(), p.expect.clone());
            tauri::async_runtime::spawn(async move {
                let _permit = sem.acquire_owned().await;
                http::download(&url, &tmp, &expect, || job.cancelled()).await
            })
        })
        .collect();
    let total = plans.len();
    let mut ready = Vec::new();
    for (n, (p, h)) in plans.into_iter().zip(handles).enumerate() {
        job.progress(n, total, &p.req.title);
        match h.await.map_err(|e| AppError::Invalid(e.to_string())).and_then(|r| r) {
            Ok(()) => ready.push(p),
            Err(e) => failed.push(Failure { file_name: p.req.file_name.clone(), error: e.to_string() }),
        }
    }
    if job.cancelled() {
        for p in &ready {
            let _ = fs::remove_file(&p.tmp);
        }
        return Err(AppError::Cancelled);
    }
    job.progress(total, total, "");

    // Minecraft may have started while downloading.
    if let Err(e) = util::ensure_minecraft_closed(&root) {
        for p in &ready {
            let _ = fs::remove_file(&p.tmp);
        }
        return Err(e);
    }
    let data = app.state::<DataDir>();
    let mut rec = db::with(&app, |c| Recorder::start(c, &data, instance_id, "update"))?;
    let mut updated = 0;
    for p in ready {
        let dir = p.req.kind.dir();
        let old_rel = format!("{dir}/{}", p.req.file_name);
        if let Err(e) =
            rec.save(&root, &old_rel).and_then(|_| fs::rename(&p.tmp, &p.new).map_err(AppError::from))
        {
            let _ = fs::remove_file(&p.tmp);
            failed.push(Failure { file_name: p.req.file_name, error: e.to_string() });
            continue;
        }
        let entry = Entry {
            title: p.req.title,
            old: Some(old_rel),
            new: Some(format!("{dir}/{}", p.new_name)),
            from_version: Some(p.req.current_version),
            to_version: Some(p.to_version),
            rolled_back: false,
        };
        db::with(&app, |c| rec.record(c, entry))?;
        // Only now that the new file is in place does the old one go (it's in the snapshot).
        if p.new != p.old
            && let Err(e) = fs::remove_file(&p.old)
        {
            failed.push(Failure {
                file_name: p.req.file_name,
                error: format!("Couldn't remove the old file: {e}"),
            });
        }
        updated += 1;
    }
    let snapshot_id = db::with(&app, |c| rec.finish(c))?;
    Ok(ApplyResult { snapshot_id, updated, failed })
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
    let latest = latest_for(&modrinth_items(&list.items), meta.loader, &mc_version, &job).await?;
    Ok(list
        .items
        .iter()
        .map(|i| {
            let target = latest.get(&i.sha1);
            UpgradeRow {
                file_name: i.file_name.clone(),
                kind: i.kind,
                title: content::display_name(i),
                enabled: i.enabled,
                identified: i.remote.is_some(),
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

    fn version(id: &str, kind: &str, date: &str) -> Version {
        serde_json::from_value(serde_json::json!({
            "id": id, "project_id": "p", "name": id, "version_number": id, "version_type": kind,
            "date_published": date, "game_versions": ["26.4"], "loaders": ["fabric"], "files": []
        }))
        .unwrap()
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
