//! `content.lock.json`: what's installed in a FluxWB instance and where each file came from,
//! so export, sync and share codes don't need the identification cache. Rewritten after
//! every content scan; linked instances from other launchers never get one.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::content::{Item, Kind, Source};
use crate::error::AppResult;

const FILE: &str = "content.lock.json";
const FORMAT: &str = "fluxwb-content-lock";

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LockFile {
    format: String,
    schema: u32,
    files: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub kind: Kind,
    pub file_name: String,
    pub enabled: bool,
    /// None for files no source knows (local files).
    pub source: Option<Source>,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub sha1: String,
    pub sha512: String,
    pub size: u64,
}

/// The lock entries, if `dir` has a readable lock file.
pub fn read(dir: &Path) -> Option<Vec<Entry>> {
    let f: LockFile = serde_json::from_slice(&fs::read(dir.join(FILE)).ok()?).ok()?;
    (f.format == FORMAT).then_some(f.files)
}

/// Writes the lock for a FluxWB instance (does nothing for linked ones, or when unchanged).
/// A file that couldn't be identified this time (offline, say) keeps the source it had.
pub fn write(dir: &Path, items: &[Item]) -> AppResult<()> {
    if super::managed::detect(dir).is_none() {
        return Ok(());
    }
    let old = read(dir).unwrap_or_default();
    let files = entries(items, &old);
    if files == old {
        return Ok(());
    }
    let file = LockFile { format: FORMAT.into(), schema: 1, files };
    let tmp = dir.join(format!("{FILE}.fluxwb-part"));
    fs::write(&tmp, serde_json::to_vec_pretty(&file)?)?;
    fs::rename(&tmp, dir.join(FILE))?;
    Ok(())
}

fn entries(items: &[Item], old: &[Entry]) -> Vec<Entry> {
    let known: HashMap<&str, &Entry> =
        old.iter().filter(|e| e.source.is_some()).map(|e| (e.sha1.as_str(), e)).collect();
    let mut files: Vec<Entry> = items
        .iter()
        .map(|i| {
            let (source, project_id, version_id) = match (&i.remote, known.get(i.sha1.as_str())) {
                (Some(r), _) => (Some(r.source), Some(r.project_id.clone()), Some(r.version_id.clone())),
                (None, Some(e)) => (e.source, e.project_id.clone(), e.version_id.clone()),
                (None, None) => (None, None, None),
            };
            Entry {
                kind: i.kind,
                file_name: i.file_name.clone(),
                enabled: i.enabled,
                source,
                project_id,
                version_id,
                sha1: i.sha1.clone(),
                sha512: i.sha512.clone(),
                size: i.size,
            }
        })
        .collect();
    files.sort_by(|a, b| (a.kind.dir(), &a.file_name).cmp(&(b.kind.dir(), &b.file_name)));
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, sha1: &str) -> Item {
        Item {
            file_name: name.into(),
            kind: Kind::Mod,
            enabled: true,
            size: 1,
            sha1: sha1.into(),
            sha512: "x".into(),
            fingerprint: 0,
            jar: None,
            remote: None,
        }
    }

    #[test]
    fn unidentified_files_keep_their_old_source_and_output_is_sorted() {
        let old = vec![Entry {
            source: Some(Source::Modrinth),
            project_id: Some("AANobbMI".into()),
            version_id: Some("v1".into()),
            ..entries(&[item("sodium.jar", "aa")], &[])[0].clone()
        }];
        let got = entries(&[item("zz-local.jar", "bb"), item("sodium-renamed.jar", "aa")], &old);
        assert_eq!(got[0].file_name, "sodium-renamed.jar");
        assert_eq!(got[0].project_id.as_deref(), Some("AANobbMI"));
        assert_eq!(got[1].source, None);
    }

    #[test]
    fn only_fluxwb_instances_get_a_lock() {
        let dir = std::env::temp_dir().join(format!("fluxwb-lock-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        write(&dir, &[item("a.jar", "aa")]).unwrap();
        assert!(read(&dir).is_none());
        fs::remove_dir_all(&dir).unwrap();
    }
}
