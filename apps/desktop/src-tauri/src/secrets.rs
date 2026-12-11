//! API keys live only in the OS keychain. The frontend can set or clear them and ask
//! whether one is stored, but never reads a value back.

use keyring::Entry;
use serde::Serialize;

use crate::error::{AppError, AppResult};

pub const SERVICE: &str = "dev.fluxwb.app";
const NAMES: &[&str] = &["curseforge", "github"];

fn entry(name: &str) -> AppResult<Entry> {
    if !NAMES.contains(&name) {
        return Err(AppError::Invalid(format!("unknown secret '{name}'")));
    }
    Ok(Entry::new(SERVICE, name)?)
}

pub fn get(name: &str) -> AppResult<Option<String>> {
    match entry(name)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[derive(Serialize)]
pub struct SecretStatus {
    curseforge: bool,
    github: bool,
}

#[tauri::command]
pub fn secret_status() -> AppResult<SecretStatus> {
    Ok(SecretStatus { curseforge: get("curseforge")?.is_some(), github: get("github")?.is_some() })
}

#[tauri::command]
pub fn set_secret(name: String, value: String) -> AppResult<()> {
    let value = value.trim();
    if value.is_empty() {
        return Err(AppError::Invalid("Key is empty".into()));
    }
    Ok(entry(&name)?.set_password(value)?)
}

#[tauri::command]
pub fn clear_secret(name: String) -> AppResult<()> {
    match entry(&name)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

// Windows Credential Manager caps a secret at 2560 bytes (UTF-16), and Microsoft
// refresh tokens can be longer, so they're stored in chunks plus a count.
const CHUNK: usize = 1000;

fn long_entry(key: &str, part: Option<usize>) -> AppResult<Entry> {
    let name = match part {
        Some(i) => format!("{key}:{i}"),
        None => key.to_string(),
    };
    Ok(Entry::new(SERVICE, &name)?)
}

fn chunk_count(key: &str) -> AppResult<usize> {
    match long_entry(key, None)?.get_password() {
        Ok(n) => Ok(n.parse().unwrap_or(0)),
        Err(keyring::Error::NoEntry) => Ok(0),
        Err(e) => Err(e.into()),
    }
}

/// Removes a secret stored with `save_long`.
pub fn delete_long(key: &str) -> AppResult<()> {
    let n = chunk_count(key)?;
    for i in 0..n {
        match long_entry(key, Some(i))?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(e) => return Err(e.into()),
        }
    }
    match long_entry(key, None)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Stores a secret too long for one keychain entry (e.g. a Microsoft refresh token).
pub fn save_long(key: &str, token: &str) -> AppResult<()> {
    delete_long(key)?;
    let chars: Vec<char> = token.chars().collect();
    let parts: Vec<String> = chars.chunks(CHUNK).map(|c| c.iter().collect()).collect();
    for (i, p) in parts.iter().enumerate() {
        long_entry(key, Some(i))?.set_password(p)?;
    }
    // The count last, so a half-written token reads as missing rather than corrupt.
    long_entry(key, None)?.set_password(&parts.len().to_string())?;
    Ok(())
}

/// Reads a secret stored with `save_long`; None if missing or half-written.
pub fn load_long(key: &str) -> AppResult<Option<String>> {
    let n = chunk_count(key)?;
    if n == 0 {
        return Ok(None);
    }
    let mut out = String::new();
    for i in 0..n {
        match long_entry(key, Some(i))?.get_password() {
            Ok(p) => out.push_str(&p),
            Err(keyring::Error::NoEntry) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_unknown_names() {
        assert!(super::entry("aws").is_err());
    }
}
