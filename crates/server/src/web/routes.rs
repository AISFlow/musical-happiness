//! The routes of the web app: its files under `/static/`, and its page for every path
//! that no other route takes.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{OriginalUri, State};
use axum::http::header::ALLOW;
use axum::http::{HeaderValue, Method, Request, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;

use super::{WebRoot, not_found, site_meta};
use crate::error::AppError;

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
