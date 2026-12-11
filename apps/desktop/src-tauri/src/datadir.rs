//! Where FluxWB keeps its data (the database and update snapshots). The chosen folder
//! is stored in a pointer file inside the OS default data folder, because it has to be
//! known before the database can be opened.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::db::Db;
use crate::error::{AppError, AppResult};

pub const DB_FILE: &str = "fluxwb.db";
const POINTER: &str = "data-location.json";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pointer {
    data_dir: PathBuf,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDir {
    pub current: PathBuf,
    pub default: PathBuf,
    /// The saved folder was missing (e.g. an unplugged drive), so the default is in use.
    pub fallback: bool,
}

impl DataDir {
    pub fn resolve(default: PathBuf) -> Self {
        let chosen = fs::read_to_string(default.join(POINTER))
            .ok()
            .and_then(|s| serde_json::from_str::<Pointer>(&s).ok())
            .map(|p| p.data_dir);
        match chosen {
            Some(dir) if dir.is_dir() => Self { current: dir, default, fallback: false },
            Some(_) => Self { current: default.clone(), default, fallback: true },
            None => Self { current: default.clone(), default, fallback: false },
        }
    }
}

/// Copies the live database into `target`. An existing database there is renamed to a
/// timestamped backup first, never overwritten.
fn copy_db(conn: &Connection, target: &Path) -> AppResult<()> {
    fs::create_dir_all(target).map_err(io)?;
    let dest = target.join(DB_FILE);
    if dest.exists() {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        fs::rename(&dest, target.join(format!("{DB_FILE}.bak-{ts}"))).map_err(io)?;
    }
    conn.execute("VACUUM INTO ?1", [dest.to_string_lossy()])?;
    Ok(())
}

fn write_pointer(default: &Path, target: &Path) -> AppResult<()> {
    let pointer = default.join(POINTER);
    if target == default {
        return match fs::remove_file(&pointer) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(e)),
            _ => Ok(()),
        };
    }
    let tmp = pointer.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(&Pointer { data_dir: target.to_path_buf() })?).map_err(io)?;
    fs::rename(tmp, pointer).map_err(io)
}

fn io(e: std::io::Error) -> AppError {
    AppError::Invalid(format!("file error: {e}"))
}

#[tauri::command]
pub fn get_data_dir(dir: State<DataDir>) -> DataDir {
    dir.inner().clone()
}

/// Copies the data to `path` (or back to the default when `None`), then restarts the app.
/// The old copy is left in place so nothing is lost if the new folder misbehaves.
#[tauri::command]
pub fn move_data_dir(
    app: AppHandle,
    db: State<Db>,
    dir: State<DataDir>,
    path: Option<String>,
) -> AppResult<()> {
    let target = path.map_or_else(|| dir.default.clone(), PathBuf::from);
    if !target.is_absolute() {
        return Err(AppError::Invalid("Choose a full folder path".into()));
    }
    if target == dir.current {
        return Err(AppError::Invalid("FluxWB already uses that folder".into()));
    }
    copy_db(&db.0.lock().unwrap(), &target)?;
    for (from, name) in
        [(crate::snapshots::root(&dir), "snapshots"), (crate::worlds::backups_root(&dir), "backups")]
    {
        if from.is_dir() {
            crate::util::copy_tree(&from, &target.join(name)).map_err(io)?;
        }
    }
    // FluxWB's own instances live in the data folder too: copy them and point the copied
    // database at their new home.
    let (old_instances, new_instances) = (dir.current.join("instances"), target.join("instances"));
    if old_instances.is_dir() {
        crate::util::copy_tree(&old_instances, &new_instances).map_err(io)?;
        let moved = crate::db::open(&target.join(DB_FILE))?;
        rebase_instances(&moved, &old_instances, &new_instances)?;
    }
    write_pointer(&dir.default, &target)?;
    app.restart()
}

/// Points instances stored under `old` at the same place under `new`.
fn rebase_instances(conn: &rusqlite::Connection, old: &Path, new: &Path) -> AppResult<()> {
    let rows: Vec<(i64, String)> = {
        let mut stmt = conn.prepare("SELECT id, path FROM instances")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
    };
    for (id, path) in rows {
        // Whole path components, so a sibling like "instancesX" is left alone.
        if let Ok(rest) = Path::new(&path).strip_prefix(old) {
            conn.execute(
                "UPDATE instances SET path = ?1 WHERE id = ?2",
                (new.join(rest).to_string_lossy(), id),
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{self, Settings, Theme};

    fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("fluxwb-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn managed_instance_paths_follow_the_move() {
        let conn = crate::db::memory();
        for p in ["C:/old/instances/a", "C:/old/instances/b/c", "D:/prism/x", "C:/old/instancesX/y"] {
            conn.execute("INSERT INTO instances (path, meta) VALUES (?1, '{}')", [p]).unwrap();
        }
        rebase_instances(&conn, Path::new("C:/old/instances"), Path::new("E:/new/instances")).unwrap();
        let mut stmt = conn.prepare("SELECT path FROM instances ORDER BY id").unwrap();
        let paths: Vec<String> = stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        // Joined paths use the OS separator; compare with forward slashes.
        let paths: Vec<String> = paths.iter().map(|p| p.replace('\\', "/")).collect();
        // A sibling folder that only shares a text prefix ("instancesX") is left alone.
        assert_eq!(
            paths,
            ["E:/new/instances/a", "E:/new/instances/b/c", "D:/prism/x", "C:/old/instancesX/y"]
        );
    }

    #[test]
    fn copy_keeps_data_and_backs_up_existing() {
        let target = temp("copy");
        let conn = crate::db::memory();
        let s = Settings { theme: Theme::Light, ..Default::default() };
        settings::save(&conn, &s).unwrap();

        copy_db(&conn, &target).unwrap();
        copy_db(&conn, &target).unwrap();

        let copied = crate::db::open(&target.join(DB_FILE)).unwrap();
        assert_eq!(settings::load(&copied).unwrap(), s);
        let backups = fs::read_dir(&target)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("fluxwb.db.bak-"));
        assert_eq!(backups.count(), 1);
    }

    #[test]
    fn pointer_roundtrip_and_fallback() {
        let default = temp("default");
        let chosen = temp("chosen");
        assert_eq!(DataDir::resolve(default.clone()).current, default);

        write_pointer(&default, &chosen).unwrap();
        assert_eq!(DataDir::resolve(default.clone()).current, chosen);

        fs::remove_dir_all(&chosen).unwrap();
        let d = DataDir::resolve(default.clone());
        assert!(d.fallback && d.current == default);

        write_pointer(&default, &default).unwrap();
        assert!(!default.join(POINTER).exists());
    }
}
