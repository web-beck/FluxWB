//! A log of what the app did (requests, file changes, errors) for the Logs view and bug
//! reports. Never holds secrets: API keys travel in headers, which aren't logged.

use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::datadir::DataDir;
use crate::db;
use crate::error::AppResult;
use crate::{instances, secrets, settings};

// shortcut: memory only, so a crash loses it; write to a rotating file if reports need older history.
const MAX: usize = 1000;
static LOG: LazyLock<Mutex<VecDeque<Line>>> = LazyLock::new(Default::default);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    /// Milliseconds since the Unix epoch.
    at: i64,
    level: &'static str,
    message: String,
}

fn push(level: &'static str, message: String) {
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let mut log = LOG.lock().unwrap();
    if log.len() == MAX {
        log.pop_front();
    }
    log.push_back(Line { at, level, message });
}

pub fn info(message: impl Into<String>) {
    push("info", message.into());
}

pub fn error(message: impl Into<String>) {
    push("error", message.into());
}

#[tauri::command]
pub fn get_logs() -> Vec<Line> {
    LOG.lock().unwrap().iter().cloned().collect()
}

/// Version, platform, settings (no keys, only whether they're set) and recent log lines,
/// to paste into a bug report.
#[tauri::command]
pub fn debug_info(app: AppHandle) -> AppResult<String> {
    let (settings, instances) =
        db::with(&app, |c| AppResult::Ok((settings::load(c)?, instances::count(c)?)))?;
    let keys = (secrets::get("curseforge")?.is_some(), secrets::get("github")?.is_some());
    let data = &app.state::<DataDir>().current;
    let mut out = format!(
        "FluxWB {}\nOS: {} {}\nData folder: {}\nInstances: {instances}\nCurseForge key: {}\nGitHub token: {}\nSettings: {}\n\nRecent log:\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        data.display(),
        if keys.0 { "set" } else { "not set" },
        if keys.1 { "set" } else { "not set" },
        serde_json::to_string(&settings)?,
    );
    let log = LOG.lock().unwrap();
    for l in log.iter().rev().take(200).collect::<Vec<_>>().into_iter().rev() {
        out.push_str(&format!("{} {:5} {}\n", l.at, l.level, l.message));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_the_newest_lines() {
        for n in 0..super::MAX + 5 {
            super::info(format!("line {n}"));
        }
        let lines = super::get_logs();
        assert_eq!(lines.len(), super::MAX);
        assert_eq!(lines.last().unwrap().message, format!("line {}", super::MAX + 4));
    }
}
