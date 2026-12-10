//! Browsing Modrinth and CurseForge and installing projects into an instance, with their
//! dependencies.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::content::{self, Kind, Source};
use crate::datadir::DataDir;
use crate::db;
use crate::downloads::{self, BatchResult, Failure, Fetch};
use crate::error::{AppError, AppResult};
use crate::instances::{self, Loader, Meta};
use crate::jobs::Job;
use crate::settings;
use crate::snapshots::{Entry, Recorder};
use crate::sources::{self, VersionInfo, curseforge, github, modrinth};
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

/// A search result or project summary, from any source.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    source: Source,
    pub(crate) id: String,
    slug: String,
    title: String,
    description: String,
    author: String,
    icon_url: Option<String>,
    downloads: u64,
    follows: Option<u64>,
    categories: Vec<String>,
    /// Known to run on the client only (Modrinth says so; CurseForge search doesn't tell).
    client_only: bool,
    url: String,
    kind: Option<Kind>,
}

impl Hit {
    pub(crate) fn from_modrinth_hit(h: modrinth::SearchHit) -> Self {
        Self {
            source: Source::Modrinth,
            url: format!("https://modrinth.com/{}/{}", h.project_type, h.slug),
            kind: kind_of(&h.project_type),
            client_only: h.server_side == "unsupported",
            id: h.project_id,
            slug: h.slug,
            title: h.title,
            description: h.description,
            author: h.author,
            icon_url: h.icon_url,
            downloads: h.downloads,
            follows: Some(h.follows),
            categories: h.categories,
        }
    }

    pub(crate) fn from_modrinth_project(p: &modrinth::Project, author: String) -> Self {
        Self {
            source: Source::Modrinth,
            id: p.id.clone(),
            slug: p.slug.clone(),
            title: p.title.clone(),
            description: p.description.clone(),
            author,
            icon_url: p.icon_url.clone(),
            downloads: p.downloads,
            follows: Some(p.follows),
            categories: p.categories.clone(),
            client_only: p.server_side == "unsupported",
            url: format!("https://modrinth.com/{}/{}", p.project_type, p.slug),
            kind: kind_of(&p.project_type),
        }
    }

    fn from_curseforge(m: &curseforge::Mod) -> Self {
        Self {
            source: Source::CurseForge,
            id: m.id.to_string(),
            slug: m.slug.clone(),
            title: m.name.clone(),
            description: m.summary.clone(),
            author: m.authors.first().map(|a| a.name.clone()).unwrap_or_default(),
            icon_url: m.logo.as_ref().and_then(|l| l.thumbnail_url.clone()),
            downloads: m.download_count as u64,
            follows: m.thumbs_up_count.filter(|n| *n > 0),
            categories: m.categories.iter().map(|c| c.name.clone()).collect(),
            client_only: false,
            url: m.website(),
            kind: curseforge::kind_of(m.class_id),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    hits: Vec<Hit>,
    total: u32,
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
    pub(crate) source: Source,
    pub(crate) query: String,
    pub(crate) kind: Kind,
    pub(crate) mc_version: Option<String>,
    pub(crate) loader: Option<Loader>,
    /// Category ids: names on Modrinth, numbers on CurseForge (which takes one).
    pub(crate) categories: Vec<String>,
    /// Modrinth only; CurseForge search has no environment filter.
    pub(crate) env: Env,
    pub(crate) sort: String,
    pub(crate) offset: u32,
}

const SORTS: [&str; 5] = ["relevance", "downloads", "follows", "newest", "updated"];
const PAGE: u32 = 20;

/// Modrinth search facets: a list of AND-ed groups, each an OR of `field:value`.
pub(crate) fn facets(f: &SearchFilters) -> Vec<Vec<String>> {
    let one = |s: String| vec![s];
    let mut out = vec![one(format!("project_type:{}", project_type(f.kind)))];
    if let Some(v) = &f.mc_version {
        out.push(one(format!("versions:{v}")));
    }
    let loaders = sources::loaders_for(f.kind, f.loader);
    if !loaders.is_empty() {
        // Search lists loaders as categories.
        out.push(loaders.iter().map(|l| format!("categories:{l}")).collect());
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

/// CurseForge's `sortField` for each of our sorts. It has no relevance sort; popularity
/// is the closest.
fn curseforge_sort(sort: &str) -> u8 {
    match sort {
        "downloads" => 6,
        "follows" => 12,
        "newest" => 11,
        "updated" => 3,
        _ => 2,
    }
}

#[tauri::command]
pub async fn search_projects(filters: SearchFilters) -> AppResult<SearchPage> {
    let f = &filters;
    let sort = SORTS.into_iter().find(|s| *s == f.sort).unwrap_or("relevance");
    match f.source {
        Source::Modrinth => {
            let r = modrinth::search(&f.query, &facets(f), sort, f.offset, PAGE).await?;
            Ok(SearchPage {
                total: r.total_hits,
                hits: r.hits.into_iter().map(Hit::from_modrinth_hit).collect(),
            })
        }
        Source::CurseForge => {
            let s = curseforge::Search {
                text: &f.query,
                kind: f.kind,
                mc: f.mc_version.as_deref(),
                loader: f.loader,
                category: f.categories.first().and_then(|c| c.parse().ok()),
                sort: curseforge_sort(sort),
                offset: f.offset,
                limit: PAGE.min(curseforge::MAX_RESULTS.saturating_sub(f.offset)),
            };
            let (mods, total) = curseforge::search(&s).await?;
            Ok(SearchPage { total, hits: mods.iter().map(Hit::from_curseforge).collect() })
        }
        Source::GitHub => Err(AppError::Invalid("GitHub can't be searched".into())),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GalleryImage {
    url: String,
    title: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDetails {
    hit: Hit,
    /// Markdown and/or HTML from the author. Render only after sanitizing.
    body: String,
    gallery: Vec<GalleryImage>,
    /// The author only allows downloads on the source's website.
    blocked: bool,
}

#[tauri::command]
pub async fn get_project(source: Source, id: String) -> AppResult<ProjectDetails> {
    match source {
        Source::Modrinth => {
            let p = modrinth::project(&id).await?;
            let author = modrinth::team_owners(std::slice::from_ref(&p.team))
                .await?
                .remove(&p.team)
                .unwrap_or_default();
            Ok(ProjectDetails {
                hit: Hit::from_modrinth_project(&p, author),
                gallery: p
                    .gallery
                    .iter()
                    .map(|g| GalleryImage { url: g.url.clone(), title: g.title.clone() })
                    .collect(),
                body: p.body,
                blocked: false,
            })
        }
        Source::CurseForge => {
            let mod_id = id.parse().map_err(|_| AppError::Invalid("Not a CurseForge id".into()))?;
            let m = curseforge::get_mod(mod_id).await?;
            Ok(ProjectDetails {
                hit: Hit::from_curseforge(&m),
                body: curseforge::description(mod_id).await?,
                gallery: m
                    .screenshots
                    .iter()
                    .map(|s| GalleryImage { url: s.url.clone(), title: s.title.clone() })
                    .collect(),
                blocked: m.allow_mod_distribution == Some(false),
            })
        }
        Source::GitHub => Err(AppError::Invalid("GitHub projects have no project page".into())),
    }
}

/// Short info on several projects, e.g. to name dependencies.
#[tauri::command]
pub async fn get_projects(source: Source, ids: Vec<String>) -> AppResult<Vec<Hit>> {
    Ok(match source {
        Source::Modrinth => modrinth::projects(&ids)
            .await?
            .iter()
            .map(|p| Hit::from_modrinth_project(p, String::new()))
            .collect(),
        Source::CurseForge => {
            let ids: Vec<u64> = ids.iter().filter_map(|i| i.parse().ok()).collect();
            curseforge::mods(&ids).await?.iter().map(Hit::from_curseforge).collect()
        }
        Source::GitHub => Vec::new(),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryInfo {
    id: String,
    name: String,
    header: String,
}

/// Categories for one content kind (not loaders; those are a separate filter).
#[tauri::command]
pub async fn list_categories(source: Source, kind: Kind) -> AppResult<Vec<CategoryInfo>> {
    Ok(match source {
        Source::Modrinth => {
            let t = project_type(kind);
            modrinth::categories()
                .await?
                .into_iter()
                .filter(|c| c.project_type == t)
                .map(|c| CategoryInfo { id: c.name.clone(), name: c.name, header: c.header })
                .collect()
        }
        Source::CurseForge => curseforge::categories(kind)
            .await?
            .into_iter()
            .map(|c| CategoryInfo { id: c.id.to_string(), name: c.name, header: "categories".into() })
            .collect(),
        Source::GitHub => Vec::new(),
    })
}

/// A project's versions, newest first. With a version and loader, only those that fit.
#[tauri::command]
pub async fn list_project_versions(
    source: Source,
    project_id: String,
    kind: Kind,
    mc_version: Option<String>,
    loader: Option<Loader>,
) -> AppResult<Vec<VersionInfo>> {
    sources::project_versions(source, &project_id, kind, mc_version.as_deref(), loader).await
}

#[tauri::command]
pub async fn get_changelog(source: Source, project_id: String, version_id: String) -> AppResult<String> {
    match source {
        Source::CurseForge => {
            let (m, f) = (project_id.parse(), version_id.parse());
            let (Ok(m), Ok(f)) = (m, f) else { return Err(AppError::Invalid("Not a CurseForge id".into())) };
            curseforge::changelog(m, f).await
        }
        _ => Ok(sources::versions_by_id(source, &[version_id])
            .await?
            .into_iter()
            .next()
            .and_then(|v| v.changelog)
            .unwrap_or_default()),
    }
}

fn describe(meta: &Meta) -> String {
    let loader = meta.loader.map(|l| format!(" {l:?}")).unwrap_or_default();
    format!("Minecraft {}{loader}", meta.mc_version.as_deref().unwrap_or("?"))
}

/// One project to install; `version_id` pins a version, otherwise the best fit is chosen.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    source: Source,
    project_id: String,
    version_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedInstall {
    source: Source,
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
    /// Must be downloaded from this page by hand (the author blocked other downloads).
    manual_url: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionalDep {
    source: Source,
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

type Key = (Source, String);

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
    let mc = meta.mc_version.clone().ok_or_else(|| {
        AppError::Invalid("Set this instance's Minecraft version first (Edit instance)".into())
    })?;
    let allowed: Vec<&str> = global.allowed_channels.iter().map(|c| c.as_str()).collect();
    let installed: HashMap<Key, String> = list
        .items
        .iter()
        .filter_map(|i| i.remote.as_ref().map(|r| ((r.source, r.project_id.clone()), r.title.clone())))
        .collect();

    let mut queue: VecDeque<(Key, Option<String>, Option<String>)> =
        roots.into_iter().map(|r| ((r.source, r.project_id), r.version_id, None)).collect();
    let mut seen = HashSet::new();
    let (mut installs, mut warnings) = (Vec::<PlannedInstall>::new(), Vec::new());
    let (mut optional, mut incompatible) = (Vec::<(Key, String)>::new(), Vec::new());
    while let Some((key, vid, required_by)) = queue.pop_front() {
        job.check()?;
        job.progress(installs.len(), installs.len() + queue.len() + 1, "");
        if !seen.insert(key.clone()) {
            continue;
        }
        if let Some(title) = installed.get(&key) {
            if required_by.is_none() {
                warnings.push(format!("{title} is already installed"));
            }
            continue;
        }
        let (source, pid) = (key.0, key.1.clone());
        let Some(brief) = sources::briefs(source, std::slice::from_ref(&pid)).await?.remove(&pid) else {
            warnings.push(format!("Couldn't find project {pid}"));
            continue;
        };
        let Some(kind) = brief.kind else {
            warnings.push(format!(
                "{} isn't a mod, resource pack or shader, so FluxWB can't install it",
                brief.title
            ));
            continue;
        };
        let version = match &vid {
            Some(v) => sources::versions_by_id(source, std::slice::from_ref(v)).await?.into_iter().next(),
            None => {
                let vs = sources::project_versions(source, &pid, kind, Some(&mc), meta.loader).await?;
                sources::pick_best(&vs, &allowed)
            }
        };
        let Some(version) = version else {
            let target = describe(&meta);
            // Multi-loader jars often list each loader's own deps as required, so say so.
            warnings.push(match &required_by {
                Some(by) => format!(
                    "{by} lists {} as required, but it has no version for {target}. It may only be needed on another loader.",
                    brief.title
                ),
                None => format!("{} has no version for {target}", brief.title),
            });
            continue;
        };
        for d in &version.deps {
            let dep_pid = if d.project_id.is_empty() {
                // Modrinth can name a dependency by version only.
                let ids = d.version_id.iter().cloned().collect::<Vec<_>>();
                match sources::versions_by_id(source, &ids).await?.into_iter().next() {
                    Some(dv) => dv.project_id,
                    None => continue,
                }
            } else {
                d.project_id.clone()
            };
            let dep = (source, dep_pid);
            match d.kind {
                "required" => queue.push_back((dep, d.version_id.clone(), Some(brief.title.clone()))),
                "optional" => optional.push((dep, brief.title.clone())),
                _ => incompatible.push((dep, brief.title.clone())),
            }
        }
        installs.push(PlannedInstall {
            source,
            project_id: pid,
            title: brief.title,
            icon_url: brief.icon_url,
            kind,
            version_id: version.id.clone(),
            version_number: version.version_number.clone(),
            version_type: version.version_type.clone(),
            file_name: version.file_name.clone(),
            required_by,
            manual_url: version.download_url.is_none().then_some(brief.url),
        });
    }

    let planned: HashMap<Key, &str> =
        installs.iter().map(|i| ((i.source, i.project_id.clone()), i.title.as_str())).collect();
    for (key, by) in incompatible {
        if let Some(t) = installed.get(&key).map(String::as_str).or_else(|| planned.get(&key).copied()) {
            warnings.push(format!("{by} is marked incompatible with {t}"));
        }
    }
    let mut offered = HashSet::new();
    optional.retain(|(k, _)| !seen.contains(k) && !installed.contains_key(k) && offered.insert(k.clone()));
    let mut out = Vec::new();
    for source in [Source::Modrinth, Source::CurseForge] {
        let ids: Vec<String> =
            optional.iter().filter(|(k, _)| k.0 == source).map(|(k, _)| k.1.clone()).collect();
        let info = sources::briefs(source, &ids).await?;
        for ((s, pid), by) in optional.iter().filter(|(k, _)| k.0 == source) {
            if let Some(b) = info.get(pid) {
                let (title, icon_url) = (b.title.clone(), b.icon_url.clone());
                out.push(OptionalDep {
                    source: *s,
                    project_id: pid.clone(),
                    title,
                    icon_url,
                    wanted_by: by.clone(),
                });
            }
        }
    }
    Ok(InstallPlan { installs, optional: out, warnings })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pick {
    source: Source,
    project_id: String,
    version_id: String,
}

/// Downloads these versions into the instance. Never overwrites a file; every install is
/// recorded in a snapshot so it can be rolled back from History.
#[tauri::command]
pub async fn install_versions(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    picks: Vec<Pick>,
) -> AppResult<BatchResult> {
    let job = Job::start(&app, job_id);
    let (root, concurrency) = db::with(&app, |c| {
        AppResult::Ok((instances::path_of(c, instance_id)?, settings::load(c)?.download_concurrency))
    })?;
    util::ensure_minecraft_closed(&root)?;

    // Look everything up on the source; the UI only says which versions it wants.
    let mut versions = Vec::new();
    let mut briefs = HashMap::new();
    for source in [Source::Modrinth, Source::CurseForge, Source::GitHub] {
        let mine: Vec<&Pick> = picks.iter().filter(|p| p.source == source).collect();
        let ids: Vec<String> = mine.iter().map(|p| p.version_id.clone()).collect();
        let pids: Vec<String> = mine.iter().map(|p| p.project_id.clone()).collect();
        versions.extend(sources::versions_by_id(source, &ids).await?);
        briefs.extend(sources::briefs(source, &pids).await?.into_iter().map(|(k, v)| ((source, k), v)));
    }

    let mut failed = Vec::new();
    let mut fetches = Vec::new();
    let mut targets: Vec<(String, String, String, PathBuf, Option<github::Link>)> = Vec::new();
    for v in &versions {
        let prepared = || -> AppResult<(Fetch, String, String, PathBuf)> {
            let b = briefs
                .get(&(v.source, v.project_id.clone()))
                .ok_or_else(|| AppError::Invalid("Project not found".into()))?;
            let kind = b.kind.ok_or_else(|| AppError::Invalid(format!("Can't install {}", b.title)))?;
            let dir = root.join(kind.dir());
            fs::create_dir_all(&dir)?;
            let dest = util::child(&dir, &v.file_name)?;
            if dest.exists() || util::child(&dir, &format!("{}.disabled", v.file_name))?.exists() {
                return Err(AppError::Invalid(format!("{} is already installed", v.file_name)));
            }
            let rel = format!("{}/{}", kind.dir(), v.file_name);
            Ok((Fetch::from_version(&b.title, &dir, v)?, b.title.clone(), rel, dest))
        };
        match prepared() {
            Ok((fetch, title, rel, dest)) => {
                fetches.push(fetch);
                let link = (v.source == Source::GitHub).then(|| github::Link::from_version(v));
                targets.push((title, v.version_number.clone(), rel, dest, link));
            }
            Err(e) => failed.push(Failure { file_name: v.file_name.clone(), error: e.to_string() }),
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
    for ((fetch, result), (title, version, rel, dest, link)) in fetches.iter().zip(results).zip(targets) {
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
        let entry = Entry {
            title,
            old: None,
            new: Some(rel.clone()),
            to_version: Some(version),
            ..Default::default()
        };
        db::with(&app, |c| rec.record(c, entry))?;
        if let Some(link) = link
            && let Err(e) = github::remember(&app, &dest, &link)
        {
            failed
                .push(Failure { file_name: rel, error: format!("Installed, but not linked to GitHub: {e}") });
        }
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
            source: Source::Modrinth,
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
    fn kinds_round_trip() {
        for k in Kind::ALL {
            assert_eq!(kind_of(project_type(k)), Some(k));
        }
        assert_eq!(kind_of("modpack"), None);
    }

    #[test]
    fn curseforge_sorts() {
        assert_eq!(curseforge_sort("relevance"), 2);
        assert_eq!(curseforge_sort("updated"), 3);
    }
}
