//! Public-origin computation and RFC 4918 `Destination` URI resolution (trusted-proxy
//! aware, enforcing `502 Bad Gateway` for foreign hosts while allowing reverse-proxied
//! HTTPS URLs and absolute-path destinations per `litmus` `copy_abspath`).

use axum::http::header::HOST;
use axum::http::{HeaderMap, Uri};
use fvoci_webdav::{PathMode, parse_relative_path};

use crate::app::App;
use crate::request_log::Peer;

/// External scheme + authority under which the server is addressed by the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ExternalOrigin {
    pub(super) scheme: String,
    pub(super) host: String,
    pub(super) port: Option<u16>,
    pub(super) base_path: String,
}

/// Target namespace parsed from a WebDAV path (either the request URI or `Destination`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DavRoute {
    /// `/dav` or `/dav/` root (only `OPTIONS` succeeds here).
    ServiceRoot,
    /// `/dav/personal` or `/dav/personal/…`.
    Personal(Vec<String>),
    /// `/dav/w/{workspace_id}` or `/dav/w/{workspace_id}/…`.
    Workspace {
        workspace_id: String,
        segments: Vec<String>,
    },
    /// `/dav/_tus/{upload_id}` (TUS v1.0.0 upload endpoint; wired on top of core DAV).
    Tus(String),
    /// `/dav/vault` or `/dav/vault/` root (`OPTIONS` -> `200 OK`, other methods -> `404`).
    VaultRoot,
    /// `/dav/vault/personal` or `/dav/vault/personal/…`.
    VaultPersonal(Vec<String>),
    /// `/dav/vault/w/{workspace_id}` or `/dav/vault/w/{workspace_id}/…`.
    VaultWorkspace {
        workspace_id: String,
        segments: Vec<String>,
    },
}

/// Why a `Destination` header was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DestinationError {
    /// Missing or syntactically invalid URI / path / Windows-unsafe segment -> 400.
    BadRequest(String),
    /// Destination names a different host/scheme/port -> 502 Bad Gateway (RFC 4918 §9.8.5).
    ForeignHost,
    /// Destination path does not point under `/dav/…` -> 403/502.
    OutsideDav,
}

impl ExternalOrigin {
    /// Derives the server's external origin from `server_url`, the request's `Host`, and
    /// (only when the TCP peer is inside `trusted_proxies`) `X-Forwarded-Proto` and
    /// `X-Forwarded-Host`.
    pub(super) fn from_request(app: &App, headers: &HeaderMap, peer: Option<Peer>) -> Self {
        let server_uri: Option<Uri> = app.config().server_url.trim().parse().ok();
        let base_path = base_path_of(&app.config().server_url);
        let default_scheme = server_uri
            .as_ref()
            .and_then(Uri::scheme_str)
            .map_or_else(|| "http".to_owned(), str::to_ascii_lowercase);
        let (default_host, default_port) = server_uri
            .as_ref()
            .and_then(|u| u.authority().map(parse_authority))
            .unwrap_or_else(|| ("localhost".to_owned(), None));

        let trusted = matches!(
            peer,
            Some(Peer::Tcp(addr)) if app.settings().trusted_proxies().trusts(addr.ip())
        );

        let forwarded_proto = trusted
            .then(|| first_forwarded_token(headers, "x-forwarded-proto"))
            .flatten()
            .filter(|s| matches!(s.as_str(), "http" | "https"));
        let forwarded_host = trusted
            .then(|| first_forwarded_token(headers, "x-forwarded-host"))
            .flatten()
            .and_then(|raw| parse_host_port(&raw));

        let req_host = headers
            .get(HOST)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_host_port);

        let scheme = forwarded_proto.unwrap_or(default_scheme);
        let (host, port) = forwarded_host
            .or(req_host)
            .unwrap_or((default_host, default_port));
        let port = normalize_port(&scheme, port);
        Self {
            scheme,
            host,
            port,
            base_path,
        }
    }

    /// Formats an absolute external URL (`scheme://authority<base_path><path_under_base>`)
    /// so clients like `rclone` oCIS/TUS receive a valid absolute `Location` header behind
    /// reverse proxies.
    pub(super) fn url_for(&self, path_under_base: &str) -> String {
        let host = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let authority = match self.port {
            Some(p) => format!("{host}:{p}"),
            None => host,
        };
        format!(
            "{}://{authority}{}{path_under_base}",
            self.scheme, self.base_path
        )
    }

    /// Returns `true` when `(scheme, host, port)` matches this server's external origin
    /// (or the configured `server_url` origin, allowing reverse proxies that rewrite `Host`).
    fn matches_origin(&self, app: &App, scheme: &str, host: &str, port: Option<u16>) -> bool {
        let s = scheme.to_ascii_lowercase();
        let h = host.to_ascii_lowercase();
        let p = normalize_port(&s, port);
        if s == self.scheme && h == self.host && p == self.port {
            return true;
        }
        if let Ok(cfg_uri) = app.config().server_url.trim().parse::<Uri>()
            && let (Some(cs), Some(ca)) = (cfg_uri.scheme_str(), cfg_uri.authority())
        {
            let cs = cs.to_ascii_lowercase();
            let (ch, cp) = parse_authority(ca);
            if s == cs && h == ch && p == normalize_port(&cs, cp) {
                return true;
            }
        }
        false
    }
}

/// Extracts the normalized base path from `server_url` (empty string when served at `/`).
pub(super) fn base_path_of(server_url: &str) -> String {
    let trimmed = server_url.trim();
    let Ok(uri) = trimmed.parse::<Uri>() else {
        return String::new();
    };
    let path = uri.path().trim_end_matches('/');
    if path.is_empty() || path == "/" {
        String::new()
    } else {
        path.to_owned()
    }
}

/// Parses a `Destination` header value (absolute URL or origin-form absolute path) into
/// a write-validated [`DavRoute`].
pub(super) fn parse_destination(
    app: &App,
    headers: &HeaderMap,
    peer: Option<Peer>,
) -> Result<DavRoute, DestinationError> {
    let raw = headers
        .get("destination")
        .ok_or_else(|| DestinationError::BadRequest("missing Destination header".to_owned()))?
        .to_str()
        .map_err(|_| {
            DestinationError::BadRequest("Destination header must be valid UTF-8".to_owned())
        })?
        .trim();
    if raw.is_empty() {
        return Err(DestinationError::BadRequest(
            "Destination header is empty".to_owned(),
        ));
    }
    parse_dav_uri(app, headers, peer, raw, PathMode::Write)
}

/// Parses an absolute URI or origin-form absolute path (such as `Destination` or an `If`
/// header `<Resource-Tag>`) into a [`DavRoute`], enforcing trusted-proxy external origin.
pub(super) fn parse_dav_uri(
    app: &App,
    headers: &HeaderMap,
    peer: Option<Peer>,
    raw: &str,
    mode: PathMode,
) -> Result<DavRoute, DestinationError> {
    let origin = ExternalOrigin::from_request(app, headers, peer);
    let raw_path = if raw.starts_with('/') {
        raw.split(['?', '#']).next().unwrap_or(raw).to_owned()
    } else {
        let uri: Uri = raw
            .parse()
            .map_err(|_| DestinationError::BadRequest("URI is malformed".to_owned()))?;
        let Some(scheme) = uri.scheme_str() else {
            return Err(DestinationError::BadRequest(
                "URI must be an absolute URI or absolute path".to_owned(),
            ));
        };
        let Some(authority) = uri.authority() else {
            return Err(DestinationError::BadRequest(
                "URI is missing authority".to_owned(),
            ));
        };
        let (host, port) = parse_authority(authority);
        if !origin.matches_origin(app, scheme, &host, port) {
            return Err(DestinationError::ForeignHost);
        }
        uri.path().to_owned()
    };
    if raw.contains('#') {
        return Err(DestinationError::BadRequest(
            "URI must not contain a fragment".to_owned(),
        ));
    }
    parse_dav_route(&raw_path, &origin.base_path, mode).map_err(|err| match err {
        RouteParseError::NotUnderDav => DestinationError::OutsideDav,
        RouteParseError::BadRequest(msg) => DestinationError::BadRequest(msg),
    })
}

/// Error returned while splitting a raw request path into a [`DavRoute`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RouteParseError {
    /// Path does not start with `<base_path>/dav`.
    NotUnderDav,
    /// Invalid percent-encoding, UTF-8, dot segment, raw `#`, or Windows-unsafe name.
    BadRequest(String),
}

/// Parses a raw request path (with optional `base_path` prefix) into a [`DavRoute`].
pub(super) fn parse_dav_route(
    raw_path: &str,
    base_path: &str,
    mode: PathMode,
) -> Result<DavRoute, RouteParseError> {
    let after_base = if base_path.is_empty() {
        raw_path
    } else {
        raw_path
            .strip_prefix(base_path)
            .ok_or(RouteParseError::NotUnderDav)?
    };
    let rest = if after_base == "/dav" {
        ""
    } else if let Some(tail) = after_base.strip_prefix("/dav/") {
        tail
    } else {
        return Err(RouteParseError::NotUnderDav);
    };
    if rest.is_empty() {
        return Ok(DavRoute::ServiceRoot);
    }
    if rest.contains('#') {
        return Err(RouteParseError::BadRequest(
            "request path must not contain a '#' fragment".to_owned(),
        ));
    }
    let (first, tail) = match rest.split_once('/') {
        Some((head, tail)) => (head, tail),
        None => (rest, ""),
    };
    match first {
        "personal" => {
            let parsed = parse_relative_path(tail, mode)
                .map_err(|e| RouteParseError::BadRequest(e.to_string()))?;
            Ok(DavRoute::Personal(
                parsed
                    .into_iter()
                    .map(fvoci_webdav::DavSegment::into_string)
                    .collect(),
            ))
        }
        "w" => {
            let (ws_id, ws_tail) = match tail.split_once('/') {
                Some((id, rest_tail)) => (id, rest_tail),
                None => (tail, ""),
            };
            if ws_id.is_empty() {
                return Err(RouteParseError::NotUnderDav);
            }
            let parsed = parse_relative_path(ws_tail, mode)
                .map_err(|e| RouteParseError::BadRequest(e.to_string()))?;
            Ok(DavRoute::Workspace {
                workspace_id: ws_id.to_owned(),
                segments: parsed
                    .into_iter()
                    .map(fvoci_webdav::DavSegment::into_string)
                    .collect(),
            })
        }
        "_tus" => {
            let id = tail.trim_end_matches('/');
            if id.is_empty() || id.contains('/') {
                return Err(RouteParseError::NotUnderDav);
            }
            Ok(DavRoute::Tus(id.to_owned()))
        }
        "vault" => parse_vault_subroute(tail, mode),
        _ => Err(RouteParseError::NotUnderDav),
    }
}

fn parse_vault_subroute(tail: &str, mode: PathMode) -> Result<DavRoute, RouteParseError> {
    if tail.is_empty() {
        return Ok(DavRoute::VaultRoot);
    }
    let (sub, rest) = match tail.split_once('/') {
        Some((head, rest)) => (head, rest),
        None => (tail, ""),
    };
    match sub {
        "personal" => {
            let parsed = parse_relative_path(rest, mode)
                .map_err(|e| RouteParseError::BadRequest(e.to_string()))?;
            Ok(DavRoute::VaultPersonal(
                parsed
                    .into_iter()
                    .map(fvoci_webdav::DavSegment::into_string)
                    .collect(),
            ))
        }
        "w" => {
            let (ws_id, ws_tail) = match rest.split_once('/') {
                Some((id, rest_tail)) => (id, rest_tail),
                None => (rest, ""),
            };
            if ws_id.is_empty() {
                return Err(RouteParseError::NotUnderDav);
            }
            let parsed = parse_relative_path(ws_tail, mode)
                .map_err(|e| RouteParseError::BadRequest(e.to_string()))?;
            Ok(DavRoute::VaultWorkspace {
                workspace_id: ws_id.to_owned(),
                segments: parsed
                    .into_iter()
                    .map(fvoci_webdav::DavSegment::into_string)
                    .collect(),
            })
        }
        _ => Err(RouteParseError::NotUnderDav),
    }
}

/// Builds a [`Href`] from a base path, namespace prefix, and relative segments.
pub(super) fn href_for_prefix(
    base_path: &str,
    namespace_prefix: &[String],
    rel_segments: &[String],
    kind: fvoci_model::dav::DavNodeKind,
) -> Result<fvoci_webdav::Href, super::DavReject> {
    let mut all: Vec<&str> = Vec::new();
    for seg in base_path.split('/').filter(|s| !s.is_empty()) {
        all.push(seg);
    }
    for seg in namespace_prefix {
        all.push(seg.as_str());
    }
    for seg in rel_segments {
        all.push(seg.as_str());
    }
    let res = match kind {
        fvoci_model::dav::DavNodeKind::Collection => fvoci_webdav::Href::collection(all),
        fvoci_model::dav::DavNodeKind::Resource => fvoci_webdav::Href::resource(all),
    };
    res.map_err(|_| {
        super::reject(axum::response::IntoResponse::into_response(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        ))
    })
}

/// Builds a map of ancestor node IDs (plus optional target node) to their canonical [`Href`].
pub(super) fn ancestor_href_map_for_prefix(
    base_path: &str,
    namespace_prefix: &[String],
    segments: &[String],
    ancestor_ids: &[String],
    target: Option<(&fvoci_model::dav::DavNode, &fvoci_webdav::Href)>,
) -> std::collections::BTreeMap<String, fvoci_webdav::Href> {
    let mut map = std::collections::BTreeMap::new();
    for (idx, id) in ancestor_ids.iter().enumerate() {
        let prefix = &segments[..idx.min(segments.len())];
        if let Ok(href) = href_for_prefix(
            base_path,
            namespace_prefix,
            prefix,
            fvoci_model::dav::DavNodeKind::Collection,
        ) {
            map.insert(id.clone(), href);
        }
    }
    if let Some((node, href)) = target {
        map.insert(node.id.clone(), href.clone());
    }
    map
}

fn first_forwarded_token(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(name)?.to_str().ok()?;
    let first = raw.split(',').next()?.trim();
    (!first.is_empty()).then(|| first.to_ascii_lowercase())
}

fn parse_authority(authority: &axum::http::uri::Authority) -> (String, Option<u16>) {
    (authority.host().to_ascii_lowercase(), authority.port_u16())
}

fn parse_host_port(raw: &str) -> Option<(String, Option<u16>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let authority: axum::http::uri::Authority = trimmed.parse().ok()?;
    Some(parse_authority(&authority))
}

fn normalize_port(scheme: &str, port: Option<u16>) -> Option<u16> {
    match (scheme, port) {
        ("http", Some(80)) | ("https", Some(443)) => None,
        (_, other) => other,
    }
}
