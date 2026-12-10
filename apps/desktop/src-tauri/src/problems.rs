//! Problems in an instance's mods: the same mod twice, mods for another loader or
//! Minecraft version, declared incompatibilities, and missing required dependencies.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use tauri::AppHandle;

use crate::content::jar::DepKind;
use crate::content::{self, Item, Kind, Remote, Source};
use crate::db;
use crate::error::AppResult;
use crate::instances::{self, Loader, Meta};
use crate::jobs::Job;
use crate::sources::modrinth;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProblemKind {
    Duplicate,
    Missing,
    Loader,
    Version,
    Incompatible,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    kind: ProblemKind,
    title: String,
    files: Vec<String>,
    /// The other mod, loader or versions involved.
    detail: String,
}

fn problem(kind: ProblemKind, title: String, files: Vec<String>, detail: String) -> Problem {
    Problem { kind, title, files, detail }
}

/// Checks that need no network: duplicates, loader and version mismatches, and
/// incompatibilities declared in the jars.
fn local(items: &[Item], meta: &Meta) -> Vec<Problem> {
    let mods: Vec<&Item> = items.iter().filter(|i| i.kind == Kind::Mod && i.enabled).collect();
    let mut out = Vec::new();

    // The same project (or jar id) installed more than once.
    let mut groups: HashMap<String, Vec<&Item>> = HashMap::new();
    for i in &mods {
        let key = match (&i.remote, i.jar.as_ref().and_then(|j| j.id.as_ref())) {
            (Some(r), _) => format!("{:?}:{}", r.source, r.project_id),
            (None, Some(id)) => format!("jar:{id}"),
            (None, None) => continue,
        };
        groups.entry(key).or_default().push(i);
    }
    let mut dups: Vec<_> = groups.into_values().filter(|g| g.len() > 1).collect();
    dups.sort_by_key(|g| content::display_name(g[0]));
    for g in dups {
        let files = g.iter().map(|i| i.file_name.clone()).collect();
        out.push(problem(ProblemKind::Duplicate, content::display_name(g[0]), files, String::new()));
    }

    // Loaders whose mods run here; Quilt runs Fabric mods too.
    let runs: Vec<Loader> = match meta.loader {
        Some(Loader::Quilt) => vec![Loader::Quilt, Loader::Fabric],
        Some(Loader::Vanilla) | None => Vec::new(),
        Some(l) => vec![l],
    };
    let jar_ids: HashMap<&str, &Item> =
        mods.iter().filter_map(|i| Some((i.jar.as_ref()?.id.as_deref()?, *i))).collect();
    for i in &mods {
        let title = content::display_name(i);
        if let Some(j) = &i.jar {
            if !runs.is_empty() && !j.loaders.is_empty() && !j.loaders.iter().any(|l| runs.contains(l)) {
                let names: Vec<String> = j.loaders.iter().map(|l| format!("{l:?}")).collect();
                out.push(problem(
                    ProblemKind::Loader,
                    title.clone(),
                    vec![i.file_name.clone()],
                    names.join(", "),
                ));
            }
            for d in j.dependencies.iter().filter(|d| d.kind == DepKind::Incompatible) {
                if let Some(other) = jar_ids.get(d.id.as_str()) {
                    let detail = content::display_name(other);
                    out.push(problem(
                        ProblemKind::Incompatible,
                        title.clone(),
                        vec![i.file_name.clone()],
                        detail,
                    ));
                }
            }
        }
        if let (Some(r), Some(mc)) = (&i.remote, &meta.mc_version)
            && !r.game_versions.is_empty()
            && !r.game_versions.contains(mc)
        {
            let detail = r.game_versions.iter().rev().take(3).cloned().collect::<Vec<_>>().join(", ");
            out.push(problem(ProblemKind::Version, title, vec![i.file_name.clone()], detail));
        }
    }
    out
}

/// Required dependencies not installed, and installed mods a mod says it's incompatible
/// with, from Modrinth's version data: (project id, title of the mod that declares it).
pub async fn dependency_issues(
    mods: &[(&Item, &Remote)],
    have: &HashSet<String>,
) -> AppResult<(Vec<(String, String)>, Vec<(String, String)>)> {
    let ids: Vec<String> = mods
        .iter()
        .filter(|(_, r)| r.source == Source::Modrinth)
        .map(|(_, r)| r.version_id.clone())
        .collect();
    let (mut missing, mut clashes) = (Vec::new(), Vec::new());
    if ids.is_empty() {
        return Ok((missing, clashes));
    }
    for v in modrinth::versions(&ids).await? {
        let Some((_, by)) = mods.iter().find(|(_, r)| r.version_id == v.id) else { continue };
        for d in &v.dependencies {
            let Some(pid) = &d.project_id else { continue };
            let entry = (pid.clone(), by.title.clone());
            match d.dependency_type.as_str() {
                "required" if !have.contains(pid) && !missing.iter().any(|(p, _)| p == pid) => {
                    missing.push(entry)
                }
                "incompatible" if have.contains(pid) => clashes.push(entry),
                _ => {}
            }
        }
    }
    Ok((missing, clashes))
}

/// Ids and slugs of everything installed; slugs often match across sources.
pub fn installed_keys(items: &[Item]) -> HashSet<String> {
    items
        .iter()
        .filter_map(|i| i.remote.as_ref())
        .flat_map(|r| [Some(r.project_id.clone()), r.slug.clone()])
        .flatten()
        .collect()
}

#[tauri::command]
pub async fn list_problems(app: AppHandle, instance_id: i64, job_id: String) -> AppResult<Vec<Problem>> {
    let job = Job::start(&app, job_id);
    let list = content::load(&app, instance_id, &job, false).await?;
    let meta = db::with(&app, |c| instances::meta_of(c, instance_id))?;
    let mut out = local(&list.items, &meta);

    let mods: Vec<(&Item, &Remote)> = list
        .items
        .iter()
        .filter(|i| i.kind == Kind::Mod && i.enabled)
        .filter_map(|i| Some((i, i.remote.as_ref()?)))
        .collect();
    let have = installed_keys(&list.items);
    // Offline, the local checks still stand.
    let Ok((missing, clashes)) = dependency_issues(&mods, &have).await else { return Ok(out) };
    let wanted: Vec<String> = missing.iter().chain(&clashes).map(|(p, _)| p.clone()).collect();
    let titles: HashMap<String, String> = if wanted.is_empty() {
        HashMap::new()
    } else {
        modrinth::projects(&wanted).await.unwrap_or_default().into_iter().map(|p| (p.id, p.title)).collect()
    };
    let name = |pid: &String| titles.get(pid).cloned().unwrap_or_else(|| pid.clone());
    let file_of = |by: &String| {
        mods.iter().find(|(_, r)| &r.title == by).map(|(i, _)| i.file_name.clone()).into_iter().collect()
    };
    for (pid, by) in &missing {
        out.push(problem(ProblemKind::Missing, by.clone(), file_of(by), name(pid)));
    }
    for (pid, by) in &clashes {
        out.push(problem(ProblemKind::Incompatible, by.clone(), file_of(by), name(pid)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::jar::{Dependency, JarMeta};

    fn jar_item(file: &str, id: &str, loaders: &[Loader], deps: Vec<Dependency>) -> Item {
        Item {
            file_name: file.into(),
            kind: Kind::Mod,
            enabled: true,
            size: 0,
            sha1: file.into(),
            sha512: String::new(),
            fingerprint: 0,
            jar: Some(JarMeta {
                id: Some(id.into()),
                name: Some(id.into()),
                loaders: loaders.to_vec(),
                dependencies: deps,
                ..Default::default()
            }),
            remote: None,
        }
    }

    fn meta(loader: Loader) -> Meta {
        serde_json::from_value(serde_json::json!({
            "name": "i", "launcher": "manual", "mcVersion": "26.4", "loader": loader, "loaderVersion": null, "icon": null
        }))
        .unwrap()
    }

    #[test]
    fn finds_duplicates_wrong_loader_and_clashes() {
        let breaks = vec![Dependency { id: "b".into(), kind: DepKind::Incompatible }];
        let items = [
            jar_item("a-1.jar", "a", &[Loader::Fabric], breaks),
            jar_item("a-2.jar", "a", &[Loader::Fabric], vec![]),
            jar_item("b.jar", "b", &[Loader::Fabric], vec![]),
            jar_item("f.jar", "f", &[Loader::Forge], vec![]),
        ];
        let got: Vec<(ProblemKind, String)> =
            local(&items, &meta(Loader::Quilt)).into_iter().map(|p| (p.kind, p.title)).collect();
        assert!(got.contains(&(ProblemKind::Duplicate, "a".into())));
        assert!(got.contains(&(ProblemKind::Loader, "f".into())));
        assert!(got.contains(&(ProblemKind::Incompatible, "a".into())));
        // Quilt runs Fabric mods, so those aren't flagged.
        assert!(!got.iter().any(|(k, t)| *k == ProblemKind::Loader && t != "f"));
    }

    #[test]
    fn disabled_mods_are_ignored() {
        let mut off = jar_item("f.jar", "f", &[Loader::Forge], vec![]);
        off.enabled = false;
        assert!(local(&[off], &meta(Loader::Fabric)).is_empty());
    }
}
