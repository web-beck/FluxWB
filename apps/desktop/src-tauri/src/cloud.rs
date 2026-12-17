//! FluxWB account sign-in from the desktop app, through the FluxWB website. The browser
//! does the sign-in; the site hands a one-time code back to a 127.0.0.1 port this app
//! listens on, bound to a PKCE challenge so only this app can redeem it. The refresh
//! token lives in the OS keychain, the access token in memory.

use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::{Response, StatusCode};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::accounts::api_base;
use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::http::{self, CLIENT};
use crate::jobs::Job;
use crate::{logs, secrets, util};

const REFRESH_KEY: &str = "fluxwb-cloud";
const USER_KEY: &str = "cloud_user";
const SIGN_IN_TIMEOUT_SECS: i64 = 10 * 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudUser {
    id: String,
    email: String,
    name: Option<String>,
    picture: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_in: i64,
    #[serde(default)]
    user: Option<CloudUser>,
}

fn expired() -> AppError {
    AppError::Invalid("Your FluxWB session expired. Sign in again.".into())
}

fn random(bytes: usize) -> AppResult<String> {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).map_err(|e| AppError::Invalid(format!("No secure randomness available: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(b))
}

/// PKCE S256 challenge for a verifier (RFC 7636).
fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The code from `GET /callback?code=…&state=… HTTP/1.1`, if the state matches.
fn parse_callback(request_line: &str, state: &str) -> Option<String> {
    let mut parts = request_line.split_whitespace();
    let (method, target) = (parts.next()?, parts.next()?);
    if method != "GET" || !target.starts_with("/callback?") {
        return None;
    }
    let url = reqwest::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    let get = |k: &str| url.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    (get("state")? == state).then(|| get("code")).flatten().filter(|c| !c.is_empty())
}

/// Answers requests on `listener` until the browser brings back the code for `state`.
async fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    cancelled: impl Fn() -> bool,
    deadline: i64,
) -> AppResult<String> {
    loop {
        if cancelled() {
            return Err(AppError::Cancelled);
        }
        if util::now() > deadline {
            return Err(AppError::Invalid("Sign-in took too long. Try again.".into()));
        }
        let Ok(Ok((mut stream, _))) = tokio::time::timeout(Duration::from_secs(1), listener.accept()).await
        else {
            continue;
        };
        let mut buf = vec![0u8; 8192];
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(0);
        let head = String::from_utf8_lossy(&buf[..n]);
        let code = parse_callback(head.lines().next().unwrap_or(""), state);
        let (status, body) = match code {
            Some(_) => (
                "200 OK",
                "<!doctype html><meta charset=utf-8><title>FluxWB</title><body style=\"font:16px system-ui;background:#0f1115;color:#e6e8ee;padding:3rem\"><h1>You're signed in</h1><p>You can close this tab and go back to FluxWB.</p>",
            ),
            None => ("404 Not Found", ""),
        };
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(reply.as_bytes()).await;
        if let Some(code) = code {
            return Ok(code);
        }
    }
}

async fn exchange(base: &str, code: &str, verifier: &str, device: &str) -> AppResult<Tokens> {
    let res = CLIENT
        .post(format!("{base}/api/v1/session/exchange"))
        .json(&json!({ "code": code, "verifier": verifier, "deviceName": device }))
        .send()
        .await?;
    http::log_response(&res);
    if res.status() == StatusCode::BAD_REQUEST {
        return Err(AppError::Invalid("That sign-in link expired or was already used. Try again.".into()));
    }
    Ok(http::check(res).await?.json().await?)
}

/// New tokens for a refresh token, or None when the session has ended.
async fn refresh(base: &str, refresh_token: &str) -> AppResult<Option<Tokens>> {
    let res = CLIENT
        .post(format!("{base}/api/v1/session/refresh"))
        .json(&json!({ "refreshToken": refresh_token }))
        .send()
        .await?;
    http::log_response(&res);
    if res.status() == StatusCode::UNAUTHORIZED {
        return Ok(None);
    }
    Ok(Some(http::check(res).await?.json().await?))
}

/// The access token in memory, with its expiry.
static ACCESS: Mutex<Option<(String, i64)>> = Mutex::new(None);
// The site rotates refresh tokens and treats reuse as theft, so refreshes must never overlap.
static REFRESHING: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);

fn stored_user(conn: &Connection) -> AppResult<Option<CloudUser>> {
    let raw: Option<String> =
        conn.query_row("SELECT value FROM kv WHERE key = ?1", [USER_KEY], |r| r.get(0)).optional()?;
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
}

fn keep(app: &AppHandle, t: &Tokens) -> AppResult<()> {
    secrets::save_long(REFRESH_KEY, &t.refresh_token)?;
    *ACCESS.lock().unwrap() = Some((t.access_token.clone(), util::now() + t.expires_in));
    if let Some(u) = &t.user {
        db::with(app, |c| {
            c.execute(
                "INSERT OR REPLACE INTO kv (key, value) VALUES (?1, ?2)",
                (USER_KEY, serde_json::to_string(u)?),
            )?;
            AppResult::Ok(())
        })?;
    }
    Ok(())
}

/// Forgets the session on this computer.
fn forget(app: &AppHandle) -> AppResult<()> {
    *ACCESS.lock().unwrap() = None;
    secrets::delete_long(REFRESH_KEY)?;
    db::with(app, |c| c.execute("DELETE FROM kv WHERE key = ?1", [USER_KEY]))?;
    Ok(())
}

/// A valid access token, refreshing when it's within a minute of expiring (or `force`).
async fn access_token(app: &AppHandle, force: bool) -> AppResult<String> {
    let _one_at_a_time = REFRESHING.lock().await;
    if !force
        && let Some((token, exp)) = ACCESS.lock().unwrap().clone()
        && exp - util::now() > 60
    {
        return Ok(token);
    }
    let Some(rt) = secrets::load_long(REFRESH_KEY)? else {
        return Err(AppError::Invalid("You're not signed in to a FluxWB account.".into()));
    };
    match refresh(&api_base(), &rt).await? {
        Some(t) => {
            keep(app, &t)?;
            Ok(t.access_token)
        }
        None => {
            forget(app)?;
            Err(expired())
        }
    }
}

/// Sends an authenticated request; on a 401 refreshes once and retries, then gives up
/// and signs out locally. Network errors leave the session alone (offline is fine).
async fn authed(app: &AppHandle, method: reqwest::Method, path: &str) -> AppResult<Response> {
    authed_json(app, method, path, None).await
}

async fn authed_json(
    app: &AppHandle,
    method: reqwest::Method,
    path: &str,
    body: Option<&serde_json::Value>,
) -> AppResult<Response> {
    let url = format!("{}{path}", api_base());
    for attempt in 0..2 {
        let token = access_token(app, attempt > 0).await?;
        let mut req = CLIENT.request(method.clone(), &url).bearer_auth(token);
        if let Some(b) = body {
            req = req.json(b);
        }
        let res = req.send().await?;
        http::log_response(&res);
        if res.status() != StatusCode::UNAUTHORIZED {
            return http::check(res).await;
        }
    }
    forget(app)?;
    Err(expired())
}

/// The social API paths the UI may call through `cloud_api`; the token never leaves Rust.
const SOCIAL_PATHS: [&str; 9] = [
    "/api/v1/social",
    "/api/v1/friends/",
    "/api/v1/blocks/",
    "/api/v1/users/search?",
    "/api/v1/messages",
    "/api/v1/reports",
    "/api/v1/me/username",
    "/api/v1/me/privacy",
    "/api/v1/me/minecraft",
];

fn social_path_ok(path: &str) -> bool {
    // No escapes before the query: URL parsing turns %2e%2e into .. and would leave the list.
    let route = path.split('?').next().unwrap_or_default();
    SOCIAL_PATHS.iter().any(|p| path.starts_with(p))
        && !route.contains("..")
        && !route.contains('%')
        && path.chars().all(|c| c.is_ascii_alphanumeric() || "/_-.?=&%:".contains(c))
}

/// Calls the FluxWB social API as the signed-in user. Returns the JSON reply (null when empty).
#[tauri::command]
pub async fn cloud_api(
    app: AppHandle,
    method: String,
    path: String,
    body: Option<serde_json::Value>,
) -> AppResult<serde_json::Value> {
    let method = match method.as_str() {
        "GET" => reqwest::Method::GET,
        "POST" => reqwest::Method::POST,
        "PUT" => reqwest::Method::PUT,
        "DELETE" => reqwest::Method::DELETE,
        _ => return Err(AppError::Invalid("Unsupported method".into())),
    };
    if !social_path_ok(&path) {
        return Err(AppError::Invalid("Not a FluxWB social path".into()));
    }
    let res = authed_json(&app, method, &path, body.as_ref()).await?;
    let bytes = res.bytes().await?;
    Ok(if bytes.is_empty() { serde_json::Value::Null } else { serde_json::from_slice(&bytes)? })
}

/// Links the active Minecraft account to the FluxWB account, so friends can find it. Ownership is
/// proved the way game servers check players: the app joins Mojang's session server with a code
/// from the FluxWB server, which then asks Mojang to confirm. The game token goes only to Mojang.
/// Does nothing unless both accounts are signed in.
pub async fn link_minecraft(app: &AppHandle) -> AppResult<()> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Challenge {
        server_id: String,
    }
    let signed_in = db::with(app, stored_user)?.is_some();
    let Some((uuid, name)) = db::with(app, crate::accounts::active_profile)? else { return Ok(()) };
    if !signed_in {
        return Ok(());
    }
    let challenge: Challenge =
        authed_json(app, reqwest::Method::GET, "/api/v1/me/minecraft/challenge", None).await?.json().await?;
    let token = crate::accounts::access_token(app, &uuid, false).await?;
    let joined = CLIENT
        .post("https://sessionserver.mojang.com/session/minecraft/join")
        .json(&json!({ "accessToken": token, "selectedProfile": uuid.replace('-', ""), "serverId": challenge.server_id }))
        .send()
        .await?;
    http::check(joined).await?;
    let body = json!({ "username": name, "serverId": challenge.server_id });
    authed_json(app, reqwest::Method::POST, "/api/v1/me/minecraft", Some(&body)).await?;
    logs::info("linked the Minecraft account to the FluxWB account");
    Ok(())
}

/// Runs `link_minecraft` in the background; a failure is only logged.
pub fn link_minecraft_later(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = link_minecraft(&app).await {
            logs::error(format!("couldn't link the Minecraft account: {e}"));
        }
    });
}

/// Whether a FluxWB account is signed in on this computer.
pub fn signed_in(app: &AppHandle) -> bool {
    db::with(app, stored_user).ok().flatten().is_some()
}

/// Sends presence; errors (offline, signed out) are the caller's to ignore.
pub async fn send_presence(app: &AppHandle, body: &serde_json::Value) -> AppResult<()> {
    authed_json(app, reqwest::Method::PUT, "/api/v1/presence", Some(body)).await?;
    Ok(())
}

/// The signed-in FluxWB account, from this computer only (works offline).
#[tauri::command]
pub fn cloud_account(db: State<Db>) -> AppResult<Option<CloudUser>> {
    stored_user(&db.0.lock().unwrap())
}

/// The website's sign-in page for this app. A known sign-in method skips the website's picker
/// (e.g. Microsoft, right after adding a Minecraft account with it).
fn login_url(base: &str, port: u16, state: &str, challenge: &str, provider: Option<&str>) -> String {
    // state and challenge are base64url, so they need no further escaping.
    let mut url = format!("{base}/login?port={port}&state={state}&challenge={challenge}");
    if let Some(p) = provider.filter(|p| ["microsoft", "google", "discord"].contains(p)) {
        url.push_str(&format!("&provider={p}"));
    }
    url
}

/// Signs in through the browser and the FluxWB website. Cancel with the job.
#[tauri::command]
pub async fn cloud_sign_in(app: AppHandle, job_id: String, provider: Option<String>) -> AppResult<CloudUser> {
    let job = Job::start(&app, job_id);
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let (verifier, state) = (random(32)?, random(24)?);
    let base = api_base();
    let url = login_url(&base, port, &state, &challenge(&verifier), provider.as_deref());
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| AppError::Invalid(format!("Couldn't open your browser: {e}")))?;
    let code =
        wait_for_code(&listener, &state, || job.cancelled(), util::now() + SIGN_IN_TIMEOUT_SECS).await?;
    let device = sysinfo::System::host_name().unwrap_or_else(|_| "Desktop".into());
    let tokens = exchange(&base, &code, &verifier, &device).await?;
    let user =
        tokens.user.clone().ok_or_else(|| AppError::Api("The FluxWB server sent no account".into()))?;
    keep(&app, &tokens)?;
    logs::info("signed in to a FluxWB account");
    link_minecraft_later(&app);
    crate::presence::nudge();
    Ok(user)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSession {
    id: String,
    device_name: Option<String>,
    last_used_at: Option<String>,
}

#[tauri::command]
pub async fn cloud_sessions(app: AppHandle) -> AppResult<Vec<CloudSession>> {
    Ok(authed(&app, reqwest::Method::GET, "/api/v1/me/sessions").await?.json().await?)
}

#[tauri::command]
pub async fn cloud_revoke_session(app: AppHandle, id: String) -> AppResult<()> {
    // Session ids are UUIDs; anything else never reaches the URL.
    if !(id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')) {
        return Err(AppError::Invalid("Not a session id".into()));
    }
    authed(&app, reqwest::Method::DELETE, &format!("/api/v1/me/sessions/{id}")).await?;
    Ok(())
}

/// Ends the session on the server if it can be reached, and always on this computer.
#[tauri::command]
pub async fn cloud_sign_out(app: AppHandle) -> AppResult<()> {
    // Friends see this computer go offline now rather than after the timeout.
    let _ = send_presence(&app, &json!({ "status": "offline" })).await;
    if let Some(rt) = secrets::load_long(REFRESH_KEY)? {
        let req =
            CLIENT.post(format!("{}/api/v1/session/logout", api_base())).json(&json!({ "refreshToken": rt }));
        if let Ok(res) = req.send().await {
            http::log_response(&res);
        }
    }
    forget(&app)?;
    logs::info("signed out of the FluxWB account");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_social_paths_go_through_cloud_api() {
        assert!(social_path_ok("/api/v1/social"));
        assert!(social_path_ok("/api/v1/reports"));
        assert!(social_path_ok("/api/v1/users/search?q=steve"));
        assert!(social_path_ok("/api/v1/messages/0b6f-11?before=2026-12-17T10:00:00.000Z"));
        assert!(!social_path_ok("/api/v1/me/sessions"), "sessions have their own commands");
        assert!(!social_path_ok("/api/v1/session/refresh"));
        assert!(!social_path_ok("/api/v1/friends/../session/logout"));
        assert!(!social_path_ok("/api/v1/friends/x y"));
        assert!(!social_path_ok("/api/v1/friends/%2e%2e/me/sessions"));
        assert!(!social_path_ok("/api/v1/friends/.%2E/me/sessions"));
        assert!(social_path_ok("/api/v1/users/search?q=a%20b"), "escapes are fine in the query");
        assert!(!social_path_ok("https://evil.example/api/v1/social"));
    }

    #[test]
    fn login_url_names_only_known_providers() {
        assert_eq!(login_url("https://x", 5, "s", "c", None), "https://x/login?port=5&state=s&challenge=c");
        assert!(login_url("https://x", 5, "s", "c", Some("microsoft")).ends_with("&provider=microsoft"));
        assert!(!login_url("https://x", 5, "s", "c", Some("evil&x=1")).contains("provider"));
    }
    use crate::mock_http;
    use serde_json::Value;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    #[test]
    fn pkce_challenge_matches_the_website() {
        // Same value the website computes: Node `createHash("sha256").update(v).digest("base64url")`.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mJ92K9WXWQZbEvSo3t3Nnh0ZaZSE0k"),
            "5ZktYD9sP_au0QjTkiKxrc2mzeTpfnGot3e5lqGD7Sg"
        );
        let v = random(32).unwrap();
        assert_eq!(v.len(), 43);
        assert_ne!(v, random(32).unwrap());
    }

    #[test]
    fn callback_needs_the_right_state() {
        let ok = parse_callback("GET /callback?code=abc%2Bd&state=s1 HTTP/1.1", "s1");
        assert_eq!(ok.as_deref(), Some("abc+d"));
        assert_eq!(parse_callback("GET /callback?code=abc&state=other HTTP/1.1", "s1"), None);
        assert_eq!(parse_callback("GET /favicon.ico HTTP/1.1", "s1"), None);
        assert_eq!(parse_callback("POST /callback?code=abc&state=s1 HTTP/1.1", "s1"), None);
        assert_eq!(parse_callback("GET /callback?state=s1 HTTP/1.1", "s1"), None);
    }

    #[test]
    fn loopback_listener_ignores_strays_and_returns_the_code() {
        rt().block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let browser = tokio::spawn(async move {
                let mut replies = Vec::new();
                for line in [
                    "GET /favicon.ico",
                    "GET /callback?code=evil&state=wrong",
                    "GET /callback?code=C1&state=S1",
                ] {
                    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                    s.write_all(format!("{line} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).await.unwrap();
                    let mut out = String::new();
                    s.read_to_string(&mut out).await.unwrap();
                    replies.push(out.lines().next().unwrap_or("").to_string());
                }
                replies
            });
            let code = wait_for_code(&listener, "S1", || false, util::now() + 30).await.unwrap();
            assert_eq!(code, "C1");
            let replies = browser.await.unwrap();
            assert_eq!(replies, ["HTTP/1.1 404 Not Found", "HTTP/1.1 404 Not Found", "HTTP/1.1 200 OK"]);
        });
    }

    #[test]
    fn exchange_and_refresh_against_mock() {
        let tokens = json!({"accessToken": "A", "refreshToken": "R2", "expiresIn": 900,
            "user": {"id": "u1", "email": "steve@example.com", "name": "Steve", "picture": null}});
        let server = mock_http::serve_status(vec![
            ("/api/v1/session/exchange", 200, tokens.to_string()),
            ("/api/v1/session/refresh", 401, json!({"error": "session_expired"}).to_string()),
        ]);
        let t = rt().block_on(exchange(&server.base, "code", "verifier", "PC")).unwrap();
        assert_eq!((t.access_token.as_str(), t.refresh_token.as_str()), ("A", "R2"));
        assert_eq!(t.user.unwrap().name.as_deref(), Some("Steve"));
        let sent: Value = serde_json::from_str(&server.requests.lock().unwrap()[0].body).unwrap();
        assert_eq!(sent, json!({"code": "code", "verifier": "verifier", "deviceName": "PC"}));
        assert!(rt().block_on(refresh(&server.base, "old")).unwrap().is_none());

        let used = mock_http::serve_status(vec![("/api/v1/session/exchange", 400, "{}".into())]);
        let err = rt().block_on(exchange(&used.base, "c", "v", "PC")).unwrap_err();
        assert!(err.to_string().contains("already used"), "{err}");
    }
}
