//! Commands for GitHub: listing a repo's releases with the asset FluxWB would pick, and
//! linking installed files to a repo so its releases are tracked as updates.

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, State};

use crate::content::{Kind, hash};
use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::instances;
use crate::sources::{VersionInfo, github, loaders_for};
use crate::util;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GhAsset {
    version_id: String,
    name: String,
    size: u64,
    /// GitHub gave a digest, so the download is checked against it.
    verified: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GhRelease {
    tag: String,
    name: Option<String>,
    prerelease: bool,
    published_at: String,
    body: Option<String>,
    url: String,
    assets: Vec<GhAsset>,
    /// The version id of the asset that would be installed or tracked.
    picked: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GhProject {
    repo: String,
    owner: String,
    name: String,
    avatar: String,
    url: String,
    /// The asset pattern in effect.
    pattern: Option<String>,
    releases: Vec<GhRelease>,
}

async fn releases_for(url: &str) -> AppResult<(String, Vec<github::Release>)> {
    let (repo, tag) = github::parse_url(url)?;
    let list = match tag {
        Some(tag) => vec![github::release_by_tag(&repo, &tag).await?],
        None => github::releases(&repo).await?,
    };
    Ok((repo, list))
}

/// A repo's releases (or the one release a release URL names) and the `.jar` each would
/// install in this instance. `pattern` None uses the pattern saved for the repo here.
#[tauri::command]
pub async fn github_releases(
    app: AppHandle,
    instance_id: i64,
    url: String,
    pattern: Option<String>,
) -> AppResult<GhProject> {
    let (repo, list) = releases_for(&url).await?;
    let (meta, saved) = db::with(&app, |c| {
        AppResult::Ok((instances::meta_of(c, instance_id)?, github::pattern(c, instance_id, &repo)?))
    })?;
    let pattern = pattern.or(saved).filter(|p| !p.trim().is_empty());
    let re = github::compile(pattern.as_deref())?;
    let loaders = loaders_for(Kind::Mod, meta.loader);
    let releases = list
        .iter()
        .map(|r| GhRelease {
            tag: r.tag_name.clone(),
            name: r.name.clone(),
            prerelease: r.prerelease,
            published_at: r.published_at.clone().unwrap_or_default(),
            body: r.body.clone(),
            url: r.html_url.clone(),
            assets: r
                .assets
                .iter()
                .filter(|a| a.name.to_ascii_lowercase().ends_with(".jar"))
                .map(|a| GhAsset {
                    version_id: VersionInfo::from_github(&repo, r, a).id,
                    name: a.name.clone(),
                    size: a.size,
                    verified: a.sha256().is_some(),
                })
                .collect(),
            picked: github::pick_asset(&r.assets, meta.mc_version.as_deref(), &loaders, re.as_ref())
                .map(|a| VersionInfo::from_github(&repo, r, a).id),
        })
        .collect();
    let (owner, name) = repo.split_once('/').expect("parse_url gives owner/repo");
    Ok(GhProject {
        owner: owner.into(),
        name: name.into(),
        avatar: github::avatar(owner),
        url: format!("https://github.com/{repo}"),
        repo: repo.clone(),
        pattern,
        releases,
    })
}

/// Saves (or with an empty pattern, clears) the asset pattern for a repo in an instance.
#[tauri::command]
pub fn set_github_pattern(db: State<Db>, instance_id: i64, repo: String, pattern: String) -> AppResult<()> {
    github::compile(Some(&pattern))?;
    github::set_pattern(&db.0.lock().unwrap(), instance_id, &repo, Some(&pattern))
}

/// Links an installed mod to a GitHub repo. The installed version is found by file name or
/// digest among the releases; if it isn't there, any matching release counts as newer.
#[tauri::command]
pub async fn github_link(
    app: AppHandle,
    instance_id: i64,
    file_name: String,
    url: String,
    pattern: String,
) -> AppResult<()> {
    let root = db::with(&app, |c| instances::path_of(c, instance_id))?;
    let path = util::child(&root.join(Kind::Mod.dir()), &file_name)?;
    let bytes =
        std::fs::read(&path).map_err(|_| AppError::Invalid(format!("{file_name} no longer exists")))?;
    let (repo, list) = releases_for(&url).await?;
    let base = file_name.strip_suffix(".disabled").unwrap_or(&file_name);
    let sha256 = util::hex(&Sha256::digest(&bytes));
    let found = list.iter().find_map(|r| {
        let a = r.assets.iter().find(|a| a.name == base || a.sha256().as_deref() == Some(&sha256))?;
        Some(VersionInfo::from_github(&repo, r, a))
    });
    let link = match &found {
        Some(v) => github::Link::from_version(v),
        None => github::Link { repo: repo.clone(), ..Default::default() },
    };
    github::compile(Some(&pattern))?;
    let sha1 = hash::hash(&bytes).sha1;
    db::with(&app, |c| {
        github::set_pattern(c, instance_id, &repo, Some(&pattern))?;
        github::save_link(c, &sha1, &link)
    })
}

#[tauri::command]
pub fn github_unlink(db: State<Db>, sha1: String) -> AppResult<()> {
    github::remove_link(&db.0.lock().unwrap(), &sha1)
}
