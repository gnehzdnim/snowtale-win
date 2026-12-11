//! Update checking, download, and self-replacement support.

pub mod http;
pub mod install;
pub mod json;
pub mod sha256;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const VERSION: &str = env!("SNOWTALE_VERSION");

pub const DEFAULT_API_URL: &str =
    "https://api.github.com/repos/gnehzdnim/snowtale-win/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/gnehzdnim/snowtale-win/releases/latest";

const MAX_MANIFEST_BYTES: usize = 256 * 1024;
const MAX_SUMS_BYTES: usize = 64 * 1024;
const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub page_url: String,
    pub asset_name: String,
    pub asset_url: String,
    pub size: u64,
    pub sha256: Option<String>,
}

pub fn check_for_update(api_url: &str, current: &str) -> Result<Option<ReleaseInfo>, String> {
    let body = http::http_get(api_url, MAX_MANIFEST_BYTES)
        .map_err(|e| format!("fetch {api_url}: {e}"))?;
    let text = String::from_utf8(body).map_err(|e| format!("manifest is not UTF-8: {e}"))?;
    let release = json::parse_latest_release(&text)?;

    if parse_version(&release.tag).is_none() {
        return Ok(None);
    }
    if !is_newer(current, &release.tag) {
        return Ok(None);
    }

    let asset = json::select_asset(&release, &release.tag)
        .ok_or_else(|| format!("release {} has no x64 asset", release.tag))?;

    if asset.size == 0 || asset.size > MAX_ASSET_BYTES {
        return Err(format!("asset size {} is out of range", asset.size));
    }
    if !is_allowed_asset_url(&asset.url, api_url) {
        return Err(format!("refusing insecure asset URL: {}", asset.url));
    }

    let mut sha256 = asset.digest.as_deref().and_then(json::normalize_digest);
    if sha256.is_none() {
        if let Some(sums) = release.assets.iter().find(|a| a.name == "SHA256SUMS") {
            if is_allowed_asset_url(&sums.url, api_url) {
                if let Ok(body) = http::http_get(&sums.url, MAX_SUMS_BYTES) {
                    if let Ok(text) = String::from_utf8(body) {
                        sha256 = json::parse_sums(&text, &asset.name);
                    }
                }
            }
        }
    }

    let asset_name = asset.name.clone();
    let asset_url = asset.url.clone();
    let asset_size = asset.size;

    let page_url = if release.html_url.is_empty() {
        RELEASES_PAGE.to_string()
    } else {
        release.html_url
    };
    let tag = release.tag;
    let version = tag.strip_prefix('v').unwrap_or(&tag).to_string();

    Ok(Some(ReleaseInfo {
        version,
        tag,
        page_url,
        asset_name,
        asset_url,
        size: asset_size,
        sha256,
    }))
}

fn is_allowed_asset_url(asset_url: &str, api_url: &str) -> bool {
    let Ok((asset_secure, asset_host, _, _)) = http::split_url(asset_url) else {
        return false;
    };
    if asset_secure {
        return true;
    }
    let Ok((api_secure, api_host, _, _)) = http::split_url(api_url) else {
        return false;
    };
    !api_secure && is_loopback(&asset_host) && is_loopback(&api_host)
}

fn is_loopback(host: &str) -> bool {
    host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost")
}

/// True for a plain-HTTP loopback URL, the only endpoint Debug `--update-api`
/// is allowed to use.
pub fn is_loopback_url(url: &str) -> bool {
    matches!(http::split_url(url), Ok((false, host, _, _)) if is_loopback(&host))
}

// ---------------------------------------------------------------------------
// Background worker and UI events
// ---------------------------------------------------------------------------

pub const WM_UPDATE_EVENT: u32 = WM_APP + 2;

#[derive(Debug, Clone)]
pub enum UpdateEvent {
    Available(ReleaseInfo),
    UpToDate,
    Failed(String),
    Downloaded(ReleaseInfo, PathBuf),
}

static EVENT: Mutex<Option<UpdateEvent>> = Mutex::new(None);
static PROGRESS: AtomicU32 = AtomicU32::new(u32::MAX);
static BUSY: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn updates_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("SnowTale")
        .join("updates")
}

pub fn take_event() -> Option<UpdateEvent> {
    EVENT.lock().ok().and_then(|mut slot| slot.take())
}

pub fn is_busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

pub fn progress_percent() -> Option<u32> {
    let progress = PROGRESS.load(Ordering::SeqCst);
    (progress != u32::MAX).then_some(progress)
}

pub fn start_check(hwnd: HWND, api_url: String) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    CANCEL.store(false, Ordering::SeqCst);
    PROGRESS.store(u32::MAX, Ordering::SeqCst);
    let hwnd = hwnd.0 as isize;

    std::thread::spawn(move || {
        let event = match check_for_update(&api_url, VERSION) {
            Ok(Some(info)) => UpdateEvent::Available(info),
            Ok(None) => UpdateEvent::UpToDate,
            Err(error) => UpdateEvent::Failed(error),
        };
        BUSY.store(false, Ordering::SeqCst);
        post(hwnd, event);
    });
}

pub fn start_download(hwnd: HWND, info: ReleaseInfo) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    CANCEL.store(false, Ordering::SeqCst);
    PROGRESS.store(0, Ordering::SeqCst);
    let hwnd = hwnd.0 as isize;

    std::thread::spawn(move || {
        let event = match download(&info) {
            Ok(path) => UpdateEvent::Downloaded(info, path),
            Err(error) => UpdateEvent::Failed(error),
        };
        PROGRESS.store(u32::MAX, Ordering::SeqCst);
        BUSY.store(false, Ordering::SeqCst);
        post(hwnd, event);
    });
}

fn download(info: &ReleaseInfo) -> Result<PathBuf, String> {
    let expected = info
        .sha256
        .as_deref()
        .ok_or("release has no SHA-256 digest; refusing to install")?;
    let name = Path::new(&info.asset_name)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("bad asset name: {}", info.asset_name))?;

    let dir = updates_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let part = dir.join(format!("{name}.part"));
    let final_path = dir.join(name);

    let mut on_progress = |downloaded: u64, total: u64| {
        let percent = if total == 0 {
            0
        } else {
            (downloaded.saturating_mul(100) / total).min(100) as u32
        };
        PROGRESS.store(percent, Ordering::SeqCst);
    };
    let should_cancel = || CANCEL.load(Ordering::SeqCst);

    let actual = http::download_to(
        &info.asset_url,
        &part,
        info.size,
        &mut on_progress,
        &should_cancel,
    )?;
    if !actual.eq_ignore_ascii_case(expected) {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "SHA-256 mismatch: expected {expected}, got {actual}"
        ));
    }

    let _ = std::fs::remove_file(&final_path);
    std::fs::rename(&part, &final_path)
        .map_err(|e| format!("move {} into place: {e}", final_path.display()))?;
    Ok(final_path)
}

fn post(hwnd: isize, event: UpdateEvent) {
    if let Ok(mut slot) = EVENT.lock() {
        *slot = Some(event);
    }
    let hwnd = HWND(hwnd as *mut std::ffi::c_void);
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_UPDATE_EVENT, WPARAM(0), LPARAM(0));
    }
}

/// Parse a release tag such as `v0.1.2` or `0.1.2` into numeric components.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.strip_prefix('v').unwrap_or(s);
    let mut parts = s.split('.');
    let major = parse_component(parts.next()?)?;
    let minor = parse_component(parts.next()?)?;
    let patch = parse_component(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn parse_component(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// True when `candidate` is a strictly newer semantic version than `current`.
pub fn is_newer(current: &str, candidate: &str) -> bool {
    match (parse_version(current), parse_version(candidate)) {
        (Some(current), Some(candidate)) => candidate > current,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions_with_optional_v() {
        assert_eq!(parse_version("v0.1.2"), Some((0, 1, 2)));
        assert_eq!(parse_version("0.1.2"), Some((0, 1, 2)));
        assert_eq!(parse_version("v1.20.300"), Some((1, 20, 300)));
    }

    #[test]
    fn rejects_non_numeric_versions() {
        assert_eq!(parse_version("v0.2.0-beta"), None);
        assert_eq!(parse_version("latest"), None);
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.1.2", "v0.1.3"));
        assert!(is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("0.1.2", "v0.1.2"));
        assert!(!is_newer("0.1.2", "v0.1.1"));
        assert!(!is_newer("0.1.2", "not-a-version"));
    }

    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn bind() -> (TcpListener, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    fn serve_on(listener: TcpListener, routes: Vec<(&'static str, u16, Vec<u8>)>) {
        let n = routes.len();
        std::thread::spawn(move || {
            for _ in 0..n {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buf = [0u8; 8192];
                let read = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..read]);
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let (status, body) = routes
                    .iter()
                    .find(|(p, _, _)| *p == path)
                    .map(|(_, status, body)| (*status, body.clone()))
                    .unwrap_or((404, Vec::new()));
                let reason = if status == 200 { "OK" } else { "Error" };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
    }

    fn release_json(
        port: u16,
        tag: &str,
        digest: Option<&str>,
        with_sums: bool,
    ) -> Vec<u8> {
        let digest_field = match digest {
            Some(digest) => format!("\"digest\":\"{digest}\""),
            None => "\"digest\":null".to_string(),
        };
        let sums_asset = if with_sums {
            format!(
                r#",{{"name":"SHA256SUMS","browser_download_url":"http://127.0.0.1:{port}/SHA256SUMS","size":96,"digest":null}}"#
            )
        } else {
            String::new()
        };
        format!(
            r#"{{
              "tag_name": "{tag}",
              "html_url": "https://github.com/gnehzdnim/snowtale-win/releases/tag/{tag}",
              "assets": [
                {{"name":"SnowTale-Windows-{tag}-x64.exe","browser_download_url":"http://127.0.0.1:{port}/asset.exe","size":900000,{digest_field}}}{sums_asset}
              ]
            }}"#
        )
        .into_bytes()
    }

    fn hash() -> &'static str {
        "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"
    }

    #[test]
    fn newer_release_with_digest_is_available() {
        let (listener, port) = bind();
        let digest = format!("sha256:{}", hash().to_uppercase());
        serve_on(
            listener,
            vec![(
                "/latest.json",
                200,
                release_json(port, "v0.1.3", Some(&digest), false),
            )],
        );
        let info = check_for_update(
            &format!("http://127.0.0.1:{port}/latest.json"),
            "0.1.2",
        )
        .unwrap()
        .expect("update available");
        assert_eq!(info.version, "0.1.3");
        assert_eq!(info.tag, "v0.1.3");
        assert_eq!(info.asset_name, "SnowTale-Windows-v0.1.3-x64.exe");
        assert_eq!(info.size, 900000);
        assert_eq!(info.sha256.as_deref(), Some(hash()));
    }

    #[test]
    fn same_version_is_up_to_date() {
        let (listener, port) = bind();
        serve_on(
            listener,
            vec![(
                "/latest.json",
                200,
                release_json(port, "v0.1.2", None, false),
            )],
        );
        assert!(
            check_for_update(&format!("http://127.0.0.1:{port}/latest.json"), "0.1.2")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn digest_missing_is_allowed_but_has_no_hash() {
        let (listener, port) = bind();
        serve_on(
            listener,
            vec![(
                "/latest.json",
                200,
                release_json(port, "v0.1.3", None, false),
            )],
        );
        let info = check_for_update(
            &format!("http://127.0.0.1:{port}/latest.json"),
            "0.1.2",
        )
        .unwrap()
        .expect("update available");
        assert_eq!(info.sha256, None);
    }

    #[test]
    fn sums_asset_supplies_hash() {
        let (listener, port) = bind();
        let sums = format!("{}  SnowTale-Windows-v0.1.3-x64.exe\n", hash());
        serve_on(
            listener,
            vec![
                (
                    "/latest.json",
                    200,
                    release_json(port, "v0.1.3", None, true),
                ),
                ("/SHA256SUMS", 200, sums.into_bytes()),
            ],
        );
        let info = check_for_update(
            &format!("http://127.0.0.1:{port}/latest.json"),
            "0.1.2",
        )
        .unwrap()
        .expect("update available");
        assert_eq!(info.sha256.as_deref(), Some(hash()));
    }

    #[test]
    fn rejects_non_json_body() {
        let (listener, port) = bind();
        serve_on(
            listener,
            vec![(
                "/latest.json",
                200,
                b"<html>not json</html>".to_vec(),
            )],
        );
        assert!(
            check_for_update(&format!("http://127.0.0.1:{port}/latest.json"), "0.1.2")
                .is_err()
        );
    }

    #[test]
    fn rejects_http_error() {
        let (listener, port) = bind();
        serve_on(
            listener,
            vec![("/latest.json", 403, b"rate limited".to_vec())],
        );
        assert!(
            check_for_update(&format!("http://127.0.0.1:{port}/latest.json"), "0.1.2")
                .is_err()
        );
    }

    #[test]
    fn loopback_url_check() {
        assert!(is_loopback_url("http://127.0.0.1:8765/latest.json"));
        assert!(is_loopback_url("http://localhost:8765/latest.json"));
        assert!(!is_loopback_url("https://127.0.0.1:8765/latest.json"));
        assert!(!is_loopback_url("http://example.com/latest.json"));
    }

    #[test]
    fn rejects_plain_http_asset_from_https_api() {
        assert!(!is_allowed_asset_url(
            "http://example.com/x.exe",
            "https://api.github.com/repos/x/y"
        ));
        assert!(is_allowed_asset_url(
            "https://github.com/x/y.exe",
            "https://api.github.com/repos/x/y"
        ));
        assert!(is_allowed_asset_url(
            "http://127.0.0.1:1/x.exe",
            "http://127.0.0.1:1/latest.json"
        ));
    }
}
