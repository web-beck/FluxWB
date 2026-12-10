//! FluxWB Cloud API. For now only the health check; the database, auth and cloud
//! features arrive in later milestones (see docs/BACKEND.md once written).

use axum::{Json, Router, routing::get};
use shared::Health;

fn app() -> Router {
    Router::new().route("/health", get(health))
}

async fn health() -> Json<Health> {
    // shortcut: no database yet, so it reports false until the Postgres milestone.
    Json(Health { status: "ok".into(), version: env!("CARGO_PKG_VERSION").into(), database: false })
}

#[tokio::main]
async fn main() {
    // Railway sets PORT; 8080 for local runs.
    let port = std::env::var("PORT").ok().and_then(|p| p.parse::<u16>().ok()).unwrap_or(8080);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await.expect("bind port");
    axum::serve(listener, app()).await.expect("server");
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn health_answers() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, super::app()).await.unwrap() });
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        stream.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await.unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).await.unwrap();
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
        assert!(out.contains(r#""status":"ok""#));
    }
}
