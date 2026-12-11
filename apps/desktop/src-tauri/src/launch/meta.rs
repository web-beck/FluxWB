//! Mojang's version metadata: the version JSON (merged with its parent through
//! `inheritsFrom`, as loaders use), OS rules, library paths and launch arguments.
//! No I/O here, so all of it is unit-tested.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use crate::error::{AppError, AppResult};

pub const MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
pub const RESOURCES_URL: &str = "https://resources.download.minecraft.net";

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub versions: Vec<ManifestEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestEntry {
    pub id: String,
    pub url: String,
    pub sha1: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Download {
    pub url: String,
    pub sha1: String,
    pub size: u64,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssetIndexRef {
    pub id: String,
    pub url: String,
    pub sha1: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LibraryDownloads {
    pub artifact: Option<Download>,
    #[serde(default)]
    pub classifiers: HashMap<String, Download>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Library {
    pub name: String,
    #[serde(default)]
    pub downloads: LibraryDownloads,
    /// Maven repository base, for loader libraries that list no `downloads`.
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Old-style natives: OS name → classifier (with `${arch}` to fill in).
    #[serde(default)]
    pub natives: HashMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Rule {
    pub action: String,
    #[serde(default)]
    pub os: Option<OsRule>,
    #[serde(default)]
    pub features: Option<HashMap<String, bool>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaVersion {
    pub component: String,
}

/// A version JSON after `inheritsFrom` is resolved.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub id: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    pub main_class: String,
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub arguments: Option<Arguments>,
    pub asset_index: Option<AssetIndexRef>,
    #[serde(default)]
    pub downloads: HashMap<String, Download>,
    #[serde(default)]
    pub java_version: Option<JavaVersion>,
    #[serde(default)]
    pub libraries: Vec<Library>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<Value>,
    #[serde(default)]
    pub jvm: Vec<Value>,
}

/// The child's fields win; libraries and arguments are concatenated (parent first), and a
/// child library replaces the parent's copy of the same `group:artifact`.
pub fn merge(child: Value, parent: Value) -> AppResult<Value> {
    let (Value::Object(mut c), Value::Object(mut p)) = (child, parent) else {
        return Err(AppError::Invalid("Version file isn't a JSON object".into()));
    };
    let key = |l: &Value| {
        let name = l["name"].as_str().unwrap_or("");
        let parts: Vec<&str> = name.split(':').collect();
        let classifier = parts.get(3).copied().unwrap_or("");
        format!("{}:{}:{classifier}", parts.first().unwrap_or(&""), parts.get(1).unwrap_or(&""))
    };
    let child_libs = c.remove("libraries").and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let mut libs: Vec<Value> = p
        .remove("libraries")
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|pl| !child_libs.iter().any(|cl| key(cl) == key(pl)))
        .collect();
    libs.extend(child_libs);
    let mut args = p.remove("arguments").unwrap_or(Value::Null);
    if let Some(ca) = c.remove("arguments") {
        for side in ["game", "jvm"] {
            let mut list = args[side].as_array().cloned().unwrap_or_default();
            list.extend(ca[side].as_array().cloned().unwrap_or_default());
            if args.is_null() {
                args = Value::Object(Default::default());
            }
            args[side] = Value::Array(list);
        }
    }
    p.extend(c);
    p.insert("libraries".into(), Value::Array(libs));
    if !args.is_null() {
        p.insert("arguments".into(), args);
    }
    p.remove("inheritsFrom");
    Ok(Value::Object(p))
}

/// The platform as Mojang's rules name it.
#[derive(Debug, Clone, Copy)]
pub struct Platform {
    pub os: &'static str,
    pub arch: &'static str,
}

impl Platform {
    pub fn current() -> Self {
        let os = match std::env::consts::OS {
            "windows" => "windows",
            "macos" => "osx",
            _ => "linux",
        };
        let arch = match std::env::consts::ARCH {
            "x86" => "x86",
            "aarch64" => "arm64",
            _ => "x86_64",
        };
        Self { os, arch }
    }
}

/// Mojang's rule list: no rules means allowed; otherwise the last matching rule decides,
/// starting from disallowed. Features (demo user, custom resolution…) are all off.
pub fn allowed(rules: &[Rule], p: Platform) -> bool {
    if rules.is_empty() {
        return true;
    }
    let mut ok = false;
    for r in rules {
        let os_matches = r.os.as_ref().is_none_or(|os| {
            os.name.as_deref().is_none_or(|n| n == p.os)
                && os.arch.as_deref().is_none_or(|a| a == p.arch || (a == "x86" && p.arch == "x86"))
        });
        let features_match = r.features.as_ref().is_none_or(|f| f.values().all(|v| !v));
        if os_matches && features_match {
            ok = r.action == "allow";
        }
    }
    ok
}

/// `group:artifact:version[:classifier][@ext]` → `group/path/artifact/version/artifact-version[-classifier].ext`.
pub fn maven_path(name: &str) -> Option<String> {
    let (coords, ext) = name.split_once('@').unwrap_or((name, "jar"));
    let parts: Vec<&str> = coords.split(':').collect();
    let (group, artifact, version) = (parts.first()?, parts.get(1)?, parts.get(2)?);
    let classifier = parts.get(3).map(|c| format!("-{c}")).unwrap_or_default();
    Some(format!("{}/{artifact}/{version}/{artifact}-{version}{classifier}.{ext}", group.replace('.', "/")))
}

/// A file to have under `libraries/`, and whether it holds natives to extract.
#[derive(Debug, Clone, PartialEq)]
pub struct LibFile {
    pub path: String,
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    pub natives: bool,
}

/// Every library file this platform needs, in classpath order.
pub fn library_files(v: &Version, p: Platform) -> Vec<LibFile> {
    let mut out = Vec::new();
    for lib in v.libraries.iter().filter(|l| allowed(&l.rules, p)) {
        // Modern natives are ordinary libraries with a natives classifier in the name.
        let named_natives = lib.name.split(':').nth(3).is_some_and(|c| c.starts_with("natives"));
        if let Some(a) = &lib.downloads.artifact {
            let path = a.path.clone().or_else(|| maven_path(&lib.name)).unwrap_or_default();
            out.push(LibFile {
                path,
                url: a.url.clone(),
                sha1: Some(a.sha1.clone()),
                size: Some(a.size),
                natives: named_natives,
            });
        } else if lib.downloads.classifiers.is_empty()
            && let (Some(base), Some(path)) = (&lib.url, maven_path(&lib.name))
        {
            out.push(LibFile {
                url: format!("{}/{path}", base.trim_end_matches('/')),
                path,
                sha1: None,
                size: None,
                natives: named_natives,
            });
        }
        // Old-style natives, listed per OS as a classifier.
        if let Some(classifier) = lib.natives.get(p.os) {
            let bits = if p.arch == "x86" { "32" } else { "64" };
            let classifier = classifier.replace("${arch}", bits);
            if let Some(d) = lib.downloads.classifiers.get(&classifier) {
                out.push(LibFile {
                    path: d.path.clone().unwrap_or_else(|| {
                        maven_path(&format!("{}:{classifier}", lib.name)).unwrap_or_default()
                    }),
                    url: d.url.clone(),
                    sha1: Some(d.sha1.clone()),
                    size: Some(d.size),
                    natives: true,
                });
            }
        }
    }
    out
}

/// Fills `${placeholders}`; unknown ones are left as they are.
pub fn substitute(arg: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        match rest[start..].find('}') {
            Some(end) => {
                let name = &rest[start + 2..start + end];
                match vars.get(name) {
                    Some(v) => out.push_str(v),
                    None => out.push_str(&rest[start..=start + end]),
                }
                rest = &rest[start + end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Modern `arguments` entries: plain strings, or `{rules, value}` with one or many values.
fn expand(list: &[Value], p: Platform, vars: &HashMap<&str, String>) -> Vec<String> {
    let mut out = Vec::new();
    for item in list {
        match item {
            Value::String(s) => out.push(substitute(s, vars)),
            Value::Object(o) => {
                let rules: Vec<Rule> =
                    o.get("rules").and_then(|r| serde_json::from_value(r.clone()).ok()).unwrap_or_default();
                if !allowed(&rules, p) {
                    continue;
                }
                match o.get("value") {
                    Some(Value::String(s)) => out.push(substitute(s, vars)),
                    Some(Value::Array(a)) => {
                        out.extend(a.iter().filter_map(Value::as_str).map(|s| substitute(s, vars)))
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    out
}

/// JVM arguments, then the main class, then game arguments. Old versions only have
/// `minecraftArguments`, so the classpath and natives flags are added by hand.
pub fn command_line(
    v: &Version,
    p: Platform,
    vars: &HashMap<&str, String>,
    extra_jvm: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = extra_jvm.to_vec();
    match &v.arguments {
        Some(a) if !a.jvm.is_empty() => out.extend(expand(&a.jvm, p, vars)),
        _ => {
            out.push(substitute("-Djava.library.path=${natives_directory}", vars));
            out.push("-cp".into());
            out.push(substitute("${classpath}", vars));
        }
    }
    out.push(v.main_class.clone());
    match (&v.arguments, &v.minecraft_arguments) {
        (Some(a), _) if !a.game.is_empty() => out.extend(expand(&a.game, p, vars)),
        (_, Some(legacy)) => out.extend(legacy.split_whitespace().map(|s| substitute(s, vars))),
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const WIN: Platform = Platform { os: "windows", arch: "x86_64" };
    const LINUX: Platform = Platform { os: "linux", arch: "x86_64" };

    fn rules(v: Value) -> Vec<Rule> {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn os_rules() {
        let only_windows = rules(json!([{"action": "allow", "os": {"name": "windows"}}]));
        assert!(allowed(&only_windows, WIN) && !allowed(&only_windows, LINUX));
        let not_osx = rules(json!([{"action": "allow"}, {"action": "disallow", "os": {"name": "osx"}}]));
        assert!(allowed(&not_osx, LINUX));
        assert!(!allowed(&not_osx, Platform { os: "osx", arch: "arm64" }));
        let demo = rules(json!([{"action": "allow", "features": {"is_demo_user": true}}]));
        assert!(!allowed(&demo, WIN));
        assert!(allowed(&[], LINUX));
    }

    #[test]
    fn maven_paths() {
        assert_eq!(maven_path("org.lwjgl:lwjgl:3.3.3").unwrap(), "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar");
        assert_eq!(
            maven_path("org.lwjgl:lwjgl:3.3.3:natives-windows").unwrap(),
            "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar"
        );
        assert_eq!(maven_path("a.b:c:1@zip").unwrap(), "a/b/c/1/c-1.zip");
        assert!(maven_path("broken").is_none());
    }

    #[test]
    fn libraries_follow_rules_and_natives() {
        let v: Version = serde_json::from_value(json!({
            "id": "1.0", "mainClass": "M",
            "libraries": [
                {"name": "a:core:1", "downloads": {"artifact": {"path": "a/core/1/core-1.jar", "url": "https://x/core", "sha1": "s1", "size": 1}}},
                {"name": "org.lwjgl:lwjgl:3:natives-windows", "rules": [{"action": "allow", "os": {"name": "windows"}}],
                 "downloads": {"artifact": {"path": "n/w.jar", "url": "https://x/w", "sha1": "s2", "size": 2}}},
                {"name": "old:lwjgl-platform:2", "natives": {"linux": "natives-linux", "windows": "natives-windows-${arch}"},
                 "downloads": {"classifiers": {"natives-windows-64": {"path": "o/w64.jar", "url": "https://x/o", "sha1": "s3", "size": 3}}}},
                {"name": "net.fabricmc:fabric-loader:0.16.0", "url": "https://maven.fabricmc.net/"}
            ]
        }))
        .unwrap();
        let win: Vec<(String, bool)> =
            library_files(&v, WIN).into_iter().map(|l| (l.path, l.natives)).collect();
        assert_eq!(
            win,
            [
                ("a/core/1/core-1.jar".into(), false),
                ("n/w.jar".into(), true),
                ("o/w64.jar".into(), true),
                ("net/fabricmc/fabric-loader/0.16.0/fabric-loader-0.16.0.jar".into(), false),
            ]
        );
        let fabric = &library_files(&v, WIN)[3];
        assert_eq!(
            fabric.url,
            "https://maven.fabricmc.net/net/fabricmc/fabric-loader/0.16.0/fabric-loader-0.16.0.jar"
        );
        assert_eq!(library_files(&v, LINUX).len(), 2, "no linux natives download listed, no windows natives");
    }

    #[test]
    fn inherits_from_merges_child_over_parent() {
        let parent = json!({
            "id": "26.4", "mainClass": "net.minecraft.client.main.Main", "type": "release",
            "arguments": {"game": ["--username", "${auth_player_name}"], "jvm": ["-cp", "${classpath}"]},
            "libraries": [{"name": "org.ow2.asm:asm:9.6"}, {"name": "x:y:1"}],
            "assetIndex": {"id": "30", "url": "https://x/30.json", "sha1": "a", "size": 1}
        });
        let child = json!({
            "id": "fabric-loader-0.16.0-26.4", "inheritsFrom": "26.4", "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
            "arguments": {"game": [], "jvm": ["-DFabricMcEmu= net.minecraft.client.main.Main "]},
            "libraries": [{"name": "org.ow2.asm:asm:9.7", "url": "https://maven.fabricmc.net/"}]
        });
        let v: Version = serde_json::from_value(merge(child, parent).unwrap()).unwrap();
        assert_eq!(v.id, "fabric-loader-0.16.0-26.4");
        assert_eq!(v.main_class, "net.fabricmc.loader.impl.launch.knot.KnotClient");
        assert_eq!(v.asset_index.unwrap().id, "30");
        let names: Vec<&str> = v.libraries.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["x:y:1", "org.ow2.asm:asm:9.7"]);
        assert_eq!(v.arguments.unwrap().jvm.len(), 3);
    }

    #[test]
    fn command_lines_modern_and_legacy() {
        let vars: HashMap<&str, String> = [
            ("auth_player_name", "Steve".to_string()),
            ("classpath", "a.jar;b.jar".into()),
            ("natives_directory", "N".into()),
        ]
        .into();
        let modern: Version = serde_json::from_value(json!({
            "id": "26.4", "mainClass": "Main",
            "arguments": {
                "game": ["--username", "${auth_player_name}", {"rules": [{"action": "allow", "features": {"is_demo_user": true}}], "value": "--demo"}],
                "jvm": [{"rules": [{"action": "allow", "os": {"name": "windows"}}], "value": ["-XX:HeapDumpPath=x"]}, "-cp", "${classpath}"]
            }
        }))
        .unwrap();
        assert_eq!(
            command_line(&modern, WIN, &vars, &["-Xmx2G".into()]),
            ["-Xmx2G", "-XX:HeapDumpPath=x", "-cp", "a.jar;b.jar", "Main", "--username", "Steve"]
        );
        assert_eq!(command_line(&modern, LINUX, &vars, &[])[0], "-cp");
        let legacy: Version = serde_json::from_value(json!({
            "id": "1.8.9", "mainClass": "Main", "minecraftArguments": "--username ${auth_player_name} --x ${unknown}"
        }))
        .unwrap();
        assert_eq!(
            command_line(&legacy, WIN, &vars, &[]),
            [
                "-Djava.library.path=N",
                "-cp",
                "a.jar;b.jar",
                "Main",
                "--username",
                "Steve",
                "--x",
                "${unknown}"
            ]
        );
    }
}
