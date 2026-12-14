//! Validation and normalization for `map_base_path` (`FVOCI_MAP_BASE_PATH`).
//!
//! Accepts `""` (disabled), same-origin path prefixes starting with a single `'/'`, or
//! explicit operator-controlled first-party `https://` basemap URLs (plus loopback
//! `http://127.0.0.1[:port]` / `http://localhost[:port]` only when `server_url` is plain
//! HTTP for local tests). Never echoes raw input values into startup error messages.

use anyhow::bail;

/// Transport scheme of `server_url`, controlling whether loopback `http://`
/// basemap origins are permitted for local tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerScheme {
    /// Plain `http://` server: permits loopback `http://127.0.0.1` and `http://localhost`.
    Http,
    /// TLS `https://` server: requires `https://` for any explicit basemap URL.
    Https,
}

impl ServerScheme {
    /// Derives the transport scheme from a `server_url` string.
    #[must_use]
    pub fn from_server_url(server_url: &str) -> Self {
        if server_url
            .trim()
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
        {
            Self::Https
        } else {
            Self::Http
        }
    }
}

/// Validates and normalizes `map_base_path` as empty, a strict same-origin path prefix,
/// or an explicit HTTPS basemap URL (plus loopback `http://` when `server_scheme` is `Http`).
pub(super) fn checked_map_base_path(
    raw: &str,
    server_scheme: ServerScheme,
) -> anyhow::Result<(String, Option<String>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok((String::new(), None));
    }
    if trimmed.contains(['?', '#', '\\'])
        || trimmed
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        bail!(
            "map_base_path contains a forbidden character \
             (query, fragment, backslash, whitespace, or control)"
        );
    }
    if trimmed.starts_with('/') {
        if trimmed.starts_with("//") {
            bail!(
                "map_base_path must be a same-origin path starting with a single '/' \
                 or an explicit https:// URL (never a protocol-relative host)"
            );
        }
        if trimmed.contains("//") {
            bail!("map_base_path must not contain empty path segments ('//')");
        }
        let normalized = trimmed.strip_suffix('/').unwrap_or(trimmed);
        if normalized.is_empty() {
            bail!(
                "map_base_path cannot be \"/\": use a dedicated prefix such as \"/api/geo\" or \"/tiles\""
            );
        }
        if has_invalid_path_segments(normalized) {
            bail!("map_base_path must not contain '.', '..', or encoded traversal path segments");
        }
        return Ok((normalized.to_owned(), None));
    }
    if trimmed.contains("://") {
        return checked_map_base_url(trimmed, server_scheme);
    }
    bail!(
        "map_base_path must be a same-origin path starting with a single '/' \
         or an explicit https:// URL"
    );
}

/// Validates and normalizes an explicit absolute basemap URL (`https://...` or loopback `http://...`).
fn checked_map_base_url(
    trimmed: &str,
    server_scheme: ServerScheme,
) -> anyhow::Result<(String, Option<String>)> {
    let after_scheme = trimmed.split_once("://").map_or("", |(_, rest)| rest);
    let (raw_authority, raw_path) = match after_scheme.find('/') {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, ""),
    };
    if raw_authority.is_empty() {
        bail!("map_base_path must name a host");
    }
    if raw_authority.contains('@') {
        bail!("map_base_path must not contain credentials");
    }
    if raw_path.contains("//") {
        bail!("map_base_path must not contain empty path segments ('//')");
    }
    let raw_path_trimmed = raw_path.strip_suffix('/').unwrap_or(raw_path);
    if has_invalid_path_segments(raw_path_trimmed) {
        bail!("map_base_path must not contain '.', '..', or encoded traversal path segments");
    }
    let url = reqwest::Url::parse(trimmed)
        .map_err(|err| anyhow::anyhow!("map_base_path is not a valid absolute URL ({err})"))?;
    if !url.username().is_empty() || url.password().is_some() {
        bail!("map_base_path must not contain credentials");
    }
    if url.query().is_some() || url.fragment().is_some() {
        bail!("map_base_path must not contain a query or fragment");
    }
    let Some(host_name) = url.host_str() else {
        bail!("map_base_path must name a host");
    };
    if host_name.starts_with('[') || host_name.contains(':') {
        bail!(
            "map_base_path must not use an IPv6 literal host \
             (unsupported by browser CSP host-source)"
        );
    }
    match url.scheme() {
        "https" => {}
        "http" if is_loopback_host(host_name) => {
            if server_scheme == ServerScheme::Https {
                bail!(
                    "map_base_path must use https:// when server_url uses https:// \
                     (loopback http:// is only allowed for non-HTTPS local servers)"
                );
            }
        }
        _ => {
            bail!(
                "map_base_path must use https:// (or loopback http://127.0.0.1 / \
                 http://localhost for non-HTTPS local tests)"
            );
        }
    }
    let host = match url.port() {
        Some(port) => format!("{host_name}:{port}"),
        None => host_name.to_owned(),
    };
    let origin = format!("{}://{host}", url.scheme());
    if !crate::config::is_policy_origin(&origin) {
        bail!("map_base_path names an origin a Content-Security-Policy cannot allow");
    }
    let path = url.path().strip_suffix('/').unwrap_or(url.path());
    if has_invalid_path_segments(path) {
        bail!("map_base_path must not contain '.', '..', or encoded traversal path segments");
    }
    Ok((format!("{origin}{path}"), Some(origin)))
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost")
}

/// Rejects empty, `.`, `..`, and percent-encoded traversal segments (`%2e`, `%2E`, `%2f`, `%5c`).
fn has_invalid_path_segments(path: &str) -> bool {
    path.split('/').skip(1).any(|segment| {
        if segment.is_empty() || segment == "." || segment == ".." {
            return true;
        }
        let decoded = percent_encoding::percent_decode_str(segment).decode_utf8_lossy();
        decoded == "." || decoded == ".." || decoded.contains(['/', '\\'])
    })
}
