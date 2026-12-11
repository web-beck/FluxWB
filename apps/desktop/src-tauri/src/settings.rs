use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::content::Source;
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::launch::options::LaunchOptions;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Release,
    Beta,
    Alpha,
}

impl Channel {
    pub const ALL: [Channel; 3] = [Channel::Release, Channel::Beta, Channel::Alpha];

    /// Modrinth's `version_type`.
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Release => "release",
            Channel::Beta => "beta",
            Channel::Alpha => "alpha",
        }
    }
}

/// Unknown or missing fields fall back to defaults, so older saved settings keep loading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub theme: Theme,
    pub download_concurrency: u8,
    pub allowed_channels: Vec<Channel>,
    pub auto_check_on_launch: bool,
    /// 0 = no scheduled checks.
    pub auto_check_hours: u32,
    /// Which card to keep when a project is on both Modrinth and CurseForge.
    pub prefer_source: Source,
    /// A system notification when a scheduled or launch check finds updates.
    pub notify_updates: bool,
    /// Custom colors over the theme, e.g. `accent` → `#3a8ef0`. Keys are in [`COLOR_KEYS`].
    pub colors: BTreeMap<String, String>,
    /// Launch defaults every instance inherits unless it sets its own.
    pub launch: LaunchOptions,
    pub world_backups: crate::worlds::BackupSettings,
}

/// The theme colors that can be overridden; each is the CSS variable `--<key>`.
pub const COLOR_KEYS: [&str; 8] = ["bg", "surface", "raised", "line", "fg", "muted", "accent", "danger"];

pub fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            download_concurrency: 4,
            allowed_channels: vec![Channel::Release],
            auto_check_on_launch: false,
            auto_check_hours: 0,
            prefer_source: Source::Modrinth,
            notify_updates: false,
            colors: BTreeMap::new(),
            launch: LaunchOptions::default(),
            world_backups: Default::default(),
        }
    }
}

impl Settings {
    fn validate(&self) -> AppResult<()> {
        if !(1..=16).contains(&self.download_concurrency) {
            return Err(AppError::Invalid("Download concurrency must be 1–16".into()));
        }
        if self.allowed_channels.is_empty() {
            return Err(AppError::Invalid("Allow at least one release channel".into()));
        }
        if self.prefer_source == Source::GitHub {
            return Err(AppError::Invalid("Prefer Modrinth or CurseForge".into()));
        }
        self.launch.validate()?;
        if !(1..=100).contains(&self.world_backups.keep) {
            return Err(AppError::Invalid("Keep 1–100 world backups".into()));
        }
        // The values end up in CSS, so only plain #rrggbb colors for known keys.
        for (key, value) in &self.colors {
            if !COLOR_KEYS.contains(&key.as_str()) || !is_hex_color(value) {
                return Err(AppError::Invalid(format!("Invalid color {key}: {value}")));
            }
        }
        Ok(())
    }
}

const KEY: &str = "settings";

pub fn load(conn: &Connection) -> AppResult<Settings> {
    let raw: Option<String> =
        conn.query_row("SELECT value FROM kv WHERE key = ?1", [KEY], |r| r.get(0)).optional()?;
    Ok(match raw {
        Some(s) => serde_json::from_str(&s)?,
        None => Settings::default(),
    })
}

pub fn save(conn: &Connection, settings: &Settings) -> AppResult<()> {
    settings.validate()?;
    conn.execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (KEY, serde_json::to_string(settings)?),
    )?;
    Ok(())
}

#[tauri::command]
pub fn get_settings(db: State<Db>) -> AppResult<Settings> {
    load(&db.0.lock().unwrap())
}

#[tauri::command]
pub fn save_settings(db: State<Db>, settings: Settings) -> AppResult<Settings> {
    save(&db.0.lock().unwrap(), &settings)?;
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_then_roundtrip() {
        let conn = crate::db::memory();
        assert_eq!(load(&conn).unwrap(), Settings::default());
        let s = Settings {
            theme: Theme::Light,
            allowed_channels: vec![Channel::Release, Channel::Beta],
            ..Default::default()
        };
        save(&conn, &s).unwrap();
        assert_eq!(load(&conn).unwrap(), s);
    }

    #[test]
    fn rejects_invalid() {
        let conn = crate::db::memory();
        assert!(save(&conn, &Settings { download_concurrency: 0, ..Default::default() }).is_err());
        assert!(save(&conn, &Settings { allowed_channels: vec![], ..Default::default() }).is_err());
        let colors = |k: &str, v: &str| Settings {
            colors: BTreeMap::from([(k.to_string(), v.to_string())]),
            ..Default::default()
        };
        assert!(save(&conn, &colors("accent", "#3A8ef0")).is_ok());
        assert!(save(&conn, &colors("accent", "red; x: y")).is_err());
        assert!(save(&conn, &colors("accent", "#3a8ef")).is_err());
        assert!(save(&conn, &colors("font", "#3a8ef0")).is_err());
    }

    #[test]
    fn partial_json_uses_defaults() {
        let s: Settings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(s, Settings { theme: Theme::Light, ..Default::default() });
    }
}
