//! Snapshots: before FluxWB replaces or removes files in an instance it copies them to
//! `<data dir>/snapshots/<id>/`, and records each change so it can be undone one file
//! at a time or as a whole batch. Updates use this now; instance sync reuses it.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::datadir::DataDir;
use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::{instances, util};

/// One file change, with paths relative to the instance folder (e.g. `mods/a.jar`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub title: String,
    /// The file before the change, saved in the snapshot. None when the change added a file.
    pub old: Option<String>,
    /// The file after the change. None when the change removed a file.
    pub new: Option<String>,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    #[serde(default)]
    pub rolled_back: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    id: i64,
    instance_id: i64,
    created_at: i64,
    label: String,
    entries: Vec<Entry>,
}

pub fn root(data: &DataDir) -> PathBuf {
    data.current.join("snapshots")
}

/// An open snapshot that changes are recorded into as they happen, so a crash midway
/// still leaves a usable record.
pub struct Recorder {
    id: i64,
    dir: PathBuf,
    entries: Vec<Entry>,
}

impl Recorder {
    pub fn start(conn: &Connection, data: &DataDir, instance_id: i64, label: &str) -> AppResult<Self> {
        conn.execute(
            "INSERT INTO snapshots (instance_id, created_at, label, entries) VALUES (?1, ?2, ?3, '[]')",
            (instance_id, util::now(), label),
        )?;
        let id = conn.last_insert_rowid();
        let dir = root(data).join(id.to_string());
        fs::create_dir_all(&dir)?;
        Ok(Self { id, dir, entries: Vec::new() })
    }

    /// Copies `instance/rel` into the snapshot. Call before changing that file.
    pub fn save(&self, instance: &Path, rel: &str) -> AppResult<()> {
        let dest = util::join_rel(&self.dir, rel)?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(util::join_rel(instance, rel)?, dest)?;
        Ok(())
    }

    pub fn record(&mut self, conn: &Connection, entry: Entry) -> AppResult<()> {
        let change = match (&entry.old, &entry.new) {
            (None, Some(n)) => format!("added {n}"),
            (Some(o), None) => format!("removed {o}"),
            (Some(o), Some(n)) if o == n => format!("replaced {n}"),
            (Some(o), Some(n)) => format!("replaced {o} with {n}"),
            (None, None) => String::new(),
        };
        crate::logs::info(format!("snapshot {}: {change}", self.id));
        self.entries.push(entry);
        conn.execute(
            "UPDATE snapshots SET entries = ?1 WHERE id = ?2",
            (serde_json::to_string(&self.entries)?, self.id),
        )?;
        Ok(())
    }

    /// Drops the snapshot if nothing was recorded. Returns its id if it was kept.
    pub fn finish(self, conn: &Connection) -> AppResult<Option<i64>> {
        if !self.entries.is_empty() {
            return Ok(Some(self.id));
        }
        conn.execute("DELETE FROM snapshots WHERE id = ?1", [self.id])?;
        let _ = fs::remove_dir_all(&self.dir);
        Ok(None)
    }
}

fn load(conn: &Connection, id: i64) -> AppResult<(i64, Vec<Entry>)> {
    let (instance_id, entries): (i64, String) = conn
        .query_row("SELECT instance_id, entries FROM snapshots WHERE id = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?
        .ok_or_else(|| AppError::Invalid("That snapshot no longer exists".into()))?;
    Ok((instance_id, serde_json::from_str(&entries)?))
}

/// Undoes one change: removes the file it wrote and puts the saved file back.
fn undo(instance: &Path, saved: &Path, e: &Entry) -> AppResult<()> {
    if let Some(new) = &e.new
        && e.old.as_ref() != Some(new)
    {
        let p = util::join_rel(instance, new)?;
        if p.exists() {
            // FluxWB wrote this file (a download), so it can be fetched again.
            fs::remove_file(p)?;
        }
    }
    if let Some(old) = &e.old {
        let src = util::join_rel(saved, old)?;
        let dest = util::join_rel(instance, old)?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = PathBuf::from(format!("{}.fluxwb-part", dest.display()));
        fs::copy(&src, &tmp)?;
        fs::rename(&tmp, &dest)?;
    }
    Ok(())
}

/// Rolls back one entry (`index`) or every entry not yet rolled back.
pub fn rollback(conn: &Connection, data: &DataDir, id: i64, index: Option<usize>) -> AppResult<()> {
    let (instance_id, mut entries) = load(conn, id)?;
    let instance = instances::path_of(conn, instance_id)?;
    util::ensure_minecraft_closed(&instance)?;
    crate::logs::info(format!(
        "rolling back snapshot {id}{}",
        index.map(|i| format!(" entry {i}")).unwrap_or_default()
    ));
    let saved = root(data).join(id.to_string());
    let targets: Vec<usize> = match index {
        Some(i) if entries.get(i).is_some_and(|e| !e.rolled_back) => vec![i],
        Some(_) => return Err(AppError::Invalid("That change was already rolled back".into())),
        None => (0..entries.len()).filter(|&i| !entries[i].rolled_back).collect(),
    };
    let mut result = Ok(());
    // Newest first, so a file changed twice in one batch ends up as it started.
    for i in targets.into_iter().rev() {
        if let Err(e) = undo(&instance, &saved, &entries[i]) {
            result = Err(e);
            break;
        }
        entries[i].rolled_back = true;
    }
    conn.execute("UPDATE snapshots SET entries = ?1 WHERE id = ?2", (serde_json::to_string(&entries)?, id))?;
    result
}

#[tauri::command]
pub fn list_snapshots(db: State<Db>, instance_id: i64) -> AppResult<Vec<Snapshot>> {
    let conn = db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, created_at, label, entries FROM snapshots WHERE instance_id = ?1 ORDER BY id DESC",
    )?;
    let rows = stmt.query_map([instance_id], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))
    })?;
    rows.map(|row| {
        let (id, created_at, label, entries) = row?;
        Ok(Snapshot { id, instance_id, created_at, label, entries: serde_json::from_str(&entries)? })
    })
    .collect()
}

#[tauri::command]
pub fn rollback_snapshot(app: AppHandle, id: i64, index: Option<usize>) -> AppResult<()> {
    let data = app.state::<DataDir>();
    db::with(&app, |c| rollback(c, &data, id, index))
}

/// Forgets a snapshot and deletes its saved files.
#[tauri::command]
pub fn delete_snapshot(app: AppHandle, id: i64) -> AppResult<()> {
    let data = app.state::<DataDir>();
    db::with(&app, |c| c.execute("DELETE FROM snapshots WHERE id = ?1", [id]))?;
    let dir = root(&data).join(id.to_string());
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_rolls_back_an_update_and_an_addition() {
        let base = std::env::temp_dir().join(format!("fluxwb-snap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let inst = base.join("inst");
        fs::create_dir_all(inst.join("mods")).unwrap();
        fs::write(inst.join("mods/a-1.jar"), b"old").unwrap();
        let data = DataDir { current: base.join("data"), default: base.join("data"), fallback: false };
        let conn = crate::db::memory();
        conn.execute(
            "INSERT INTO instances (id, path, meta) VALUES (1, ?1, ?2)",
            (inst.to_string_lossy(), r#"{"name":"t","launcher":"manual"}"#),
        )
        .unwrap();

        let mut rec = Recorder::start(&conn, &data, 1, "Update").unwrap();
        rec.save(&inst, "mods/a-1.jar").unwrap();
        fs::remove_file(inst.join("mods/a-1.jar")).unwrap();
        fs::write(inst.join("mods/a-2.jar"), b"new").unwrap();
        let update = Entry {
            title: "A".into(),
            old: Some("mods/a-1.jar".into()),
            new: Some("mods/a-2.jar".into()),
            from_version: Some("1".into()),
            to_version: Some("2".into()),
            rolled_back: false,
        };
        rec.record(&conn, update).unwrap();
        fs::write(inst.join("mods/b.jar"), b"added").unwrap();
        let added =
            Entry { title: "B".into(), old: None, new: Some("mods/b.jar".into()), ..Default::default() };
        rec.record(&conn, added).unwrap();
        let id = rec.finish(&conn).unwrap().unwrap();

        rollback(&conn, &data, id, Some(1)).unwrap();
        assert!(!inst.join("mods/b.jar").exists());
        assert!(rollback(&conn, &data, id, Some(1)).is_err(), "already rolled back");

        rollback(&conn, &data, id, None).unwrap();
        assert_eq!(fs::read(inst.join("mods/a-1.jar")).unwrap(), b"old");
        assert!(!inst.join("mods/a-2.jar").exists());
        assert!(load(&conn, id).unwrap().1.iter().all(|e| e.rolled_back));

        let empty = Recorder::start(&conn, &data, 1, "Nothing").unwrap();
        assert_eq!(empty.finish(&conn).unwrap(), None);
    }
}
