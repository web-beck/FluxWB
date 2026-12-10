//! Presets: named sets of projects (e.g. "performance pack") that can be installed into
//! any instance, with versions resolved for that instance by the install plan.

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::content::Source;
use crate::db::Db;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetItem {
    source: Source,
    project_id: String,
    title: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    id: i64,
    name: String,
    items: Vec<PresetItem>,
}

#[tauri::command]
pub fn list_presets(db: State<Db>) -> AppResult<Vec<Preset>> {
    let conn = db.0.lock().unwrap();
    let mut stmt = conn.prepare("SELECT id, name, items FROM presets ORDER BY name COLLATE NOCASE")?;
    let rows =
        stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (id, name, items) = row?;
        out.push(Preset { id, name, items: serde_json::from_str(&items)? });
    }
    Ok(out)
}

/// Saves under `name`, replacing a preset of the same name. GitHub projects are left
/// out: they're installed from a release, not resolved by version.
#[tauri::command]
pub fn save_preset(db: State<Db>, name: String, items: Vec<PresetItem>) -> AppResult<()> {
    let name = name.trim();
    let items: Vec<PresetItem> = items.into_iter().filter(|i| i.source != Source::GitHub).collect();
    if name.is_empty() {
        return Err(AppError::Invalid("Give the preset a name".into()));
    }
    if items.is_empty() {
        return Err(AppError::Invalid("Pick mods found on Modrinth or CurseForge".into()));
    }
    db.0.lock().unwrap().execute(
        "INSERT INTO presets (name, items) VALUES (?1, ?2) ON CONFLICT (name) DO UPDATE SET items = excluded.items",
        (name, serde_json::to_string(&items)?),
    )?;
    Ok(())
}

#[tauri::command]
pub fn delete_preset(db: State<Db>, id: i64) -> AppResult<()> {
    db.0.lock().unwrap().execute("DELETE FROM presets WHERE id = ?1", [id])?;
    Ok(())
}
