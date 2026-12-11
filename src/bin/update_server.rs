//! Tiny static HTTP server for local update end-to-end tests.
//!
//! Usage: `update_server <dir> <port>` (binds 127.0.0.1 only).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = args.first().cloned().unwrap_or_else(|| ".".to_string());
    let port: u16 = args
        .get(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(8765);
    let root = std::fs::canonicalize(&dir).unwrap_or_else(|_| PathBuf::from(dir));

    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind 127.0.0.1");
    println!(
        "update_server: serving {} at http://127.0.0.1:{port}/",
        root.display()
    );

    for stream in listener.incoming().flatten() {
        let root = root.clone();
        std::thread::spawn(move || handle(stream, root));
    }
}

fn handle(mut stream: TcpStream, root: PathBuf) {
    let mut buf = [0u8; 8192];
    let n = stream.read(&mut buf).unwrap_or(0);
    let request = String::from_utf8_lossy(&buf[..n]);
    let mut parts = request.lines().next().unwrap_or("").split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    if method != "GET" {
        respond(&mut stream, 405, "Method Not Allowed", "text/plain", b"method not allowed");
        return;
    }

    let Some(rel) = safe_rel_path(target) else {
        respond(&mut stream, 404, "Not Found", "text/plain", b"not found");
        return;
    };
    let path = root.join(&rel);
    match std::fs::read(&path) {
        Ok(body) => respond(
            &mut stream,
            200,
            "OK",
            content_type(&rel),
            &body,
        ),
        Err(_) => respond(&mut stream, 404, "Not Found", "text/plain", b"not found"),
    }
}

fn respond(stream: &mut TcpStream, status: u16, reason: &str, content_type: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

/// Strip query/fragment, reject absolute and parent components.
fn safe_rel_path(target: &str) -> Option<PathBuf> {
    let path = target.split(['?', '#']).next().unwrap_or("");
    let rel = path.trim_start_matches('/');
    if rel.is_empty() {
        return None;
    }
    let mut out = PathBuf::new();
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(part) => out.push(part),
            _ => return None,
        }
    }
    Some(out)
}

fn content_type(rel: &Path) -> &'static str {
    match rel.extension().and_then(|e| e.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("json") => "application/json",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_normal_paths() {
        assert_eq!(
            safe_rel_path("/latest.json"),
            Some(PathBuf::from("latest.json"))
        );
        assert_eq!(
            safe_rel_path("/sub/asset.exe?x=1"),
            Some(PathBuf::from("sub/asset.exe"))
        );
    }

    #[test]
    fn rejects_parent_and_empty_paths() {
        assert_eq!(safe_rel_path("/../etc/passwd"), None);
        assert_eq!(safe_rel_path("/"), None);
        assert_eq!(safe_rel_path("/a/../../b"), None);
    }

    #[test]
    fn picks_content_type() {
        assert_eq!(content_type(Path::new("latest.json")), "application/json");
        assert_eq!(
            content_type(Path::new("asset.exe")),
            "application/octet-stream"
        );
    }
}
