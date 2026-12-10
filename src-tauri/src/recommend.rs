//! Suggestions for the Browse landing page, from Modrinth: popular and recently updated
//! content for the instance, mods in the categories it uses most, common companions of
//! mods it has, and required dependencies that are missing.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use tauri::AppHandle;

use crate::browse::{Env, Hit, SearchFilters, facets};
use crate::content::{self, Kind, Source};
use crate::db;
use crate::error::AppResult;
use crate::instances::{self, Meta};
use crate::jobs::Job;
use crate::sources::{self, modrinth};

/// (installed, suggested) Modrinth slugs: mods people usually run together.
const PAIRINGS: &[(&str, &str)] = &[
    ("sodium", "iris"),
    ("sodium", "sodium-extra"),
    ("sodium", "reeses-sodium-options"),
    ("entity-model-features", "entitytexturefeatures"),
    ("entitytexturefeatures", "entity-model-features"),
    ("lithium", "ferrite-core"),
    ("xaeros-minimap", "xaeros-world-map"),
    ("xaeros-world-map", "xaeros-minimap"),
];
const SHOWN: usize = 8;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    hit: Hit,
    /// Title of the installed mod that led to this suggestion.
    because: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendations {
    popular: Vec<Hit>,
    updated: Vec<Hit>,
    /// Popular in the categories the installed mods are in.
    similar: Vec<Hit>,
    similar_categories: Vec<String>,
    pairings: Vec<Suggestion>,
    /// Required by an installed mod but not installed.
    missing: Vec<Suggestion>,
}

/// The `n` categories most installed mods are in, most common first.
fn top_categories<'a>(lists: impl Iterator<Item = &'a Vec<String>>, n: usize) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for c in lists.flatten() {
        *counts.entry(c).or_default() += 1;
    }
    let mut v: Vec<(&str, usize)> = counts.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    v.into_iter().take(n).map(|(c, _)| c.to_string()).collect()
}

/// Suggested slugs for what's installed, each with the installed slug that suggested it.
fn pairings_for(have: &HashSet<String>) -> Vec<(&'static str, &'static str)> {
    let mut seen = HashSet::new();
    PAIRINGS
        .iter()
        .filter(|(a, b)| have.contains(*a) && !have.contains(*b) && seen.insert(*b))
        .map(|(a, b)| (*b, *a))
        .collect()
}

fn fits(p: &modrinth::Project, meta: &Meta) -> bool {
    let mc_ok = meta.mc_version.as_ref().is_none_or(|v| p.game_versions.contains(v));
    let loaders = sources::loaders_for(Kind::Mod, meta.loader);
    mc_ok && (loaders.is_empty() || p.loaders.iter().any(|l| loaders.contains(&l.as_str())))
}

/// Projects by id or slug as hits with their owner's name, in the order asked.
async fn hits(ids: &[String]) -> AppResult<Vec<(String, modrinth::Project)>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let projects = modrinth::projects(ids).await?;
    Ok(ids
        .iter()
        .filter_map(|id| {
            let p = projects.iter().find(|p| &p.id == id || &p.slug == id)?;
            Some((id.clone(), p.clone()))
        })
        .collect())
}

async fn suggestions(
    asked: &[(String, String)],
    meta: &Meta,
    have: &HashSet<String>,
) -> AppResult<Vec<Suggestion>> {
    let ids: Vec<String> = asked.iter().map(|(id, _)| id.clone()).collect();
    let found = hits(&ids).await?;
    let teams: Vec<String> = found.iter().map(|(_, p)| p.team.clone()).collect();
    let owners = modrinth::team_owners(&teams).await.unwrap_or_default();
    Ok(found
        .into_iter()
        .filter(|(_, p)| fits(p, meta) && !have.contains(&p.id) && !have.contains(&p.slug))
        .filter_map(|(id, p)| {
            let because = asked.iter().find(|(a, _)| *a == id)?.1.clone();
            let author = owners.get(&p.team).cloned().unwrap_or_default();
            Some(Suggestion { hit: Hit::from_modrinth_project(&p, author), because })
        })
        .take(SHOWN)
        .collect())
}

#[tauri::command]
pub async fn recommendations(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    kind: Kind,
) -> AppResult<Recommendations> {
    let job = Job::start(&app, job_id);
    let list = content::load(&app, instance_id, &job, false).await?;
    let meta = db::with(&app, |c| instances::meta_of(c, instance_id))?;
    let remotes: Vec<_> = list.items.iter().filter_map(|i| Some((i, i.remote.as_ref()?))).collect();
    // Ids and slugs of everything installed; slugs often match across sources.
    let have: HashSet<String> =
        remotes.iter().flat_map(|(_, r)| [Some(r.project_id.clone()), r.slug.clone()]).flatten().collect();

    let filters = SearchFilters {
        source: Source::Modrinth,
        query: String::new(),
        kind,
        mc_version: meta.mc_version.clone(),
        loader: meta.loader,
        categories: Vec::new(),
        env: Env::Any,
        sort: String::new(),
        offset: 0,
    };
    let base = facets(&filters);
    let search = |facets: Vec<Vec<String>>, sort: &'static str| {
        let have = &have;
        async move {
            let r = modrinth::search("", &facets, sort, 0, 30).await?;
            AppResult::Ok(
                r.hits
                    .into_iter()
                    .map(Hit::from_modrinth_hit)
                    .filter(|h| !have.contains(&h.id))
                    .take(SHOWN)
                    .collect::<Vec<_>>(),
            )
        }
    };
    job.progress(0, 0, "");
    let popular = search(base.clone(), "downloads").await?;
    let updated = search(base.clone(), "updated").await?;

    let mut out = Recommendations {
        popular,
        updated,
        similar: Vec::new(),
        similar_categories: Vec::new(),
        pairings: Vec::new(),
        missing: Vec::new(),
    };
    if kind != Kind::Mod {
        return Ok(out);
    }

    let mods: Vec<_> =
        remotes.iter().filter(|(i, r)| i.kind == Kind::Mod && r.source == Source::Modrinth).collect();
    out.similar_categories = top_categories(mods.iter().map(|(_, r)| &r.categories), 3);
    if !out.similar_categories.is_empty() {
        let mut f = base.clone();
        f.push(out.similar_categories.iter().map(|c| format!("categories:{c}")).collect());
        out.similar = search(f, "downloads").await?;
    }

    let title_of =
        |slug: &str| mods.iter().find(|(_, r)| r.slug.as_deref() == Some(slug)).map(|(_, r)| r.title.clone());
    let pairs: Vec<(String, String)> = pairings_for(&have)
        .into_iter()
        .filter_map(|(want, because)| Some((want.to_string(), title_of(because)?)))
        .collect();
    out.pairings = suggestions(&pairs, &meta, &have).await?;

    let version_ids: Vec<String> = mods.iter().map(|(_, r)| r.version_id.clone()).collect();
    let mut needed: Vec<(String, String)> = Vec::new();
    for v in modrinth::versions(&version_ids).await? {
        let Some((_, by)) = mods.iter().find(|(_, r)| r.version_id == v.id) else { continue };
        for d in v.dependencies.iter().filter(|d| d.dependency_type == "required") {
            if let Some(pid) = &d.project_id
                && !have.contains(pid)
                && !needed.iter().any(|(id, _)| id == pid)
            {
                needed.push((pid.clone(), by.title.clone()));
            }
        }
    }
    out.missing = suggestions(&needed, &meta, &have).await?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairings_skip_what_is_installed() {
        let have: HashSet<String> = ["sodium", "iris", "lithium"].map(String::from).into();
        let got = pairings_for(&have);
        assert!(got.contains(&("sodium-extra", "sodium")));
        assert!(got.contains(&("ferrite-core", "lithium")));
        assert!(!got.iter().any(|(want, _)| *want == "iris"));
        let none: HashSet<String> = HashSet::new();
        assert!(pairings_for(&none).is_empty());
    }

    #[test]
    fn top_categories_by_count_then_name() {
        let lists = [
            vec!["optimization".to_string(), "utility".into()],
            vec!["optimization".into()],
            vec!["decoration".into(), "utility".into()],
        ];
        assert_eq!(top_categories(lists.iter(), 2), ["optimization", "utility"]);
    }
}
