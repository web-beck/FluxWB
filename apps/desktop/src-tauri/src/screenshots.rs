//! The screenshots gallery: every instance's `screenshots/` folder in one list.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::db;
use crate::error::{AppError, AppResult};
use crate::{instances, util};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
    instance_id: i64,
    file_name: String,
    /// Shown with the asset protocol, which allows exactly these files.
    path: PathBuf,
    /// Milliseconds since the epoch (the file's modified time).
    taken_at: i64,
    size: u64,
}

fn list_dir(instance_id: i64, dir: &Path) -> Vec<Screenshot> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let file_name = e.file_name().to_string_lossy().into_owned();
        let lower = file_name.to_ascii_lowercase();
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file()
            || !(lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg"))
        {
            continue;
        }
        let taken_at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        out.push(Screenshot { instance_id, file_name, path: e.path(), taken_at, size: meta.len() });
    }
    out
}

/// Every instance's screenshots, newest first.
#[tauri::command]
pub fn list_screenshots(app: AppHandle) -> AppResult<Vec<Screenshot>> {
    let dirs: Vec<(i64, PathBuf)> = db::with(&app, |c| {
        let mut st = c.prepare("SELECT id, path FROM instances")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, PathBuf::from(r.get::<_, String>(1)?))))?;
        AppResult::Ok(rows.collect::<Result<Vec<_>, _>>()?)
    })?;
    let mut all: Vec<Screenshot> =
        dirs.iter().flat_map(|(id, dir)| list_dir(*id, &dir.join("screenshots"))).collect();
    all.sort_by_key(|s| std::cmp::Reverse(s.taken_at));
    let scope = app.asset_protocol_scope();
    for s in &all {
        scope
            .allow_file(&s.path)
            .map_err(|e| AppError::Invalid(format!("Couldn't show {}: {e}", s.file_name)))?;
    }
    Ok(all)
}

/// Moves one screenshot to the system trash.
#[tauri::command]
pub fn trash_screenshot(app: AppHandle, instance_id: i64, file_name: String) -> AppResult<()> {
    let dir = db::with(&app, |c| instances::path_of(c, instance_id))?.join("screenshots");
    let path = util::child(&dir, &file_name)?;
    if !path.is_file() {
        return Err(AppError::Invalid(format!("{file_name} no longer exists")));
    }
    trash::delete(&path).map_err(|e| AppError::Invalid(format!("Couldn't move to the trash: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_images() {
        let dir = std::env::temp_dir().join(format!("fluxwb-shots-{}", std::process::id()));
        fs::create_dir_all(dir.join("sub.png")).unwrap();
        for f in ["2026-12-17_15.00.00.png", "b.JPG", "notes.txt"] {
            fs::write(dir.join(f), b"x").unwrap();
        }
        let mut got: Vec<String> = list_dir(7, &dir).into_iter().map(|s| s.file_name).collect();
        got.sort();
        assert_eq!(got, ["2026-12-17_15.00.00.png", "b.JPG"]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
