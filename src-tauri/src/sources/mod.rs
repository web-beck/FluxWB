//! Content sources: where mods come from and where updates are found. Each source's own
//! API types stay in its module; the rest of the app works with the neutral shapes here.

pub mod curseforge;
pub mod github;
pub mod modrinth;

use std::collections::HashMap;

use serde::Serialize;

use crate::content::{Kind, Remote, Source};
use crate::error::{AppError, AppResult};
use crate::instances::Loader;

/// One downloadable version of a project, from any source.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    pub source: Source,
    pub id: String,
    pub project_id: String,
    pub version_number: String,
    /// release | beta | alpha
    pub version_type: String,
    pub date_published: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub file_name: String,
    /// None when the author only allows downloads on the source's website.
    pub download_url: Option<String>,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub sha256: Option<String>,
    /// Inline for Modrinth; CurseForge changelogs are fetched on demand.
    pub changelog: Option<String>,
    pub deps: Vec<Dep>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dep {
    pub project_id: String,
    pub version_id: Option<String>,
    /// required | optional | incompatible
    pub kind: &'static str,
}

impl VersionInfo {
    pub fn from_modrinth(v: &modrinth::Version) -> Option<Self> {
        let f = v.primary_file()?;
        Some(Self {
            source: Source::Modrinth,
            id: v.id.clone(),
            project_id: v.project_id.clone(),
            version_number: v.version_number.clone(),
            version_type: v.version_type.clone(),
            date_published: v.date_published.clone(),
            game_versions: v.game_versions.clone(),
            loaders: v.loaders.clone(),
            file_name: f.filename.clone(),
            download_url: Some(f.url.clone()),
            sha1: Some(f.hashes.sha1.clone()),
            sha512: Some(f.hashes.sha512.clone()),
            sha256: None,
            changelog: v.changelog.clone(),
            deps: v
                .dependencies
                .iter()
                .filter_map(|d| {
                    let kind = match d.dependency_type.as_str() {
                        "required" => "required",
                        "optional" => "optional",
                        "incompatible" => "incompatible",
                        _ => return None,
                    };
                    // A dependency given only by version id is resolved by the caller.
                    Some(Dep {
                        project_id: d.project_id.clone().unwrap_or_default(),
                        version_id: d.version_id.clone(),
                        kind,
                    })
                })
                .collect(),
        })
    }

    pub fn from_curseforge(f: &curseforge::File) -> Self {
        Self {
            source: Source::CurseForge,
            id: f.id.to_string(),
            project_id: f.mod_id.to_string(),
            version_number: f.display_name.clone(),
            version_type: f.channel().into(),
            date_published: f.file_date.clone(),
            game_versions: f.mc_versions(),
            loaders: f.loaders(),
            file_name: f.file_name.clone(),
            download_url: f.download_url.clone(),
            sha1: f.sha1(),
            sha512: None,
            sha256: None,
            changelog: None,
            deps: f
                .dependencies
                .iter()
                .filter_map(|d| {
                    let kind = match d.relation_type {
                        3 => "required",
                        2 => "optional",
                        5 => "incompatible",
                        _ => return None,
                    };
                    Some(Dep { project_id: d.mod_id.to_string(), version_id: None, kind })
                })
                .collect(),
        }
    }

    pub fn from_github(repo: &str, r: &github::Release, a: &github::Asset) -> Self {
        Self {
            source: Source::GitHub,
            id: format!("{repo}/{}", a.id),
            project_id: repo.to_string(),
            version_number: r.tag_name.clone(),
            version_type: if r.prerelease { "beta" } else { "release" }.into(),
            date_published: r.published_at.clone().unwrap_or_default(),
            game_versions: Vec::new(),
            loaders: Vec::new(),
            file_name: a.name.clone(),
            download_url: Some(a.browser_download_url.clone()),
            sha1: None,
            sha512: None,
            sha256: a.sha256(),
            changelog: r.body.clone(),
            deps: Vec::new(),
        }
    }
}

/// The version of each release that `pattern` (or the asset heuristics) picks, newest first.
pub fn github_versions(
    repo: &str,
    releases: &[github::Release],
    mc: Option<&str>,
    loader: Option<Loader>,
    pattern: Option<&regex::Regex>,
) -> Vec<VersionInfo> {
    let loaders = loaders_for(Kind::Mod, loader);
    releases
        .iter()
        .filter_map(|r| {
            let a = github::pick_asset(&r.assets, mc, &loaders, pattern)?;
            Some(VersionInfo::from_github(repo, r, a))
        })
        .collect()
}

fn cf_id(id: &str) -> AppResult<u64> {
    id.parse().map_err(|_| AppError::Invalid(format!("Not a CurseForge id: {id}")))
}

/// Modrinth loader names whose content runs here. Only mods depend on the loader.
pub fn loaders_for(kind: Kind, loader: Option<Loader>) -> Vec<&'static str> {
    match (kind, loader) {
        (Kind::Mod, Some(l)) => l.mod_loaders().to_vec(),
        _ => Vec::new(),
    }
}

/// A project's versions that fit `mc` and `loader` (either may be None for all), newest first.
pub async fn project_versions(
    source: Source,
    project_id: &str,
    kind: Kind,
    mc: Option<&str>,
    loader: Option<Loader>,
) -> AppResult<Vec<VersionInfo>> {
    let loaders = loaders_for(kind, loader);
    let mut out: Vec<VersionInfo> = match source {
        Source::Modrinth => {
            let ls: Vec<String> = loaders.iter().map(|s| s.to_string()).collect();
            let mc: Vec<String> = mc.map(String::from).into_iter().collect();
            let vs = modrinth::project_versions(project_id, &ls, &mc).await?;
            vs.iter().filter_map(VersionInfo::from_modrinth).collect()
        }
        Source::CurseForge => curseforge::files(cf_id(project_id)?, mc)
            .await?
            .iter()
            .filter(|f| f.fits(mc, &loaders))
            .map(VersionInfo::from_curseforge)
            .collect(),
        Source::GitHub => return Err(AppError::Invalid("GitHub projects are tracked, not browsed".into())),
    };
    out.sort_by(|a, b| b.date_published.cmp(&a.date_published));
    Ok(out)
}

pub async fn versions_by_id(source: Source, ids: &[String]) -> AppResult<Vec<VersionInfo>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(match source {
        Source::Modrinth => {
            modrinth::versions(ids).await?.iter().filter_map(VersionInfo::from_modrinth).collect()
        }
        Source::CurseForge => {
            let ids = ids.iter().map(|i| cf_id(i)).collect::<AppResult<Vec<_>>>()?;
            curseforge::files_by_id(&ids).await?.iter().map(VersionInfo::from_curseforge).collect()
        }
        Source::GitHub => {
            let mut out = Vec::new();
            let repos: std::collections::HashSet<&str> =
                ids.iter().filter_map(|id| Some(id.rsplit_once('/')?.0)).collect();
            for repo in repos {
                for r in github::releases(repo).await? {
                    out.extend(
                        r.assets
                            .iter()
                            .map(|a| VersionInfo::from_github(repo, &r, a))
                            .filter(|v| ids.contains(&v.id)),
                    );
                }
            }
            out
        }
    })
}

/// The newest version in an allowed channel, or the newest of any channel if none is.
pub fn pick_best(versions: &[VersionInfo], allowed: &[&str]) -> Option<VersionInfo> {
    let newest = |it: &mut dyn Iterator<Item = &VersionInfo>| {
        it.max_by(|a, b| a.date_published.cmp(&b.date_published)).cloned()
    };
    newest(&mut versions.iter().filter(|v| allowed.contains(&v.version_type.as_str())))
        .or_else(|| newest(&mut versions.iter()))
}

/// Title, icon and kind of each project, keyed by id.
pub struct Brief {
    pub title: String,
    pub icon_url: Option<String>,
    pub kind: Option<Kind>,
    pub url: String,
}

pub async fn briefs(source: Source, ids: &[String]) -> AppResult<HashMap<String, Brief>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(match source {
        Source::Modrinth => modrinth::projects(ids)
            .await?
            .into_iter()
            .map(|p| {
                let url = format!("https://modrinth.com/{}/{}", p.project_type, p.slug);
                let kind = crate::browse::kind_of(&p.project_type);
                (p.id, Brief { title: p.title, icon_url: p.icon_url, kind, url })
            })
            .collect(),
        Source::CurseForge => {
            let ids = ids.iter().map(|i| cf_id(i)).collect::<AppResult<Vec<_>>>()?;
            curseforge::mods(&ids)
                .await?
                .into_iter()
                .map(|m| {
                    let b = Brief {
                        title: m.name.clone(),
                        icon_url: m.logo.as_ref().and_then(|l| l.thumbnail_url.clone()),
                        kind: curseforge::kind_of(m.class_id),
                        url: m.website(),
                    };
                    (m.id.to_string(), b)
                })
                .collect()
        }
        // GitHub links are always mods; nothing to look up.
        Source::GitHub => ids
            .iter()
            .map(|repo| {
                let (owner, name) = repo.split_once('/').unwrap_or(("", repo));
                let b = Brief {
                    title: name.to_string(),
                    icon_url: Some(github::avatar(owner)),
                    kind: Some(Kind::Mod),
                    url: format!("https://github.com/{repo}"),
                };
                (repo.clone(), b)
            })
            .collect(),
    })
}

/// What CurseForge knows about a file, in the same shape as a Modrinth identification.
pub fn remote_from_curseforge(m: &curseforge::Mod, f: &curseforge::File) -> Remote {
    let client_only = f.client_only();
    Remote {
        source: Source::CurseForge,
        project_id: m.id.to_string(),
        version_id: f.id.to_string(),
        slug: Some(m.slug.clone()),
        title: m.name.clone(),
        author: m.authors.first().map(|a| a.name.clone()),
        icon_url: m.logo.as_ref().and_then(|l| l.thumbnail_url.clone()),
        version_number: f.display_name.clone(),
        version_type: f.channel().into(),
        date_published: f.file_date.clone(),
        url: m.website(),
        client_side: client_only.then(|| "required".into()),
        server_side: client_only.then(|| "unsupported".into()),
        categories: m.categories.iter().map(|c| c.slug.clone()).collect(),
        game_versions: f.mc_versions(),
        loaders: f.loaders(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(id: &str, kind: &str, date: &str) -> VersionInfo {
        VersionInfo {
            source: Source::Modrinth,
            id: id.into(),
            project_id: "p".into(),
            version_number: id.into(),
            version_type: kind.into(),
            date_published: date.into(),
            game_versions: vec![],
            loaders: vec![],
            file_name: String::new(),
            download_url: None,
            sha1: None,
            sha512: None,
            sha256: None,
            changelog: None,
            deps: vec![],
        }
    }

    #[test]
    fn best_prefers_allowed_channel_then_falls_back() {
        let vs = [v("r1", "release", "2026-01-01"), v("b2", "beta", "2026-02-01")];
        assert_eq!(pick_best(&vs, &["release"]).unwrap().id, "r1");
        assert_eq!(pick_best(&vs, &["release", "beta"]).unwrap().id, "b2");
        assert_eq!(pick_best(&[v("a", "alpha", "2026-01-01")], &["release"]).unwrap().id, "a");
        assert!(pick_best(&[], &["release"]).is_none());
    }

    #[test]
    fn curseforge_dependencies_map_to_kinds() {
        let f: curseforge::File = serde_json::from_value(serde_json::json!({
            "id": 1, "modId": 2, "displayName": "x", "fileName": "x.jar", "releaseType": 1,
            "fileDate": "2026-01-01", "downloadUrl": "https://edge.forgecdn.net/x.jar",
            "dependencies": [
                {"modId": 10, "relationType": 3}, {"modId": 11, "relationType": 2},
                {"modId": 12, "relationType": 5}, {"modId": 13, "relationType": 1}
            ]
        }))
        .unwrap();
        let kinds: Vec<_> =
            VersionInfo::from_curseforge(&f).deps.iter().map(|d| (d.project_id.clone(), d.kind)).collect();
        assert_eq!(
            kinds,
            [("10".into(), "required"), ("11".into(), "optional"), ("12".into(), "incompatible")]
        );
    }
}
