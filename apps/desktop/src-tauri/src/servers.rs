//! The multiplayer server list (`servers.dat`, which the game reads too) and live status
//! through the Server List Ping protocol.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::AppHandle;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::error::{AppError, AppResult};
use crate::nbt::{self, Tag};
use crate::{db, instances};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    name: String,
    address: String,
    icon: Option<String>,
}

/// One row of an edited list. `index` is the row's place in the list as it was read, so
/// tags FluxWB doesn't edit (the icon, resource pack choice) stay with it; None for a new row.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerEdit {
    name: String,
    address: String,
    index: Option<usize>,
}

fn servers_dat(app: &AppHandle, instance_id: i64) -> AppResult<PathBuf> {
    Ok(db::with(app, |c| instances::path_of(c, instance_id))?.join("servers.dat"))
}

fn read_entries(path: &PathBuf) -> AppResult<Vec<Tag>> {
    match fs::read(path) {
        Ok(bytes) => Ok(nbt::read(&bytes)?
            .get("servers")
            .and_then(Tag::as_list)
            .map(<[Tag]>::to_vec)
            .unwrap_or_default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

#[tauri::command]
pub fn list_servers(app: AppHandle, instance_id: i64) -> AppResult<Vec<Server>> {
    let entries = read_entries(&servers_dat(&app, instance_id)?)?;
    Ok(entries
        .iter()
        .map(|t| Server {
            name: t.get("name").and_then(Tag::as_str).unwrap_or("Minecraft Server").to_string(),
            address: t.get("ip").and_then(Tag::as_str).unwrap_or_default().to_string(),
            icon: t.get("icon").and_then(Tag::as_str).map(|b| format!("data:image/png;base64,{b}")),
        })
        .collect())
}

fn apply_edits(old: &[Tag], list: &[ServerEdit]) -> AppResult<Vec<Tag>> {
    list.iter()
        .map(|e| {
            let address = e.address.trim();
            if address.is_empty() || address.len() > 255 || address.contains(char::is_whitespace) {
                return Err(AppError::Invalid(format!("'{address}' isn't a server address")));
            }
            let mut tag = e.index.and_then(|i| old.get(i)).cloned().unwrap_or(Tag::Compound(Vec::new()));
            // A changed address is a different server: its saved icon no longer applies.
            if tag.get("ip").and_then(Tag::as_str) != Some(address)
                && let Tag::Compound(entries) = &mut tag
            {
                entries.retain(|(k, _)| k != "icon");
            }
            let name = match e.name.trim() {
                "" => "Minecraft Server",
                n => n,
            };
            tag.set("name", Tag::String(name.to_string()));
            tag.set("ip", Tag::String(address.to_string()));
            Ok(tag)
        })
        .collect()
}

#[tauri::command]
pub fn save_servers(app: AppHandle, instance_id: i64, list: Vec<ServerEdit>) -> AppResult<()> {
    let path = servers_dat(&app, instance_id)?;
    let entries = apply_edits(&read_entries(&path)?, &list)?;
    let root = Tag::Compound(vec![("servers".into(), Tag::List(10, entries))]);
    let tmp = path.with_extension("dat.fluxwb-part");
    fs::write(&tmp, nbt::write(&root))?;
    Ok(fs::rename(tmp, path)?)
}

// --- Server List Ping ---

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// The MOTD as the server sent it: a string with § codes or a JSON text component.
    motd: Value,
    version: Option<String>,
    protocol: Option<i64>,
    online: Option<i64>,
    max: Option<i64>,
    /// Some of the online players' names.
    sample: Vec<String>,
    favicon: Option<String>,
    latency_ms: Option<u64>,
}

const DEFAULT_PORT: u16 = 25565;
const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_PACKET: usize = 2 * 1024 * 1024;

/// `host`, `host:port`, `[v6]` or `[v6]:port`.
// shortcut: no SRV lookup (`_minecraft._tcp`), so servers that rely on one need their port typed; add a DNS resolver if users hit it.
pub(crate) fn split_address(address: &str) -> AppResult<(String, u16)> {
    let bad = || AppError::Invalid(format!("'{address}' isn't a server address"));
    let address = address.trim();
    let (host, port) = if let Some(rest) = address.strip_prefix('[') {
        let (host, after) = rest.split_once(']').ok_or_else(bad)?;
        // Brackets hold an IPv6 address, followed by nothing or a port.
        if host.parse::<std::net::Ipv6Addr>().is_err() || !(after.is_empty() || after.starts_with(':')) {
            return Err(bad());
        }
        (host, after.strip_prefix(':'))
    } else {
        match address.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => (h, Some(p)),
            _ => (address, None),
        }
    };
    let port = port.map_or(Ok(DEFAULT_PORT), |p| p.parse().map_err(|_| bad()))?;
    // Host names and IP literals only: addresses can come from friends and end up as game
    // arguments, so nothing that could pass for an option (a leading '-') or carry spaces.
    let plain = host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c));
    if host.is_empty() || host.starts_with('-') || !plain { Err(bad()) } else { Ok((host.to_string(), port)) }
}

fn varint(out: &mut Vec<u8>, v: i32) {
    let mut v = v as u32;
    loop {
        if v & !0x7f == 0 {
            out.push(v as u8);
            return;
        }
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
}

fn packet(id: i32, body: &[u8]) -> Vec<u8> {
    let mut inner = Vec::new();
    varint(&mut inner, id);
    inner.extend(body);
    let mut out = Vec::new();
    varint(&mut out, inner.len() as i32);
    out.extend(inner);
    out
}

async fn read_varint(s: &mut TcpStream) -> AppResult<i32> {
    let mut v: u32 = 0;
    for i in 0..5 {
        let b = s.read_u8().await?;
        v |= u32::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(v as i32);
        }
    }
    Err(AppError::Invalid("The server sent a broken reply".into()))
}

fn take_varint(buf: &mut &[u8]) -> Option<i32> {
    let mut v: u32 = 0;
    for i in 0..5 {
        let (&b, rest) = buf.split_first()?;
        *buf = rest;
        v |= u32::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Some(v as i32);
        }
    }
    None
}

async fn read_packet(s: &mut TcpStream) -> AppResult<Vec<u8>> {
    let len = usize::try_from(read_varint(s).await?).unwrap_or(usize::MAX);
    if len == 0 || len > MAX_PACKET {
        return Err(AppError::Invalid("The server sent a broken reply".into()));
    }
    let mut buf = vec![0; len];
    s.read_exact(&mut buf).await?;
    Ok(buf)
}

async fn ping(host: &str, port: u16) -> AppResult<Status> {
    let mut s = TcpStream::connect((host, port)).await?;
    let mut hs = Vec::new();
    varint(&mut hs, -1); // protocol: "just asking"
    varint(&mut hs, host.len() as i32);
    hs.extend(host.as_bytes());
    hs.extend(port.to_be_bytes());
    varint(&mut hs, 1); // next state: status
    s.write_all(&packet(0, &hs)).await?;
    s.write_all(&packet(0, &[])).await?;

    let buf = read_packet(&mut s).await?;
    let mut rest = &buf[..];
    let broken = || AppError::Invalid("The server sent a broken reply".into());
    if take_varint(&mut rest) != Some(0) {
        return Err(broken());
    }
    let len = usize::try_from(take_varint(&mut rest).ok_or_else(broken)?).map_err(|_| broken())?;
    let json: Value = serde_json::from_slice(rest.get(..len).ok_or_else(broken)?)?;

    // Latency: some servers close instead of answering the ping, which is fine.
    let sent = Instant::now();
    let latency = async {
        s.write_all(&packet(1, &42i64.to_be_bytes())).await?;
        read_packet(&mut s).await?;
        AppResult::Ok(sent.elapsed().as_millis() as u64)
    }
    .await
    .ok();
    Ok(status(&json, latency))
}

fn status(json: &Value, latency_ms: Option<u64>) -> Status {
    let players = json.get("players");
    let int = |v: Option<&Value>| v.and_then(Value::as_i64);
    Status {
        motd: json.get("description").cloned().unwrap_or(Value::String(String::new())),
        version: json.pointer("/version/name").and_then(Value::as_str).map(str::to_string),
        protocol: int(json.pointer("/version/protocol")),
        online: int(players.and_then(|p| p.get("online"))),
        max: int(players.and_then(|p| p.get("max"))),
        sample: players
            .and_then(|p| p.get("sample"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|p| p.get("name")?.as_str()).map(plain_codes).take(12).collect())
            .unwrap_or_default(),
        // Only PNG data URLs reach the UI.
        favicon: json
            .get("favicon")
            .and_then(Value::as_str)
            .filter(|f| f.starts_with("data:image/png;base64,") && f.len() < 256 * 1024)
            .map(str::to_string),
        latency_ms,
    }
}

#[tauri::command]
pub async fn ping_server(address: String) -> AppResult<Status> {
    let (host, port) = split_address(&address)?;
    tokio::time::timeout(TIMEOUT, ping(&host, port))
        .await
        .map_err(|_| AppError::Invalid("The server didn't answer".into()))?
        .map_err(|e| match e {
            AppError::Io(_) => AppError::Invalid("Can't reach the server".into()),
            e => e,
        })
}

/// Text with `§` formatting codes removed.
fn plain_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// A text component (string, `{text, extra}` object or array) as plain text.
pub fn plain_text(v: &Value) -> String {
    fn walk(v: &Value, out: &mut String) {
        match v {
            Value::String(s) => out.push_str(s),
            Value::Array(items) => items.iter().for_each(|i| walk(i, out)),
            Value::Object(o) => {
                if let Some(t) = o.get("text").or_else(|| o.get("translate")) {
                    walk(t, out);
                }
                if let Some(extra) = o.get("extra") {
                    walk(extra, out);
                }
            }
            _ => {}
        }
    }
    let mut out = String::new();
    walk(v, &mut out);
    plain_codes(&out)
}

/// Whether the game takes `--quickPlay…` arguments (1.20 and newer).
pub fn has_quick_play(v: &crate::launch::meta::Version) -> bool {
    v.arguments
        .as_ref()
        .is_some_and(|a| a.game.iter().any(|x| x.to_string().contains("quickPlayMultiplayer")))
}

/// A starred server and the instance it's joined with.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Favorite {
    instance_id: i64,
    name: String,
    address: String,
}

#[tauri::command]
pub fn list_favorite_servers(app: AppHandle) -> AppResult<Vec<Favorite>> {
    db::with(&app, |c| {
        let mut st = c.prepare(
            "SELECT instance_id, name, address FROM favorite_servers
             WHERE instance_id IN (SELECT id FROM instances) ORDER BY added_at",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Favorite { instance_id: r.get(0)?, name: r.get(1)?, address: r.get(2)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    })
}

#[tauri::command]
pub fn set_favorite_server(
    app: AppHandle,
    instance_id: i64,
    name: String,
    address: String,
    favorite: bool,
) -> AppResult<()> {
    db::with(&app, |c| {
        if favorite {
            split_address(&address)?;
            c.execute(
                "INSERT INTO favorite_servers (instance_id, address, name, added_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (instance_id, address) DO UPDATE SET name = excluded.name",
                (instance_id, &address, &name, crate::util::now()),
            )?;
        } else {
            c.execute(
                "DELETE FROM favorite_servers WHERE instance_id = ?1 AND address = ?2",
                (instance_id, &address),
            )?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn addresses_split_into_host_and_port() {
        assert_eq!(split_address("play.example.net").unwrap(), ("play.example.net".into(), 25565));
        assert_eq!(split_address("1.2.3.4:25570").unwrap(), ("1.2.3.4".into(), 25570));
        assert_eq!(split_address("[::1]:7").unwrap(), ("::1".into(), 7));
        assert_eq!(split_address("::1").unwrap(), ("::1".into(), 25565));
        assert!(split_address("host:abc").is_err() && split_address(":1").is_err());
        for odd in [
            "[evil.example] other.example",
            "[::1]junk",
            "[evil.example]:25565",
            "--demo",
            "-x.example",
            "a b.example",
            "evil.example --demo",
            "x\n.example",
        ] {
            assert!(split_address(odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn edits_keep_unknown_tags_and_drop_stale_icons() {
        let old = vec![Tag::Compound(vec![
            ("name".into(), Tag::String("A".into())),
            ("ip".into(), Tag::String("a.net".into())),
            ("icon".into(), Tag::String("AAA".into())),
            ("acceptTextures".into(), Tag::Byte(1)),
        ])];
        let kept = apply_edits(
            &old,
            &[ServerEdit { name: "Renamed".into(), address: "a.net".into(), index: Some(0) }],
        )
        .unwrap();
        assert_eq!(kept[0].get("icon").and_then(Tag::as_str), Some("AAA"));
        assert_eq!(kept[0].get("acceptTextures"), Some(&Tag::Byte(1)));
        let moved =
            apply_edits(&old, &[ServerEdit { name: " ".into(), address: "b.net".into(), index: Some(0) }])
                .unwrap();
        assert!(moved[0].get("icon").is_none());
        assert_eq!(moved[0].get("name").and_then(Tag::as_str), Some("Minecraft Server"));
        assert!(
            apply_edits(&old, &[ServerEdit { name: "x".into(), address: "a b".into(), index: None }])
                .is_err()
        );
    }

    #[test]
    fn text_components_become_plain_text() {
        let v = serde_json::json!({"text": "§aHi ", "extra": [{"text": "there", "bold": true}, "!"]});
        assert_eq!(plain_text(&v), "Hi there!");
    }

    #[test]
    fn pings_a_server() {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(pings());
    }

    async fn pings() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let hs = read_packet(&mut s).await.unwrap();
            assert_eq!(hs[0], 0, "handshake");
            assert_eq!(*hs.last().unwrap(), 1, "status state");
            read_packet(&mut s).await.unwrap();
            let json = r#"{"version":{"name":"1.21.4","protocol":769},"players":{"max":20,"online":3,"sample":[{"name":"§cAlex"}]},"description":{"text":"Hello"},"favicon":"data:text/html,x"}"#;
            let mut body = Vec::new();
            varint(&mut body, json.len() as i32);
            body.extend(json.as_bytes());
            s.write_all(&packet(0, &body)).await.unwrap();
            let ping = read_packet(&mut s).await.unwrap();
            s.write_all(&packet(1, &ping[1..])).await.unwrap();
        });
        let st = ping("127.0.0.1", port).await.unwrap();
        assert_eq!(st.version.as_deref(), Some("1.21.4"));
        assert_eq!((st.online, st.max), (Some(3), Some(20)));
        assert_eq!(st.sample, ["Alex"]);
        assert_eq!(st.favicon, None, "non-PNG favicons are dropped");
        assert!(st.latency_ms.is_some());
    }
}
