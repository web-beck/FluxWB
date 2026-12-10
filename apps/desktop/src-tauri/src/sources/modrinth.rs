//! Modrinth API v2 client (https://docs.modrinth.com/api/).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::AppResult;
use crate::http::{CLIENT, json};

pub const API: &str = "https://api.modrinth.com/v2";

#[cfg(test)]
thread_local! {
    /// Tests point the client at a mock server here; release builds can't.
    pub static TEST_BASE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn url(path: &str) -> String {
    #[cfg(test)]
    if let Some(base) = TEST_BASE.with(|b| b.borrow().clone()) {
        return format!("{base}{path}");
    }
    format!("{API}{path}")
}
/// Modrinth caps list endpoints; stay well under it.
const BATCH: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileHashes {
    pub sha1: String,
    pub sha512: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionFile {
    pub url: String,
    pub filename: String,
    pub primary: bool,
    pub size: u64,
    pub hashes: FileHashes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionDependency {
    pub version_id: Option<String>,
    pub project_id: Option<String>,
    pub file_name: Option<String>,
    /// required | optional | incompatible | embedded
    pub dependency_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Version {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    /// release | beta | alpha
    pub version_type: String,
    pub date_published: String,
    #[serde(default)]
    pub changelog: Option<String>,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub files: Vec<VersionFile>,
    #[serde(default)]
    pub dependencies: Vec<VersionDependency>,
}

impl Version {
    pub fn primary_file(&self) -> Option<&VersionFile> {
        self.files.iter().find(|f| f.primary).or(self.files.first())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub icon_url: Option<String>,
    /// required | optional | unsupported | unknown
    pub client_side: String,
    pub server_side: String,
    pub project_type: String,
    #[serde(default)]
    pub categories: Vec<String>,
    pub team: String,
    #[serde(default)]
    pub downloads: u64,
    /// The project endpoint calls it `followers`; search results call it `follows`.
    #[serde(default, alias = "followers")]
    pub follows: u64,
    #[serde(default)]
    pub updated: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub gallery: Vec<GalleryImage>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GalleryImage {
    pub url: String,
    pub title: Option<String>,
}

#[derive(Deserialize)]
struct TeamMember {
    team_id: String,
    role: String,
    user: User,
}

#[derive(Deserialize)]
struct User {
    username: String,
}

/// Versions for files with these SHA-1 hashes, keyed by hash. Unknown hashes are absent.
pub async fn versions_by_hash(sha1s: &[String]) -> AppResult<HashMap<String, Version>> {
    let mut out = HashMap::new();
    for chunk in sha1s.chunks(BATCH * 5) {
        let body = json!({ "hashes": chunk, "algorithm": "sha1" });
        out.extend(json::<HashMap<String, Version>>(CLIENT.post(url("/version_files")).json(&body)).await?);
    }
    Ok(out)
}

/// For each hash, the newest version of the same project for these loaders and game
/// versions (any release channel; filter afterwards).
pub async fn latest_by_hash(
    sha1s: &[String],
    loaders: &[String],
    game_versions: &[String],
) -> AppResult<HashMap<String, Version>> {
    let mut out = HashMap::new();
    for chunk in sha1s.chunks(BATCH * 5) {
        let body = json!({ "hashes": chunk, "algorithm": "sha1", "loaders": loaders, "game_versions": game_versions });
        out.extend(
            json::<HashMap<String, Version>>(CLIENT.post(url("/version_files/update")).json(&body)).await?,
        );
    }
    Ok(out)
}

pub async fn projects(ids: &[String]) -> AppResult<Vec<Project>> {
    let mut out = Vec::new();
    for chunk in ids.chunks(BATCH) {
        let ids = serde_json::to_string(chunk)?;
        out.extend(json::<Vec<Project>>(CLIENT.get(url("/projects")).query(&[("ids", ids)])).await?);
    }
    Ok(out)
}

pub async fn project(id_or_slug: &str) -> AppResult<Project> {
    json(CLIENT.get(url(&format!("/project/{id_or_slug}")))).await
}

/// A project's versions, newest first, optionally filtered by loader and game version.
pub async fn project_versions(
    id: &str,
    loaders: &[String],
    game_versions: &[String],
) -> AppResult<Vec<Version>> {
    let mut q = Vec::new();
    if !loaders.is_empty() {
        q.push(("loaders", serde_json::to_string(loaders)?));
    }
    if !game_versions.is_empty() {
        q.push(("game_versions", serde_json::to_string(game_versions)?));
    }
    json(CLIENT.get(url(&format!("/project/{id}/version"))).query(&q)).await
}

pub async fn versions(ids: &[String]) -> AppResult<Vec<Version>> {
    let mut out = Vec::new();
    for chunk in ids.chunks(BATCH) {
        let ids = serde_json::to_string(chunk)?;
        out.extend(json::<Vec<Version>>(CLIENT.get(url("/versions")).query(&[("ids", ids)])).await?);
    }
    Ok(out)
}

/// Owner username for each team id (the first member if no one is marked owner).
pub async fn team_owners(team_ids: &[String]) -> AppResult<HashMap<String, String>> {
    let mut out = HashMap::new();
    for chunk in team_ids.chunks(BATCH) {
        let ids = serde_json::to_string(chunk)?;
        let teams: Vec<Vec<TeamMember>> = json(CLIENT.get(url("/teams")).query(&[("ids", ids)])).await?;
        for team in teams {
            if let Some(m) = team.iter().find(|m| m.role.eq_ignore_ascii_case("owner")).or(team.first()) {
                out.insert(m.team_id.clone(), m.user.username.clone());
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameVersionTag {
    pub version: String,
    /// release | snapshot | alpha | beta
    pub version_type: String,
    pub date: String,
}

/// Every Minecraft version Modrinth knows, newest first.
pub async fn game_versions() -> AppResult<Vec<GameVersionTag>> {
    json(CLIENT.get(url("/tag/game_version"))).await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub follows: u64,
    pub categories: Vec<String>,
    pub client_side: String,
    pub server_side: String,
    pub project_type: String,
    pub date_modified: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResults {
    pub hits: Vec<SearchHit>,
    pub offset: u32,
    pub limit: u32,
    pub total_hits: u32,
}

/// `facets` is Modrinth's AND-of-ORs list, e.g. `[["project_type:mod"], ["versions:26.4"]]`.
pub async fn search(
    query: &str,
    facets: &[Vec<String>],
    index: &str,
    offset: u32,
    limit: u32,
) -> AppResult<SearchResults> {
    let q = [
        ("query", query.to_string()),
        ("facets", serde_json::to_string(facets)?),
        ("index", index.to_string()),
        ("offset", offset.to_string()),
        ("limit", limit.to_string()),
    ];
    json(CLIENT.get(url("/search")).query(&q)).await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryTag {
    pub name: String,
    pub project_type: String,
    /// categories | features | resolutions | performance impact
    pub header: String,
}

pub async fn categories() -> AppResult<Vec<CategoryTag>> {
    json(CLIENT.get(url("/tag/category"))).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn project_followers_fill_follows() {
        let p: super::Project = serde_json::from_value(serde_json::json!({
            "id": "P", "slug": "p", "title": "P", "description": "", "icon_url": null,
            "client_side": "required", "server_side": "optional", "project_type": "mod",
            "team": "T", "followers": 42
        }))
        .unwrap();
        assert_eq!(p.follows, 42);
    }
}
