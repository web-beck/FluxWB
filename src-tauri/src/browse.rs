//! Browsing Modrinth and installing projects into an instance, with their dependencies.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::content::{self, Kind};
use crate::datadir::DataDir;
use crate::db;
use crate::downloads::{self, BatchResult, Failure, Fetch};
use crate::error::{AppError, AppResult};
use crate::instances::{self, Loader, Meta};
use crate::jobs::Job;
use crate::settings;
use crate::snapshots::{Entry, Recorder};
use crate::sources::modrinth::{self, CategoryTag, Project, SearchResults, Version};
use crate::util;

pub fn project_type(kind: Kind) -> &'static str {
    match kind {
        Kind::Mod => "mod",
        Kind::ResourcePack => "resourcepack",
        Kind::Shader => "shader",
    }
}

pub fn kind_of(project_type: &str) -> Option<Kind> {
    Kind::ALL.into_iter().find(|k| self::project_type(*k) == project_type)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Env {
    Any,
    /// Runs on the client and isn't needed on a server.
    ClientOnly,
    ServerOnly,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilters {
    query: String,
    kind: Kind,
    mc_version: Option<String>,
    loader: Option<Loader>,
    categories: Vec<String>,
    env: Env,
    sort: String,
    offset: u32,
}

const SORTS: [&str; 5] = ["relevance", "downloads", "follows", "newest", "updated"];
const PAGE: u32 = 20;

/// Modrinth search facets: a list of AND-ed groups, each an OR of `field:value`.
fn facets(f: &SearchFilters) -> Vec<Vec<String>> {
    let one = |s: String| vec![s];
    let mut out = vec![one(format!("project_type:{}", project_type(f.kind)))];
    if let Some(v) = &f.mc_version {
        out.push(one(format!("versions:{v}")));
    }
    if f.kind == Kind::Mod
        && let Some(l) = f.loader
        && !l.mod_loaders().is_empty()
    {
        // Search lists loaders as categories.
        out.push(l.mod_loaders().iter().map(|l| format!("categories:{l}")).collect());
    }
    out.extend(f.categories.iter().map(|c| one(format!("categories:{c}"))));
    let (runs, not_on) = match f.env {
        Env::Any => return out,
        Env::ClientOnly => ("client_side", "server_side"),
        Env::ServerOnly => ("server_side", "client_side"),
    };
    out.push(vec![format!("{runs}:required"), format!("{runs}:optional")]);
    out.push(one(format!("{not_on}:unsupported")));
    out
}

#[tauri::command]
pub async fn search_projects(filters: SearchFilters) -> AppResult<SearchResults> {
    let sort = SORTS.into_iter().find(|s| *s == filters.sort).unwrap_or("relevance");
    modrinth::search(&filters.query, &facets(&filters), sort, filters.offset, PAGE).await
}

#[tauri::command]
pub async fn get_project(id: String) -> AppResult<Project> {
    modrinth::project(&id).await
}

#[tauri::command]
pub async fn get_projects(ids: Vec<String>) -> AppResult<Vec<Project>> {
    modrinth::projects(&ids).await
}

/// Categories for one content kind (not loaders; those are a separate filter).
#[tauri::command]
pub async fn list_categories(kind: Kind) -> AppResult<Vec<CategoryTag>> {
    let t = project_type(kind);
    Ok(modrinth::categories().await?.into_iter().filter(|c| c.project_type == t).collect())
}

fn mod_loaders(kind: Kind, loader: Option<Loader>) -> Vec<String> {
    match (kind, loader) {
        (Kind::Mod, Some(l)) => l.mod_loaders().iter().map(|s| s.to_string()).collect(),
        _ => Vec::new(),
    }
}

/// A project's versions, newest first. With a version and loader, only those that fit.
#[tauri::command]
pub async fn list_project_versions(
    project_id: String,
    kind: Kind,
    mc_version: Option<String>,
    loader: Option<Loader>,
) -> AppResult<Vec<Version>> {
    let mc: Vec<String> = mc_version.into_iter().collect();
    modrinth::project_versions(&project_id, &mod_loaders(kind, loader), &mc).await
}

/// The newest version in an allowed channel, or the newest of any channel if none is.
fn pick_best(versions: Vec<Version>, allowed: &[&str]) -> Option<Version> {
    let newest = |it: &mut dyn Iterator<Item = &Version>| {
        it.max_by(|a, b| a.date_published.cmp(&b.date_published)).cloned()
    };
    newest(&mut versions.iter().filter(|v| allowed.contains(&v.version_type.as_str())))
        .or_else(|| newest(&mut versions.iter()))
}

fn describe(meta: &Meta) -> String {
    let loader = meta.loader.map(|l| format!(" {l:?}")).unwrap_or_default();
    format!("Minecraft {}{loader}", meta.mc_version.as_deref().unwrap_or("?"))
}

/// One project to install; `version_id` pins a version, otherwise the best fit is chosen.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    project_id: String,
    version_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedInstall {
    project_id: String,
    title: String,
    icon_url: Option<String>,
    kind: Kind,
    version_id: String,
    version_number: String,
    version_type: String,
    file_name: String,
    /// The project that needs it, for dependencies; None for what the user picked.
    required_by: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionalDep {
    project_id: String,
    title: String,
    icon_url: Option<String>,
    wanted_by: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlan {
    installs: Vec<PlannedInstall>,
    optional: Vec<OptionalDep>,
    warnings: Vec<String>,
}

/// Works out what installing `roots` means: the versions to download, required
/// dependencies (recursively), optional ones to offer, and conflicts to warn about.
#[tauri::command]
pub async fn install_plan(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    roots: Vec<Root>,
) -> AppResult<InstallPlan> {
    let job = Job::start(&app, job_id);
    let list = content::load(&app, instance_id, &job, false).await?;
    let (meta, global) =
        db::with(&app, |c| AppResult::Ok((instances::meta_of(c, instance_id)?, settings::load(c)?)))?;
    if meta.mc_version.is_none() {
        return Err(AppError::Invalid("Set this instance's Minecraft version first (Edit instance)".into()));
    }
    let allowed: Vec<&str> = global.allowed_channels.iter().map(|c| c.as_str()).collect();
    let installed: HashMap<String, String> = list
        .items
        .iter()
        .filter_map(|i| i.remote.as_ref().map(|r| (r.project_id.clone(), r.title.clone())))
        .collect();

    let mut queue: VecDeque<(String, Option<String>, Option<String>)> =
        roots.into_iter().map(|r| (r.project_id, r.version_id, None)).collect();
    let mut seen = HashSet::new();
    let (mut installs, mut warnings) = (Vec::<PlannedInstall>::new(), Vec::new());
    let (mut optional, mut incompatible) = (Vec::new(), Vec::new());
    while let Some((pid, vid, required_by)) = queue.pop_front() {
        job.check()?;
        job.progress(installs.len(), installs.len() + queue.len() + 1, "");
        if !seen.insert(pid.clone()) {
            continue;
        }
        if let Some(title) = installed.get(&pid) {
            if required_by.is_none() {
                warnings.push(format!("{title} is already installed"));
            }
            continue;
        }
        let project = modrinth::project(&pid).await?;
        let Some(kind) = kind_of(&project.project_type) else {
            warnings
                .push(format!("{} is a {}, which FluxWB can't install", project.title, project.project_type));
            continue;
        };
        let version = match &vid {
            Some(v) => modrinth::versions(std::slice::from_ref(v)).await?.into_iter().next(),
            None => {
                let mc: Vec<String> = meta.mc_version.iter().cloned().collect();
                let vs = modrinth::project_versions(&pid, &mod_loaders(kind, meta.loader), &mc).await?;
                pick_best(vs, &allowed)
            }
        };
        let Some((version, file)) = version.as_ref().and_then(|v| Some((v, v.primary_file()?))) else {
            let target = describe(&meta);
            // Multi-loader jars often list each loader's own deps as required, so say so.
            warnings.push(match &required_by {
                Some(by) => format!(
                    "{by} lists {} as required, but it has no version for {target}. It may only be needed on another loader.",
                    project.title
                ),
                None => format!("{} has no version for {target}", project.title),
            });
            continue;
        };
        for d in &version.dependencies {
            let dep = match (&d.project_id, &d.version_id) {
                (Some(p), _) => p.clone(),
                (None, Some(v)) => {
                    match modrinth::versions(std::slice::from_ref(v)).await?.into_iter().next() {
                        Some(dv) => dv.project_id,
                        None => continue,
                    }
                }
                _ => continue,
            };
            let by = project.title.clone();
            match d.dependency_type.as_str() {
                "required" => queue.push_back((dep, d.version_id.clone(), Some(by))),
                "optional" => optional.push((dep, by)),
                "incompatible" => incompatible.push((dep, by)),
                _ => {}
            }
        }
        installs.push(PlannedInstall {
            project_id: pid,
            title: project.title.clone(),
            icon_url: project.icon_url.clone(),
            kind,
            version_id: version.id.clone(),
            version_number: version.version_number.clone(),
            version_type: version.version_type.clone(),
            file_name: file.filename.clone(),
            required_by,
        });
    }

    let planned: HashMap<&str, &str> =
        installs.iter().map(|i| (i.project_id.as_str(), i.title.as_str())).collect();
    for (pid, by) in incompatible {
        if let Some(t) =
            installed.get(&pid).map(String::as_str).or_else(|| planned.get(pid.as_str()).copied())
        {
            warnings.push(format!("{by} is marked incompatible with {t}"));
        }
    }
    let mut offered = HashSet::new();
    optional.retain(|(p, _)| !seen.contains(p) && !installed.contains_key(p) && offered.insert(p.clone()));
    let ids: Vec<String> = optional.iter().map(|(p, _)| p.clone()).collect();
    let info: HashMap<String, Project> = if ids.is_empty() {
        HashMap::new()
    } else {
        modrinth::projects(&ids).await?.into_iter().map(|p| (p.id.clone(), p)).collect()
    };
    let optional = optional
        .into_iter()
        .filter_map(|(p, by)| {
            let i = info.get(&p)?;
            Some(OptionalDep {
                project_id: p,
                title: i.title.clone(),
                icon_url: i.icon_url.clone(),
                wanted_by: by,
            })
        })
        .collect();
    Ok(InstallPlan { installs, optional, warnings })
}

/// Downloads these Modrinth versions into the instance. Never overwrites a file; every
/// install is recorded in a snapshot so it can be rolled back from History.
#[tauri::command]
pub async fn install_versions(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    version_ids: Vec<String>,
) -> AppResult<BatchResult> {
    let job = Job::start(&app, job_id);
    let (root, concurrency) = db::with(&app, |c| {
        AppResult::Ok((instances::path_of(c, instance_id)?, settings::load(c)?.download_concurrency))
    })?;
    util::ensure_minecraft_closed(&root)?;
    let versions = modrinth::versions(&version_ids).await?;
    let pids: Vec<String> =
        versions.iter().map(|v| v.project_id.clone()).collect::<HashSet<_>>().into_iter().collect();
    let projects: HashMap<String, Project> =
        modrinth::projects(&pids).await?.into_iter().map(|p| (p.id.clone(), p)).collect();

    let mut failed = Vec::new();
    let mut fetches = Vec::new();
    let mut targets: Vec<(String, String, String, PathBuf)> = Vec::new();
    for v in &versions {
        let prepared = || -> AppResult<(Fetch, String, String, PathBuf)> {
            let p =
                projects.get(&v.project_id).ok_or_else(|| AppError::Invalid("Project not found".into()))?;
            let kind = kind_of(&p.project_type)
                .ok_or_else(|| AppError::Invalid(format!("Can't install a {}", p.project_type)))?;
            let f = v.primary_file().ok_or_else(|| AppError::Invalid("That version has no file".into()))?;
            let dir = root.join(kind.dir());
            fs::create_dir_all(&dir)?;
            let dest = util::child(&dir, &f.filename)?;
            if dest.exists() || util::child(&dir, &format!("{}.disabled", f.filename))?.exists() {
                return Err(AppError::Invalid(format!("{} is already installed", f.filename)));
            }
            Ok((
                Fetch::modrinth(&p.title, &dir, f)?,
                p.title.clone(),
                format!("{}/{}", kind.dir(), f.filename),
                dest,
            ))
        };
        match prepared() {
            Ok((fetch, title, rel, dest)) => {
                fetches.push(fetch);
                targets.push((title, v.version_number.clone(), rel, dest));
            }
            Err(e) => failed.push(Failure { file_name: v.name.clone(), error: e.to_string() }),
        }
    }

    let results = downloads::fetch_all(&job, concurrency, &fetches).await?;
    if let Err(e) = util::ensure_minecraft_closed(&root) {
        downloads::discard(&fetches, &results);
        return Err(e);
    }
    let data = app.state::<DataDir>();
    let mut rec = db::with(&app, |c| Recorder::start(c, &data, instance_id, "install"))?;
    let mut done = 0;
    for ((fetch, result), (title, version, rel, dest)) in fetches.iter().zip(results).zip(targets) {
        let placed = result.and_then(|_| {
            // Something may have appeared under that name while downloading.
            if dest.exists() {
                return Err(AppError::Invalid(format!("{rel} already exists")));
            }
            Ok(fs::rename(&fetch.tmp, &dest)?)
        });
        if let Err(e) = placed {
            let _ = fs::remove_file(&fetch.tmp);
            failed.push(Failure { file_name: rel, error: e.to_string() });
            continue;
        }
        let entry =
            Entry { title, old: None, new: Some(rel), to_version: Some(version), ..Default::default() };
        db::with(&app, |c| rec.record(c, entry))?;
        done += 1;
    }
    let snapshot_id = db::with(&app, |c| rec.finish(c))?;
    Ok(BatchResult { snapshot_id, done, failed })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filters(kind: Kind, loader: Option<Loader>, env: Env) -> SearchFilters {
        SearchFilters {
            query: String::new(),
            kind,
            mc_version: Some("26.4".into()),
            loader,
            categories: vec!["optimization".into()],
            env,
            sort: "downloads".into(),
            offset: 0,
        }
    }

    #[test]
    fn builds_facets() {
        let f = facets(&filters(Kind::Mod, Some(Loader::Quilt), Env::ClientOnly));
        assert_eq!(
            f,
            vec![
                vec!["project_type:mod"],
                vec!["versions:26.4"],
                vec!["categories:quilt", "categories:fabric"],
                vec!["categories:optimization"],
                vec!["client_side:required", "client_side:optional"],
                vec!["server_side:unsupported"],
            ]
        );
        // Loaders only filter mods.
        let f = facets(&filters(Kind::Shader, Some(Loader::Fabric), Env::Any));
        assert_eq!(
            f,
            vec![vec!["project_type:shader"], vec!["versions:26.4"], vec!["categories:optimization"]]
        );
    }

    #[test]
    fn best_prefers_allowed_channel_then_falls_back() {
        let v = |id: &str, kind: &str, date: &str| -> Version {
            serde_json::from_value(serde_json::json!({
                "id": id, "project_id": "p", "name": id, "version_number": id, "version_type": kind,
                "date_published": date, "game_versions": [], "loaders": [], "files": []
            }))
            .unwrap()
        };
        let vs = vec![v("r1", "release", "2026-01-01"), v("b2", "beta", "2026-02-01")];
        assert_eq!(pick_best(vs.clone(), &["release"]).unwrap().id, "r1");
        assert_eq!(pick_best(vs.clone(), &["release", "beta"]).unwrap().id, "b2");
        assert_eq!(pick_best(vec![v("a", "alpha", "2026-01-01")], &["release"]).unwrap().id, "a");
        assert!(pick_best(vec![], &["release"]).is_none());
    }

    #[test]
    fn kinds_round_trip() {
        for k in Kind::ALL {
            assert_eq!(kind_of(project_type(k)), Some(k));
        }
        assert_eq!(kind_of("modpack"), None);
    }
}
