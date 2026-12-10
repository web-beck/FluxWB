//! One shared HTTP client. Every request identifies FluxWB (Modrinth requires a
//! descriptive User-Agent) and waits out rate limits instead of failing.

use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use reqwest::{RequestBuilder, Response};
use serde::de::DeserializeOwned;
use sha1::{Digest, Sha1};
use sha2::{Sha256, Sha512};

use crate::error::{AppError, AppResult};
use crate::util::hex;

// shortcut: no contact URL yet; add the public repo URL once the project has one.
pub const USER_AGENT: &str =
    concat!("FluxWB/", env!("CARGO_PKG_VERSION"), " (desktop Minecraft mod manager)");

pub static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .build()
        .expect("HTTP client")
});

/// Sends a request, waiting and retrying (up to twice) when the server says
/// "too many requests". Non-success statuses become errors with the server's message.
pub async fn send(req: RequestBuilder) -> AppResult<Response> {
    for _ in 0..3 {
        let res = req.try_clone().expect("request bodies are never streams").send().await?;
        log_response(&res);
        if res.status().as_u16() != 429 {
            return check(res).await;
        }
        let wait = ["x-ratelimit-reset", "retry-after"]
            .iter()
            .find_map(|h| res.headers().get(*h)?.to_str().ok()?.parse::<u64>().ok())
            .unwrap_or(5)
            .clamp(1, 60);
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
    Err(AppError::Api("The server is limiting requests. Try again in a minute.".into()))
}

/// One log line per response: method isn't known here, so host, path and status.
pub fn log_response(res: &Response) {
    let url = res.url();
    let target: String =
        format!("{}{}", url.host_str().unwrap_or(""), url.path()).chars().take(160).collect();
    crate::logs::info(format!("{} {target}", res.status().as_u16()));
}

pub async fn json<T: DeserializeOwned>(req: RequestBuilder) -> AppResult<T> {
    Ok(send(req).await?.json().await?)
}

/// Hashes a download must match; any that are set are checked.
#[derive(Clone, Default)]
pub struct Expect {
    pub sha1: Option<String>,
    pub sha256: Option<String>,
    pub sha512: Option<String>,
    /// Exact size in bytes; the download stops as soon as it goes past it.
    pub size: Option<u64>,
}

/// Downloads `url` (HTTPS only) to `dest`, verifying hashes as it goes. On any failure,
/// including a hash mismatch or `cancelled()` turning true, `dest` is removed.
pub async fn download(
    url: &str,
    dest: &Path,
    expect: &Expect,
    cancelled: impl Fn() -> bool,
) -> AppResult<()> {
    let result = download_inner(url, dest, expect, cancelled).await;
    if result.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    result
}

async fn download_inner(
    url: &str,
    dest: &Path,
    expect: &Expect,
    cancelled: impl Fn() -> bool,
) -> AppResult<()> {
    if !url.starts_with("https://") {
        return Err(AppError::Invalid(format!("Refusing non-HTTPS download {url}")));
    }
    let mut res = send(CLIENT.get(url)).await?;
    let mut file = std::fs::File::create(dest)?;
    let (mut s1, mut s256, mut s512) = (Sha1::new(), Sha256::new(), Sha512::new());
    let mut written: u64 = 0;
    while let Some(chunk) = res.chunk().await? {
        if cancelled() {
            return Err(AppError::Cancelled);
        }
        written += chunk.len() as u64;
        if expect.size.is_some_and(|max| written > max) {
            return Err(AppError::Invalid(format!("Download of {url} is larger than expected")));
        }
        file.write_all(&chunk)?;
        s1.update(&chunk);
        s256.update(&chunk);
        s512.update(&chunk);
    }
    file.sync_all()?;
    if expect.size.is_some_and(|n| n != written) {
        return Err(AppError::Invalid(format!("Download of {url} was cut short")));
    }
    let checks = [
        (&expect.sha1, hex(&s1.finalize())),
        (&expect.sha256, hex(&s256.finalize())),
        (&expect.sha512, hex(&s512.finalize())),
    ];
    for (want, got) in checks {
        if let Some(want) = want
            && !want.eq_ignore_ascii_case(&got)
        {
            return Err(AppError::Invalid(format!("Download of {url} was corrupted (hash mismatch)")));
        }
    }
    Ok(())
}

pub async fn check(res: Response) -> AppResult<Response> {
    let status = res.status();
    if status.is_success() {
        return Ok(res);
    }
    let host = res.url().host_str().unwrap_or("server").to_string();
    let body: String = res.text().await.unwrap_or_default().chars().take(300).collect();
    Err(AppError::Api(format!("{host} returned {status}: {body}")))
}
