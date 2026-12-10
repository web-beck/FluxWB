//! Reads mod metadata from inside a jar: Fabric, Quilt, NeoForge, Forge (`mods.toml`)
//! and legacy `mcmod.info`. Jars come from anywhere, so every read is size-capped and
//! a broken file just yields less information.

use std::io::{Cursor, Read};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zip::ZipArchive;

use crate::instances::Loader;
use crate::util::image_data_url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Client,
    Server,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DepKind {
    Required,
    Optional,
    Incompatible,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dependency {
    pub id: String,
    pub kind: DepKind,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct JarMeta {
    /// Every loader the jar ships metadata for (multi-loader jars list several).
    pub loaders: Vec<Loader>,
    pub id: Option<String>,
    pub name: Option<String>,
    pub version: Option<String>,
    pub authors: Vec<String>,
    pub description: Option<String>,
    /// `data:` URL of the jar's own icon.
    pub icon: Option<String>,
    pub side: Option<Side>,
    pub dependencies: Vec<Dependency>,
    /// The Minecraft version range the mod declares, as written (e.g. `~1.20.1`).
    pub minecraft: Option<String>,
}

type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

const TEXT_LIMIT: u64 = 1024 * 1024;
const ICON_LIMIT: u64 = 256 * 1024;
/// Ids that describe the platform rather than a mod you could install.
const PLATFORM: &[&str] =
    &["minecraft", "java", "fabricloader", "fabric-loader", "quilt_loader", "forge", "neoforge"];

pub fn read(bytes: &[u8]) -> Option<JarMeta> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut m = JarMeta::default();
    let mut icon = None;

    // Multi-loader jars carry several metadata files; the first one fills in the details.
    if let Some(v) = json(&mut zip, "fabric.mod.json") {
        m.loaders.push(Loader::Fabric);
        icon = fabric(&v, &mut m);
    }
    if let Some(v) = json(&mut zip, "quilt.mod.json") {
        m.loaders.push(Loader::Quilt);
        let fill = m.id.is_none();
        let i = quilt(&v, &mut m, fill);
        icon = icon.or(i);
    }
    for (file, loader) in
        [("META-INF/neoforge.mods.toml", Loader::NeoForge), ("META-INF/mods.toml", Loader::Forge)]
    {
        if let Some(t) = toml_file(&mut zip, file) {
            m.loaders.push(loader);
            let fill = m.id.is_none();
            let i = forge(&t, &mut m, fill);
            icon = icon.or(i);
        }
    }
    if m.loaders.is_empty()
        && let Some(v) = json(&mut zip, "mcmod.info")
    {
        m.loaders.push(Loader::Forge);
        icon = mcmod(&v, &mut m);
    }
    if m.loaders.is_empty() {
        return None;
    }

    if m.version.as_deref().is_some_and(|v| v.contains("${")) {
        m.version = manifest_version(&mut zip);
    }
    m.icon = icon.and_then(|path| {
        let path = path.trim_start_matches('/');
        image_data_url(&entry(&mut zip, path, ICON_LIMIT)?, path)
    });
    Some(m)
}

fn fabric(v: &Value, m: &mut JarMeta) -> Option<String> {
    m.id = s(&v["id"]);
    m.name = s(&v["name"]);
    m.version = s(&v["version"]);
    m.description = s(&v["description"]);
    m.authors = list(&v["authors"]).iter().filter_map(|a| s(a).or_else(|| s(&a["name"]))).collect();
    m.side = match v["environment"].as_str() {
        Some("client") => Some(Side::Client),
        Some("server") => Some(Side::Server),
        Some("*") | None => Some(Side::Both),
        _ => None,
    };
    for (key, kind) in
        [("depends", DepKind::Required), ("recommends", DepKind::Optional), ("breaks", DepKind::Incompatible)]
    {
        for (id, range) in v[key].as_object().into_iter().flatten() {
            if id == "minecraft" && kind == DepKind::Required {
                m.minecraft = ranges(range);
            }
            push_dep(m, id, kind);
        }
    }
    icon_of(&v["icon"])
}

fn quilt(v: &Value, m: &mut JarMeta, fill: bool) -> Option<String> {
    let ql = &v["quilt_loader"];
    let meta = &ql["metadata"];
    if fill {
        m.id = s(&ql["id"]);
        m.version = s(&ql["version"]);
        m.name = s(&meta["name"]);
        m.description = s(&meta["description"]);
        m.authors = meta["contributors"].as_object().map(|c| c.keys().cloned().collect()).unwrap_or_default();
        m.side = match v["minecraft"]["environment"].as_str() {
            Some("client") => Some(Side::Client),
            Some("dedicated_server") => Some(Side::Server),
            _ => Some(Side::Both),
        };
    }
    for (key, kind) in [("depends", DepKind::Required), ("breaks", DepKind::Incompatible)] {
        for d in list(&ql[key]) {
            let Some(id) = s(d).or_else(|| s(&d["id"])) else { continue };
            if id == "minecraft" {
                m.minecraft = m.minecraft.take().or_else(|| ranges(&d["versions"]));
            }
            let kind =
                if kind == DepKind::Required && d["optional"] == true { DepKind::Optional } else { kind };
            push_dep(m, &id, kind);
        }
    }
    if fill { icon_of(&meta["icon"]) } else { None }
}

fn forge(t: &toml::Table, m: &mut JarMeta, fill: bool) -> Option<String> {
    let first =
        t.get("mods").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_table())?;
    let text = |tab: &toml::Table, k: &str| {
        tab.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).map(String::from)
    };
    let mod_id = text(first, "modId");
    if fill {
        m.id = mod_id.clone();
        m.name = text(first, "displayName");
        m.version = text(first, "version");
        m.description = text(first, "description");
        m.authors = text(first, "authors").map(|a| vec![a]).unwrap_or_default();
    }
    let deps = mod_id.as_deref().and_then(|id| t.get("dependencies")?.get(id)?.as_array());
    for d in deps.into_iter().flatten().filter_map(|d| d.as_table()) {
        let Some(id) = text(d, "modId") else { continue };
        let kind = match (text(d, "type").as_deref(), d.get("mandatory").and_then(|v| v.as_bool())) {
            (Some("required"), _) | (None, Some(true)) => DepKind::Required,
            (Some("incompatible"), _) => DepKind::Incompatible,
            _ => DepKind::Optional,
        };
        if id == "minecraft" {
            m.minecraft = m.minecraft.take().or_else(|| text(d, "versionRange"));
        }
        push_dep(m, &id, kind);
    }
    if fill { text(first, "logoFile").or_else(|| text(t, "logoFile")) } else { None }
}

fn mcmod(v: &Value, m: &mut JarMeta) -> Option<String> {
    let first = v.get(0).or_else(|| v["modList"].get(0))?;
    m.id = s(&first["modid"]);
    m.name = s(&first["name"]);
    m.version = s(&first["version"]);
    m.description = s(&first["description"]);
    m.authors = list(&first["authorList"]).iter().filter_map(s).collect();
    s(&first["logoFile"])
}

fn push_dep(m: &mut JarMeta, id: &str, kind: DepKind) {
    if !PLATFORM.contains(&id) && !m.dependencies.iter().any(|d| d.id == id) {
        m.dependencies.push(Dependency { id: id.to_string(), kind });
    }
}

/// A Fabric/Quilt icon is a path or `{ "16": path, "128": path }`; take the largest.
fn icon_of(v: &Value) -> Option<String> {
    s(v).or_else(|| {
        v.as_object()?.iter().max_by_key(|(size, _)| size.parse::<u32>().unwrap_or(0)).and_then(|(_, p)| s(p))
    })
}

fn ranges(v: &Value) -> Option<String> {
    s(v).or_else(|| {
        Some(list(v).iter().filter_map(s).collect::<Vec<_>>().join(" || ")).filter(|r| !r.is_empty())
    })
}

fn manifest_version(zip: &mut Zip) -> Option<String> {
    let text = String::from_utf8_lossy(&entry(zip, "META-INF/MANIFEST.MF", TEXT_LIMIT)?).into_owned();
    text.lines().find_map(|l| l.strip_prefix("Implementation-Version:")).map(|v| v.trim().to_string())
}

fn entry(zip: &mut Zip, name: &str, limit: u64) -> Option<Vec<u8>> {
    let file = zip.by_name(name).ok()?;
    if file.size() > limit {
        return None;
    }
    let mut buf = Vec::new();
    // The header's size can lie; `take` bounds what a crafted entry can unpack to.
    file.take(limit).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn text(zip: &mut Zip, name: &str) -> Option<String> {
    let raw = String::from_utf8_lossy(&entry(zip, name, TEXT_LIMIT)?).into_owned();
    Some(raw.trim_start_matches('\u{feff}').to_string())
}

fn json(zip: &mut Zip, name: &str) -> Option<Value> {
    let t = text(zip, name)?;
    // Plenty of mods ship raw newlines or tabs inside JSON strings; as whitespace they're harmless.
    serde_json::from_str(&t).ok().or_else(|| serde_json::from_str(&t.replace(['\n', '\r', '\t'], " ")).ok())
}

fn toml_file(zip: &mut Zip, name: &str) -> Option<toml::Table> {
    text(zip, name)?.parse().ok()
}

fn s(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|v| !v.is_empty()).map(String::from)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    /// Builds a jar in memory from (path, contents) pairs.
    pub fn jar(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in files {
            w.start_file(*name, SimpleFileOptions::default()).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn fabric_full() {
        let j = jar(&[
            (
                "fabric.mod.json",
                br#"{"id":"sodium","name":"Sodium","version":"0.6.0+mc26.4","environment":"client",
                "description":"Fast\nrendering","authors":["jellysquid",{"name":"IMS"}],
                "icon":{"16":"s.png","128":"assets/big.png"},
                "depends":{"fabricloader":">=0.16","minecraft":["26.4","26.4.1"],"fabric-api":"*"},
                "breaks":{"optifabric":"*"}}"#,
            ),
            ("assets/big.png", b"PNG"),
        ]);
        let m = read(&j).unwrap();
        assert_eq!(m.loaders, vec![Loader::Fabric]);
        assert_eq!(m.id.as_deref(), Some("sodium"));
        assert_eq!(m.description.as_deref(), Some("Fast\nrendering"));
        // A raw (unescaped) newline inside a string is invalid JSON, but common in real mods.
        let sloppy = jar(&[("fabric.mod.json", "{\"id\":\"x\",\"description\":\"two\nlines\"}".as_bytes())]);
        assert_eq!(read(&sloppy).unwrap().description.as_deref(), Some("two lines"));
        assert_eq!(m.authors, vec!["jellysquid", "IMS"]);
        assert_eq!(m.side, Some(Side::Client));
        assert_eq!(m.minecraft.as_deref(), Some("26.4 || 26.4.1"));
        assert_eq!(
            m.dependencies,
            vec![
                Dependency { id: "fabric-api".into(), kind: DepKind::Required },
                Dependency { id: "optifabric".into(), kind: DepKind::Incompatible }
            ]
        );
        assert_eq!(m.icon.as_deref(), Some("data:image/png;base64,UE5H"));
    }

    #[test]
    fn quilt_mod() {
        let j = jar(&[(
            "quilt.mod.json",
            br#"{"quilt_loader":{"id":"qmod","version":"1.0","metadata":{"name":"Q","contributors":{"Ann":"Owner"}},
            "depends":["quilted_fabric_api",{"id":"minecraft","versions":">=26.3"},{"id":"emi","optional":true}]},
            "minecraft":{"environment":"dedicated_server"}}"#,
        )]);
        let m = read(&j).unwrap();
        assert_eq!((m.loaders[0], m.side, m.authors[0].as_str()), (Loader::Quilt, Some(Side::Server), "Ann"));
        assert_eq!(m.minecraft.as_deref(), Some(">=26.3"));
        assert_eq!(m.dependencies[1], Dependency { id: "emi".into(), kind: DepKind::Optional });
    }

    #[test]
    fn neoforge_with_jar_version_from_manifest() {
        let j = jar(&[
            (
                "META-INF/neoforge.mods.toml",
                br#"modLoader="javafml"
logoFile="logo.png"
[[mods]]
modId="create"
version="${file.jarVersion}"
displayName="Create"
authors="simibubi"
[[dependencies.create]]
modId="minecraft"
type="required"
versionRange="[1.21.1,1.22)"
[[dependencies.create]]
modId="flywheel"
type="required"
[[dependencies.create]]
modId="jei"
type="optional"
"#,
            ),
            ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\r\nImplementation-Version: 6.0.4\r\n"),
            ("logo.png", b"PNG"),
        ]);
        let m = read(&j).unwrap();
        assert_eq!(m.loaders, vec![Loader::NeoForge]);
        assert_eq!(m.version.as_deref(), Some("6.0.4"));
        assert_eq!(m.minecraft.as_deref(), Some("[1.21.1,1.22)"));
        assert_eq!(
            m.dependencies.iter().map(|d| (d.id.as_str(), d.kind)).collect::<Vec<_>>(),
            vec![("flywheel", DepKind::Required), ("jei", DepKind::Optional)]
        );
        assert!(m.icon.is_some());
    }

    #[test]
    fn old_forge_mandatory_flag_and_multiloader() {
        let j = jar(&[
            ("fabric.mod.json", br#"{"id":"both","version":"2.0"}"#),
            (
                "META-INF/mods.toml",
                b"[[mods]]\nmodId=\"both\"\nversion=\"2.0\"\n[[dependencies.both]]\nmodId=\"architectury\"\nmandatory=true\n",
            ),
        ]);
        let m = read(&j).unwrap();
        assert_eq!(m.loaders, vec![Loader::Fabric, Loader::Forge]);
        assert!(m.dependencies.contains(&Dependency { id: "architectury".into(), kind: DepKind::Required }));
    }

    #[test]
    fn legacy_mcmod_info() {
        let j = jar(&[(
            "mcmod.info",
            br#"[{"modid":"old","name":"Old Mod","version":"1.7.10-1","authorList":["A"]}]"#,
        )]);
        let m = read(&j).unwrap();
        assert_eq!((m.loaders[0], m.name.as_deref()), (Loader::Forge, Some("Old Mod")));
    }

    #[test]
    fn not_a_mod() {
        assert!(read(&jar(&[("pack.mcmeta", b"{}")])).is_none());
        assert!(read(b"not a zip").is_none());
    }
}
