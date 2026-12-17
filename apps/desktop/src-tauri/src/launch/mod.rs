//! Launching Minecraft: game files, libraries, natives, assets and a Java runtime from
//! Mojang's servers into shared caches under `<data dir>/minecraft`, then the game
//! process with its output streamed to the UI.

pub mod crash;
pub mod loader;
pub mod meta;
pub mod options;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use tauri::{AppHandle, Emitter, Manager};

use crate::datadir::DataDir;
use crate::downloads::{self, Fetch};
use crate::error::{AppError, AppResult};
use crate::http::{self, CLIENT, Expect};
use crate::instances;
use crate::jobs::Job;
use crate::{accounts, db, logs, settings, util};
use meta::{Platform, Version};
use options::OnLaunch;

const RUNTIMES_URL: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";

fn root(app: &AppHandle) -> PathBuf {
    app.state::<DataDir>().current.join("minecraft")
}

/// Reads `path` if it's there and matches `sha1`; otherwise downloads it (verified) first.
async fn cached(path: &Path, url: &str, sha1: Option<&str>) -> AppResult<Vec<u8>> {
    if let Ok(bytes) = fs::read(path)
        && sha1.is_none_or(|want| util::hex(&Sha1::digest(&bytes)).eq_ignore_ascii_case(want))
    {
        return Ok(bytes);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = PathBuf::from(format!("{}.fluxwb-part", path.display()));
    let expect = Expect { sha1: sha1.map(String::from), ..Default::default() };
    http::download(url, &tmp, &expect, || false).await?;
    fs::rename(&tmp, path)?;
    Ok(fs::read(path)?)
}

/// The version JSON for `id`, with `inheritsFrom` parents merged in.
async fn version(root: &Path, id: &str) -> AppResult<Version> {
    let manifest_path = root.join("versions").join("version_manifest_v2.json");
    // Fresh when online; the cached copy when not.
    let fresh = async {
        let bytes = http::send(CLIENT.get(meta::MANIFEST_URL)).await?.bytes().await?.to_vec();
        serde_json::from_slice::<meta::Manifest>(&bytes)?;
        fs::create_dir_all(root.join("versions"))?;
        fs::write(&manifest_path, &bytes)?;
        AppResult::Ok(bytes)
    }
    .await;
    let bytes = match fresh {
        Ok(b) => b,
        Err(e) => fs::read(&manifest_path).map_err(|_| e)?,
    };
    let manifest: meta::Manifest = serde_json::from_slice(&bytes)?;
    let mut chain: Vec<Value> = Vec::new();
    let mut next = Some(id.to_string());
    while let Some(vid) = next.take() {
        if chain.len() > 5 {
            return Err(AppError::Invalid("Version files inherit from each other in a loop".into()));
        }
        let path = util::join_rel(&root.join("versions"), &format!("{vid}/{vid}.json"))?;
        let entry = manifest.versions.iter().find(|v| v.id == vid);
        let bytes = match entry {
            Some(e) => cached(&path, &e.url, Some(&e.sha1)).await?,
            // Loader versions (M4) are written locally, not listed by Mojang.
            None => fs::read(&path)
                .map_err(|_| AppError::Invalid(format!("Minecraft {vid} isn't a known version")))?,
        };
        let v: Value = serde_json::from_slice(&bytes)?;
        next = v["inheritsFrom"].as_str().map(String::from);
        chain.push(v);
    }
    let mut merged = chain.pop().expect("at least one");
    while let Some(child) = chain.pop() {
        merged = meta::merge(child, merged)?;
    }
    Ok(serde_json::from_value(merged)?)
}

/// The version to launch for this Minecraft version and loader, installing the loader first if
/// needed. Forge and NeoForge installers run with Mojang's Java for the Minecraft version.
async fn version_id(
    app: &AppHandle,
    job: &Job,
    mc: &str,
    loader: Option<instances::Loader>,
    loader_version: Option<&str>,
) -> AppResult<String> {
    let root = root(app);
    match loader {
        Some(l @ (instances::Loader::Forge | instances::Loader::NeoForge)) => {
            let concurrency = db::with(app, settings::load)?.download_concurrency;
            job.progress(0, 0, "Java");
            let java = java(job, &root, &version(&root, mc).await?, concurrency).await?;
            loader::install_with_installer(job, &root, mc, l, loader_version, &java).await
        }
        _ => loader::ensure(&root, mc, loader, loader_version).await,
    }
}

struct Want {
    label: String,
    url: String,
    dest: PathBuf,
    sha1: Option<String>,
    size: Option<u64>,
}

/// Downloads what's missing (size check for files already there; new files are verified).
async fn fetch_missing(job: &Job, concurrency: u8, wants: Vec<Want>) -> AppResult<()> {
    // The same file can be listed twice (e.g. by a loader and by vanilla); fetch it once.
    let mut seen = HashSet::new();
    let missing: Vec<Want> = wants
        .into_iter()
        .filter(|w| seen.insert(w.dest.clone()))
        .filter(|w| fs::metadata(&w.dest).map_or(true, |m| w.size.is_some_and(|s| s != m.len())))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let mut fetches = Vec::with_capacity(missing.len());
    for w in &missing {
        if let Some(parent) = w.dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fetches.push(Fetch {
            label: w.label.clone(),
            url: w.url.clone(),
            expect: Expect { sha1: w.sha1.clone(), size: w.size, ..Default::default() },
            tmp: PathBuf::from(format!("{}.fluxwb-part", w.dest.display())),
        });
    }
    let results = downloads::fetch_all(job, concurrency, &fetches).await?;
    let mut first_error = None;
    for ((f, w), r) in fetches.iter().zip(&missing).zip(results) {
        // Every finished download is put in place or cleaned up, even after an error.
        let placed = r.and_then(|_| Ok(fs::rename(&f.tmp, &w.dest)?));
        if let Err(e) = placed {
            let _ = fs::remove_file(&f.tmp);
            first_error.get_or_insert(format!("{}: {e}", w.label));
        }
    }
    match first_error {
        Some(e) => Err(AppError::Api(format!("Some game files couldn't be downloaded. {e}"))),
        None => Ok(()),
    }
}

/// Mojang's Java runtime for this version, downloaded on first use. Returns the java binary.
async fn java(job: &Job, root: &Path, v: &Version, concurrency: u8) -> AppResult<PathBuf> {
    let component = v.java_version.as_ref().map_or("jre-legacy", |j| j.component.as_str());
    let p = Platform::current();
    let platform = match (p.os, p.arch) {
        ("windows", "x86") => "windows-x86",
        ("windows", "arm64") => "windows-arm64",
        ("windows", _) => "windows-x64",
        ("linux", "x86") => "linux-i386",
        ("osx", "arm64") => "mac-os-arm64",
        ("osx", _) => "mac-os",
        _ => "linux",
    };
    let all: Value = http::json(CLIENT.get(RUNTIMES_URL)).await?;
    let manifest_url = all[platform][component][0]["manifest"]["url"].as_str().ok_or_else(|| {
        AppError::Invalid(format!("Mojang has no Java runtime \"{component}\" for this system"))
    })?;
    let manifest: Value = http::json(CLIENT.get(manifest_url)).await?;
    let dir = util::join_rel(&root.join("runtimes"), component)?;
    let files =
        manifest["files"].as_object().ok_or_else(|| AppError::Api("Bad Java runtime manifest".into()))?;
    let mut wants = Vec::new();
    let mut executables = Vec::new();
    for (rel, f) in files {
        let dest = util::join_rel(&dir, rel)?;
        match f["type"].as_str() {
            Some("directory") => fs::create_dir_all(&dest)?,
            Some("file") => {
                let raw = &f["downloads"]["raw"];
                if f["executable"].as_bool() == Some(true) {
                    executables.push(dest.clone());
                }
                wants.push(Want {
                    label: format!("Java: {rel}"),
                    url: raw["url"].as_str().unwrap_or_default().to_string(),
                    dest,
                    sha1: raw["sha1"].as_str().map(String::from),
                    size: raw["size"].as_u64(),
                });
            }
            // Symlinks only appear in the macOS runtimes.
            _ => {}
        }
    }
    fetch_missing(job, concurrency, wants).await?;
    #[cfg(unix)]
    for exe in executables {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = executables;
    let bin = if cfg!(windows) { "bin/javaw.exe" } else { "bin/java" };
    Ok(dir.join(bin))
}

/// Native libraries (.dll/.so/.dylib) from natives jars, flattened into `dir`.
fn extract_natives(jars: &[PathBuf], dir: &Path) -> AppResult<()> {
    fs::create_dir_all(dir)?;
    for jar in jars {
        let mut zip = zip::ZipArchive::new(fs::File::open(jar)?)
            .map_err(|e| AppError::Invalid(format!("Broken natives file {}: {e}", jar.display())))?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| AppError::Invalid(e.to_string()))?;
            let Ok(name) = entry.name().map(|n| n.into_owned()) else { continue };
            let file = name.rsplit('/').next().unwrap_or("");
            if name.starts_with("META-INF/")
                || !(file.ends_with(".dll") || file.ends_with(".so") || file.ends_with(".dylib"))
            {
                continue;
            }
            let dest = util::child(dir, file)?;
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            fs::write(dest, bytes)?;
        }
    }
    Ok(())
}

/// Everything needed to start `v` in `game_dir`: files, Java, and the command line.
async fn prepare(
    app: &AppHandle,
    job: &Job,
    v: &Version,
    game_dir: &Path,
    custom_java: Option<&str>,
) -> AppResult<(PathBuf, HashMap<&'static str, String>)> {
    let root = root(app);
    let concurrency = db::with(app, settings::load)?.download_concurrency;
    let p = Platform::current();

    job.progress(0, 0, "Game files");
    let client =
        v.downloads.get("client").ok_or_else(|| AppError::Invalid("This version has no client".into()))?;
    let client_jar = util::join_rel(&root.join("versions"), &format!("{0}/{0}.jar", v.id))?;
    let libs = meta::library_files(v, p);
    let lib_root = root.join("libraries");
    let mut wants = vec![Want {
        label: format!("Minecraft {}", v.id),
        url: client.url.clone(),
        dest: client_jar.clone(),
        sha1: Some(client.sha1.clone()),
        size: Some(client.size),
    }];
    for l in &libs {
        wants.push(Want {
            label: l.path.rsplit('/').next().unwrap_or(&l.path).to_string(),
            url: l.url.clone(),
            dest: util::join_rel(&lib_root, &l.path)?,
            sha1: l.sha1.clone(),
            size: l.size,
        });
    }
    fetch_missing(job, concurrency, wants).await?;

    job.progress(0, 0, "Assets");
    let index_ref =
        v.asset_index.as_ref().ok_or_else(|| AppError::Invalid("This version has no assets".into()))?;
    let assets = root.join("assets");
    let index_bytes = cached(
        &util::join_rel(&assets.join("indexes"), &format!("{}.json", index_ref.id))?,
        &index_ref.url,
        Some(&index_ref.sha1),
    )
    .await?;
    let index: Value = serde_json::from_slice(&index_bytes)?;
    let objects = index["objects"].as_object().cloned().unwrap_or_default();
    let mut wants = Vec::new();
    let mut seen = HashSet::new();
    for (name, o) in &objects {
        let (Some(hash), Some(size)) = (o["hash"].as_str(), o["size"].as_u64()) else { continue };
        if hash.len() < 2 || !hash.chars().all(|c| c.is_ascii_hexdigit()) || !seen.insert(hash.to_string()) {
            continue;
        }
        wants.push(Want {
            label: name.clone(),
            url: format!("{}/{}/{hash}", meta::RESOURCES_URL, &hash[..2]),
            dest: assets.join("objects").join(&hash[..2]).join(hash),
            sha1: Some(hash.to_string()),
            size: Some(size),
        });
    }
    fetch_missing(job, concurrency.max(8), wants).await?;
    // Versions before 1.7 read assets by name from a "virtual" copy or the game folder.
    let virtual_dir = util::join_rel(&assets.join("virtual"), &index_ref.id)?;
    let legacy_virtual = index["virtual"].as_bool() == Some(true);
    let to_resources = index["map_to_resources"].as_bool() == Some(true);
    if legacy_virtual || to_resources {
        let target = if to_resources { game_dir.join("resources") } else { virtual_dir.clone() };
        for (name, o) in &objects {
            let Some(hash) = o["hash"].as_str().filter(|h| h.len() > 2) else { continue };
            let dest = util::join_rel(&target, name)?;
            if !dest.exists() {
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(assets.join("objects").join(&hash[..2]).join(hash), dest)?;
            }
        }
    }

    job.progress(0, 0, "Java");
    let java = match custom_java {
        Some(p) if !Path::new(p).is_file() => {
            return Err(AppError::Invalid(format!(
                "Java isn't at {p}. Fix the path in this instance's settings."
            )));
        }
        Some(p) => PathBuf::from(p),
        None => java(job, &root, v, concurrency).await?,
    };

    let natives = util::join_rel(&root.join("natives"), &v.id)?;
    let native_jars: Vec<PathBuf> = libs
        .iter()
        .filter(|l| l.natives)
        .map(|l| util::join_rel(&lib_root, &l.path))
        .collect::<AppResult<_>>()?;
    extract_natives(&native_jars, &natives)?;

    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut classpath: Vec<String> =
        libs.iter().map(|l| lib_root.join(&l.path).display().to_string()).collect();
    classpath.push(client_jar.display().to_string());
    let path = |p: &Path| p.display().to_string();
    // The account's variables are added by the caller, right before starting.
    let vars: HashMap<&'static str, String> = [
        ("auth_xuid", String::new()),
        ("clientid", String::new()),
        ("user_type", "msa".into()),
        ("user_properties", "{}".into()),
        ("version_name", v.id.clone()),
        ("version_type", v.kind.clone()),
        ("game_directory", path(game_dir)),
        ("assets_root", path(&assets)),
        ("game_assets", path(&virtual_dir)),
        ("assets_index_name", index_ref.id.clone()),
        ("natives_directory", path(&natives)),
        ("library_directory", path(&lib_root)),
        ("classpath", classpath.join(sep)),
        ("classpath_separator", sep.into()),
        ("launcher_name", "FluxWB".into()),
        ("launcher_version", env!("CARGO_PKG_VERSION").into()),
    ]
    .into();
    Ok((java, vars))
}

static RUNNING: LazyLock<Mutex<HashMap<i64, Child>>> = LazyLock::new(Default::default);
/// The last lines each running game printed, for the crash helper (errors before the log starts).
static OUTPUT: LazyLock<Mutex<HashMap<i64, std::collections::VecDeque<String>>>> =
    LazyLock::new(Default::default);
const OUTPUT_LINES: usize = 3000;
/// Instances the user stopped, so their exit isn't reported as a crash.
static STOPPED: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(Default::default);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GameLine {
    instance_id: i64,
    line: String,
    stderr: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GameState {
    instance_id: i64,
    running: bool,
    exit_code: Option<i32>,
    /// What the crash helper found, when the game didn't close normally.
    crash: Option<crash::Crash>,
}

/// Old versions print the session ("token:<access token>:<uuid>"); it never reaches the UI.
fn redact(line: String, secret: &str) -> String {
    if secret.len() >= 8 && line.contains(secret) { line.replace(secret, "[hidden]") } else { line }
}

fn pipe(app: &AppHandle, instance_id: i64, stream: impl Read + Send + 'static, stderr: bool, secret: String) {
    let app = app.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            let line = redact(line, &secret);
            if let Some(buf) = OUTPUT.lock().unwrap().get_mut(&instance_id) {
                if buf.len() == OUTPUT_LINES {
                    buf.pop_front();
                }
                buf.push_back(line.clone());
            }
            let _ = app.emit("game-log", GameLine { instance_id, line, stderr });
        }
    });
}

/// Downloads what's missing (and the Fabric or Quilt loader) and starts the game with the
/// active account.
#[tauri::command]
pub async fn launch_instance(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    quick_play: Option<QuickPlay>,
) -> AppResult<()> {
    launch(app, instance_id, job_id, false, quick_play).await
}

/// Downloads an instance's game files, loader and Java ahead of time (e.g. right after
/// creating it), without starting the game.
#[tauri::command]
pub async fn prepare_instance(app: AppHandle, instance_id: i64, job_id: String) -> AppResult<()> {
    let (game_dir, meta) = db::with(&app, |c| {
        AppResult::Ok((instances::path_of(c, instance_id)?, instances::meta_of(c, instance_id)?))
    })?;
    let mc = meta
        .mc_version
        .ok_or_else(|| AppError::Invalid("Set this instance's Minecraft version first (Edit)".into()))?;
    let opts = db::with(&app, |c| options::effective(c, instance_id))?;
    let job = Job::start(&app, job_id);
    let id = version_id(&app, &job, &mc, meta.loader, meta.loader_version.as_deref()).await?;
    let v = version(&root(&app), &id).await?;
    prepare(&app, &job, &v, &game_dir, opts.java_path.as_deref()).await?;
    Ok(())
}

/// Development builds only: starts the game in Minecraft's own demo mode with no account,
/// to test launching before Mojang approves the app for real sign-in. Refused in releases.
#[tauri::command]
pub async fn launch_demo(app: AppHandle, instance_id: i64, job_id: String) -> AppResult<()> {
    if !cfg!(debug_assertions) {
        return Err(AppError::Invalid("Demo test launches are only in development builds".into()));
    }
    launch(app, instance_id, job_id, true, None).await
}

/// Where the game goes straight to once it starts.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum QuickPlay {
    /// A world folder in `saves/`.
    World {
        folder: String,
    },
    Server {
        address: String,
    },
}

/// The game arguments for `qp`. 1.20+ has Quick Play; older versions can only join a server.
fn quick_play_args(qp: &QuickPlay, modern: bool) -> AppResult<Vec<String>> {
    Ok(match qp {
        QuickPlay::World { .. } if !modern => {
            return Err(AppError::Invalid("Opening a world directly needs Minecraft 1.20 or newer".into()));
        }
        QuickPlay::World { folder } if util::is_plain_file_name(folder) => {
            vec!["--quickPlaySingleplayer".into(), folder.clone()]
        }
        QuickPlay::World { folder } => {
            return Err(AppError::Invalid(format!("'{folder}' isn't a world folder")));
        }
        QuickPlay::Server { address } => {
            let (host, port) = crate::servers::split_address(address)?;
            if modern {
                vec!["--quickPlayMultiplayer".into(), format!("{host}:{port}")]
            } else {
                vec!["--server".into(), host, "--port".into(), port.to_string()]
            }
        }
    })
}

async fn launch(
    app: AppHandle,
    instance_id: i64,
    job_id: String,
    demo: bool,
    quick_play: Option<QuickPlay>,
) -> AppResult<()> {
    if RUNNING.lock().unwrap().contains_key(&instance_id) {
        return Err(AppError::Invalid("This instance is already running".into()));
    }
    let (game_dir, meta, opts, own_java) = db::with(&app, |c| {
        AppResult::Ok((
            instances::path_of(c, instance_id)?,
            instances::meta_of(c, instance_id)?,
            options::effective(c, instance_id)?,
            instances::options_of(c, instance_id)?.java_path.is_some(),
        ))
    })?;
    let jvm = opts.jvm()?;
    let mc = meta
        .mc_version
        .ok_or_else(|| AppError::Invalid("Set this instance's Minecraft version first (Edit)".into()))?;
    util::ensure_minecraft_closed(&game_dir)?;
    let job = Job::start(&app, job_id);
    let id = version_id(&app, &job, &mc, meta.loader, meta.loader_version.as_deref()).await?;
    let v = version(&root(&app), &id).await?;
    // Files first: they download without an account, and the token is freshest last.
    let (java, mut vars) = prepare(&app, &job, &v, &game_dir, opts.java_path.as_deref()).await?;
    job.check()?;
    let (uuid, name, token) = if demo {
        // No account at all: a placeholder player in the game's demo mode, which can't play online.
        ("00000000000000000000000000000000".to_string(), "Player".to_string(), "demo".to_string())
    } else {
        let (uuid, name) = db::with(&app, accounts::active_profile)?.ok_or_else(|| {
            AppError::Invalid("Game files are ready. Sign in with a Microsoft account to play.".into())
        })?;
        let token = accounts::access_token(&app, &uuid, false).await?;
        (uuid, name, token)
    };
    vars.insert("auth_session", format!("token:{token}:{uuid}"));
    let secret = token.clone();
    vars.insert("auth_access_token", token);
    vars.insert("auth_player_name", name);
    vars.insert("auth_uuid", uuid);
    let mut args = meta::command_line(&v, Platform::current(), &vars, &jvm);
    args.extend(opts.game());
    if let Some(qp) = &quick_play {
        args.extend(quick_play_args(qp, crate::servers::has_quick_play(&v))?);
    }
    if demo {
        args.push("--demo".into());
    }

    // Hook commands get the instance's details; never the account token.
    let mut hook_env = opts.env.clone();
    hook_env.extend([
        ("INST_ID".to_string(), instance_id.to_string()),
        ("INST_NAME".into(), meta.name.clone()),
        ("INST_DIR".into(), game_dir.to_string_lossy().into_owned()),
        ("INST_MC_VERSION".into(), mc.clone()),
        ("INST_JAVA".into(), java.to_string_lossy().into_owned()),
    ]);
    if let Some(command) = opts.pre_launch.clone().filter(|c| !c.trim().is_empty()) {
        job.progress(0, 0, "Pre-launch command");
        let (app2, dir, env) = (app.clone(), game_dir.clone(), hook_env.clone());
        let code = tokio::task::spawn_blocking(move || {
            options::run_hook(&command, &dir, &env, |line, stderr| console(&app2, instance_id, line, stderr))
        })
        .await
        .map_err(|e| AppError::Invalid(e.to_string()))??;
        if code != 0 {
            return Err(AppError::Invalid(format!(
                "The pre-launch command failed (exit code {code}), so the game didn't start. Its output is in the Console tab."
            )));
        }
        job.check()?;
    }

    let mut cmd = Command::new(&java);
    cmd.args(&args)
        .current_dir(&game_dir)
        .envs(&opts.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| AppError::Invalid(format!("Couldn't start Java: {e}")))?;
    OUTPUT.lock().unwrap().insert(instance_id, Default::default());
    if let Some(out) = child.stdout.take() {
        pipe(&app, instance_id, out, false, secret.clone());
    }
    if let Some(err) = child.stderr.take() {
        pipe(&app, instance_id, err, true, secret.clone());
    }
    RUNNING.lock().unwrap().insert(instance_id, child);
    crate::presence::playing(
        instance_id,
        crate::presence::Activity {
            instance: meta.name.clone(),
            mc_version: Some(mc.clone()),
            loader: meta.loader.map(|l| format!("{l:?}").to_lowercase()),
            server: match &quick_play {
                Some(QuickPlay::Server { address }) => crate::presence::shareable_server(address),
                _ => None,
            },
        },
    );
    STOPPED.lock().unwrap().remove(&instance_id);
    let started = Instant::now();
    let started_at = std::time::SystemTime::now();
    // Never log the command line: it carries the access token.
    logs::info(format!("started Minecraft {} for instance {instance_id}", v.id));
    if let Err(e) = db::with(&app, |c| instances::played(c, instance_id, 0)) {
        logs::error(format!("couldn't record the game start: {e}"));
    }
    let _ = app.emit("game-state", GameState { instance_id, running: true, exit_code: None, crash: None });
    let window = app.get_webview_window("main");
    match (&window, opts.on_launch) {
        (Some(w), Some(OnLaunch::Minimize)) => drop(w.minimize()),
        (Some(w), Some(OnLaunch::Hide)) => drop(w.hide()),
        _ => {}
    }

    let app2 = app.clone();
    std::thread::spawn(move || {
        let status = loop {
            std::thread::sleep(Duration::from_millis(500));
            let mut running = RUNNING.lock().unwrap();
            let Some(child) = running.get_mut(&instance_id) else { return };
            if let Ok(Some(status)) = child.try_wait() {
                running.remove(&instance_id);
                break status;
            }
        };
        logs::info(format!("Minecraft for instance {instance_id} exited with {status}"));
        crate::presence::stopped(instance_id);
        if let Err(e) =
            db::with(&app2, |c| instances::played(c, instance_id, started.elapsed().as_secs() as i64))
        {
            logs::error(format!("couldn't record playtime: {e}"));
        }
        if let (Some(w), Some(OnLaunch::Hide)) = (&window, opts.on_launch) {
            let _ = w.show();
            let _ = w.set_focus();
        }
        let crash = if STOPPED.lock().unwrap().remove(&instance_id) {
            None
        } else {
            let ctx = crash::Context {
                max_memory_mb: options::heap_mb(&jvm).unwrap_or(options::DEFAULT_MAX_MB),
                heap_in_args: opts.jvm_args.as_deref().is_some_and(|a| a.contains("-Xmx")),
                system_mb: options::system_memory_mb(),
                instance_java: own_java,
                custom_java: opts.java_path.is_some(),
            };
            // Give the output threads a moment to pass on the last lines.
            std::thread::sleep(Duration::from_millis(300));
            let output = OUTPUT.lock().unwrap().get(&instance_id).map(|b| Vec::from(b.clone()).join("\n"));
            crash::collect(&game_dir, started_at, status.code(), output.as_deref().unwrap_or(""), &ctx)
        };
        OUTPUT.lock().unwrap().remove(&instance_id);
        if let Some(c) = &crash {
            logs::info(format!(
                "instance {instance_id} crashed: {} ({} findings)",
                c.summary,
                c.findings.len()
            ));
        }
        let exit_code = status.code();
        let _ = app2.emit("game-state", GameState { instance_id, running: false, exit_code, crash });
        crate::worlds::backup_after_session(&app2, instance_id, started_at);
        if let Some(command) = opts.post_exit.filter(|c| !c.trim().is_empty()) {
            hook_env.insert("INST_EXIT_CODE".into(), status.code().unwrap_or(-1).to_string());
            let result = options::run_hook(&command, &game_dir, &hook_env, |line, stderr| {
                console(&app2, instance_id, line, stderr)
            });
            match result {
                Ok(0) => {}
                Ok(code) => {
                    console(&app2, instance_id, format!("Post-exit command exited with {code}"), true)
                }
                Err(e) => console(&app2, instance_id, e.to_string(), true),
            }
        }
    });
    Ok(())
}

/// A line in the instance's console that didn't come from the game (hook output, notes).
fn console(app: &AppHandle, instance_id: i64, line: String, stderr: bool) {
    let _ = app.emit("game-log", GameLine { instance_id, line, stderr });
}

#[tauri::command]
pub fn stop_instance(instance_id: i64) -> AppResult<()> {
    if let Some(child) = RUNNING.lock().unwrap().get_mut(&instance_id) {
        STOPPED.lock().unwrap().insert(instance_id);
        child.kill()?;
    }
    Ok(())
}

#[tauri::command]
pub fn running_instances() -> Vec<i64> {
    RUNNING.lock().unwrap().keys().copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_play_arguments_fit_the_game_version() {
        let world = QuickPlay::World { folder: "My World".into() };
        let server = QuickPlay::Server { address: "play.example.net".into() };
        assert_eq!(quick_play_args(&world, true).unwrap(), ["--quickPlaySingleplayer", "My World"]);
        assert!(quick_play_args(&world, false).is_err());
        assert!(quick_play_args(&QuickPlay::World { folder: "../x".into() }, true).is_err());
        assert_eq!(
            quick_play_args(&server, true).unwrap(),
            ["--quickPlayMultiplayer", "play.example.net:25565"]
        );
        assert_eq!(
            quick_play_args(&server, false).unwrap(),
            ["--server", "play.example.net", "--port", "25565"]
        );
    }

    #[test]
    fn the_access_token_never_reaches_the_console() {
        let token = "eyJhbGciOiJIUzI1NiJ9.secret-part";
        let line = format!("[Client thread/INFO]: (Session ID is token:{token}:0123)");
        assert_eq!(redact(line, token), "[Client thread/INFO]: (Session ID is token:[hidden]:0123)");
        // Too short to be a real token (e.g. the demo placeholder): left alone.
        assert_eq!(redact("demo mode".into(), "demo"), "demo mode");
    }

    #[test]
    fn natives_are_flattened_and_meta_inf_skipped() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("fluxwb-natives-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let jar = dir.join("n.jar");
        {
            let mut z = zip::ZipWriter::new(fs::File::create(&jar).unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            for (name, body) in
                [("windows/x64/org/lwjgl/lwjgl.dll", "dll"), ("META-INF/x.dll", "no"), ("readme.txt", "no")]
            {
                z.start_file(name, opts).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        let out = dir.join("natives");
        extract_natives(&[jar], &out).unwrap();
        let names: Vec<String> = fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["lwjgl.dll"]);
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Against Mojang's real metadata (no game files):
    /// `cargo test real_version_metadata -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_version_metadata() {
        let root = std::env::temp_dir().join("fluxwb-live-meta");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for id in ["26.4", "1.8.9"] {
            let v = rt.block_on(version(&root, id)).unwrap();
            let libs = meta::library_files(&v, Platform::current());
            let component =
                v.java_version.as_ref().map_or("jre-legacy", |j| j.component.as_str()).to_string();
            println!(
                "{id}: main={} libs={} natives={} assets={} java={component} modern_args={}",
                v.main_class,
                libs.len(),
                libs.iter().filter(|l| l.natives).count(),
                v.asset_index.as_ref().unwrap().id,
                v.arguments.is_some()
            );
            assert!(!libs.is_empty() && v.downloads.contains_key("client"));
            let all: Value = rt.block_on(http::json(CLIENT.get(RUNTIMES_URL))).unwrap();
            assert!(
                all["windows-x64"][&component][0]["manifest"]["url"].is_string(),
                "no runtime {component}"
            );
            let vars: HashMap<&str, String> = [("auth_player_name", "Steve".to_string())].into();
            let args = meta::command_line(&v, Platform::current(), &vars, &[]);
            assert!(args.contains(&v.main_class));
            let unresolved: Vec<&String> = args.iter().filter(|a| a.contains("${")).collect();
            println!("  placeholders left for prepare() to fill: {unresolved:?}");
        }
    }
}
