//! Microsoft sign-in for Minecraft: the OAuth device code flow on the `consumers`
//! tenant, then Xbox Live → XSTS → Minecraft services, the ownership check and the
//! profile. Endpoints are passed in so tests run against a local mock, never real auth.
//! Tokens are never logged: requests only log host, path and status.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{AppError, AppResult};
use crate::http::{self, CLIENT};

pub const SCOPE: &str = "XboxLive.signin offline_access";

#[derive(Debug, Clone)]
pub struct Endpoints {
    /// `…/consumers/oauth2/v2.0`
    pub login: String,
    pub xbox: String,
    pub xsts: String,
    pub minecraft: String,
}

impl Endpoints {
    pub fn live() -> Self {
        Self {
            login: "https://login.microsoftonline.com/consumers/oauth2/v2.0".into(),
            xbox: "https://user.auth.xboxlive.com".into(),
            xsts: "https://xsts.auth.xboxlive.com".into(),
            minecraft: "https://api.minecraftservices.com".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MsTokens {
    pub access_token: String,
    /// Present because `offline_access` is requested. Replace the stored one each time.
    pub refresh_token: Option<String>,
}

#[derive(Debug)]
pub enum Poll {
    Pending,
    SlowDown,
    Done(MsTokens),
}

#[derive(Deserialize)]
struct OAuthError {
    error: String,
    error_description: Option<String>,
}

async fn post_form(url: String, form: &[(&str, &str)]) -> AppResult<(u16, String)> {
    let res = CLIENT.post(url).form(form).send().await?;
    http::log_response(&res);
    let status = res.status().as_u16();
    Ok((status, res.text().await?))
}

pub async fn device_code(ep: &Endpoints, client_id: &str) -> AppResult<DeviceCode> {
    let (status, body) =
        post_form(format!("{}/devicecode", ep.login), &[("client_id", client_id), ("scope", SCOPE)]).await?;
    if status != 200 {
        return Err(oauth_failure(&body));
    }
    Ok(serde_json::from_str(&body)?)
}

/// One poll of the token endpoint while the user signs in.
pub async fn poll(ep: &Endpoints, client_id: &str, device_code: &str) -> AppResult<Poll> {
    let (status, body) = post_form(
        format!("{}/token", ep.login),
        &[
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", client_id),
            ("device_code", device_code),
        ],
    )
    .await?;
    parse_poll(status, &body)
}

fn parse_poll(status: u16, body: &str) -> AppResult<Poll> {
    if status == 200 {
        return Ok(Poll::Done(serde_json::from_str(body)?));
    }
    let err: OAuthError = serde_json::from_str(body).map_err(|_| oauth_failure(body))?;
    match err.error.as_str() {
        "authorization_pending" => Ok(Poll::Pending),
        // RFC 8628: wait longer between polls.
        "slow_down" => Ok(Poll::SlowDown),
        "authorization_declined" => Err(AppError::Invalid("Sign-in was declined.".into())),
        "expired_token" => Err(AppError::Invalid("The sign-in code expired. Try again.".into())),
        _ => Err(oauth_failure(body)),
    }
}

/// New Microsoft tokens from a stored refresh token. An expired or revoked one means the
/// user has to sign in again.
pub async fn refresh(ep: &Endpoints, client_id: &str, refresh_token: &str) -> AppResult<MsTokens> {
    let (status, body) = post_form(
        format!("{}/token", ep.login),
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
            ("scope", SCOPE),
        ],
    )
    .await?;
    if status == 200 {
        return Ok(serde_json::from_str(&body)?);
    }
    match serde_json::from_str::<OAuthError>(&body) {
        Ok(e) if e.error == "invalid_grant" || e.error == "interaction_required" => {
            Err(AppError::SignInAgain)
        }
        _ => Err(oauth_failure(&body)),
    }
}

/// Only the error code and Microsoft's description: never echoes request data.
fn oauth_failure(body: &str) -> AppError {
    match serde_json::from_str::<OAuthError>(body) {
        Ok(e) if e.error == "unauthorized_client" || e.error == "invalid_client" => AppError::Invalid(
            "Microsoft sign-in isn't set up correctly for FluxWB yet (the Azure app needs public client flows and Mojang's approval; see AUTH_SETUP.md)."
                .into(),
        ),
        Ok(e) => AppError::Api(format!(
            "Microsoft sign-in failed: {}{}",
            e.error,
            e.error_description.map(|d| format!(" ({})", short_description(&d))).unwrap_or_default()
        )),
        Err(_) => AppError::Api("Microsoft sign-in failed".into()),
    }
}

/// Microsoft descriptions end with trace and correlation ids nobody needs to read.
fn short_description(d: &str) -> &str {
    let first = d.lines().next().unwrap_or("");
    first.split(" Trace ID:").next().unwrap_or(first).trim()
}

/// Friendly text for XSTS `XErr` codes.
fn xsts_error(xerr: u64) -> String {
    match xerr {
        2148916227 => "This account is banned from Xbox.".into(),
        2148916233 => {
            "This Microsoft account has no Xbox profile yet. Sign in once at xbox.com to create one, then try again."
                .into()
        }
        2148916235 => "Xbox Live isn't available in this account's country or region.".into(),
        2148916236 | 2148916237 => {
            "This account needs adult verification on the Xbox website before it can play.".into()
        }
        2148916238 => {
            "This is a child account. An adult needs to add it to a Microsoft family before it can sign in.".into()
        }
        other => format!("Xbox sign-in was refused (code {other})."),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Skin {
    pub id: String,
    pub state: String,
    pub url: String,
    #[serde(default)]
    pub variant: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Cape {
    pub id: String,
    pub state: String,
    pub url: String,
    #[serde(default)]
    pub alias: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    /// UUID without dashes.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub skins: Vec<Skin>,
    #[serde(default)]
    pub capes: Vec<Cape>,
}

impl Profile {
    pub fn active_skin(&self) -> Option<&Skin> {
        self.skins.iter().find(|s| s.state == "ACTIVE").or(self.skins.first())
    }
}

pub struct Session {
    pub access_token: String,
    /// Seconds since the epoch.
    pub expires_at: i64,
    pub profile: Profile,
}

async fn post_json(url: String, body: Value, bearer: Option<&str>) -> AppResult<(u16, Value)> {
    let mut req = CLIENT.post(url).header("Accept", "application/json").json(&body);
    if let Some(b) = bearer {
        req = req.bearer_auth(b);
    }
    let res = req.send().await?;
    http::log_response(&res);
    let status = res.status().as_u16();
    let text = res.text().await?;
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

async fn get_json(url: String, bearer: &str) -> AppResult<(u16, Value)> {
    let res = CLIENT.get(url).bearer_auth(bearer).header("Accept", "application/json").send().await?;
    http::log_response(&res);
    let status = res.status().as_u16();
    let text = res.text().await?;
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

fn field<'a>(v: &'a Value, path: &[&str]) -> AppResult<&'a str> {
    let mut cur = v;
    for p in path {
        cur = match p.parse::<usize>() {
            Ok(i) => &cur[i],
            Err(_) => &cur[*p],
        };
    }
    cur.as_str().ok_or_else(|| AppError::Api(format!("Unexpected sign-in response (no {})", path.join("."))))
}

const OWNERSHIP: [&str; 4] =
    ["product_minecraft", "game_minecraft", "product_game_pass_pc", "product_game_pass_ultimate"];

/// Microsoft access token → Minecraft access token, ownership check and profile.
pub async fn minecraft_session(ep: &Endpoints, ms_access_token: &str) -> AppResult<Session> {
    let (status, xbl) = post_json(
        format!("{}/user/authenticate", ep.xbox),
        json!({
            "Properties": {"AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("d={ms_access_token}")},
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        }),
        None,
    )
    .await?;
    if status != 200 {
        return Err(AppError::Api(format!("Xbox Live sign-in failed (HTTP {status})")));
    }
    let xbl_token = field(&xbl, &["Token"])?;

    let (status, xsts) = post_json(
        format!("{}/xsts/authorize", ep.xsts),
        json!({
            "Properties": {"SandboxId": "RETAIL", "UserTokens": [xbl_token]},
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT"
        }),
        None,
    )
    .await?;
    if status == 401 {
        return Err(AppError::Invalid(xsts_error(xsts["XErr"].as_u64().unwrap_or(0))));
    }
    if status != 200 {
        return Err(AppError::Api(format!("Xbox authorization failed (HTTP {status})")));
    }
    let (xsts_token, uhs) = (field(&xsts, &["Token"])?, field(&xsts, &["DisplayClaims", "xui", "0", "uhs"])?);

    let (status, mc) = post_json(
        format!("{}/authentication/login_with_xbox", ep.minecraft),
        json!({ "identityToken": format!("XBL3.0 x={uhs};{xsts_token}") }),
        None,
    )
    .await?;
    if status == 403 {
        return Err(AppError::Invalid(
            "Minecraft refused this app. New Azure apps need Mojang's approval first (see AUTH_SETUP.md)."
                .into(),
        ));
    }
    if status != 200 {
        return Err(AppError::Api(format!("Minecraft sign-in failed (HTTP {status})")));
    }
    let access_token = field(&mc, &["access_token"])?.to_string();
    let expires_in = mc["expires_in"].as_i64().unwrap_or(3600);

    // shortcut: the entitlements JWT signature isn't verified; launching re-checks with Mojang anyway.
    let (_, ent) = get_json(format!("{}/entitlements/mcstore", ep.minecraft), &access_token).await?;
    let owns = ent["items"].as_array().is_some_and(|items| {
        items.iter().any(|i| i["name"].as_str().is_some_and(|n| OWNERSHIP.contains(&n)))
    });
    if !owns {
        return Err(AppError::Invalid("This Microsoft account doesn't own Minecraft: Java Edition.".into()));
    }

    let (status, profile) = get_json(format!("{}/minecraft/profile", ep.minecraft), &access_token).await?;
    if status == 404 {
        return Err(AppError::Invalid(
            "This account has no Minecraft profile yet. Game Pass players: open the official launcher once to pick a name."
                .into(),
        ));
    }
    if status != 200 {
        return Err(AppError::Api(format!("Couldn't read the Minecraft profile (HTTP {status})")));
    }
    Ok(Session {
        access_token,
        expires_at: crate::util::now() + expires_in,
        profile: serde_json::from_value(profile)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_http;

    fn endpoints(base: &str) -> Endpoints {
        Endpoints {
            login: format!("{base}/consumers/oauth2/v2.0"),
            xbox: base.into(),
            xsts: base.into(),
            minecraft: base.into(),
        }
    }

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    fn routes(entitlements: Value, xsts_status: u16, xsts: Value) -> Vec<(&'static str, u16, String)> {
        vec![
            ("/user/authenticate", 200, json!({"Token": "XBL", "DisplayClaims": {"xui": [{"uhs": "UHS"}]}}).to_string()),
            ("/xsts/authorize", xsts_status, xsts.to_string()),
            ("/authentication/login_with_xbox", 200, json!({"access_token": "MC", "expires_in": 86400}).to_string()),
            ("/entitlements/mcstore", 200, entitlements.to_string()),
            (
                "/minecraft/profile",
                200,
                json!({"id": "abc123", "name": "Steve", "skins": [{"id": "s", "state": "ACTIVE", "url": "https://textures.minecraft.net/texture/x", "variant": "CLASSIC"}], "capes": []}).to_string(),
            ),
        ]
    }

    #[test]
    fn full_chain_against_mock() {
        let xsts = json!({"Token": "XSTS", "DisplayClaims": {"xui": [{"uhs": "UHS"}]}});
        let owned = json!({"items": [{"name": "product_minecraft"}, {"name": "game_minecraft"}]});
        let server = mock_http::serve_status(routes(owned, 200, xsts));
        let s = rt().block_on(minecraft_session(&endpoints(&server.base), "MSACCESS")).unwrap();
        assert_eq!((s.access_token.as_str(), s.profile.name.as_str()), ("MC", "Steve"));
        assert_eq!(s.profile.active_skin().unwrap().variant, "CLASSIC");
        let sent = server.requests.lock().unwrap().clone();
        let xbl: Value = serde_json::from_str(&sent[0].body).unwrap();
        assert_eq!(xbl["Properties"]["RpsTicket"], "d=MSACCESS");
        let mc = sent.iter().find(|r| r.path == "/authentication/login_with_xbox").unwrap();
        assert!(mc.body.contains("XBL3.0 x=UHS;XSTS"));
    }

    #[test]
    fn no_ownership_and_xsts_errors_are_friendly() {
        let xsts = json!({"Token": "XSTS", "DisplayClaims": {"xui": [{"uhs": "UHS"}]}});
        let server = mock_http::serve_status(routes(json!({"items": []}), 200, xsts));
        let err = rt().block_on(minecraft_session(&endpoints(&server.base), "T")).err().unwrap();
        assert!(err.to_string().contains("doesn't own"), "{err}");

        let child = json!({"XErr": 2148916238u64, "Message": ""});
        let server = mock_http::serve_status(routes(json!({"items": []}), 401, child));
        let err = rt().block_on(minecraft_session(&endpoints(&server.base), "T")).err().unwrap();
        assert!(err.to_string().contains("child account"), "{err}");
    }

    #[test]
    fn descriptions_drop_trace_ids() {
        assert_eq!(
            short_description("AADSTS70012: Try later. Trace ID: x Correlation ID: y"),
            "AADSTS70012: Try later."
        );
    }

    #[test]
    fn polling_states() {
        assert!(matches!(parse_poll(400, r#"{"error":"authorization_pending"}"#), Ok(Poll::Pending)));
        assert!(matches!(parse_poll(400, r#"{"error":"slow_down"}"#), Ok(Poll::SlowDown)));
        assert!(parse_poll(400, r#"{"error":"expired_token"}"#).unwrap_err().to_string().contains("expired"));
        assert!(parse_poll(400, r#"{"error":"authorization_declined"}"#).is_err());
        let done = parse_poll(200, r#"{"access_token":"A","refresh_token":"R","expires_in":3600}"#).unwrap();
        assert!(matches!(done, Poll::Done(t) if t.refresh_token.as_deref() == Some("R")));
    }

    #[test]
    fn expired_refresh_means_sign_in_again() {
        let server = mock_http::serve_status(vec![(
            "/consumers/oauth2/v2.0/token",
            400,
            json!({"error": "invalid_grant", "error_description": "expired"}).to_string(),
        )]);
        let err = rt().block_on(refresh(&endpoints(&server.base), "client", "old")).err().unwrap();
        assert!(matches!(err, AppError::SignInAgain));
        let sent = server.requests.lock().unwrap().clone();
        assert!(sent[0].body.contains("grant_type=refresh_token"));
    }
}
