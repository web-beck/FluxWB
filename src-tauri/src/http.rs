//! One shared HTTP client. Every request identifies FluxWB (Modrinth requires a
//! descriptive User-Agent) and waits out rate limits instead of failing.

use std::sync::LazyLock;
use std::time::Duration;

use reqwest::{RequestBuilder, Response};
use serde::de::DeserializeOwned;

use crate::error::{AppError, AppResult};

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

pub async fn json<T: DeserializeOwned>(req: RequestBuilder) -> AppResult<T> {
    Ok(send(req).await?.json().await?)
}

async fn check(res: Response) -> AppResult<Response> {
    let status = res.status();
    if status.is_success() {
        return Ok(res);
    }
    let host = res.url().host_str().unwrap_or("server").to_string();
    let body: String = res.text().await.unwrap_or_default().chars().take(300).collect();
    Err(AppError::Api(format!("{host} returned {status}: {body}")))
}
