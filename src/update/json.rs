//! Minimal hand-written parser for the GitHub "latest release" JSON.
//!
//! Only the fields the updater needs are extracted. The scanner is deliberately
//! tolerant of field order and unknown fields, but rejects truncated or
//! structurally invalid responses.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRelease {
    pub tag: String,
    pub html_url: String,
    pub assets: Vec<ParsedAsset>,
}

pub fn parse_latest_release(json: &str) -> Result<ParsedRelease, String> {
    let tag = string_field(json, "tag_name").ok_or("missing tag_name")?;
    let html_url = string_field(json, "html_url").unwrap_or_default();
    let assets = assets(json)?;
    Ok(ParsedRelease {
        tag,
        html_url,
        assets,
    })
}

fn assets(json: &str) -> Result<Vec<ParsedAsset>, String> {
    let Some(after_key) = find_key(json, "assets") else {
        return Ok(Vec::new());
    };
    let bytes = json.as_bytes();
    let mut i = skip_ws(bytes, after_key);
    if bytes.get(i) != Some(&b':') {
        return Err("assets is not an object field".into());
    }
    i = skip_ws(bytes, i + 1);
    if bytes.get(i) != Some(&b'[') {
        return Err("assets is not an array".into());
    }
    i += 1;

    let mut out = Vec::new();
    loop {
        i = skip_ws_and_commas(bytes, i);
        match bytes.get(i) {
            Some(b']') => return Ok(out),
            Some(b'{') => {
                let end = object_end(json, i).ok_or("unterminated asset object")?;
                out.push(parse_asset(&json[i..end])?);
                i = end;
            }
            None => return Err("unterminated assets array".into()),
            Some(_) => return Err("unexpected token in assets array".into()),
        }
    }
}

fn parse_asset(object: &str) -> Result<ParsedAsset, String> {
    let name = string_field(object, "name").ok_or("asset missing name")?;
    let url = string_field(object, "browser_download_url")
        .ok_or("asset missing browser_download_url")?;
    let size = u64_field(object, "size").unwrap_or(0);
    let digest = optional_string_field(object, "digest");
    Ok(ParsedAsset {
        name,
        url,
        size,
        digest,
    })
}

pub fn select_asset<'a>(release: &'a ParsedRelease, tag: &str) -> Option<&'a ParsedAsset> {
    let exact = format!("SnowTale-Windows-{tag}-x64.exe");
    let pick = |name: &str| {
        release
            .assets
            .iter()
            .find(|a| a.name == name && safe_name(&a.name))
    };
    // Newer releases use the stable, unversioned name; older releases used
    // the versioned asset name.
    pick("SnowTale-Windows-x64.exe")
        .or_else(|| pick(&exact))
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|a| a.name.ends_with("-x64.exe") && safe_name(&a.name))
        })
}

fn safe_name(name: &str) -> bool {
    !name.contains('/') && !name.contains('\\')
}

pub fn normalize_digest(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let hex = raw
        .strip_prefix("sha256:")
        .or_else(|| raw.strip_prefix("SHA256:"))
        .unwrap_or(raw);
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn parse_sums(text: &str, asset_name: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?;
        let name = name.strip_prefix('*').unwrap_or(name);
        if name == asset_name {
            return normalize_digest(hash);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Scanner
// ---------------------------------------------------------------------------

fn find_key(json: &str, key: &str) -> Option<usize> {
    let pattern = format!("\"{key}\"");
    json.find(&pattern).map(|i| i + pattern.len())
}

fn string_field(json: &str, key: &str) -> Option<String> {
    let after = find_key(json, key)?;
    let bytes = json.as_bytes();
    let mut i = skip_ws(bytes, after);
    if bytes.get(i) != Some(&b':') {
        return None;
    }
    i = skip_ws(bytes, i + 1);
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let (value, _) = parse_string(json, i)?;
    Some(value)
}

fn optional_string_field(json: &str, key: &str) -> Option<String> {
    let after = find_key(json, key)?;
    let bytes = json.as_bytes();
    let mut i = skip_ws(bytes, after);
    if bytes.get(i) != Some(&b':') {
        return None;
    }
    i = skip_ws(bytes, i + 1);
    if json[i..].starts_with("null") {
        return None;
    }
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let (value, _) = parse_string(json, i)?;
    Some(value)
}

fn u64_field(json: &str, key: &str) -> Option<u64> {
    let after = find_key(json, key)?;
    let bytes = json.as_bytes();
    let mut i = skip_ws(bytes, after);
    if bytes.get(i) != Some(&b':') {
        return None;
    }
    i = skip_ws(bytes, i + 1);
    let start = i;
    while bytes.get(i).is_some_and(|b| b.is_ascii_digit()) {
        i += 1;
    }
    if i == start {
        return None;
    }
    json[start..i].parse().ok()
}

fn parse_string(s: &str, start: usize) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Some((out, i + 1)),
            b'\\' => {
                i += 1;
                match *bytes.get(i)? {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex = s.get(i + 1..i + 5)?;
                        let code = u32::from_str_radix(hex, 16).ok()?;
                        out.push(char::from_u32(code)?);
                        i += 4;
                    }
                    _ => return None,
                }
            }
            b => {
                let ch = s[i..].chars().next()?;
                let _ = b;
                out.push(ch);
                i += ch.len_utf8() - 1;
            }
        }
        i += 1;
    }
    None
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while bytes
        .get(i)
        .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    {
        i += 1;
    }
    i
}

fn skip_ws_and_commas(bytes: &[u8], mut i: usize) -> usize {
    loop {
        i = skip_ws(bytes, i);
        if bytes.get(i) == Some(&b',') {
            i += 1;
        } else {
            return i;
        }
    }
}

/// End index (exclusive) of the object starting at `start` (which must be `{`).
fn object_end(json: &str, start: usize) -> Option<usize> {
    let bytes = json.as_bytes();
    debug_assert_eq!(bytes.get(start), Some(&b'{'));
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for i in start..bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{
      "html_url": "https://github.com/gnehzdnim/snowtale-win/releases/tag/v0.1.3",
      "assets": [
        {
          "digest": null,
          "size": 96,
          "browser_download_url": "https://github.com/gnehzdnim/snowtale-win/releases/download/v0.1.3/SHA256SUMS",
          "name": "SHA256SUMS"
        },
        {
          "name": "SnowTale-Windows-v0.1.3-x64.exe",
          "digest": "sha256:ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789",
          "browser_download_url": "https://github.com/gnehzdnim/snowtale-win/releases/download/v0.1.3/SnowTale-Windows-v0.1.3-x64.exe",
          "size": 900000
        }
      ],
      "tag_name": "v0.1.3"
    }"#;

    #[test]
    fn parses_reordered_fields() {
        let release = parse_latest_release(FIXTURE).unwrap();
        assert_eq!(release.tag, "v0.1.3");
        assert_eq!(
            release.html_url,
            "https://github.com/gnehzdnim/snowtale-win/releases/tag/v0.1.3"
        );
        assert_eq!(release.assets.len(), 2);
        assert_eq!(release.assets[0].name, "SHA256SUMS");
        assert_eq!(release.assets[1].size, 900000);
    }

    #[test]
    fn digest_missing_is_none() {
        let release = parse_latest_release(FIXTURE).unwrap();
        assert_eq!(release.assets[0].digest, None);
        assert_eq!(
            release.assets[1].digest.as_deref(),
            Some("sha256:ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789")
        );
    }

    #[test]
    fn normalizes_digest() {
        let upper = "sha256:ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789";
        assert_eq!(
            normalize_digest(upper).as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );
        assert_eq!(normalize_digest("md5:abc"), None);
        assert_eq!(normalize_digest("sha256:abc"), None);
    }

    #[test]
    fn selects_exact_asset() {
        let release = parse_latest_release(FIXTURE).unwrap();
        let asset = select_asset(&release, "v0.1.3").unwrap();
        assert_eq!(asset.name, "SnowTale-Windows-v0.1.3-x64.exe");
    }

    #[test]
    fn selects_stable_asset_name() {
        let release = ParsedRelease {
            tag: "v0.1.4".into(),
            html_url: String::new(),
            assets: vec![
                ParsedAsset {
                    name: "SHA256SUMS".into(),
                    url: "https://example.invalid/SHA256SUMS".into(),
                    size: 90,
                    digest: None,
                },
                ParsedAsset {
                    name: "SnowTale-Windows-x64.exe".into(),
                    url: "https://example.invalid/SnowTale-Windows-x64.exe".into(),
                    size: 900000,
                    digest: None,
                },
            ],
        };
        let asset = select_asset(&release, "v0.1.4").unwrap();
        assert_eq!(asset.name, "SnowTale-Windows-x64.exe");
    }

    #[test]
    fn rejects_asset_name_with_path() {
        let release = ParsedRelease {
            tag: "v0.1.3".into(),
            html_url: String::new(),
            assets: vec![ParsedAsset {
                name: "../SnowTale-Windows-v0.1.3-x64.exe".into(),
                url: "https://example.invalid/x".into(),
                size: 1,
                digest: None,
            }],
        };
        assert!(select_asset(&release, "v0.1.3").is_none());
    }

    #[test]
    fn rejects_truncated_json() {
        let truncated =
            r#"{"tag_name":"v0.1.3","assets":[{"name":"SnowTale-Windows-v0.1.3-x64.exe""#;
        assert!(parse_latest_release(truncated).is_err());
    }

    #[test]
    fn parses_sums_line() {
        let hash = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let text = format!("{hash}  SnowTale-Windows-v0.1.3-x64.exe\n");
        assert_eq!(
            parse_sums(&text, "SnowTale-Windows-v0.1.3-x64.exe").as_deref(),
            Some(hash)
        );
        assert_eq!(parse_sums(&text, "other.exe"), None);
    }
}
