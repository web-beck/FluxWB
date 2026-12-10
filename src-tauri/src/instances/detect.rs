//! Finds Minecraft instances on disk and reads version and loader info from each
//! launcher's own files. Every reader is best effort: anything it can't read is left
//! as `None` for the user to fill in. Other launchers' files are only ever read.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Loader {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
    Vanilla,
}

impl Loader {
    fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "fabric" => Some(Self::Fabric),
            "quilt" => Some(Self::Quilt),
            "forge" => Some(Self::Forge),
            "neoforge" => Some(Self::NeoForge),
            "vanilla" => Some(Self::Vanilla),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[allow(clippy::enum_variant_names)] // product names: ATLauncher, GDLauncher
pub enum Launcher {
    Modrinth,
    Prism,
    CurseForge,
    AtLauncher,
    GdLauncher,
    Vanilla,
    #[default]
    Manual,
}

/// What we know about one instance, apart from its folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Meta {
    pub name: String,
    pub launcher: Launcher,
    pub mc_version: Option<String>,
    pub loader: Option<Loader>,
    pub loader_version: Option<String>,
    pub icon: Option<PathBuf>,
}

/// The OS folders launchers install into.
pub struct Bases {
    pub data: PathBuf,
    pub home: PathBuf,
}

/// Turns a folder the user picked (an instance root, its `mods` folder, or a launcher's
/// instance folder) into the game folder that holds `mods/`.
pub fn resolve_game_dir(input: &Path) -> Result<PathBuf, String> {
    let mut dir = canonical(input).map_err(|_| "That folder doesn't exist".to_string())?;
    if !dir.is_dir() {
        return Err("Choose a folder, not a file".into());
    }
    if dir
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("mods"))
    {
        dir.pop();
    }
    if is_prism_instance(&dir) {
        dir = prism_game_dir(&dir);
    } else if gdl_carbon_json(&dir).is_some() {
        dir = dir.join("instance");
    }
    const MARKERS: &[&str] = &[
        "mods",
        "config",
        "options.txt",
        "saves",
        "resourcepacks",
        "minecraftinstance.json",
    ];
    if MARKERS.iter().any(|m| dir.join(m).exists()) {
        Ok(dir)
    } else {
        Err("This doesn't look like a Minecraft instance: no mods, config, saves or options.txt inside".into())
    }
}

/// Like `fs::canonicalize`, minus the `\\?\` prefix Windows adds, so paths look normal
/// and the same folder always gives the same string.
pub fn canonical(p: &Path) -> io::Result<PathBuf> {
    let c = fs::canonicalize(p)?;
    #[cfg(windows)]
    if let Some(s) = c.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
        && !s.starts_with("UNC\\")
    {
        return Ok(PathBuf::from(s));
    }
    Ok(c)
}

pub fn detect(dir: &Path, bases: &Bases) -> Meta {
    let folder = name_of(dir);
    let parent = dir.parent();
    if let Some(inst) = parent.filter(|p| is_prism_instance(p)) {
        return prism(inst);
    }
    if let Some(meta) = parent.filter(|_| folder == "instance").and_then(gdl_carbon) {
        return meta;
    }
    if let Some(v) = read_json(&dir.join("minecraftinstance.json")) {
        return curseforge(&v, folder);
    }
    if let Some(meta) = atlauncher(dir)
        .or_else(|| gdl_legacy(dir))
        .or_else(|| modrinth(dir, bases))
    {
        return meta;
    }
    if folder == ".minecraft" {
        return Meta {
            name: "Minecraft (default folder)".into(),
            launcher: Launcher::Vanilla,
            ..Default::default()
        };
    }
    Meta {
        name: folder,
        ..Default::default()
    }
}

/// Game folders in every known launcher location.
pub fn scan(b: &Bases) -> Vec<PathBuf> {
    let mut out = Vec::new();

    for root in [
        b.data.join("ModrinthApp"),
        b.data.join("com.modrinth.theseus"),
    ] {
        let base = modrinth_custom_dir(&root).unwrap_or(root);
        out.extend(subdirs(&base.join("profiles")));
    }

    let prism_roots = [
        b.data.join("PrismLauncher"),
        b.home
            .join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher"),
    ];
    for root in prism_roots {
        out.extend(
            subdirs(&prism_instances_dir(&root))
                .filter(|d| is_prism_instance(d))
                .map(|d| prism_game_dir(&d)),
        );
    }

    out.extend(subdirs(&b.home.join("curseforge/minecraft/Instances")));

    for dir in [
        b.data.join("ATLauncher/instances"),
        b.home
            .join(".var/app/com.atlauncher.ATLauncher/data/instances"),
    ] {
        out.extend(subdirs(&dir));
    }

    let gdl = b.data.join("gdlauncher_carbon");
    let gdl_data = fs::read_to_string(gdl.join("runtime_path_override"))
        .ok()
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| gdl.join("data"));
    out.extend(subdirs(&gdl_data.join("instances")).map(|d| d.join("instance")));
    out.extend(subdirs(&b.data.join("gdlauncher_next/instances")));

    out.extend([b.data.join(".minecraft"), b.home.join(".minecraft")]);

    let mut out: Vec<PathBuf> = out
        .iter()
        .filter(|p| p.is_dir())
        .filter_map(|p| canonical(p).ok())
        .collect();
    out.sort();
    out.dedup();
    out
}

// ---- Modrinth App -------------------------------------------------------------------

fn modrinth(dir: &Path, bases: &Bases) -> Option<Meta> {
    let profiles = dir.parent().filter(|p| name_of(p) == "profiles")?;
    let key = name_of(dir);
    let mut meta = Meta {
        name: key.clone(),
        launcher: Launcher::Modrinth,
        ..Default::default()
    };
    // The database stays in the default folder even when profiles were moved elsewhere.
    let dbs = [
        profiles.parent().map(|p| p.join("app.db")),
        Some(bases.data.join("ModrinthApp/app.db")),
        Some(bases.data.join("com.modrinth.theseus/app.db")),
    ];
    if let Some((name, mc, loader, loader_version, icon)) =
        dbs.iter().flatten().find_map(|db| modrinth_row(db, &key))
    {
        meta.name = name;
        meta.mc_version = mc;
        meta.loader = loader.as_deref().and_then(Loader::parse);
        meta.loader_version = loader_version;
        meta.icon = icon.map(PathBuf::from);
    }
    Some(meta)
}

type ModrinthRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn modrinth_row(db: &Path, key: &str) -> Option<ModrinthRow> {
    let conn = open_readonly(db)?;
    // Current schema first, then the older single-table one.
    const QUERIES: [&str; 2] = [
        "SELECT i.name, c.game_version, c.loader, c.loader_version, i.icon_path FROM instances i
         LEFT JOIN instance_content_sets c ON c.id = i.applied_content_set_id WHERE i.path = ?1",
        "SELECT name, game_version, mod_loader, mod_loader_version, icon_path FROM profiles WHERE path = ?1",
    ];
    QUERIES.iter().find_map(|q| {
        conn.query_row(q, [key], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .ok()
    })
}

fn modrinth_custom_dir(root: &Path) -> Option<PathBuf> {
    let conn = open_readonly(&root.join("app.db"))?;
    let dir: Option<String> = conn
        .query_row("SELECT custom_dir FROM settings", [], |r| r.get(0))
        .ok()?;
    dir.map(PathBuf::from).filter(|p| p.is_dir())
}

fn open_readonly(db: &Path) -> Option<Connection> {
    if !db.is_file() {
        return None;
    }
    Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()
}

// ---- Prism Launcher / MultiMC -------------------------------------------------------

fn is_prism_instance(dir: &Path) -> bool {
    dir.join("mmc-pack.json").is_file() || dir.join("instance.cfg").is_file()
}

fn prism_game_dir(inst: &Path) -> PathBuf {
    [".minecraft", "minecraft"]
        .iter()
        .map(|n| inst.join(n))
        .find(|p| p.is_dir())
        .unwrap_or_else(|| inst.join(".minecraft"))
}

fn prism_instances_dir(root: &Path) -> PathBuf {
    let cfg = fs::read_to_string(root.join("prismlauncher.cfg")).unwrap_or_default();
    match ini_value(&cfg, "InstanceDir") {
        Some(dir) => root.join(dir), // `join` keeps an absolute path as is
        None => root.join("instances"),
    }
}

fn prism(inst: &Path) -> Meta {
    let cfg = fs::read_to_string(inst.join("instance.cfg")).unwrap_or_default();
    let mut meta = Meta {
        name: ini_value(&cfg, "name").unwrap_or_else(|| name_of(inst)),
        launcher: Launcher::Prism,
        ..Default::default()
    };
    if let Some(pack) = read_json(&inst.join("mmc-pack.json")) {
        for c in pack["components"].as_array().into_iter().flatten() {
            let version = str_of(&c["version"]);
            let loader = match c["uid"].as_str().unwrap_or_default() {
                "net.minecraft" => {
                    meta.mc_version = version;
                    continue;
                }
                "net.fabricmc.fabric-loader" => Loader::Fabric,
                "org.quiltmc.quilt-loader" => Loader::Quilt,
                "net.minecraftforge" => Loader::Forge,
                "net.neoforged" => Loader::NeoForge,
                _ => continue,
            };
            meta.loader = Some(loader);
            meta.loader_version = version;
        }
        if meta.loader.is_none() && meta.mc_version.is_some() {
            meta.loader = Some(Loader::Vanilla);
        }
    }
    meta.icon = ini_value(&cfg, "iconKey")
        .filter(|k| is_plain_file_name(k))
        .and_then(|key| {
            let icons = inst.parent()?.parent()?.join("icons");
            ["png", "jpg", "gif", "webp"]
                .iter()
                .map(|ext| icons.join(format!("{key}.{ext}")))
                .find(|p| p.is_file())
        });
    meta
}

/// Icon names come from other apps' files, which a downloaded modpack can control:
/// allow only a bare name, never `..`, separators, drive prefixes or network paths.
fn is_plain_file_name(s: &str) -> bool {
    !s.contains(['/', '\\', ':']) && Path::new(s).file_name().is_some_and(|n| n == s)
}

/// A path on a local disk. Touching a `\\server\share` path makes Windows try to sign in
/// to that server, which can leak the user's credentials hash.
pub fn is_local_path(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        matches!(p.components().next(), Some(Component::Prefix(pre))
            if matches!(pre.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    }
    #[cfg(not(windows))]
    {
        p.is_absolute()
    }
}

fn ini_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

// ---- CurseForge, ATLauncher, GDLauncher ---------------------------------------------

fn curseforge(v: &Value, folder: String) -> Meta {
    let mc_version = str_of(&v["gameVersion"]);
    // e.g. "fabric-0.15.7-1.20.4", "forge-47.2.0", "neoforge-21.0.1"
    let mut parts = v["baseModLoader"]["name"]
        .as_str()
        .unwrap_or_default()
        .split('-');
    let loader = parts
        .next()
        .and_then(Loader::parse)
        .or(mc_version.as_ref().map(|_| Loader::Vanilla));
    Meta {
        name: str_of(&v["name"]).unwrap_or(folder),
        launcher: Launcher::CurseForge,
        loader_version: parts
            .next()
            .filter(|_| loader != Some(Loader::Vanilla))
            .map(String::from),
        mc_version,
        loader,
        icon: None,
    }
}

fn atlauncher(dir: &Path) -> Option<Meta> {
    let v = read_json(&dir.join("instance.json")).filter(|v| v.get("launcher").is_some())?;
    let l = &v["launcher"];
    let mc_version = str_of(&v["id"]);
    Some(Meta {
        name: str_of(&l["name"]).unwrap_or_else(|| name_of(dir)),
        launcher: Launcher::AtLauncher,
        loader: l["loaderVersion"]["type"]
            .as_str()
            .and_then(Loader::parse)
            .or(mc_version.as_ref().map(|_| Loader::Vanilla)),
        loader_version: str_of(&l["loaderVersion"]["version"]),
        mc_version,
        icon: None,
    })
}

fn gdl_carbon_json(inst: &Path) -> Option<Value> {
    read_json(&inst.join("instance.json")).filter(|v| v.get("game_configuration").is_some())
}

/// GDLauncher (current): `<instances>/<name>/instance.json`, game files in `instance/`.
fn gdl_carbon(inst: &Path) -> Option<Meta> {
    let v = gdl_carbon_json(inst)?;
    let version = &v["game_configuration"]["version"];
    let modloader = &version["modloaders"][0];
    let mc_version = str_of(&version["release"]);
    Some(Meta {
        name: str_of(&v["name"]).unwrap_or_else(|| name_of(inst)),
        launcher: Launcher::GdLauncher,
        loader: modloader["type"]
            .as_str()
            .and_then(Loader::parse)
            .or(mc_version.as_ref().map(|_| Loader::Vanilla)),
        loader_version: str_of(&modloader["version"]),
        mc_version,
        // Only a bare file name next to instance.json; never follow paths out of the folder.
        icon: v["icon"]
            .as_str()
            .filter(|f| is_plain_file_name(f))
            .map(|f| inst.join(f))
            .filter(|p| p.is_file()),
    })
}

/// GDLauncher (legacy "next"): `config.json` with a `loader` block.
fn gdl_legacy(dir: &Path) -> Option<Meta> {
    let v = read_json(&dir.join("config.json"))?;
    let l = v.get("loader")?;
    Some(Meta {
        name: name_of(dir),
        launcher: Launcher::GdLauncher,
        mc_version: str_of(&l["mcVersion"]),
        loader: l["loaderType"].as_str().and_then(Loader::parse),
        loader_version: str_of(&l["loaderVersion"]),
        icon: None,
    })
}

// ---- helpers ------------------------------------------------------------------------

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn str_of(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn subdirs(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("fluxwb-detect-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        canonical(&p).unwrap()
    }

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn bases(root: &Path) -> Bases {
        Bases {
            data: root.join("data"),
            home: root.join("home"),
        }
    }

    #[test]
    fn prism_reads_pack_and_cfg_and_icon() {
        let root = temp("prism");
        let inst = root.join("data/PrismLauncher/instances/Pack");
        write(
            inst.join("instance.cfg"),
            "[General]\nname=My Pack\niconKey=cool\n",
        );
        write(
            inst.join("mmc-pack.json"),
            r#"{"components":[{"uid":"net.minecraft","version":"26.4"},{"uid":"net.fabricmc.fabric-loader","version":"0.20.1"}]}"#,
        );
        write(inst.join(".minecraft/mods/.keep"), "");
        write(root.join("data/PrismLauncher/icons/cool.png"), "png");

        let b = bases(&root);
        let dirs = scan(&b);
        assert_eq!(dirs, vec![inst.join(".minecraft")]);
        let m = detect(&dirs[0], &b);
        assert_eq!(m.name, "My Pack");
        assert_eq!(m.launcher, Launcher::Prism);
        assert_eq!(m.mc_version.as_deref(), Some("26.4"));
        assert_eq!(m.loader, Some(Loader::Fabric));
        assert_eq!(m.loader_version.as_deref(), Some("0.20.1"));
        assert!(m.icon.unwrap().ends_with("cool.png"));
        // Picking the instance folder itself resolves to its game folder.
        assert_eq!(resolve_game_dir(&inst).unwrap(), inst.join(".minecraft"));
    }

    #[test]
    fn prism_without_loader_is_vanilla_and_honours_instance_dir() {
        let root = temp("prism-cfg");
        write(
            root.join("data/PrismLauncher/prismlauncher.cfg"),
            "InstanceDir=elsewhere\n",
        );
        let inst = root.join("data/PrismLauncher/elsewhere/Plain");
        write(
            inst.join("mmc-pack.json"),
            r#"{"components":[{"uid":"net.minecraft","version":"1.20.1"}]}"#,
        );
        write(inst.join("minecraft/options.txt"), "");
        let b = bases(&root);
        let dirs = scan(&b);
        assert_eq!(dirs, vec![inst.join("minecraft")]);
        assert_eq!(detect(&dirs[0], &b).loader, Some(Loader::Vanilla));
    }

    #[test]
    fn modrinth_reads_current_schema() {
        let root = temp("modrinth");
        let app = root.join("data/ModrinthApp");
        write(app.join("profiles/Fabric 26.4/mods/.keep"), "");
        let conn = Connection::open(app.join("app.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (custom_dir TEXT);
             INSERT INTO settings VALUES (NULL);
             CREATE TABLE instances (id TEXT, path TEXT, name TEXT, icon_path TEXT, applied_content_set_id TEXT);
             CREATE TABLE instance_content_sets (id TEXT, game_version TEXT, loader TEXT, loader_version TEXT);
             INSERT INTO instances VALUES ('i1', 'Fabric 26.4', 'Fabric 26.4', NULL, 'c1');
             INSERT INTO instance_content_sets VALUES ('c1', '26.4', 'fabric', '0.20.1');",
        )
        .unwrap();
        drop(conn);

        let b = bases(&root);
        let dirs = scan(&b);
        assert_eq!(dirs, vec![app.join("profiles/Fabric 26.4")]);
        let m = detect(&dirs[0], &b);
        assert_eq!(m.launcher, Launcher::Modrinth);
        assert_eq!(
            (m.mc_version.as_deref(), m.loader),
            (Some("26.4"), Some(Loader::Fabric))
        );
    }

    #[test]
    fn modrinth_reads_legacy_schema() {
        let root = temp("modrinth-old");
        let app = root.join("data/ModrinthApp");
        write(app.join("profiles/Old/mods/.keep"), "");
        let conn = Connection::open(app.join("app.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE profiles (path TEXT, name TEXT, icon_path TEXT, game_version TEXT, mod_loader TEXT, mod_loader_version TEXT);
             INSERT INTO profiles VALUES ('Old', 'Old Pack', NULL, '1.21.1', 'neoforge', '21.1.1');",
        )
        .unwrap();
        drop(conn);
        let m = detect(&app.join("profiles/Old"), &bases(&root));
        assert_eq!(
            (m.name.as_str(), m.loader),
            ("Old Pack", Some(Loader::NeoForge))
        );
    }

    #[test]
    fn curseforge_parses_mod_loader_name() {
        let v: Value = serde_json::from_str(
            r#"{"name":"CF Pack","gameVersion":"1.20.4","baseModLoader":{"name":"fabric-0.15.7-1.20.4"}}"#,
        )
        .unwrap();
        let m = curseforge(&v, "x".into());
        assert_eq!(
            (m.loader, m.loader_version.as_deref()),
            (Some(Loader::Fabric), Some("0.15.7"))
        );
        let v: Value = serde_json::from_str(
            r#"{"gameVersion":"1.20.1","baseModLoader":{"name":"forge-47.2.0"}}"#,
        )
        .unwrap();
        assert_eq!(
            curseforge(&v, "x".into()).loader_version.as_deref(),
            Some("47.2.0")
        );
        let v: Value =
            serde_json::from_str(r#"{"gameVersion":"26.4","baseModLoader":null}"#).unwrap();
        assert_eq!(curseforge(&v, "x".into()).loader, Some(Loader::Vanilla));
    }

    #[test]
    fn gdlauncher_carbon_matches_real_layout() {
        let root = temp("gdl");
        let inst = root.join("data/gdlauncher_carbon/data/instances/Fabric 26.3");
        // Trimmed from a real GDLauncher instance.json.
        write(
            inst.join("instance.json"),
            r#"{"_version":"1","name":"Fabric 26.3","icon":"icon.png","game_configuration":{"version":{"release":"26.3","modloaders":[{"type":"Fabric","version":"0.20.1"}]}}}"#,
        );
        write(inst.join("icon.png"), "png");
        write(inst.join("instance/mods/.keep"), "");

        let b = bases(&root);
        let dirs = scan(&b);
        assert_eq!(dirs, vec![inst.join("instance")]);
        let m = detect(&dirs[0], &b);
        assert_eq!(m.launcher, Launcher::GdLauncher);
        assert_eq!(
            (m.mc_version.as_deref(), m.loader),
            (Some("26.3"), Some(Loader::Fabric))
        );
        assert_eq!(m.icon, Some(inst.join("icon.png")));
        assert_eq!(resolve_game_dir(&inst).unwrap(), inst.join("instance"));
    }

    #[test]
    fn gdlauncher_icon_cannot_escape_instance() {
        let root = temp("gdl-escape");
        let inst = root.join("inst");
        write(
            inst.join("instance.json"),
            r#"{"icon":"../secret.png","game_configuration":{"version":{"release":"26.3","modloaders":[]}}}"#,
        );
        write(root.join("secret.png"), "png");
        assert_eq!(gdl_carbon(&inst).unwrap().icon, None);
    }

    #[test]
    fn resolve_accepts_mods_folder_and_rejects_random_dirs() {
        let root = temp("resolve");
        write(root.join("inst/mods/a.jar"), "");
        assert_eq!(
            resolve_game_dir(&root.join("inst/mods")).unwrap(),
            root.join("inst")
        );
        fs::create_dir_all(root.join("empty")).unwrap();
        assert!(resolve_game_dir(&root.join("empty")).is_err());
        assert!(resolve_game_dir(&root.join("nope")).is_err());
    }

    #[test]
    fn icon_names_and_paths_are_contained() {
        assert!(is_plain_file_name("cool") && is_plain_file_name("icon.png"));
        for bad in [
            "",
            ".",
            "..",
            "../x",
            "a/b",
            r"a\b",
            r"\\srv\share\x",
            "C:x",
            "C:/x",
            "/etc/x",
        ] {
            assert!(!is_plain_file_name(bad), "{bad}");
        }
        #[cfg(windows)]
        {
            assert!(is_local_path(Path::new(r"C:\Users\x\icon.png")));
            assert!(!is_local_path(Path::new(r"\\evil\share\icon.png")));
            assert!(!is_local_path(Path::new(r"\\?\UNC\evil\share\icon.png")));
            assert!(!is_local_path(Path::new("relative.png")));
        }
    }

    #[test]
    fn prism_icon_key_cannot_escape_icons_folder() {
        let root = temp("prism-escape");
        let inst = root.join("PrismLauncher/instances/Evil");
        write(inst.join("instance.cfg"), "iconKey=../../secret\n");
        write(root.join("secret.png"), "png");
        assert_eq!(prism(&inst).icon, None);
    }

    /// Manual check against the launchers on this machine:
    /// `cargo test scan_this_machine -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn scan_this_machine() {
        let home = PathBuf::from(
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap(),
        );
        let data = if cfg!(windows) {
            PathBuf::from(std::env::var_os("APPDATA").unwrap())
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .map_or_else(|| home.join(".local/share"), PathBuf::from)
        };
        let b = Bases { data, home };
        for dir in scan(&b) {
            println!("{}\n  {:?}", dir.display(), detect(&dir, &b));
        }
    }

    #[test]
    fn unknown_folder_is_manual() {
        let root = temp("manual");
        let m = detect(&root, &bases(&root));
        assert_eq!(m.launcher, Launcher::Manual);
        assert!(m.mc_version.is_none());
    }
}
