//! GitHub releases. Repos aren't searchable like the other sources: the user pastes a repo
//! or release URL, picks a `.jar`, and the file is linked to the repo so later releases
//! show up as updates. A version id is `owner/repo/<asset id>`.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;

use crate::content::{Remote, Source};
use crate::error::{AppError, AppResult};
use crate::http::{self, CLIENT};
use crate::secrets;

const API: &str = "https://api.github.com";

#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub name: Option<String>,
    pub prerelease: bool,
    #[serde(default)]
    pub draft: bool,
    pub published_at: Option<String>,
    pub body: Option<String>,
    pub html_url: String,
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub id: u64,
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
    /// `sha256:<hex>`, only on assets uploaded since mid-2025.
    pub digest: Option<String>,
}

impl Asset {
    pub fn sha256(&self) -> Option<String> {
        self.digest.as_deref()?.strip_prefix("sha256:").map(String::from)
    }
}

/// `owner/repo` and, for a release URL, its tag. Accepts `github.com/owner/repo[...]`
/// with or without the scheme, or just `owner/repo`.
pub fn parse_url(input: &str) -> AppResult<(String, Option<String>)> {
    let bad = || AppError::Invalid(format!("Not a GitHub repository link: {input}"));
    let s = input.trim().trim_end_matches('/');
    let s = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
    let s = s.strip_prefix("www.").unwrap_or(s);
    let s = s.strip_prefix("github.com/").unwrap_or(s);
    let mut parts = s.split('/');
    let owner = parts.next().ok_or_else(bad)?;
    let repo = parts.next().ok_or_else(bad)?.trim_end_matches(".git");
    let ok = |p: &str| {
        !p.is_empty()
            && p != "."
            && p != ".."
            && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    if !ok(owner) || !ok(repo) {
        return Err(bad());
    }
    let rest: Vec<&str> = parts.collect();
    let tag = match rest.as_slice() {
        ["releases", "tag", tag @ ..] if !tag.is_empty() => Some(tag.join("/")),
        _ => None,
    };
    Ok((format!("{owner}/{repo}"), tag))
}

fn api_url(path: &[&str]) -> reqwest::Url {
    let mut url = reqwest::Url::parse(API).expect("valid API URL");
    url.path_segments_mut().expect("base URL").extend(path);
    url
}

async fn get<T: serde::de::DeserializeOwned>(url: reqwest::Url) -> AppResult<T> {
    let mut req = CLIENT
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    // The token only ever goes to api.github.com, never to download hosts.
    if let Some(token) = secrets::get("github")? {
        req = req.bearer_auth(token);
    }
    let res = req.send().await?;
    http::log_response(&res);
    let used_up = res.headers().get("x-ratelimit-remaining").is_some_and(|v| v == "0");
    if matches!(res.status().as_u16(), 403 | 429) && used_up {
        return Err(AppError::Api(
            "GitHub's hourly request limit is used up. Add a GitHub token in Settings, or try again later."
                .into(),
        ));
    }
    Ok(http::check(res).await?.json().await?)
}

const CACHE_TTL: Duration = Duration::from_secs(5 * 60);
type Cached = (Instant, Vec<Release>);
// Unauthenticated GitHub allows 60 requests an hour, so don't ask twice in a row.
static CACHE: LazyLock<Mutex<HashMap<String, Cached>>> = LazyLock::new(Default::default);

pub fn clear_cache() {
    CACHE.lock().unwrap().clear();
}

/// Published (non-draft) releases of `owner/repo`, newest first.
pub async fn releases(repo: &str) -> AppResult<Vec<Release>> {
    if let Some((at, list)) = CACHE.lock().unwrap().get(repo)
        && at.elapsed() < CACHE_TTL
    {
        return Ok(list.clone());
    }
    let (owner, name) = repo.split_once('/').ok_or_else(|| AppError::Invalid(repo.into()))?;
    let mut url = api_url(&["repos", owner, name, "releases"]);
    url.set_query(Some("per_page=50"));
    let mut list: Vec<Release> = get(url).await?;
    list.retain(|r| !r.draft);
    CACHE.lock().unwrap().insert(repo.to_string(), (Instant::now(), list.clone()));
    Ok(list)
}

pub async fn release_by_tag(repo: &str, tag: &str) -> AppResult<Release> {
    let (owner, name) = repo.split_once('/').ok_or_else(|| AppError::Invalid(repo.into()))?;
    get(api_url(&["repos", owner, name, "releases", "tags", tag])).await
}

const LOADERS: [&str; 4] = ["neoforge", "forge", "fabric", "quilt"];

/// Loader names in an asset name. "forge" inside "neoforge" doesn't count.
fn loaders_named(name: &str) -> Vec<&'static str> {
    let rest = name.replace("neoforge", " ");
    LOADERS
        .into_iter()
        .filter(|l| if *l == "neoforge" { name.contains(l) } else { rest.contains(l) })
        .collect()
}

/// `mc` appears in `name` as a whole version: "1.20" isn't found in "1.20.1" or "11.20".
fn mentions_version(name: &str, mc: &str) -> bool {
    name.match_indices(mc).any(|(i, _)| {
        let before = name[..i].chars().next_back();
        let mut after = name[i + mc.len()..].chars();
        let ok_before = !before.is_some_and(|c| c.is_ascii_digit() || c == '.');
        let ok_after = match after.next() {
            Some(c) if c.is_ascii_digit() => false,
            Some('.') => !after.next().is_some_and(|c| c.is_ascii_digit()),
            _ => true,
        };
        ok_before && ok_after
    })
}

/// Minecraft versions an asset name tags as `mc<version>` (e.g. `+mc26.4`, `-mc1.21.1`).
fn tagged_versions(name: &str) -> Vec<&str> {
    name.match_indices("mc")
        .filter_map(|(i, _)| {
            let rest = &name[i + 2..];
            let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
            let v = rest[..end].trim_end_matches('.');
            v.contains('.').then_some(v)
        })
        .collect()
}

/// Which `.jar` of a release to install. A pattern, if set, decides alone. Otherwise source,
/// dev and javadoc jars are skipped, jars that name only other loaders are skipped, and
/// the rest are ranked by naming the Minecraft version and then the loader.
pub fn pick_asset<'a>(
    assets: &'a [Asset],
    mc: Option<&str>,
    loaders: &[&str],
    pattern: Option<&Regex>,
) -> Option<&'a Asset> {
    let jars = assets.iter().filter(|a| a.name.to_ascii_lowercase().ends_with(".jar"));
    if let Some(re) = pattern {
        return jars.into_iter().find(|a| re.is_match(&a.name));
    }
    jars.filter_map(|a| {
        let name = a.name.to_ascii_lowercase();
        let stem = name.trim_end_matches(".jar");
        if ["-sources", "-dev", "-javadoc"]
            .iter()
            .any(|s| stem.ends_with(s) || stem.contains(&format!("{s}-")))
        {
            return None;
        }
        // Tagged for another Minecraft version only.
        let tagged = tagged_versions(&name);
        if let Some(mc) = mc
            && !tagged.is_empty()
            && !tagged.contains(&mc)
        {
            return None;
        }
        let named = loaders_named(&name);
        let ours = named.iter().any(|l| loaders.contains(l));
        if !loaders.is_empty() && !named.is_empty() && !ours {
            return None;
        }
        let score = 2 * u8::from(mc.is_some_and(|mc| mentions_version(&name, mc))) + u8::from(ours);
        Some((score, a))
    })
    // max_by_key keeps the last of equal scores; reverse so the first listed wins.
    .rev()
    .max_by_key(|(score, _)| *score)
    .map(|(_, a)| a)
}

pub fn compile(pattern: Option<&str>) -> AppResult<Option<Regex>> {
    pattern
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            regex::RegexBuilder::new(p)
                .size_limit(1 << 20)
                .build()
                .map_err(|e| AppError::Invalid(format!("Invalid asset pattern: {e}")))
        })
        .transpose()
}

/// The asset pattern saved for a repo in an instance.
pub fn pattern(conn: &Connection, instance_id: i64, repo: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT pattern FROM github_patterns WHERE instance_id = ?1 AND repo = ?2",
            (instance_id, repo),
            |r| r.get(0),
        )
        .optional()?)
}

pub fn set_pattern(conn: &Connection, instance_id: i64, repo: &str, pattern: Option<&str>) -> AppResult<()> {
    match pattern.filter(|p| !p.trim().is_empty()) {
        Some(p) => conn.execute(
            "INSERT OR REPLACE INTO github_patterns (instance_id, repo, pattern) VALUES (?1, ?2, ?3)",
            (instance_id, repo, p),
        )?,
        None => conn.execute(
            "DELETE FROM github_patterns WHERE instance_id = ?1 AND repo = ?2",
            (instance_id, repo),
        )?,
    };
    Ok(())
}

/// A file linked to a GitHub release asset, keyed by the file's SHA-1 so renames
/// (disabling) and rollbacks keep the link.
#[derive(Debug, Clone, Default)]
pub struct Link {
    pub repo: String,
    /// Empty when the file didn't match any release asset.
    pub version_id: String,
    pub tag: String,
    pub prerelease: bool,
    pub published_at: String,
}

pub fn save_link(conn: &Connection, sha1: &str, l: &Link) -> AppResult<()> {
    conn.execute(
        "INSERT OR REPLACE INTO github_links (sha1, repo, version_id, tag, prerelease, published_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (sha1, &l.repo, &l.version_id, &l.tag, l.prerelease, &l.published_at),
    )?;
    Ok(())
}

/// Links the file at `path` (just installed from `link`) by its hash.
pub fn remember(app: &tauri::AppHandle, path: &std::path::Path, link: &Link) -> AppResult<()> {
    let sha1 = crate::content::hash::hash(&std::fs::read(path)?).sha1;
    crate::db::with(app, |c| save_link(c, &sha1, link))
}

pub fn remove_link(conn: &Connection, sha1: &str) -> AppResult<()> {
    conn.execute("DELETE FROM github_links WHERE sha1 = ?1", [sha1])?;
    Ok(())
}

pub fn links(conn: &Connection, sha1s: &[&str]) -> AppResult<HashMap<String, Link>> {
    let mut stmt = conn.prepare(
        "SELECT repo, version_id, tag, prerelease, published_at FROM github_links WHERE sha1 = ?1",
    )?;
    let mut out = HashMap::new();
    for sha1 in sha1s {
        let link = stmt
            .query_row([sha1], |r| {
                Ok(Link {
                    repo: r.get(0)?,
                    version_id: r.get(1)?,
                    tag: r.get(2)?,
                    prerelease: r.get(3)?,
                    published_at: r.get(4)?,
                })
            })
            .optional()?;
        if let Some(l) = link {
            out.insert(sha1.to_string(), l);
        }
    }
    Ok(out)
}

impl Link {
    pub fn from_version(v: &super::VersionInfo) -> Self {
        Self {
            repo: v.project_id.clone(),
            version_id: v.id.clone(),
            tag: v.version_number.clone(),
            prerelease: v.version_type != "release",
            published_at: v.date_published.clone(),
        }
    }

    pub fn remote(&self) -> Remote {
        let (owner, name) = self.repo.split_once('/').unwrap_or(("", &self.repo));
        Remote {
            source: Source::GitHub,
            project_id: self.repo.clone(),
            version_id: self.version_id.clone(),
            slug: None,
            title: name.to_string(),
            author: Some(owner.to_string()),
            icon_url: Some(avatar(owner)),
            version_number: self.tag.clone(),
            version_type: if self.prerelease { "beta" } else { "release" }.into(),
            date_published: self.published_at.clone(),
            url: format!("https://github.com/{}", self.repo),
            client_side: None,
            server_side: None,
            categories: Vec::new(),
            game_versions: Vec::new(),
            loaders: Vec::new(),
        }
    }
}

pub fn avatar(owner: &str) -> String {
    format!("https://avatars.githubusercontent.com/{owner}?s=64")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets(names: &[&str]) -> Vec<Asset> {
        names
            .iter()
            .enumerate()
            .map(|(i, n)| Asset {
                id: i as u64,
                name: n.to_string(),
                size: 1,
                browser_download_url: String::new(),
                digest: None,
            })
            .collect()
    }

    fn pick(names: &[&str], mc: Option<&str>, loaders: &[&str]) -> Option<String> {
        pick_asset(&assets(names), mc, loaders, None).map(|a| a.name.clone())
    }

    #[test]
    fn parses_repo_and_release_urls() {
        let p = |s| parse_url(s).unwrap();
        assert_eq!(p("https://github.com/Owner/my.mod"), ("Owner/my.mod".into(), None));
        assert_eq!(p("github.com/o/r.git/"), ("o/r".into(), None));
        assert_eq!(p("o/r"), ("o/r".into(), None));
        assert_eq!(p("https://github.com/o/r/releases/tag/v1.2/x"), ("o/r".into(), Some("v1.2/x".into())));
        assert_eq!(p("https://github.com/o/r/tree/main"), ("o/r".into(), None));
        for bad in ["", "o", "https://github.com/o/..", "o/r?x=1", "https://github.com/o"] {
            assert!(parse_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn picks_loader_and_version_specific_jar() {
        let names = [
            "mod-1.0-sources.jar",
            "mod-1.0-forge-26.4.jar",
            "mod-1.0-fabric-26.3.jar",
            "mod-1.0-fabric-26.4.jar",
            "mod-1.0-fabric-26.4-dev.jar",
            "mod-1.0-fabric-26.4.zip",
        ];
        assert_eq!(pick(&names, Some("26.4"), &["fabric"]).as_deref(), Some("mod-1.0-fabric-26.4.jar"));
        assert_eq!(pick(&names, Some("26.4"), &["forge"]).as_deref(), Some("mod-1.0-forge-26.4.jar"));
        // Quilt runs Fabric mods.
        assert_eq!(
            pick(&names, Some("26.3"), &["quilt", "fabric"]).as_deref(),
            Some("mod-1.0-fabric-26.3.jar")
        );
    }

    #[test]
    fn neoforge_is_not_forge_and_versions_match_whole() {
        let names = ["m-neoforge-1.21.1.jar", "m-forge-1.21.1.jar"];
        assert_eq!(pick(&names, Some("1.21.1"), &["forge"]).as_deref(), Some("m-forge-1.21.1.jar"));
        assert_eq!(pick(&names, Some("1.21.1"), &["neoforge"]).as_deref(), Some("m-neoforge-1.21.1.jar"));
        assert!(mentions_version("m-1.21.jar", "1.21"));
        assert!(!mentions_version("m-1.21.1.jar", "1.21"));
        assert!(!mentions_version("m-11.21.jar", "1.21"));
        assert!(mentions_version("m-mc1.21-2.0.jar", "1.21"));
    }

    #[test]
    fn universal_jar_and_other_loader_only() {
        assert_eq!(
            pick(&["mod-2.0.jar", "mod-2.0-javadoc.jar"], Some("26.4"), &["fabric"]).as_deref(),
            Some("mod-2.0.jar")
        );
        assert_eq!(pick(&["mod-forge.jar"], Some("26.4"), &["fabric"]), None);
        assert_eq!(pick(&["a.jar", "b.jar"], None, &[]).as_deref(), Some("a.jar"));
    }

    #[test]
    fn skips_jars_tagged_for_other_versions() {
        let names = ["tm-v3.33.2-mc1.14.4.jar", "tm-v3.33.2-mc1.21.1.jar", "tm-v3.33.2-mc26.2.jar"];
        assert_eq!(pick(&names, Some("26.4"), &["fabric"]), None);
        assert_eq!(pick(&names, Some("1.21.1"), &["fabric"]).as_deref(), Some("tm-v3.33.2-mc1.21.1.jar"));
        let lithium = [
            "lithium-0.27.0+mc26.4-api.jar",
            "lithium-fabric-0.27.0+mc26.4.jar",
            "lithium-neoforge-0.27.0+mc26.4.jar",
        ];
        assert_eq!(
            pick(&lithium, Some("26.4"), &["fabric"]).as_deref(),
            Some("lithium-fabric-0.27.0+mc26.4.jar")
        );
        assert_eq!(tagged_versions("x-mc26.4.jar"), ["26.4"]);
    }

    #[test]
    fn pattern_overrides_heuristics() {
        let names = assets(&["mod-fabric.jar", "mod-all-sources.jar"]);
        let re = compile(Some("sources")).unwrap();
        assert_eq!(pick_asset(&names, None, &["fabric"], re.as_ref()).unwrap().name, "mod-all-sources.jar");
        assert!(compile(Some("(")).is_err());
        assert!(compile(Some("  ")).unwrap().is_none());
    }

    #[test]
    fn links_round_trip() {
        let conn = crate::db::memory();
        let l =
            Link { repo: "o/r".into(), version_id: "o/r/1".into(), tag: "v1".into(), ..Default::default() };
        save_link(&conn, "abc", &l).unwrap();
        let got = links(&conn, &["abc", "zzz"]).unwrap();
        assert_eq!(got.len(), 1);
        let r = got["abc"].remote();
        assert_eq!(
            (r.title.as_str(), r.author.as_deref(), r.version_type.as_str()),
            ("r", Some("o"), "release")
        );
        remove_link(&conn, "abc").unwrap();
        assert!(links(&conn, &["abc"]).unwrap().is_empty());
        set_pattern(&conn, 1, "o/r", Some("fabric")).unwrap();
        assert_eq!(pattern(&conn, 1, "o/r").unwrap().as_deref(), Some("fabric"));
        set_pattern(&conn, 1, "o/r", Some("")).unwrap();
        assert_eq!(pattern(&conn, 1, "o/r").unwrap(), None);
    }
}
