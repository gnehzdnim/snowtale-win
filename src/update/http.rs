//! Minimal WinHTTP GET and streaming download.

use std::ffi::c_void;
use std::io::Write;
use std::path::Path;

use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

use super::sha256::Sha256;
use super::VERSION;

const READ_CHUNK: usize = 16 * 1024;

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct Request {
    _session: Handle,
    _connect: Handle,
    request: Handle,
}

fn open_request(url: &str) -> Result<Request, String> {
    let (secure, host, port, path) = split_url(url)?;

    let agent: Vec<u16> = format!("SnowTale-Windows/{VERSION}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let loopback = host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost");
    let access = if loopback {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    };
    let session = unsafe {
        WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            access,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session.is_null() {
        return Err("WinHttpOpen failed".into());
    }
    let session = Handle(session);
    unsafe { WinHttpSetTimeouts(session.0, 5_000, 5_000, 10_000, 10_000) }
        .map_err(|e| format!("WinHttpSetTimeouts: {e}"))?;

    let host_w: Vec<u16> = host
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let connect = unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), port, 0) };
    if connect.is_null() {
        return Err(format!("WinHttpConnect failed for {host}"));
    }
    let connect = Handle(connect);

    let path_w: Vec<u16> = path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let flags = if secure {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let request = unsafe {
        WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    };
    if request.is_null() {
        return Err(format!("WinHttpOpenRequest failed for {url}"));
    }

    Ok(Request {
        _session: session,
        _connect: connect,
        request: Handle(request),
    })
}

fn send_and_receive(req: &Request, url: &str) -> Result<u32, String> {
    unsafe { WinHttpSendRequest(req.request.0, None, None, 0, 0, 0) }
        .map_err(|e| format!("WinHttpSendRequest {url}: {e}"))?;
    unsafe { WinHttpReceiveResponse(req.request.0, std::ptr::null_mut()) }
        .map_err(|e| format!("WinHttpReceiveResponse {url}: {e}"))?;

    let mut status = 0u32;
    let mut len = std::mem::size_of::<u32>() as u32;
    let mut index = 0u32;
    unsafe {
        WinHttpQueryHeaders(
            req.request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut len,
            &mut index,
        )
    }
    .map_err(|e| format!("WinHttpQueryHeaders {url}: {e}"))?;
    Ok(status)
}

fn read_chunk(req: &Request, buf: &mut [u8], url: &str) -> Result<usize, String> {
    let mut read = 0u32;
    unsafe {
        WinHttpReadData(
            req.request.0,
            buf.as_mut_ptr() as *mut c_void,
            buf.len() as u32,
            &mut read,
        )
    }
    .map_err(|e| format!("WinHttpReadData {url}: {e}"))?;
    Ok(read as usize)
}

/// Split an HTTP(S) URL into `(secure, host, port, path_and_query)`.
pub fn split_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let (secure, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err(format!("unsupported URL scheme: {url}"));
    };

    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(format!("missing host: {url}"));
    }

    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port))
            if !host.is_empty() && port.chars().all(|c| c.is_ascii_digit()) =>
        {
            let port = port
                .parse::<u16>()
                .map_err(|_| format!("bad port in {url}"))?;
            (host, port)
        }
        _ => (authority, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err(format!("missing host: {url}"));
    }

    Ok((secure, host.to_string(), port, path.to_string()))
}

pub fn http_get(url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let req = open_request(url)?;
    let status = send_and_receive(&req, url)?;
    if status != 200 {
        return Err(format!("HTTP {status} for {url}"));
    }

    let mut out = Vec::new();
    let mut buf = [0u8; READ_CHUNK];
    loop {
        let n = read_chunk(&req, &mut buf, url)?;
        if n == 0 {
            return Ok(out);
        }
        if out.len() + n > max_bytes {
            return Err(format!("response from {url} exceeds {max_bytes} bytes"));
        }
        out.extend_from_slice(&buf[..n]);
    }
}

pub fn download_to(
    url: &str,
    dest: &Path,
    expected_size: u64,
    on_progress: &mut dyn FnMut(u64, u64),
    should_cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    let result = download_inner(url, dest, expected_size, on_progress, should_cancel);
    if result.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    result
}

fn download_inner(
    url: &str,
    dest: &Path,
    expected_size: u64,
    on_progress: &mut dyn FnMut(u64, u64),
    should_cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    let req = open_request(url)?;
    let status = send_and_receive(&req, url)?;
    if status != 200 {
        return Err(format!("HTTP {status} for {url}"));
    }

    let mut file =
        std::fs::File::create(dest).map_err(|e| format!("create {}: {e}", dest.display()))?;
    let mut hasher = Sha256::new()?;
    let mut total = 0u64;
    let mut buf = [0u8; READ_CHUNK];

    loop {
        if should_cancel() {
            return Err("download cancelled".into());
        }
        let n = read_chunk(&req, &mut buf, url)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > expected_size {
            return Err(format!(
                "download from {url} is larger than expected ({expected_size} bytes)"
            ));
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("write {}: {e}", dest.display()))?;
        hasher.update(&buf[..n])?;
        on_progress(total, expected_size);
    }

    file.flush()
        .map_err(|e| format!("flush {}: {e}", dest.display()))?;
    if total != expected_size {
        return Err(format!(
            "download size mismatch for {url}: expected {expected_size}, got {total}"
        ));
    }
    hasher.finish_hex()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    /// Serve exactly one request, then return the bound port.
    fn serve_once(status: u16, body: &[u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = body.to_vec();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        port
    }

    fn temp_path() -> std::path::PathBuf {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "snowtale-http-test-{}-{n}.bin",
            std::process::id()
        ))
    }

    #[test]
    fn splits_https_url() {
        assert_eq!(
            split_url("https://api.github.com/repos/x/y").unwrap(),
            (true, "api.github.com".into(), 443, "/repos/x/y".into())
        );
    }

    #[test]
    fn splits_loopback_http_url() {
        assert_eq!(
            split_url("http://127.0.0.1:8765/latest.json").unwrap(),
            (false, "127.0.0.1".into(), 8765, "/latest.json".into())
        );
    }

    #[test]
    fn rejects_unsupported_scheme() {
        assert!(split_url("ftp://x/y").is_err());
    }

    #[test]
    fn http_get_returns_body() {
        let port = serve_once(200, b"hello");
        let body = http_get(&format!("http://127.0.0.1:{port}/x"), 1024).unwrap();
        assert_eq!(body, b"hello");
    }

    #[test]
    fn http_get_rejects_non_200() {
        let port = serve_once(404, b"nope");
        assert!(http_get(&format!("http://127.0.0.1:{port}/x"), 1024).is_err());
    }

    #[test]
    fn http_get_enforces_max_bytes() {
        let port = serve_once(200, &[b'x'; 100]);
        assert!(http_get(&format!("http://127.0.0.1:{port}/x"), 10).is_err());
    }

    #[test]
    fn download_writes_file_and_hashes() {
        let port = serve_once(200, b"abc");
        let dest = temp_path();
        let hash = download_to(
            &format!("http://127.0.0.1:{port}/asset.exe"),
            &dest,
            3,
            &mut |_, _| {},
            &|| false,
        )
        .unwrap();
        let data = std::fs::read(&dest).unwrap();
        let _ = std::fs::remove_file(&dest);
        assert_eq!(data, b"abc");
        assert_eq!(
            hash,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn download_rejects_size_mismatch() {
        let port = serve_once(200, b"abc");
        let dest = temp_path();
        let result = download_to(
            &format!("http://127.0.0.1:{port}/asset.exe"),
            &dest,
            4,
            &mut |_, _| {},
            &|| false,
        );
        let exists = dest.exists();
        let _ = std::fs::remove_file(&dest);
        assert!(result.is_err());
        assert!(!exists, "partial file must be removed");
    }
}
