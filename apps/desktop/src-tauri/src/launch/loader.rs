//! Mod loaders for launching. Fabric and Quilt publish a ready version file per
//! Minecraft + loader version that inherits from vanilla, so installing one is writing
//! that file next to the vanilla versions. Forge and NeoForge build patched game files
//! with their own installer, which FluxWB runs headless into the shared game folder.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::error::{AppError, AppResult};
use crate::http::{self, CLIENT, Expect};
use crate::instances::Loader;
use crate::jobs::Job;
use crate::{logs, util};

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
    let base = meta_base(loader)
        .ok_or_else(|| AppError::Invalid(format!("{loader:?} is installed with its installer")))?;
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

/// Version strings go into URL paths: version-like characters only ("1.21.4", "25w14a", "1.21 Pre-Release 1").
fn version_like(v: &str) -> bool {
    !v.is_empty() && !v.contains("..") && v.chars().all(|c| c.is_ascii_alphanumeric() || "._+- ".contains(c))
}

/// Every version of `loader` made for Minecraft `mc`, newest first.
#[tauri::command]
pub async fn list_loader_versions(loader: Loader, mc_version: String) -> AppResult<Vec<LoaderVersion>> {
    let mc = mc_version.trim();
    if !version_like(mc) {
        return Ok(Vec::new());
    }
    versions_for(loader, mc).await
}

async fn versions_for(loader: Loader, mc: &str) -> AppResult<Vec<LoaderVersion>> {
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

fn installer_url(loader: Loader, mc: &str, lv: &str) -> AppResult<String> {
    if !version_like(mc) || !version_like(lv) || lv.contains(' ') {
        return Err(AppError::Invalid(format!("'{lv}' isn't a {loader:?} version for Minecraft {mc}")));
    }
    match loader {
        Loader::Forge => Ok(format!(
            "https://maven.minecraftforge.net/net/minecraftforge/forge/{mc}-{lv}/forge-{mc}-{lv}-installer.jar"
        )),
        Loader::NeoForge => Ok(format!(
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/{lv}/neoforge-{lv}-installer.jar"
        )),
        _ => Err(AppError::Invalid(format!("{loader:?} has no installer"))),
    }
}

/// The version file an installer will write. Only modern installers (Forge for 1.13+, every
/// NeoForge) carry one and can run without a window.
fn installer_version(jar: &Path) -> AppResult<Value> {
    let mut zip = zip::ZipArchive::new(fs::File::open(jar)?).map_err(|e| AppError::Invalid(e.to_string()))?;
    let Ok(entry) = zip.by_name("version.json") else {
        // shortcut: legacy installers (Forge for 1.12.2 and older) aren't supported; add their versionInfo format if asked.
        return Err(AppError::Invalid(
            "This Forge version uses the old installer, which FluxWB can't run yet. Forge for Minecraft 1.13 and newer works."
                .into(),
        ));
    };
    Ok(serde_json::from_reader(entry)?)
}

/// The version file is there, and so is every library the installer built itself (no download URL).
fn installed(root: &Path, version_file: &Path) -> bool {
    let Ok(v) = fs::read(version_file)
        .map_err(|_| ())
        .and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|_| ()))
    else {
        return false;
    };
    let libs = v["libraries"].as_array().map(Vec::as_slice).unwrap_or_default();
    libs.iter().filter(|l| l["downloads"]["artifact"]["url"].as_str() == Some("")).all(|l| {
        l["downloads"]["artifact"]["path"]
            .as_str()
            .and_then(|p| util::join_rel(&root.join("libraries"), p).ok())
            .is_some_and(|p| p.is_file())
    })
}

/// Installs Forge or NeoForge into `root` (once per version) with its official installer, run by
/// `java`. `loader_version` None means the newest stable. Returns the version id to launch.
pub async fn install_with_installer(
    job: &Job,
    root: &Path,
    mc: &str,
    loader: Loader,
    loader_version: Option<&str>,
    java: &Path,
) -> AppResult<String> {
    let name = if loader == Loader::Forge { "Forge" } else { "NeoForge" };
    let lv = match loader_version {
        Some(v) => v.trim().to_string(),
        None => versions_for(loader, mc)
            .await?
            .into_iter()
            .find(|v| v.stable)
            .map(|v| v.version)
            .ok_or_else(|| AppError::Invalid(format!("{name} doesn't support Minecraft {mc} yet")))?,
    };
    let url = installer_url(loader, mc, &lv)?;
    let dir = root.join("installers");
    fs::create_dir_all(&dir)?;
    let jar = dir.join(url.rsplit('/').next().unwrap_or("installer.jar"));
    if !jar.is_file() {
        job.progress(0, 0, &format!("Downloading the {name} installer"));
        // Both mavens publish a checksum next to each file.
        let sum = http::send(CLIENT.get(format!("{url}.sha1"))).await?.text().await?;
        let sha1 = sum.split_whitespace().next().unwrap_or_default().to_string();
        let tmp = jar.with_extension("jar.fluxwb-part");
        http::download(&url, &tmp, &Expect { sha1: Some(sha1), ..Default::default() }, || job.cancelled())
            .await?;
        fs::rename(&tmp, &jar)?;
    }
    let profile = installer_version(&jar)?;
    let id = profile["id"]
        .as_str()
        .ok_or_else(|| AppError::Api("The installer's version file has no id".into()))?;
    let version_file = util::join_rel(&root.join("versions"), &format!("{id}/{id}.json"))?;
    if installed(root, &version_file) {
        return Ok(id.to_string());
    }
    // The installer insists on a Minecraft launcher folder.
    let profiles = root.join("launcher_profiles.json");
    if !profiles.exists() {
        fs::write(&profiles, r#"{"profiles":{}}"#)?;
    }
    job.progress(0, 0, &format!("Installing {name} {lv} (a minute or two the first time)"));
    let (job2, java, jar2, root2) = (job.clone(), java.to_path_buf(), jar.clone(), root.to_path_buf());
    tokio::task::spawn_blocking(move || run_installer(&job2, &java, &jar2, &root2))
        .await
        .map_err(|e| AppError::Invalid(e.to_string()))??;
    if !installed(root, &version_file) {
        return Err(AppError::Invalid(format!("The {name} installer finished but didn't install {id}")));
    }
    logs::info(format!("installed {id}"));
    Ok(id.to_string())
}

/// Runs the installer headless (no window can open) until it ends or the job is cancelled.
fn run_installer(job: &Job, java: &Path, jar: &Path, root: &Path) -> AppResult<()> {
    let out_path: PathBuf = jar.with_extension("jar.out");
    let out = fs::File::create(&out_path)?;
    let mut cmd = Command::new(java);
    cmd.arg("-Djava.awt.headless=true")
        .arg("-jar")
        .arg(jar)
        .arg("--installClient")
        .arg(root)
        .current_dir(jar.parent().unwrap_or(root))
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn()?;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if job.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AppError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    if status.success() {
        return Ok(());
    }
    let tail: Vec<String> = fs::File::open(&out_path)
        .map(|f| BufReader::new(f).lines().map_while(Result::ok).collect::<Vec<_>>())
        .unwrap_or_default();
    let tail = tail[tail.len().saturating_sub(8)..].join("\n");
    logs::error(format!("the loader installer failed ({status}):\n{tail}"));
    Err(AppError::Invalid(format!("The installer failed ({status}). The last lines it printed:\n{tail}")))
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
    fn installer_urls_and_what_counts_as_installed() {
        assert_eq!(
            installer_url(Loader::Forge, "1.20.1", "47.1.0").unwrap(),
            "https://maven.minecraftforge.net/net/minecraftforge/forge/1.20.1-47.1.0/forge-1.20.1-47.1.0-installer.jar"
        );
        assert!(
            installer_url(Loader::NeoForge, "1.21.4", "21.4.2")
                .unwrap()
                .ends_with("/21.4.2/neoforge-21.4.2-installer.jar")
        );
        assert!(installer_url(Loader::Forge, "1.20.1", "../x").is_err());
        assert!(installer_url(Loader::Forge, "1.20.1", "47.1.0/../../evil").is_err());
        assert!(installer_url(Loader::Fabric, "1.20.1", "0.16.0").is_err());

        let root = std::env::temp_dir().join(format!("fluxwb-installed-{}", std::process::id()));
        let vf = root.join("versions/x/x.json");
        fs::create_dir_all(vf.parent().unwrap()).unwrap();
        let built = "net/minecraftforge/forge/1.20.1-47.1.0/forge-1.20.1-47.1.0-client.jar";
        let v = json!({"libraries": [
            {"downloads": {"artifact": {"path": built, "url": ""}}},
            {"downloads": {"artifact": {"path": "a/b.jar", "url": "https://maven.example/a/b.jar"}}}
        ]});
        assert!(!installed(&root, &vf), "no version file yet");
        fs::write(&vf, v.to_string()).unwrap();
        assert!(!installed(&root, &vf), "the installer-built library is missing");
        let lib = root.join("libraries").join(built);
        fs::create_dir_all(lib.parent().unwrap()).unwrap();
        fs::write(&lib, b"jar").unwrap();
        assert!(installed(&root, &vf), "downloadable libraries are the launcher's job");
        let _ = fs::remove_dir_all(&root);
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
        assert!(
            rt.block_on(ensure(&root, "26.4", Some(Loader::Forge), None)).is_err(),
            "Forge goes through its installer"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
