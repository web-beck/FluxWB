//! The user's saved instance list. Removing an instance only forgets it; FluxWB never
//! deletes or renames the instance's files or the launcher's own records.

mod detect;
pub mod lock;
pub mod managed;

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

pub use detect::{Launcher, Loader, Meta};

use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::launch::options::LaunchOptions;
use crate::util;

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
    /// The icon is one the user picked in FluxWB.
    custom_icon: bool,
    missing: bool,
    /// Seconds played in FluxWB.
    playtime: i64,
    last_played: Option<i64>,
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

const COLUMNS: &str = "id, path, meta, meta_locked, playtime, last_played, custom_icon";

type Row = (i64, String, String, bool, i64, Option<i64>, Option<String>);

fn read_row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
}

fn row((id, path, meta, locked, playtime, last_played, custom_icon): Row) -> AppResult<Instance> {
    let path = PathBuf::from(path);
    let meta: Meta = serde_json::from_str(&meta)?;
    Ok(Instance {
        custom_icon: custom_icon.is_some(),
        icon_url: custom_icon.or_else(|| meta.icon.as_deref().and_then(icon_url)),
        missing: !path.is_dir(),
        id,
        path,
        meta,
        meta_locked: locked,
        playtime,
        last_played,
    })
}

pub(crate) fn all(conn: &Connection) -> AppResult<Vec<Instance>> {
    let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM instances ORDER BY id"))?;
    let rows = stmt.query_map([], read_row)?;
    rows.map(|r| row(r?)).collect()
}

fn get(conn: &Connection, id: i64) -> AppResult<Instance> {
    let r = conn
        .query_row(&format!("SELECT {COLUMNS} FROM instances WHERE id = ?1"), [id], read_row)
        .optional()?;
    row(r.ok_or_else(|| AppError::Invalid("That instance no longer exists".into()))?)
}

fn insert(conn: &Connection, path: &Path, meta: &Meta) -> AppResult<i64> {
    let path = path.to_string_lossy();
    let exists: Option<i64> =
        conn.query_row("SELECT id FROM instances WHERE path = ?1", [&path], |r| r.get(0)).optional()?;
    if exists.is_some() {
        return Err(AppError::Invalid("That instance is already in your list".into()));
    }
    conn.execute(
        "INSERT INTO instances (path, meta) VALUES (?1, ?2)",
        (&path, serde_json::to_string(meta)?),
    )?;
    Ok(conn.last_insert_rowid())
}

/// Adds a folder FluxWB just made (e.g. for an imported modpack) with known metadata.
pub fn create(conn: &Connection, path: &Path, meta: &Meta) -> AppResult<i64> {
    insert(conn, path, meta)
}

fn save(conn: &Connection, id: i64, meta: &Meta, locked: bool) -> AppResult<()> {
    conn.execute(
        "UPDATE instances SET meta = ?1, meta_locked = ?2 WHERE id = ?3",
        params![serde_json::to_string(meta)?, locked, id],
    )?;
    Ok(())
}

/// The instance's game folder, refusing one that has gone missing.
pub fn path_of(conn: &Connection, id: i64) -> AppResult<PathBuf> {
    let i = get(conn, id)?;
    if i.missing {
        return Err(AppError::Invalid(format!("The folder {} no longer exists", i.path.display())));
    }
    Ok(i.path)
}

pub fn count(conn: &Connection) -> AppResult<i64> {
    Ok(conn.query_row("SELECT count(*) FROM instances", [], |r| r.get(0))?)
}

pub fn options_of(conn: &Connection, id: i64) -> AppResult<LaunchOptions> {
    let raw: String = conn
        .query_row("SELECT options FROM instances WHERE id = ?1", [id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| AppError::Invalid("That instance no longer exists".into()))?;
    Ok(serde_json::from_str(&raw).unwrap_or_default())
}

/// Copies the database's options and playtime into a FluxWB instance's own file.
fn record(conn: &Connection, id: i64) -> AppResult<()> {
    let i = get(conn, id)?;
    if i.meta.launcher == Launcher::FluxWb && !i.missing {
        managed::record(&i.path, &options_of(conn, id)?, i.playtime, i.last_played)?;
    }
    Ok(())
}

pub fn set_options(conn: &Connection, id: i64, options: &LaunchOptions) -> AppResult<()> {
    conn.execute(
        "UPDATE instances SET options = ?1 WHERE id = ?2",
        params![serde_json::to_string(options)?, id],
    )?;
    record(conn, id)
}

/// Marks a game start (`seconds` = 0) or adds a finished session's time.
pub fn played(conn: &Connection, id: i64, seconds: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE instances SET playtime = playtime + ?1, last_played = ?2 WHERE id = ?3",
        params![seconds.max(0), util::now(), id],
    )?;
    record(conn, id)
}

pub fn meta_of(conn: &Connection, id: i64) -> AppResult<Meta> {
    Ok(get(conn, id)?.meta)
}

/// Fills an unknown version or loader with a value inferred from the mods. Never
/// overrides a known value or one the user set by hand.
pub fn fill_missing(conn: &Connection, id: i64, mc: Option<String>, loader: Option<Loader>) -> AppResult<()> {
    let i = get(conn, id)?;
    if i.meta_locked {
        return Ok(());
    }
    let mut meta = i.meta.clone();
    if meta.mc_version.is_none() {
        meta.mc_version = mc;
    }
    if meta.loader.is_none() {
        meta.loader = loader;
    }
    if meta != i.meta {
        save(conn, id, &meta, false)?;
    }
    Ok(())
}

fn bases(app: &AppHandle) -> AppResult<detect::Bases> {
    let p = app.path();
    Ok(detect::Bases { data: p.data_dir()?, home: p.home_dir()? })
}

/// Small local images only; see `util::is_local_path` for why network paths are refused.
fn icon_url(path: &Path) -> Option<String> {
    if !util::is_local_path(path) || fs::metadata(path).ok()?.len() > 512 * 1024 {
        return None;
    }
    util::image_data_url(&fs::read(path).ok()?, &path.to_string_lossy())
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
        detect::scan(&b).into_iter().map(|p| (detect::detect(&p, &b), p)).collect::<Vec<_>>()
    })
    .await
    .map_err(|e| AppError::Invalid(format!("scan failed: {e}")))?;

    let db = app.state::<Db>();
    let conn = db.0.lock().unwrap();
    found
        .into_iter()
        .map(|(meta, path)| {
            let added_id = conn
                .query_row("SELECT id FROM instances WHERE path = ?1", [path.to_string_lossy()], |r| r.get(0))
                .optional()?;
            Ok(Found { path, meta, added_id })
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
        != (&current.meta.mc_version, current.meta.loader, &current.meta.loader_version);
    save(&conn, id, &meta, current.meta_locked || changed_by_hand)?;
    // FluxWB's own instances keep their instance.json in step with the edit.
    if meta.launcher == Launcher::FluxWb {
        managed::write(&current.path, &meta, None)?;
    }
    get(&conn, id)
}

/// Re-reads the launcher's files and drops any manual version/loader override.
/// The display name is kept, since users rename instances on purpose.
#[tauri::command]
pub fn redetect_instance(app: AppHandle, db: State<Db>, id: i64) -> AppResult<Instance> {
    let conn = db.0.lock().unwrap();
    let current = get(&conn, id)?;
    let meta = Meta { name: current.meta.name, ..detect::detect(&current.path, &bases(&app)?) };
    save(&conn, id, &meta, false)?;
    get(&conn, id)
}

/// Sets the instance's icon from an image file, or with `None` goes back to the launcher's own.
#[tauri::command]
pub fn set_instance_icon(db: State<Db>, id: i64, path: Option<String>) -> AppResult<Instance> {
    let conn = db.0.lock().unwrap();
    get(&conn, id)?;
    let url = match path {
        Some(p) => Some(
            icon_url(Path::new(&p))
                .ok_or_else(|| AppError::Invalid("Pick a PNG, JPG, GIF or WebP image under 512 KB".into()))?,
        ),
        None => None,
    };
    conn.execute("UPDATE instances SET custom_icon = ?1 WHERE id = ?2", (url, id))?;
    get(&conn, id)
}

#[tauri::command]
pub fn remove_instance(db: State<Db>, id: i64) -> AppResult<()> {
    let conn = db.0.lock().unwrap();
    conn.execute("DELETE FROM favorite_servers WHERE instance_id = ?1", [id])?;
    conn.execute("DELETE FROM instances WHERE id = ?1", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_rejects_duplicates_and_roundtrips() {
        let conn = crate::db::memory();
        let meta = Meta { name: "A".into(), loader: Some(Loader::Quilt), ..Default::default() };
        let id = insert(&conn, Path::new("/x/a"), &meta).unwrap();
        assert!(insert(&conn, Path::new("/x/a"), &meta).is_err());
        let got = get(&conn, id).unwrap();
        assert_eq!(got.meta, meta);
        assert!(got.missing && !got.meta_locked);
        save(&conn, id, &meta, true).unwrap();
        assert!(all(&conn).unwrap()[0].meta_locked);
    }

    #[test]
    fn a_custom_icon_wins_over_the_launchers() {
        let conn = crate::db::memory();
        let id = insert(&conn, Path::new("/x/b"), &Meta::default()).unwrap();
        assert_eq!(get(&conn, id).unwrap().icon_url, None);
        conn.execute("UPDATE instances SET custom_icon = 'data:image/png;base64,AA' WHERE id = ?1", [id])
            .unwrap();
        assert_eq!(get(&conn, id).unwrap().icon_url.as_deref(), Some("data:image/png;base64,AA"));
    }
}
