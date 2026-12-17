//! Tells FluxWB friends what this computer is doing: in the launcher, or playing which instance
//! (and server). Sent every 30 s while signed in to a FluxWB account, and right away when a
//! game starts or stops. The server treats a missing report as offline.

use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::json;
use tauri::AppHandle;
use tokio::sync::Notify;

use crate::cloud;

#[derive(Clone)]
pub struct Activity {
    pub instance: String,
    pub mc_version: Option<String>,
    pub loader: Option<String>,
    pub server: Option<String>,
}

static PLAYING: LazyLock<Mutex<BTreeMap<i64, Activity>>> = LazyLock::new(Default::default);
static NUDGE: LazyLock<Notify> = LazyLock::new(Notify::new);
const EVERY: Duration = Duration::from_secs(30);

/// Sends a report now instead of at the next tick.
pub fn nudge() {
    NUDGE.notify_one();
}

pub fn playing(instance_id: i64, a: Activity) {
    PLAYING.lock().unwrap().insert(instance_id, a);
    nudge();
}

/// The server address friends may see: named public servers only. An IP address or a local name
/// could point at someone's home, so those aren't shared.
pub fn shareable_server(address: &str) -> Option<String> {
    let (host, _) = crate::servers::split_address(address).ok()?;
    let host = host.to_ascii_lowercase();
    let local = host.parse::<std::net::IpAddr>().is_ok()
        || !host.contains('.')
        || [".local", ".lan", ".home", ".internal", ".localhost"].iter().any(|s| host.ends_with(s));
    (!local).then(|| address.trim().to_string())
}

pub fn stopped(instance_id: i64) {
    PLAYING.lock().unwrap().remove(&instance_id);
    nudge();
}

fn report() -> serde_json::Value {
    // With two games open, the one started last is shown.
    match PLAYING.lock().unwrap().values().last().cloned() {
        Some(a) => json!({
            "status": "in_game",
            "instance": a.instance,
            "mcVersion": a.mc_version,
            "loader": a.loader,
            "server": a.server,
        }),
        None => json!({ "status": "online" }),
    }
}

/// Starts the reporting loop for the app's lifetime.
pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            if cloud::signed_in(&app) {
                // Offline or signed out on the server: try again at the next tick.
                let _ = cloud::send_presence(&app, &report()).await;
            }
            let _ = tokio::time::timeout(EVERY, NUDGE.notified()).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_named_public_servers_are_shared() {
        assert_eq!(shareable_server("mc.hypixel.net").as_deref(), Some("mc.hypixel.net"));
        assert_eq!(shareable_server("play.example.org:25570").as_deref(), Some("play.example.org:25570"));
        for private in
            ["192.168.1.20", "203.0.113.5:25565", "[::1]:25565", "localhost", "box.local", "nas.lan"]
        {
            assert_eq!(shareable_server(private), None, "{private}");
        }
    }

    #[test]
    fn reports_the_latest_game_or_the_launcher() {
        assert_eq!(report()["status"], "online");
        let a = |name: &str| Activity {
            instance: name.into(),
            mc_version: Some("26.4".into()),
            loader: None,
            server: None,
        };
        playing(-1, a("First"));
        playing(-2, a("Second"));
        // Keys sort -2 before -1, so "last" is the higher id; either way one game shows.
        assert_eq!(report()["status"], "in_game");
        stopped(-1);
        stopped(-2);
        assert_eq!(report()["status"], "online");
    }
}
