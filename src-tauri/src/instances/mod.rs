//! The user's saved instance list. Removing an instance only forgets it; FluxWB never
//! deletes or renames the instance's files or the launcher's own records.

mod detect;

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

pub use detect::{Loader, Meta};

use crate::db::Db;
use crate::error::{AppError, AppResult};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    id: i64,
    path: PathBuf,
    #[serde(flatten)]
    meta: Meta,
    /// The user set version/loader by hand, so re-detecting leaves them alone.
    meta_locked: bool,
    icon_url: Option<String>,
    missing: bool,
}

/// A scan result; `added_id` is set when it's already in the list.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    path: PathBuf,
    #[serde(flatten)]
    meta: Meta,
    added_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceEdit {
    name: String,
    mc_version: Option<String>,
    loader: Option<Loader>,
    loader_version: Option<String>,
}

fn row(id: i64, path: String, meta: String, locked: bool) -> AppResult<Instance> {
    let path = PathBuf::from(path);
    let meta: Meta = serde_json::from_str(&meta)?;
    Ok(Instance {
        icon_url: meta.icon.as_deref().and_then(icon_url),
        missing: !path.is_dir(),
        id,
        path,
        meta,
        meta_locked: locked,
    })
}

fn all(conn: &Connection) -> AppResult<Vec<Instance>> {
    let mut stmt = conn.prepare("SELECT id, path, meta, meta_locked FROM instances ORDER BY id")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    rows.map(|r| {
        let (id, path, meta, locked) = r?;
        row(id, path, meta, locked)
    })
    .collect()
}

fn get(conn: &Connection, id: i64) -> AppResult<Instance> {
    let r: Option<(String, String, bool)> = conn
        .query_row(
            "SELECT path, meta, meta_locked FROM instances WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let (path, meta, locked) =
        r.ok_or_else(|| AppError::Invalid("That instance no longer exists".into()))?;
    row(id, path, meta, locked)
}

fn insert(conn: &Connection, path: &Path, meta: &Meta) -> AppResult<i64> {
    let path = path.to_string_lossy();
    let exists: Option<i64> = conn
        .query_row("SELECT id FROM instances WHERE path = ?1", [&path], |r| {
            r.get(0)
        })
        .optional()?;
    if exists.is_some() {
        return Err(AppError::Invalid(
            "That instance is already in your list".into(),
        ));
    }
    conn.execute(
        "INSERT INTO instances (path, meta) VALUES (?1, ?2)",
        (&path, serde_json::to_string(meta)?),
    )?;
    Ok(conn.last_insert_rowid())
}

fn save(conn: &Connection, id: i64, meta: &Meta, locked: bool) -> AppResult<()> {
    conn.execute(
        "UPDATE instances SET meta = ?1, meta_locked = ?2 WHERE id = ?3",
        params![serde_json::to_string(meta)?, locked, id],
    )?;
    Ok(())
}

fn bases(app: &AppHandle) -> AppResult<detect::Bases> {
    let p = app.path();
    Ok(detect::Bases {
        data: p.data_dir()?,
        home: p.home_dir()?,
    })
}

/// Small images only, inlined so the webview never needs file access.
fn icon_url(path: &Path) -> Option<String> {
    if !detect::is_local_path(path) {
        return None;
    }
    let mime = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    };
    if fs::metadata(path).ok()?.len() > 512 * 1024 {
        return None;
    }
    Some(format!(
        "data:{mime};base64,{}",
        base64(&fs::read(path).ok()?)
    ))
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, &b)| acc | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                T[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

fn blank(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[tauri::command]
pub fn list_instances(db: State<Db>) -> AppResult<Vec<Instance>> {
    all(&db.0.lock().unwrap())
}

#[tauri::command]
pub async fn scan_instances(app: AppHandle) -> AppResult<Vec<Found>> {
    let b = bases(&app)?;
    let found = tauri::async_runtime::spawn_blocking(move || {
        detect::scan(&b)
            .into_iter()
            .map(|p| (detect::detect(&p, &b), p))
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| AppError::Invalid(format!("scan failed: {e}")))?;

    let db = app.state::<Db>();
    let conn = db.0.lock().unwrap();
    found
        .into_iter()
        .map(|(meta, path)| {
            let added_id = conn
                .query_row(
                    "SELECT id FROM instances WHERE path = ?1",
                    [path.to_string_lossy()],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(Found {
                path,
                meta,
                added_id,
            })
        })
        .collect()
}

#[tauri::command]
pub fn add_instance(app: AppHandle, db: State<Db>, path: String) -> AppResult<Instance> {
    let dir = detect::resolve_game_dir(Path::new(path.trim())).map_err(AppError::Invalid)?;
    let meta = detect::detect(&dir, &bases(&app)?);
    let conn = db.0.lock().unwrap();
    let id = insert(&conn, &dir, &meta)?;
    get(&conn, id)
}

#[tauri::command]
pub fn update_instance(db: State<Db>, id: i64, edit: InstanceEdit) -> AppResult<Instance> {
    let conn = db.0.lock().unwrap();
    let current = get(&conn, id)?;
    let name = edit.name.trim();
    if name.is_empty() {
        return Err(AppError::Invalid("Name can't be empty".into()));
    }
    let meta = Meta {
        name: name.to_string(),
        mc_version: blank(edit.mc_version),
        loader: edit.loader,
        loader_version: blank(edit.loader_version),
        ..current.meta.clone()
    };
    let changed_by_hand = (&meta.mc_version, meta.loader, &meta.loader_version)
        != (
            &current.meta.mc_version,
            current.meta.loader,
            &current.meta.loader_version,
        );
    save(&conn, id, &meta, current.meta_locked || changed_by_hand)?;
    get(&conn, id)
}

/// Re-reads the launcher's files and drops any manual version/loader override.
/// The display name is kept, since users rename instances on purpose.
#[tauri::command]
pub fn redetect_instance(app: AppHandle, db: State<Db>, id: i64) -> AppResult<Instance> {
    let conn = db.0.lock().unwrap();
    let current = get(&conn, id)?;
    let meta = Meta {
        name: current.meta.name,
        ..detect::detect(&current.path, &bases(&app)?)
    };
    save(&conn, id, &meta, false)?;
    get(&conn, id)
}

#[tauri::command]
pub fn remove_instance(db: State<Db>, id: i64) -> AppResult<()> {
    db.0.lock()
        .unwrap()
        .execute("DELETE FROM instances WHERE id = ?1", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        for (input, want) in [
            ("", ""),
            ("M", "TQ=="),
            ("Ma", "TWE="),
            ("Man", "TWFu"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), want);
        }
    }

    #[test]
    fn insert_rejects_duplicates_and_roundtrips() {
        let conn = crate::db::memory();
        let meta = Meta {
            name: "A".into(),
            loader: Some(Loader::Quilt),
            ..Default::default()
        };
        let id = insert(&conn, Path::new("/x/a"), &meta).unwrap();
        assert!(insert(&conn, Path::new("/x/a"), &meta).is_err());
        let got = get(&conn, id).unwrap();
        assert_eq!(got.meta, meta);
        assert!(got.missing && !got.meta_locked);
        save(&conn, id, &meta, true).unwrap();
        assert!(all(&conn).unwrap()[0].meta_locked);
    }
}
