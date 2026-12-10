//! CurseForge API v1 client (https://docs.curseforge.com/rest-api/). Every call needs the
//! user's own API key from the keychain; without one, calls fail with a friendly message.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::content::Kind;
use crate::error::{AppError, AppResult};
use crate::http::{CLIENT, json};
use crate::instances::Loader;
use crate::secrets;

const API: &str = "https://api.curseforge.com/v1";
/// Minecraft's game id on CurseForge.
const GAME: u32 = 432;
pub const NO_KEY: &str = "Add your CurseForge API key in Settings to use CurseForge.";

pub fn has_key() -> bool {
    matches!(secrets::get("curseforge"), Ok(Some(_)))
}

fn key() -> AppResult<String> {
    secrets::get("curseforge")?.ok_or_else(|| AppError::Invalid(NO_KEY.into()))
}

#[derive(Deserialize)]
struct Data<T> {
    data: T,
}

async fn get<T: DeserializeOwned>(path: &str, query: &[(&str, String)]) -> AppResult<T> {
    let req = CLIENT.get(format!("{API}{path}")).header("x-api-key", key()?).query(query);
    Ok(json::<Data<T>>(req).await?.data)
}

async fn post<T: DeserializeOwned>(path: &str, body: serde_json::Value) -> AppResult<T> {
    let req = CLIENT.post(format!("{API}{path}")).header("x-api-key", key()?).json(&body);
    Ok(json::<Data<T>>(req).await?.data)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Author {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    #[serde(default)]
    pub title: Option<String>,
    pub thumbnail_url: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Links {
    pub website_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: u64,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub class_id: Option<u32>,
    #[serde(default)]
    pub is_class: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mod {
    pub id: u64,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub download_count: f64,
    #[serde(default)]
    pub thumbs_up_count: Option<u64>,
    pub class_id: Option<u32>,
    #[serde(default)]
    pub authors: Vec<Author>,
    pub logo: Option<Image>,
    #[serde(default)]
    pub screenshots: Vec<Image>,
    #[serde(default)]
    pub links: Links,
    #[serde(default)]
    pub categories: Vec<Category>,
    #[serde(default)]
    pub date_modified: String,
    /// False when the author only allows downloads through CurseForge's own site/app.
    pub allow_mod_distribution: Option<bool>,
}

impl Mod {
    pub fn website(&self) -> String {
        self.links
            .website_url
            .clone()
            .unwrap_or_else(|| format!("https://www.curseforge.com/minecraft/mc-mods/{}", self.slug))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileHash {
    pub value: String,
    /// 1 = SHA-1, 2 = MD5
    pub algo: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDependency {
    pub mod_id: u64,
    /// 1 embedded, 2 optional, 3 required, 4 tool, 5 incompatible, 6 include
    pub relation_type: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct File {
    pub id: u64,
    pub mod_id: u64,
    pub display_name: String,
    pub file_name: String,
    /// 1 release, 2 beta, 3 alpha
    pub release_type: u8,
    #[serde(default)]
    pub hashes: Vec<FileHash>,
    pub file_date: String,
    #[serde(default)]
    pub file_length: u64,
    /// None when the author blocked third-party downloads.
    pub download_url: Option<String>,
    /// Mixes Minecraft versions ("1.20.1", "26.4"), loaders ("Fabric") and sides ("Client").
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<FileDependency>,
    #[serde(default)]
    pub file_fingerprint: u64,
}

impl File {
    pub fn sha1(&self) -> Option<String> {
        self.hashes.iter().find(|h| h.algo == 1).map(|h| h.value.clone())
    }

    pub fn channel(&self) -> &'static str {
        match self.release_type {
            2 => "beta",
            3 => "alpha",
            _ => "release",
        }
    }

    pub fn mc_versions(&self) -> Vec<String> {
        self.game_versions.iter().filter(|v| v.starts_with(|c: char| c.is_ascii_digit())).cloned().collect()
    }

    pub fn loaders(&self) -> Vec<String> {
        self.game_versions
            .iter()
            .map(|v| v.to_ascii_lowercase())
            .filter(|v| ["fabric", "quilt", "forge", "neoforge"].contains(&v.as_str()))
            .collect()
    }

    /// Only the client is listed, so a server doesn't need it.
    pub fn client_only(&self) -> bool {
        let has = |s: &str| self.game_versions.iter().any(|v| v == s);
        has("Client") && !has("Server")
    }

    /// Fits this Minecraft version and (for mods) one of these loaders.
    pub fn fits(&self, mc: Option<&str>, loaders: &[&str]) -> bool {
        let own = self.loaders();
        mc.is_none_or(|mc| self.game_versions.iter().any(|v| v == mc))
            && (loaders.is_empty() || own.is_empty() || own.iter().any(|l| loaders.contains(&l.as_str())))
    }
}

pub fn class_id(kind: Kind) -> u32 {
    match kind {
        Kind::Mod => 6,
        Kind::ResourcePack => 12,
        Kind::Shader => 6552,
    }
}

pub fn kind_of(class_id: Option<u32>) -> Option<Kind> {
    Kind::ALL.into_iter().find(|k| Some(self::class_id(*k)) == class_id)
}

fn loader_type(l: Loader) -> Option<u8> {
    match l {
        Loader::Forge => Some(1),
        Loader::Fabric => Some(4),
        Loader::Quilt => Some(5),
        Loader::NeoForge => Some(6),
        Loader::Vanilla => None,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FingerprintMatch {
    pub id: u64,
    pub file: File,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FingerprintResult {
    #[serde(default)]
    exact_matches: Vec<FingerprintMatch>,
}

/// Files whose fingerprint matches exactly.
pub async fn fingerprints(fps: &[u32]) -> AppResult<Vec<FingerprintMatch>> {
    let mut out = Vec::new();
    for chunk in fps.chunks(500) {
        let r: FingerprintResult =
            post(&format!("/fingerprints/{GAME}"), json!({ "fingerprints": chunk })).await?;
        out.extend(r.exact_matches);
    }
    Ok(out)
}

pub async fn mods(ids: &[u64]) -> AppResult<Vec<Mod>> {
    let mut out = Vec::new();
    for chunk in ids.chunks(100) {
        out.extend(post::<Vec<Mod>>("/mods", json!({ "modIds": chunk, "filterPcOnly": true })).await?);
    }
    Ok(out)
}

pub async fn get_mod(id: u64) -> AppResult<Mod> {
    get(&format!("/mods/{id}"), &[]).await
}

/// The project page body, as HTML.
pub async fn description(id: u64) -> AppResult<String> {
    get(&format!("/mods/{id}/description"), &[]).await
}

/// Newest first. CurseForge filters by one loader only, so loaders are filtered after.
pub async fn files(mod_id: u64, mc: Option<&str>) -> AppResult<Vec<File>> {
    let mut q = vec![("pageSize", "50".to_string())];
    if let Some(mc) = mc {
        q.push(("gameVersion", mc.to_string()));
    }
    get(&format!("/mods/{mod_id}/files"), &q).await
}

pub async fn files_by_id(ids: &[u64]) -> AppResult<Vec<File>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    post("/mods/files", json!({ "fileIds": ids })).await
}

/// A file's changelog, as HTML.
pub async fn changelog(mod_id: u64, file_id: u64) -> AppResult<String> {
    get(&format!("/mods/{mod_id}/files/{file_id}/changelog"), &[]).await
}

pub async fn categories(kind: Kind) -> AppResult<Vec<Category>> {
    let q = [("gameId", GAME.to_string()), ("classId", class_id(kind).to_string())];
    let all: Vec<Category> = get("/categories", &q).await?;
    Ok(all.into_iter().filter(|c| c.is_class != Some(true)).collect())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pagination {
    pub total_count: u32,
}

#[derive(Deserialize)]
struct SearchPage {
    data: Vec<Mod>,
    pagination: Pagination,
}

pub struct Search<'a> {
    pub text: &'a str,
    pub kind: Kind,
    pub mc: Option<&'a str>,
    pub loader: Option<Loader>,
    pub category: Option<u64>,
    /// CurseForge `sortField`: 2 popularity, 3 last updated, 6 downloads, 11 released, 12 rating.
    pub sort: u8,
    pub offset: u32,
    pub limit: u32,
}

/// CurseForge only pages through the first 10,000 results.
pub const MAX_RESULTS: u32 = 10_000;

pub async fn search(s: &Search<'_>) -> AppResult<(Vec<Mod>, u32)> {
    let mut q = vec![
        ("gameId", GAME.to_string()),
        ("classId", class_id(s.kind).to_string()),
        ("searchFilter", s.text.to_string()),
        ("sortField", s.sort.to_string()),
        ("sortOrder", "desc".into()),
        ("index", s.offset.to_string()),
        ("pageSize", s.limit.to_string()),
    ];
    if let Some(mc) = s.mc {
        q.push(("gameVersion", mc.to_string()));
    }
    if s.kind == Kind::Mod
        && let Some(t) = s.loader.and_then(loader_type)
    {
        q.push(("modLoaderType", t.to_string()));
    }
    if let Some(c) = s.category {
        q.push(("categoryId", c.to_string()));
    }
    let req = CLIENT.get(format!("{API}/mods/search")).header("x-api-key", key()?).query(&q);
    let page: SearchPage = json(req).await?;
    Ok((page.data, page.pagination.total_count.min(MAX_RESULTS)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_file() {
        let f: File = serde_json::from_value(json!({
            "id": 5, "modId": 9, "displayName": "Zoom 2.0", "fileName": "zoom-2.0.jar", "releaseType": 2,
            "hashes": [{"value": "abc", "algo": 1}, {"value": "md5", "algo": 2}],
            "fileDate": "2026-01-01T00:00:00Z", "downloadUrl": null,
            "gameVersions": ["26.4", "Fabric", "Quilt", "Client"],
            "dependencies": [{"modId": 3, "relationType": 3}]
        }))
        .unwrap();
        assert_eq!(f.sha1().as_deref(), Some("abc"));
        assert_eq!(f.channel(), "beta");
        assert_eq!(f.mc_versions(), ["26.4"]);
        assert_eq!(f.loaders(), ["fabric", "quilt"]);
        assert!(f.client_only());
        assert!(f.fits(Some("26.4"), &["fabric"]));
        assert!(!f.fits(Some("26.3"), &["fabric"]));
        assert!(!f.fits(Some("26.4"), &["forge"]));
        assert!(f.download_url.is_none());
    }

    #[test]
    fn kinds_map_to_classes() {
        for k in Kind::ALL {
            assert_eq!(kind_of(Some(class_id(k))), Some(k));
        }
        assert_eq!(kind_of(Some(4471)), None);
    }
}
