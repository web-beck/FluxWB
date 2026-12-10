//! Minecraft accounts (Microsoft sign-in). The list lives in SQLite with no secrets;
//! each account's Microsoft refresh token is in the OS keychain, and Minecraft access
//! tokens are kept in memory only, refreshed silently when they run out.

pub mod auth;

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use keyring::Entry;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::jobs::Job;
use crate::{http, logs, secrets, util};
use auth::{Endpoints, MsTokens, Poll};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    /// Minecraft UUID without dashes.
    uuid: String,
    name: String,
    skin_url: Option<String>,
    /// CLASSIC or SLIM.
    skin_variant: Option<String>,
    /// The refresh token stopped working; the user must sign in again.
    needs_login: bool,
    active: bool,
}

fn valid_uuid(u: &str) -> bool {
    u.len() == 32 && u.chars().all(|c| c.is_ascii_hexdigit())
}

fn check_uuid(u: &str) -> AppResult<()> {
    if valid_uuid(u) { Ok(()) } else { Err(AppError::Invalid("Not a Minecraft account id".into())) }
}

// Windows Credential Manager caps a secret at 2560 bytes (UTF-16), and Microsoft
// refresh tokens can be longer, so they're stored in chunks plus a count.
const CHUNK: usize = 1000;

fn entry(uuid: &str, part: Option<usize>) -> AppResult<Entry> {
    let name = match part {
        Some(i) => format!("account:{uuid}:{i}"),
        None => format!("account:{uuid}"),
    };
    Ok(Entry::new(secrets::SERVICE, &name)?)
}

fn chunk_count(uuid: &str) -> AppResult<usize> {
    match entry(uuid, None)?.get_password() {
        Ok(n) => Ok(n.parse().unwrap_or(0)),
        Err(keyring::Error::NoEntry) => Ok(0),
        Err(e) => Err(e.into()),
    }
}

fn delete_refresh(uuid: &str) -> AppResult<()> {
    let n = chunk_count(uuid)?;
    for i in 0..n {
        match entry(uuid, Some(i))?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(e) => return Err(e.into()),
        }
    }
    match entry(uuid, None)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn save_refresh(uuid: &str, token: &str) -> AppResult<()> {
    delete_refresh(uuid)?;
    let chars: Vec<char> = token.chars().collect();
    let parts: Vec<String> = chars.chunks(CHUNK).map(|c| c.iter().collect()).collect();
    for (i, p) in parts.iter().enumerate() {
        entry(uuid, Some(i))?.set_password(p)?;
    }
    // The count last, so a half-written token reads as missing rather than corrupt.
    entry(uuid, None)?.set_password(&parts.len().to_string())?;
    Ok(())
}

fn load_refresh(uuid: &str) -> AppResult<Option<String>> {
    let n = chunk_count(uuid)?;
    if n == 0 {
        return Ok(None);
    }
    let mut out = String::new();
    for i in 0..n {
        match entry(uuid, Some(i))?.get_password() {
            Ok(p) => out.push_str(&p),
            Err(keyring::Error::NoEntry) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(Some(out))
}

/// Minecraft access tokens by account, with their expiry. Never written to disk.
static SESSIONS: LazyLock<Mutex<HashMap<String, (String, i64)>>> = LazyLock::new(Default::default);

/// The FluxWB website (fluxwb.webbeck.org). `FLUXWB_API_URL` overrides it, at build time
/// or when running, for local development.
pub fn api_base() -> String {
    std::env::var("FLUXWB_API_URL")
        .ok()
        .or_else(|| option_env!("FLUXWB_API_URL").map(String::from))
        .unwrap_or_else(|| "https://fluxwb.webbeck.org".into())
        .trim_end_matches('/')
        .to_string()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerConfig {
    msa_client_id: Option<String>,
}

static CLIENT_ID: Mutex<Option<String>> = Mutex::new(None);

/// The Azure app ID for Microsoft sign-in, from the FluxWB website's `/config`, so players
/// never enter it. A build-time `FLUXWB_MSA_CLIENT_ID` is used if the site can't be reached.
async fn client_id(base: &str) -> AppResult<String> {
    if let Some(id) = CLIENT_ID.lock().unwrap().clone() {
        return Ok(id);
    }
    let fetched = async {
        let res = http::send(http::CLIENT.get(format!("{base}/config"))).await?;
        AppResult::Ok(res.json::<ServerConfig>().await?.msa_client_id)
    }
    .await;
    let id = match fetched {
        Ok(Some(id)) if !id.trim().is_empty() => id,
        other => match option_env!("FLUXWB_MSA_CLIENT_ID") {
            Some(id) => id.to_string(),
            None => {
                return Err(match other {
                    Err(e) => {
                        AppError::Api(format!("Couldn't reach the FluxWB server for sign-in settings: {e}"))
                    }
                    _ => AppError::Invalid("Microsoft sign-in isn't set up on the FluxWB server yet.".into()),
                });
            }
        },
    };
    *CLIENT_ID.lock().unwrap() = Some(id.clone());
    Ok(id)
}

const ACTIVE: &str = "active_account";

fn active(conn: &Connection) -> AppResult<Option<String>> {
    Ok(conn.query_row("SELECT value FROM kv WHERE key = ?1", [ACTIVE], |r| r.get(0)).optional()?)
}

fn set_active(conn: &Connection, uuid: Option<&str>) -> AppResult<()> {
    match uuid {
        Some(u) => conn.execute("INSERT OR REPLACE INTO kv (key, value) VALUES (?1, ?2)", (ACTIVE, u))?,
        None => conn.execute("DELETE FROM kv WHERE key = ?1", [ACTIVE])?,
    };
    Ok(())
}

fn all(conn: &Connection) -> AppResult<Vec<Account>> {
    let active = active(conn)?;
    let mut stmt = conn
        .prepare("SELECT uuid, name, skin_url, skin_variant, needs_login FROM accounts ORDER BY added_at")?;
    let rows = stmt.query_map([], |r| {
        let uuid: String = r.get(0)?;
        Ok(Account {
            active: active.as_deref() == Some(uuid.as_str()),
            uuid,
            name: r.get(1)?,
            skin_url: r.get(2)?,
            skin_variant: r.get(3)?,
            needs_login: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn upsert(conn: &Connection, p: &auth::Profile) -> AppResult<()> {
    let skin = p.active_skin();
    conn.execute(
        "INSERT INTO accounts (uuid, name, skin_url, skin_variant, needs_login, added_at) VALUES (?1, ?2, ?3, ?4, 0, ?5)
         ON CONFLICT (uuid) DO UPDATE SET name = excluded.name, skin_url = excluded.skin_url,
           skin_variant = excluded.skin_variant, needs_login = 0",
        (&p.id, &p.name, skin.map(|s| &s.url), skin.map(|s| &s.variant), util::now()),
    )?;
    Ok(())
}

fn find(conn: &Connection, uuid: &str) -> AppResult<Account> {
    all(conn)?
        .into_iter()
        .find(|a| a.uuid == uuid)
        .ok_or_else(|| AppError::Invalid("That account isn't signed in on this PC".into()))
}

#[tauri::command]
pub fn list_accounts(db: State<Db>) -> AppResult<Vec<Account>> {
    all(&db.0.lock().unwrap())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginCode {
    job_id: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
}

/// Stores a signed-in account: refresh token to the keychain, profile to the list.
async fn store(app: &AppHandle, ep: &Endpoints, tokens: MsTokens) -> AppResult<Account> {
    let session = auth::minecraft_session(ep, &tokens.access_token).await?;
    let p = &session.profile;
    check_uuid(&p.id)?;
    let refresh = tokens
        .refresh_token
        .ok_or_else(|| AppError::Api("Microsoft didn't return a refresh token".into()))?;
    save_refresh(&p.id, &refresh)?;
    SESSIONS.lock().unwrap().insert(p.id.clone(), (session.access_token.clone(), session.expires_at));
    logs::info(format!("signed in Minecraft account {}", p.name));
    db::with(app, |c| {
        upsert(c, p)?;
        if active(c)?.is_none() {
            set_active(c, Some(&p.id))?;
        }
        find(c, &p.id)
    })
}

/// Signs in a Microsoft account with the device code flow. Emits `account-login-code`
/// with the code to show; returns once the user finishes (or the job is cancelled).
/// Signing in an account that's already listed refreshes it.
#[tauri::command]
pub async fn add_account(app: AppHandle, job_id: String) -> AppResult<Account> {
    let client_id = client_id(&api_base()).await?;
    let ep = Endpoints::live();
    let code = auth::device_code(&ep, &client_id).await?;
    let job = Job::start(&app, job_id.clone());
    app.emit(
        "account-login-code",
        LoginCode {
            job_id,
            user_code: code.user_code.clone(),
            verification_uri: code.verification_uri.clone(),
            expires_in: code.expires_in,
        },
    )?;
    let deadline = util::now() + code.expires_in as i64;
    let mut wait = code.interval.max(1);
    let tokens = loop {
        // Sleep a second at a time so Cancel is quick.
        for _ in 0..wait {
            tokio::time::sleep(Duration::from_secs(1)).await;
            job.check()?;
        }
        if util::now() > deadline {
            return Err(AppError::Invalid("The sign-in code expired. Try again.".into()));
        }
        match auth::poll(&ep, &client_id, &code.device_code).await? {
            Poll::Pending => {}
            Poll::SlowDown => wait += 5,
            Poll::Done(t) => break t,
        }
    };
    store(&app, &ep, tokens).await
}

/// A Minecraft access token for the account, refreshing it (and the Microsoft token)
/// when it's within five minutes of expiring. Used for launching and the Account page.
pub async fn access_token(app: &AppHandle, uuid: &str, force: bool) -> AppResult<String> {
    check_uuid(uuid)?;
    if !force
        && let Some((token, exp)) = SESSIONS.lock().unwrap().get(uuid).cloned()
        && exp - util::now() > 300
    {
        return Ok(token);
    }
    let client_id = client_id(&api_base()).await?;
    let ep = Endpoints::live();
    let Some(refresh) = load_refresh(uuid)? else {
        db::with(app, |c| c.execute("UPDATE accounts SET needs_login = 1 WHERE uuid = ?1", [uuid]))?;
        return Err(AppError::SignInAgain);
    };
    let tokens = match auth::refresh(&ep, &client_id, &refresh).await {
        Err(AppError::SignInAgain) => {
            db::with(app, |c| c.execute("UPDATE accounts SET needs_login = 1 WHERE uuid = ?1", [uuid]))?;
            return Err(AppError::SignInAgain);
        }
        other => other?,
    };
    let session = auth::minecraft_session(&ep, &tokens.access_token).await?;
    if session.profile.id != uuid {
        return Err(AppError::Invalid("Microsoft signed in a different Minecraft account".into()));
    }
    // Microsoft expects the old refresh token to be discarded for the new one.
    if let Some(new) = &tokens.refresh_token {
        save_refresh(uuid, new)?;
    }
    db::with(app, |c| upsert(c, &session.profile))?;
    SESSIONS.lock().unwrap().insert(uuid.to_string(), (session.access_token.clone(), session.expires_at));
    Ok(session.access_token)
}

/// Re-checks the sign-in and refreshes name and skin.
#[tauri::command]
pub async fn check_account(app: AppHandle, uuid: String) -> AppResult<Account> {
    access_token(&app, &uuid, true).await?;
    db::with(&app, |c| find(c, &uuid))
}

#[tauri::command]
pub fn set_active_account(db: State<Db>, uuid: String) -> AppResult<()> {
    check_uuid(&uuid)?;
    let conn = db.0.lock().unwrap();
    find(&conn, &uuid)?;
    set_active(&conn, Some(&uuid))
}

/// Signs the account out of FluxWB: forgets its tokens and removes it from the list.
#[tauri::command]
pub fn remove_account(db: State<Db>, uuid: String) -> AppResult<()> {
    check_uuid(&uuid)?;
    delete_refresh(&uuid)?;
    SESSIONS.lock().unwrap().remove(&uuid);
    let conn = db.0.lock().unwrap();
    conn.execute("DELETE FROM accounts WHERE uuid = ?1", [&uuid])?;
    if active(&conn)?.as_deref() == Some(uuid.as_str()) {
        let next = all(&conn)?.into_iter().next().map(|a| a.uuid);
        set_active(&conn, next.as_deref())?;
    }
    logs::info("removed a Minecraft account");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, name: &str) -> auth::Profile {
        auth::Profile { id: id.into(), name: name.into(), skins: vec![], capes: vec![] }
    }

    #[test]
    fn accounts_list_and_active() {
        let conn = crate::db::memory();
        let (a, b) = ("a".repeat(32), "b".repeat(32));
        upsert(&conn, &profile(&a, "Alex")).unwrap();
        upsert(&conn, &profile(&b, "Steve")).unwrap();
        set_active(&conn, Some(&b)).unwrap();
        upsert(&conn, &profile(&a, "Alex2")).unwrap();
        let list = all(&conn).unwrap();
        assert_eq!(
            list.iter().map(|x| (x.name.as_str(), x.active)).collect::<Vec<_>>(),
            [("Alex2", false), ("Steve", true)]
        );
        assert!(find(&conn, &"c".repeat(32)).is_err());
    }

    #[test]
    fn client_id_comes_from_the_website() {
        let server = crate::mock_http::serve(vec![(
            "/config",
            serde_json::json!({ "msaClientId": "00000000-0000-0000-0000-000000000009" }).to_string(),
        )]);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        assert_eq!(rt.block_on(client_id(&server.base)).unwrap(), "00000000-0000-0000-0000-000000000009");
        // Cached for the rest of the run.
        assert_eq!(
            rt.block_on(client_id("http://127.0.0.1:1")).unwrap(),
            "00000000-0000-0000-0000-000000000009"
        );
        *CLIENT_ID.lock().unwrap() = None;
    }

    #[test]
    fn uuids_are_checked() {
        assert!(valid_uuid("0123456789abcdef0123456789ABCDEF"));
        assert!(!valid_uuid("../x"));
        assert!(!valid_uuid("0123456789abcdef-123456789abcdef"));
    }
}
