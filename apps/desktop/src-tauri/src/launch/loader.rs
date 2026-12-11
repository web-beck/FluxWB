//! Mod loaders for launching. Fabric and Quilt publish a ready version file per
//! Minecraft + loader version that inherits from vanilla, so installing one is writing
//! that file next to the vanilla versions.

use std::fs;
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use crate::error::{AppError, AppResult};
use crate::http::{self, CLIENT};
use crate::instances::Loader;
use crate::util;

fn meta_base(loader: Loader) -> Option<&'static str> {
    match loader {
        Loader::Fabric => Some("https://meta.fabricmc.net/v2"),
        Loader::Quilt => Some("https://meta.quiltmc.org/v3"),
        _ => None,
    }
}

/// The newest stable loader version from a meta server's list for one Minecraft version.
/// Fabric marks stability; Quilt doesn't, so its newest non-beta is used.
fn pick_loader(list: &Value) -> Option<String> {
    let items = list.as_array()?;
    let version = |i: &Value| i["loader"]["version"].as_str().map(String::from);
    items
        .iter()
        .find(|i| i["loader"]["stable"].as_bool() == Some(true))
        .or_else(|| {
            items.iter().find(|i| {
                i["loader"]["stable"].is_null()
                    && version(i).is_some_and(|v| !v.contains("beta") && !v.contains("pre"))
            })
        })
        .and_then(version)
}

/// The version id to launch: vanilla's own, or a loader version file written under
/// `versions/` (inheriting from vanilla). `loader_version` None means newest stable.
pub async fn ensure(
    root: &Path,
    mc: &str,
    loader: Option<Loader>,
    loader_version: Option<&str>,
) -> AppResult<String> {
    let loader = match loader {
        None | Some(Loader::Vanilla) => return Ok(mc.to_string()),
        Some(l) => l,
    };
    let base = meta_base(loader).ok_or_else(|| {
        AppError::Invalid(format!(
            "Launching {loader:?} instances is coming in a later update. Fabric and Quilt work now."
        ))
    })?;
    install(base, root, mc, loader, loader_version).await
}

async fn install(
    base: &str,
    root: &Path,
    mc: &str,
    loader: Loader,
    loader_version: Option<&str>,
) -> AppResult<String> {
    let lv = match loader_version {
        Some(v) => v.to_string(),
        None => {
            let list: Value = http::json(CLIENT.get(format!("{base}/versions/loader/{mc}"))).await?;
            pick_loader(&list)
                .ok_or_else(|| AppError::Invalid(format!("{loader:?} doesn't support Minecraft {mc} yet")))?
        }
    };
    let url = format!("{base}/versions/loader/{mc}/{lv}/profile/json");
    let profile: Value = http::json(CLIENT.get(&url)).await?;
    let id =
        profile["id"].as_str().ok_or_else(|| AppError::Api("The loader's version file has no id".into()))?;
    if profile["inheritsFrom"].as_str() != Some(mc) {
        return Err(AppError::Api(format!("The {loader:?} version file isn't for Minecraft {mc}")));
    }
    // A plain name, so it can't point outside versions/.
    let path = util::join_rel(&root.join("versions"), &format!("{id}/{id}.json"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, serde_json::to_vec(&profile)?)?;
    Ok(id.to_string())
}

#[derive(Debug, PartialEq, Serialize)]
pub struct LoaderVersion {
    version: String,
    stable: bool,
}

/// Fabric's and Quilt's list for one Minecraft version, newest first.
fn from_meta(list: &Value) -> Vec<LoaderVersion> {
    let items = list.as_array().map(Vec::as_slice).unwrap_or_default();
    items
        .iter()
        .filter_map(|i| {
            let version = i["loader"]["version"].as_str()?.to_string();
            // Fabric's own flag only marks the newest release, so go by the name.
            let stable = !["beta", "pre", "rc"].iter().any(|t| version.contains(t));
            Some(LoaderVersion { version, stable })
        })
        .collect()
}

/// Forge's `{ "1.20.1": ["1.20.1-47.1.0", …] }`, oldest first, as this version's list newest first.
fn from_forge(meta: &Value, mc: &str) -> Vec<LoaderVersion> {
    let items = meta[mc].as_array().map(Vec::as_slice).unwrap_or_default();
    items
        .iter()
        .rev()
        .filter_map(|v| v.as_str()?.strip_prefix(&format!("{mc}-")))
        .map(|v| LoaderVersion { version: v.to_string(), stable: true })
        .collect()
}

/// NeoForge numbers its builds after the game: 1.21.4 → 21.4.x, 26.4 → 26.4.0.x.
fn from_neoforge(meta: &Value, mc: &str) -> Vec<LoaderVersion> {
    let prefix = match mc.strip_prefix("1.") {
        Some(rest) => {
            let mut parts = rest.split('.');
            format!("{}.{}.", parts.next().unwrap_or_default(), parts.next().unwrap_or("0"))
        }
        None => format!("{mc}."),
    };
    let items = meta["versions"].as_array().map(Vec::as_slice).unwrap_or_default();
    items
        .iter()
        .rev()
        .filter_map(Value::as_str)
        .filter(|v| v.starts_with(&prefix))
        .map(|v| LoaderVersion { version: v.to_string(), stable: !v.contains("beta") })
        .collect()
}

/// Every version of `loader` made for Minecraft `mc`, newest first.
#[tauri::command]
pub async fn list_loader_versions(loader: Loader, mc_version: String) -> AppResult<Vec<LoaderVersion>> {
    let mc = mc_version.trim();
    // It goes into a URL path: version-like characters only ("1.21.4", "25w14a", "1.21 Pre-Release 1").
    let ok = |c: char| c.is_ascii_alphanumeric() || "._+- ".contains(c);
    if mc.is_empty() || mc.contains("..") || !mc.chars().all(ok) {
        return Ok(Vec::new());
    }
    Ok(match loader {
        Loader::Vanilla => Vec::new(),
        Loader::Fabric | Loader::Quilt => {
            let base = meta_base(loader).expect("fabric and quilt have meta servers");
            from_meta(&http::json(CLIENT.get(format!("{base}/versions/loader/{mc}"))).await?)
        }
        Loader::Forge => from_forge(
            &http::json(
                CLIENT.get("https://files.minecraftforge.net/net/minecraftforge/forge/maven-metadata.json"),
            )
            .await?,
            mc,
        ),
        Loader::NeoForge => from_neoforge(
            &http::json(
                CLIENT.get("https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge"),
            )
            .await?,
            mc,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn loader_version_lists_are_newest_first_and_for_the_right_game_version() {
        let fabric = json!([{"loader": {"version": "0.17.3", "stable": true}}, {"loader": {"version": "0.17.2", "stable": false}}, {"loader": {"version": "0.17.0-pre.1"}}]);
        assert_eq!(
            from_meta(&fabric),
            [
                LoaderVersion { version: "0.17.3".into(), stable: true },
                LoaderVersion { version: "0.17.2".into(), stable: true },
                LoaderVersion { version: "0.17.0-pre.1".into(), stable: false }
            ]
        );
        let quilt = json!([{"loader": {"version": "0.30.0-beta.1"}}]);
        assert!(!from_meta(&quilt)[0].stable);
        let forge = json!({"1.20.1": ["1.20.1-47.0.1", "1.20.1-47.1.0"], "1.20": ["1.20-46.0.1"]});
        let f: Vec<_> = from_forge(&forge, "1.20.1").into_iter().map(|v| v.version).collect();
        assert_eq!(f, ["47.1.0", "47.0.1"]);
        let neo = json!({"versions": ["21.4.1", "21.4.2", "21.40.1", "21.1.5", "26.4.0.3-beta"]});
        let n: Vec<_> = from_neoforge(&neo, "1.21.4").into_iter().map(|v| v.version).collect();
        assert_eq!(n, ["21.4.2", "21.4.1"]);
        assert_eq!(from_neoforge(&neo, "1.21.1")[0].version, "21.1.5");
        assert!(from_neoforge(&neo, "1.21").is_empty(), "1.21 means 21.0.x, and there are none here");
        assert_eq!(
            from_neoforge(&neo, "26.4"),
            [LoaderVersion { version: "26.4.0.3-beta".into(), stable: false }]
        );
    }

    #[test]
    fn picks_stable_fabric_and_non_beta_quilt() {
        let fabric = json!([
            {"loader": {"version": "0.17.4", "stable": false}},
            {"loader": {"version": "0.17.3", "stable": true}},
            {"loader": {"version": "0.17.2", "stable": true}}
        ]);
        assert_eq!(pick_loader(&fabric).as_deref(), Some("0.17.3"));
        let quilt = json!([
            {"loader": {"version": "0.30.0-beta.2"}},
            {"loader": {"version": "0.29.2"}}
        ]);
        assert_eq!(pick_loader(&quilt).as_deref(), Some("0.29.2"));
        assert_eq!(pick_loader(&json!([])), None);
    }

    #[test]
    fn writes_the_loader_version_file() {
        let profile = json!({"id": "fabric-loader-0.17.3-26.4", "inheritsFrom": "26.4", "mainClass": "Knot", "libraries": []});
        let list = json!([{"loader": {"version": "0.17.3", "stable": true}}]);
        let server = crate::mock_http::serve(vec![
            ("/v2/versions/loader/26.4/0.17.3/profile/json", profile.to_string()),
            ("/v2/versions/loader/26.4", list.to_string()),
        ]);
        let root = std::env::temp_dir().join(format!("fluxwb-loader-{}", std::process::id()));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let base = format!("{}/v2", server.base);
        // No loader version given: the newest stable one is looked up first.
        let id = rt.block_on(install(&base, &root, "26.4", Loader::Fabric, None)).unwrap();
        assert_eq!(id, "fabric-loader-0.17.3-26.4");
        let written: Value = serde_json::from_slice(
            &fs::read(root.join("versions").join(&id).join(format!("{id}.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(written["inheritsFrom"], "26.4");
        // A file for another Minecraft version is refused.
        assert!(rt.block_on(install(&base, &root, "26.3", Loader::Fabric, Some("0.17.3"))).is_err());
        assert_eq!(rt.block_on(ensure(&root, "26.4", Some(Loader::Vanilla), None)).unwrap(), "26.4");
        let err = rt.block_on(ensure(&root, "26.4", Some(Loader::Forge), None)).unwrap_err();
        assert!(err.to_string().contains("later update"), "{err}");
        let _ = fs::remove_dir_all(&root);
    }
}
