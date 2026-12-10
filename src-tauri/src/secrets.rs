//! API keys live only in the OS keychain. The frontend can set or clear them and ask
//! whether one is stored, but never reads a value back.

use keyring::Entry;
use serde::Serialize;

use crate::error::{AppError, AppResult};

const SERVICE: &str = "dev.fluxwb.app";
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
    Ok(SecretStatus {
        curseforge: get("curseforge")?.is_some(),
        github: get("github")?.is_some(),
    })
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

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_unknown_names() {
        assert!(super::entry("aws").is_err());
    }
}
