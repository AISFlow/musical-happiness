//! Serving the web app: the files under `static/` and the `index.html` shell.
//!
//! Every path that is neither an API route nor a static file gets `index.html`, so that
//! the web app's client-side routes can be opened directly. Cache headers are set so that
//! the server can sit behind a CDN.

mod csp;
mod discovery;
mod site_meta;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use axum::body::Body;
use axum::extract::{OriginalUri, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_ORIGIN, ALLOW, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE,
    HeaderName, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderValue, Method, Request, StatusCode, Uri};
use axum::middleware;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use tower::ServiceExt as _;
use tower_http::services::ServeDir;

pub(crate) use discovery::{origin_routes, send_robots_tag};

use crate::config::SecurityContact;
use crate::error::AppError;
use csp::{CspManifest, index_csp_without_hashes, strict_index_csp};
use discovery::{SecurityTxt, https_origin_of};

/// The body of the answer to a path that names nothing.
const NOT_FOUND_BODY: &str = "not found\n";

/// The placeholder in `index.html` that is replaced with the base URL.
const BASE_URL_PLACEHOLDER: &str = "{{.BaseURL}}";

/// The policy of every HTML document under `static/`.
///
/// The one such document is the web app's file viewer frame. The app frames it with
/// `sandbox="allow-scripts"`; this sandboxes it the same way when it is opened on its
/// own, so that it never runs with the app's origin, and restricts framing to the app's
/// own origin.
const STATIC_DOCUMENT_POLICY: &str = "sandbox allow-scripts; frame-ancestors 'self'";

/// Baseline browser capability lockdown sent on every response.
const PERMISSIONS_POLICY_VALUE: &str =
    "camera=(), microphone=(), geolocation=(), payment=(), usb=()";

/// One-year `Strict-Transport-Security` policy sent when `server_url` uses HTTPS.
const HSTS_POLICY: &str = "max-age=31536000; includeSubDomains";

/// Whether responses carry `Strict-Transport-Security` (enabled when `server_url` starts
/// with `https://`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransportSecurity {
    /// `server_url` uses `http://`: do not send `Strict-Transport-Security`.
    PlainHttp,
    /// `server_url` uses `https://`: send `Strict-Transport-Security`.
    Https,
}

/// The web app directory (`web_app_path`) and how it is served.
#[derive(Debug, Clone)]
pub struct WebRoot {
    root: PathBuf,
    base_url: String,
    https_origin: Option<String>,
    security_txt: Option<SecurityTxt>,
    /// The origin the app's pages may send files to besides their own: the bucket's,
    /// when the server signs uploads to it.
    upload_origin: Option<String>,
    /// Explicit first-party basemap origin (e.g. `https://maps.fvoci.com`) allowed in
    /// `connect-src` when `map_base_path` names an external HTTPS or loopback URL.
    map_origin: Option<String>,
    logged_missing_csp: Arc<AtomicBool>,
}

impl WebRoot {
    /// Creates the web root for the `web_app_path` and `server_url` settings.
    pub fn new(web_app_path: impl AsRef<Path>, server_url: &str) -> Self {
        Self {
            root: web_app_path.as_ref().to_path_buf(),
            base_url: base_url(server_url),
            https_origin: https_origin_of(server_url),
            security_txt: None,
            upload_origin: None,
            map_origin: None,
            logged_missing_csp: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Configures the `/.well-known/security.txt` response for this web root.
    #[must_use]
    pub(crate) fn with_security_contact(mut self, contact: Option<SecurityContact>) -> Self {
        self.security_txt =
            contact.map(|contact| SecurityTxt::new(contact, self.https_origin.as_deref()));
        self
    }

    /// Lets the app's pages send files to `origin` (`https://host[:port]`, as
    /// [`crate::config::PublicBucket`] reads it), the bucket's, and to no other.
    #[must_use]
    pub fn with_upload_origin(mut self, origin: Option<String>) -> Self {
        self.upload_origin = origin;
        self
    }

    /// Lets the app's pages fetch vector basemap assets from `origin` (`https://host[:port]`
    /// or loopback `http://127.0.0.1[:port]` / `http://localhost[:port]` on non-HTTPS servers),
    /// and from no other external host.
    #[must_use]
    pub fn with_map_origin(mut self, origin: Option<String>) -> Self {
        if let Some(valid) = origin
            .as_deref()
            .filter(|candidate| crate::config::is_policy_origin(candidate))
        {
            tracing::info!(
                map_origin = %valid,
                "explicit first-party basemap origin allowed in index CSP connect-src"
            );
        }
        self.map_origin = origin;
        self
    }

    /// The `/.well-known/security.txt` policy, or `None` when `security_contact` is unset.
    pub(crate) fn security_txt(&self) -> Option<&SecurityTxt> {
        self.security_txt.as_ref()
    }

    /// The path the web app is served under: the path part of `server_url`.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Whether `server_url` uses `https://` and responses should carry HSTS.
    pub(crate) fn transport_security(&self) -> TransportSecurity {
        if self.https_origin.is_some() {
            TransportSecurity::Https
        } else {
            TransportSecurity::PlainHttp
        }
    }

    /// Serves the file `path` names under `static/`.
    ///
    /// `path` is the request path after `/static/`. Responses carry `Cache-Control`:
    /// a file whose name contains a content hash may be cached forever, any other file
    /// must be revalidated. A `.zst`, `.br` or `.gz` file next to the requested one is
    /// served instead when the client accepts that encoding (the one it prefers; zstd,
    /// then brotli, then gzip on a tie).
    ///
    /// Any origin may read these files: the file viewer's frame has an opaque origin and
    /// loads the app's scripts, style sheets and fonts across origins, and they are the
    /// public build, sent without credentials. An HTML document is sandboxed (it is the
    /// viewer's frame); whether it is one is read from the type the file service gave
    /// it, not from the requested name, which may be percent-encoded.
    pub async fn serve_static(&self, path: &str, request: Request<Body>) -> Response {
        let Ok(uri) = format!("/{path}").parse::<Uri>() else {
            return not_found();
        };
        let (mut parts, body) = request.into_parts();
        parts.uri = uri;

        let files = ServeDir::new(self.root.join("static"))
            .append_index_html_on_directories(false)
            .precompressed_zstd()
            .precompressed_br()
            .precompressed_gzip();
        let mut response = match files.oneshot(Request::from_parts(parts, body)).await {
            Ok(response) => response.map(Body::new),
            Err(never) => match never {},
        };
        if response.status() == StatusCode::NOT_FOUND {
            return not_found();
        }

        let file_name = path.rsplit('/').next().unwrap_or(path);
        let headers = response.headers_mut();
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
        let active_document = headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(is_sandboxed_static_mime);
        if active_document {
            headers.insert(
                CONTENT_SECURITY_POLICY,
                HeaderValue::from_static(STATIC_DOCUMENT_POLICY),
            );
        }

        let cacheable = matches!(
            response.status(),
            StatusCode::OK | StatusCode::PARTIAL_CONTENT | StatusCode::NOT_MODIFIED
        );
        if cacheable {
            // The parts the file was opened by: empty and `.` parts name no directory.
            let decoded = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
            let mut parts = decoded
                .split('/')
                .filter(|part| !part.is_empty() && *part != ".");
            let policy = if parts.next() == Some("version.json") && parts.next().is_none() {
                "no-store"
            } else if has_content_hash(file_name) {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static(policy));
        }
        response
    }

    /// Serves `index.html` with the base URL filled in.
    ///
    /// The file and `csp.json` are read on every request, so a new build of the web app
    /// is picked up without a restart, and the response must be revalidated by caches.
    pub async fn serve_index(&self) -> Response {
        self.render_index(None, StatusCode::OK).await
    }

    async fn index_csp_header(&self) -> HeaderValue {
        let upload_origin = self.upload_origin.as_deref();
        let map_origin = self.map_origin.as_deref();
        if !csp::has_valid_policy_origins(upload_origin, map_origin) {
            if !self.logged_missing_csp.swap(true, Ordering::Relaxed) {
                tracing::error!(
                    "configured upload or basemap origin is not a valid CSP origin; \
                     the index is served with lockdown policy"
                );
            }
            return index_csp_without_hashes(upload_origin, map_origin);
        }
        let csp_path = self.root.join("csp.json");
        let raw = match tokio::fs::read_to_string(&csp_path).await {
            Ok(raw) => raw,
            Err(error) => {
                if !self.logged_missing_csp.swap(true, Ordering::Relaxed) {
                    tracing::error!(
                        %error,
                        path = %csp_path.display(),
                        "csp.json could not be read; the index is served with no inline script allowed"
                    );
                }
                return index_csp_without_hashes(upload_origin, map_origin);
            }
        };
        let manifest = match serde_json::from_str::<CspManifest>(&raw) {
            Ok(manifest) => manifest,
            Err(error) => {
                if !self.logged_missing_csp.swap(true, Ordering::Relaxed) {
                    tracing::error!(
                        %error,
                        path = %csp_path.display(),
                        "csp.json is malformed; the index is served with no inline script allowed"
                    );
                }
                return index_csp_without_hashes(upload_origin, map_origin);
            }
        };
        if let Some(policy) = strict_index_csp(&manifest.script_src, upload_origin, map_origin) {
            self.logged_missing_csp.store(false, Ordering::Relaxed);
            return policy;
        }
        if !self.logged_missing_csp.swap(true, Ordering::Relaxed) {
            tracing::error!(
                path = %csp_path.display(),
                "csp.json contains an invalid script-src hash; \
                 the index is served with no inline script allowed"
            );
        }
        index_csp_without_hashes(upload_origin, map_origin)
    }
}

/// Whether `content_type` names an active document type under `/static/` that must carry
/// `Content-Security-Policy: sandbox allow-scripts; frame-ancestors 'self'` when served.
fn is_sandboxed_static_mime(content_type: &str) -> bool {
    let media_type = content_type.split(';').next().map_or("", str::trim);
    media_type.eq_ignore_ascii_case("text/html")
        || media_type.eq_ignore_ascii_case("image/svg+xml")
        || media_type.eq_ignore_ascii_case("application/xhtml+xml")
        || media_type.eq_ignore_ascii_case("text/xml")
        || media_type.eq_ignore_ascii_case("application/xml")
}

/// Applies baseline security headers (`Referrer-Policy`, `X-Content-Type-Options`,
/// `Permissions-Policy`, `Cross-Origin-Opener-Policy`, `Cross-Origin-Resource-Policy` on
/// non-`/static/` routes, and `Strict-Transport-Security` when `server_url` uses HTTPS)
/// to every response without duplicating headers set by inner handlers.
pub(crate) async fn send_security_headers(
    State(transport): State<TransportSecurity>,
    request: Request<Body>,
    next: middleware::Next,
) -> Response {
    let path = request.uri().path();
    let is_static = path == "/static" || path.starts_with("/static/");
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers
        .entry(REFERRER_POLICY)
        .or_insert(HeaderValue::from_static("no-referrer"));
    headers
        .entry(X_CONTENT_TYPE_OPTIONS)
        .or_insert(HeaderValue::from_static("nosniff"));
    headers
        .entry(HeaderName::from_static("permissions-policy"))
        .or_insert(HeaderValue::from_static(PERMISSIONS_POLICY_VALUE));
    headers
        .entry(HeaderName::from_static("cross-origin-opener-policy"))
        .or_insert(HeaderValue::from_static("same-origin"));
    if !is_static {
        headers
            .entry(HeaderName::from_static("cross-origin-resource-policy"))
            .or_insert(HeaderValue::from_static("same-origin"));
    }
    if transport == TransportSecurity::Https {
        headers
            .entry(STRICT_TRANSPORT_SECURITY)
            .or_insert(HeaderValue::from_static(HSTS_POLICY));
    }
    response
}

/// The routes of the web app, served from `web`: its files under `/static/`, and its page
/// for every path that no other route takes ([`handle_fallback`]). The fallback is this
/// router's: merged into one that has its own, it would panic.
pub(crate) fn app_routes(app: &crate::app::App) -> Router<Arc<WebRoot>> {
    Router::new()
        .route("/static/{*path}", get(handle_static))
        .merge(site_meta::routes(app))
        .fallback(handle_fallback)
}

/// Serves a static file under `/static/`.
async fn handle_static(State(web): State<Arc<WebRoot>>, request: Request<Body>) -> Response {
    // The path as the client sent it, still percent-encoded: the file service decodes
    // it, once.
    let path = request
        .uri()
        .path()
        .strip_prefix("/static/")
        .unwrap_or_default()
        .to_owned();
    web.serve_static(&path, request).await
}

/// The page that starts the web app, for its root.
pub(crate) async fn handle_root(State(web): State<Arc<WebRoot>>) -> Response {
    web.serve_index().await
}

/// Everything that is neither an API route nor a static file is a route of the web app:
/// the page that starts it is the answer to a `GET`.
///
/// A path that ends in a slash is redirected to the one without, so that every screen
/// has one address. The root is the exception; with a base path it is the base path
/// itself, with or without the slash.
async fn handle_fallback(
    State(web): State<Arc<WebRoot>>,
    method: Method,
    uri: Uri,
    OriginalUri(original): OriginalUri,
) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return AppError::not_found("route").into_response();
    }
    if path == "/static" || path.starts_with("/static/") {
        return not_found().into_response();
    }
    if method != Method::GET && method != Method::HEAD {
        let mut response = AppError::method_not_allowed().into_response();
        response
            .headers_mut()
            .insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
        return response;
    }
    if path.len() > 1 && path.ends_with('/') {
        return match without_trailing_slash(&original) {
            Some(location) => Redirect::permanent(&location).into_response(),
            None => not_found().into_response(),
        };
    }
    web.serve_index().await
}

/// The address a path with a trailing slash is redirected to: the same path without
/// the slash, with its query.
///
/// `None` for a path with an empty segment or a backslash, such as `//host/` and
/// `/\host/`: without its last slash it would read as an address on another host.
fn without_trailing_slash(uri: &Uri) -> Option<String> {
    let path = uri.path().trim_end_matches('/');
    // Browsers read a backslash as a slash, so `/\host` is `//host` to them.
    if path.is_empty() || path.contains("//") || path.contains('\\') {
        return None;
    }
    Some(match uri.query() {
        Some(query) => format!("{path}?{query}"),
        None => path.to_owned(),
    })
}

/// The plain-text 404 response for an unmatched path.
pub fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        [
            (
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            ),
            (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
        ],
        NOT_FOUND_BODY,
    )
        .into_response()
}

/// Returns the path part of the `server_url` URL, which is the base URL of the web app.
///
/// The path is taken as it is: a trailing slash stays, and a URL without a path gives the
/// empty string. A `server_url` that is not a URL also gives the empty string.
pub fn base_url(server_url: &str) -> String {
    let Some((_, rest)) = server_url.split_once("://") else {
        return String::new();
    };
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    match rest[..end].find('/') {
        Some(start) => rest[start..end].to_owned(),
        None => String::new(),
    }
}

/// Returns `true` if a file name carries a hash of the file's content, as build tools
/// produce (`main-0123456789abcdef.js`), so the file never changes under that name.
fn has_content_hash(file_name: &str) -> bool {
    file_name.split(['-', '.', '_']).any(|part| {
        part.len() >= 8
            && part.bytes().all(|byte| byte.is_ascii_hexdigit())
            && part.bytes().any(|byte| byte.is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Extracts the base path from `server_url`, falling back to `/` for invalid URLs.
    #[test]
    fn base_url_is_the_path_of_the_server_url() {
        let cases = [
            ("https://some-fake-server.com/fake-url", "/fake-url"),
            ("https://localhost:8080/fake-url", "/fake-url"),
            // "should return '/' as base url is not good!"
            ("https://localhost:8080/#!@$@#@", "/"),
        ];
        for (server_url, want) in cases {
            assert_eq!(base_url(server_url), want, "server_url {server_url}");
        }
    }

    #[test]
    fn base_url_edge_cases() {
        assert_eq!(base_url("http://localhost:8000"), "");
        assert_eq!(base_url("http://localhost:8000/"), "/");
        assert_eq!(base_url("http://host/boards/sub?x=1"), "/boards/sub");
        assert_eq!(base_url("not a url"), "");
    }

    #[test]
    fn content_hash_detection() {
        for hashed in [
            "main-0123456789abcdef.js",
            "app-1a2b3c4d5e6f7a8b_bg.wasm",
            "style.9f86d081884c7d65.css",
        ] {
            assert!(has_content_hash(hashed), "{hashed} has a content hash");
        }
        for plain in [
            "main.js",
            "favicon.svg",
            "Metropolis-Regular.woff2",
            "feedface.png",
            "a-1234567.js",
        ] {
            assert!(!has_content_hash(plain), "{plain} has no content hash");
        }
    }
}
