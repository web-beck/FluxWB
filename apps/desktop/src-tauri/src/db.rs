use std::path::Path;
use std::sync::Mutex;

use rusqlite::Connection;
use tauri::{AppHandle, Manager};

use crate::error::AppResult;

pub struct Db(pub Mutex<Connection>);

/// Runs `f` with the database locked; the lock is released before any `.await`.
pub fn with<T>(app: &AppHandle, f: impl FnOnce(&Connection) -> T) -> T {
    let db = app.state::<Db>();
    let conn = db.0.lock().unwrap();
    f(&conn)
}

/// Each entry upgrades the schema by one version; never edit a shipped entry, append a new one.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    "CREATE TABLE instances (
        id INTEGER PRIMARY KEY,
        path TEXT NOT NULL UNIQUE,
        meta TEXT NOT NULL,
        meta_locked INTEGER NOT NULL DEFAULT 0
    );",
    // Hashes and jar metadata per file path, reused while size and mtime are unchanged.
    "CREATE TABLE file_cache (
        path TEXT PRIMARY KEY,
        size INTEGER NOT NULL,
        mtime INTEGER NOT NULL,
        sha1 TEXT NOT NULL,
        sha512 TEXT NOT NULL,
        fingerprint INTEGER NOT NULL,
        jar TEXT
    );
    -- What a content source knows about a file hash; remote is NULL when unknown.
    CREATE TABLE remote_cache (
        sha1 TEXT PRIMARY KEY,
        remote TEXT,
        checked_at INTEGER NOT NULL
    );",
    // Per-mod update preferences, and the record of every batch of file changes that can be
    // rolled back (the replaced files themselves live in <data dir>/snapshots/<id>/).
    "CREATE TABLE content_prefs (
        instance_id INTEGER NOT NULL,
        project_id TEXT NOT NULL,
        pinned INTEGER NOT NULL DEFAULT 0,
        channel TEXT,
        PRIMARY KEY (instance_id, project_id)
    );
    CREATE TABLE snapshots (
        id INTEGER PRIMARY KEY,
        instance_id INTEGER NOT NULL,
        created_at INTEGER NOT NULL,
        label TEXT NOT NULL,
        entries TEXT NOT NULL
    );",
    // Files linked by the user to GitHub release assets (by file hash), and the asset name
    // pattern chosen for a repo in an instance.
    "CREATE TABLE github_links (
        sha1 TEXT PRIMARY KEY,
        repo TEXT NOT NULL,
        version_id TEXT NOT NULL,
        tag TEXT NOT NULL,
        prerelease INTEGER NOT NULL,
        published_at TEXT NOT NULL
    );
    CREATE TABLE github_patterns (
        instance_id INTEGER NOT NULL,
        repo TEXT NOT NULL,
        pattern TEXT NOT NULL,
        PRIMARY KEY (instance_id, repo)
    );",
    // Saved instance sync setups.
    "CREATE TABLE sync_profiles (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        spec TEXT NOT NULL
    );",
    // Named sets of projects to install into any instance.
    "CREATE TABLE presets (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        items TEXT NOT NULL
    );",
    // Minecraft accounts (no secrets: refresh tokens are in the OS keychain).
    "CREATE TABLE accounts (
        uuid TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        skin_url TEXT,
        skin_variant TEXT,
        needs_login INTEGER NOT NULL DEFAULT 0,
        added_at INTEGER NOT NULL
    );",
    // The Skin Studio library: normalized 64x64 PNGs, plus a history of applied skins.
    "CREATE TABLE skins (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        model TEXT NOT NULL,
        tags TEXT NOT NULL DEFAULT '[]',
        kind TEXT NOT NULL,
        sha1 TEXT NOT NULL,
        png BLOB NOT NULL,
        created_at INTEGER NOT NULL,
        UNIQUE (kind, sha1)
    );",
    // Launch options and playtime per instance (launcher milestone 7).
    "ALTER TABLE instances ADD COLUMN options TEXT NOT NULL DEFAULT '{}';
     ALTER TABLE instances ADD COLUMN playtime INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE instances ADD COLUMN last_played INTEGER;",
    // An icon the user picked, as a data URL; it wins over the launcher's own icon.
    "ALTER TABLE instances ADD COLUMN custom_icon TEXT;",
    // Servers starred for the Home screen, with the instance to join them with.
    "CREATE TABLE favorite_servers (
        instance_id INTEGER NOT NULL,
        address TEXT NOT NULL,
        name TEXT NOT NULL,
        added_at INTEGER NOT NULL,
        PRIMARY KEY (instance_id, address)
    );",
];

pub fn open(path: &Path) -> AppResult<Connection> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    migrate(&conn)?;
    Ok(conn)
}

pub fn migrate(conn: &Connection) -> AppResult<()> {
    let current: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        conn.execute_batch(&format!("BEGIN; {sql} PRAGMA user_version = {}; COMMIT;", i + 1))?;
    }
    Ok(())
}

#[cfg(test)]
pub fn memory() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    migrate(&conn).unwrap();
    conn
}

#[cfg(test)]
mod tests {
    #[test]
    fn migrate_is_idempotent() {
        let conn = super::memory();
        super::migrate(&conn).unwrap();
        let v: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v as usize, super::MIGRATIONS.len());
    }
}
