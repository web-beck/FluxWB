//! A tiny HTTP server for tests: answers each request by path with canned JSON and
//! records what it was sent, so API clients can be tested without the network.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub body: String,
}

pub struct MockServer {
    pub base: String,
    pub requests: Arc<Mutex<Vec<Request>>>,
}

/// Serves `routes` (path prefix, JSON body) with 200, first match wins; anything else is a 404.
pub fn serve(routes: Vec<(&'static str, String)>) -> MockServer {
    serve_status(routes.into_iter().map(|(p, b)| (p, 200, b)).collect())
}

/// Like `serve`, with a status code per route.
pub fn serve_status(routes: Vec<(&'static str, u16, String)>) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (method, path) =
                (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
            let mut length = 0;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).is_err() || h.trim().is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            log.lock().unwrap().push(Request {
                method,
                path: path.clone(),
                body: String::from_utf8_lossy(&body).into_owned(),
            });
            let found = routes.iter().find(|(prefix, _, _)| path.starts_with(prefix));
            let (status, json) = match found {
                Some((_, code, json)) => (format!("{code} X"), json.as_str()),
                None => ("404 Not Found".to_string(), "{}"),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                json.len()
            );
        }
    });
    MockServer { base, requests }
}
