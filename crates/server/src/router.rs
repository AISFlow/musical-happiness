//! HTTP router wiring, compression middleware, and WebSocket handshake handling.

use std::sync::Arc;

use axum::Router;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::{Request, State};
use axum::http::header::{ACCEPT_ENCODING, ALLOW, CONTENT_TYPE, ORIGIN};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode, Version};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, Predicate};

use crate::Server;
use crate::api;
use crate::app::App;
use crate::auth;
use crate::auth::token::Credential;
use crate::client_address::ClientAddress;
use crate::error::{AppError, ErrorKind};
use crate::error_response::{self, ReportedError};
use crate::http_credentials;
use crate::problems;
use crate::realtime;
use crate::request_log;
use crate::request_metrics;
use crate::web;
use crate::ws;

impl Server {
    /// The router that serves the API, the websocket and the web app.
    ///
    /// Every request is logged, and a handler that panics answers with a 500. If the
    /// metrics are kept, every request is measured.
    pub fn router(&self) -> Router {
        let measured = self.app.metrics().is_kept();
        let api = api::router(&self.app)
            // Under the API prefix nothing is ever answered with the web app's page.
            .fallback(api_not_found)
            .method_not_allowed_fallback(method_not_allowed)
            // Nor with an error in the framework's words, nor kept in any cache.
            .layer(middleware::from_fn(error_response::problems_only))
            .layer(middleware::from_fn(api::mark_not_cacheable));
        let api = if self.app.config().compress_responses {
            api.layer(compression())
                .layer(middleware::from_fn(identity_is_always_acceptable))
        } else {
            api
        };
        let geo_tiles = api::geo_tiles::router()
            .fallback(api_not_found)
            .method_not_allowed_fallback(method_not_allowed)
            .layer(middleware::from_fn(error_response::problems_only));
        let routes = Router::new()
            .nest(api::PREFIX, api)
            .nest(api::geo_tiles::PREFIX, geo_tiles)
            .merge(api::library_sync::zotero_downloads::beside_api())
            .route("/ws", get(handle_websocket))
            .merge(problems::routes())
            .method_not_allowed_fallback(method_not_allowed)
            .with_state(self.app.clone())
            .merge(
                web::app_routes(&self.app)
                    .method_not_allowed_fallback(method_not_allowed)
                    .with_state(Arc::clone(&self.web)),
            );
        let origin = web::origin_routes(Arc::clone(&self.web));
        // Nesting puts the API's routes into this router, so they get the layer too; its
        // fallbacks do not, and their answers are measured as unmatched.
        let (routes, origin) = if measured {
            (
                routes.route_layer(middleware::from_fn(request_metrics::note_route)),
                origin.route_layer(middleware::from_fn(request_metrics::note_route)),
            )
        } else {
            (routes, origin)
        };
        let routes = if self.base_path.is_empty() {
            routes.merge(origin)
        } else {
            // The base path with a slash is the web app's root as well; the nested router
            // gets the base path itself and what is below it. Origin-root metadata routes
            // (`/robots.txt`, `/.well-known/security.txt`) stay at the origin root.
            let root = Router::new()
                .route(&format!("{}/", self.base_path), get(web::handle_root))
                .method_not_allowed_fallback(method_not_allowed)
                .with_state(Arc::clone(&self.web));

            Router::new()
                .nest(&self.base_path, routes)
                .merge(root)
                .merge(origin)
                .fallback(|| async { web::not_found() })
        };
        let routes = routes.layer(middleware::from_fn_with_state(
            Arc::<str>::from(self.base_path.as_str()),
            web::send_robots_tag,
        ));
        let routes = self.with_request_layers(routes, &self.base_path);
        if measured {
            request_metrics::know_problems(self.app.metrics());
            routes.layer(middleware::from_fn_with_state(
                request_metrics::Measured {
                    metrics: self.app.metrics().clone(),
                    base_path: self.base_path.as_str().into(),
                },
                request_metrics::measure_requests,
            ))
        } else {
            routes
        }
    }

    /// The router of the administration socket. It must never be served on a TCP
    /// listener; its routes refuse requests that did not arrive through a Unix socket.
    pub fn admin_router(&self) -> Router {
        // The socket has no base path: its routes are at their full paths, and so are
        // the pages its error answers point at.
        self.with_request_layers(
            api::admin_router()
                .layer(middleware::from_fn(error_response::problems_only))
                .with_state(self.app.clone())
                .merge(problems::routes()),
            "",
        )
    }

    /// Wraps `router` in the layers every listener has: outermost the request log, then
    /// security headers, then the containment of handler panics, so that even a
    /// contained 500 carries baseline security headers and is logged.
    fn with_request_layers(&self, router: Router, base_path: &str) -> Router {
        let proxies = self.app.settings().trusted_proxies().clone();
        let transport = self.web.transport_security();
        router
            .layer(middleware::from_fn(request_log::contain_panics))
            .layer(middleware::from_fn_with_state(
                transport,
                web::send_security_headers,
            ))
            .layer(middleware::from_fn_with_state(
                Arc::new(request_log::Served {
                    proxies,
                    client_log: self.app.settings().client_log().clone(),
                    base_path: base_path.to_owned(),
                }),
                request_log::log_request,
            ))
    }
}

/// The websocket endpoint. Whose connection it becomes is settled here, at the
/// handshake, and so is whether it is accepted at all:
///
/// * A handshake with an `Origin` header comes from a browser. The origin must be the
///   server's own (or one of `allowed_origins`): a browser lets any page open a
///   websocket to any host and sends the cookies of that host along, so nothing else
///   keeps another site's page from listening as the user. The session is the one of
///   the cookie; without a valid one the connection is anonymous and can only follow
///   shared boards with their read token.
/// * A handshake without an `Origin` header comes from something that is no browser,
///   and needs a session token in its `Authorization` header.
async fn handle_websocket(
    State(app): State<App>,
    client: Option<axum::Extension<ClientAddress>>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let upgrade = match upgrade {
        Ok(upgrade) => upgrade,
        // The endpoint is for a websocket handshake and nothing else; what is none is
        // refused in the API's own format.
        Err(rejection) => {
            let error = if rejection.status() == StatusCode::METHOD_NOT_ALLOWED {
                AppError::method_not_allowed()
            } else {
                AppError::bad_request("this endpoint takes a websocket handshake only")
            };
            let mut response = error.into_response();
            if response.status() == StatusCode::METHOD_NOT_ALLOWED {
                response
                    .headers_mut()
                    .insert(ALLOW, HeaderValue::from_static("GET"));
            }
            return response;
        }
    };
    let identity = match websocket_identity(&app, &headers).await {
        Ok(identity) => identity,
        Err(error) => return error.into_response(),
    };
    // The commands a connection sends are small, and an update of a body edited
    // together is held to its own limit; a larger message is a mistake or an attempt
    // to make the server buffer it, and closes the connection (a text message past
    // the limit of a command too, once it is read: `Hub::serve`).
    let limit = api::WEBSOCKET_MESSAGE_LIMIT.max(app.collab().frame_bytes());
    // Readers by a public link are counted by where they come from (`realtime/readers.rs`).
    let address = client.and_then(|axum::Extension(ClientAddress(address))| address);
    upgrade
        .max_message_size(limit)
        .max_frame_size(limit)
        .on_upgrade(move |socket| async move {
            // Boxed: what serves a connection holds its whole state, which is large.
            Box::pin(ws::serve(&app, socket, identity, address)).await;
        })
}

/// Whose connection a websocket handshake opens; `None` for an anonymous one.
///
/// # Errors
///
/// Returns a 403 for a handshake from another origin, and for one that carries a
/// personal API token (reason `token_forbidden_endpoint`), which follows nothing; a
/// 401 for one without an `Origin` header that has no valid token in its
/// `Authorization` header, and for any handshake whose `Authorization` header carries a
/// token that is no session's.
async fn websocket_identity(
    app: &App,
    headers: &HeaderMap,
) -> Result<Option<realtime::Identity>, AppError> {
    let auth = app.authenticator();
    if http_credentials::foreign_origin(auth.origins(), headers).is_some() {
        tracing::debug!("a websocket handshake from another origin was refused");
        return Err(api::foreign_origin());
    }
    let from_a_browser = headers.contains_key(ORIGIN);
    let credential = http_credentials::session_credential(auth.session_cookie(), headers);
    if credential
        .as_ref()
        .is_some_and(|credential| auth::api_token::is_api_token(credential.token()))
    {
        // A 403, as every route a token does not open answers it: the token may be
        // good, and the agent is told it is the route, not the token.
        return Err(auth::api_token::refused_as_session());
    }
    match credential {
        // Sent on purpose: it is a session's, or the handshake is refused.
        Some(Credential::Bearer(token)) => {
            let session = auth.find_session(&token).await?;
            if session.processing_suspended_at.is_some() {
                return Err(AppError::processing_suspended());
            }
            Ok(Some(realtime::Identity { session, token }))
        }
        Some(Credential::Cookie(token)) if from_a_browser => {
            match auth.find_session(&token).await {
                Ok(session) => {
                    if session.processing_suspended_at.is_some() {
                        return Err(AppError::processing_suspended());
                    }
                    Ok(Some(realtime::Identity { session, token }))
                }
                // A cookie that outlived its session: the page may still follow a shared
                // board.
                Err(error) if error.kind() == ErrorKind::Unauthorized => Ok(None),
                Err(error) => Err(error),
            }
        }
        None if from_a_browser => Ok(None),
        Some(Credential::Cookie(_)) | None => Err(AppError::unauthorized(
            "a websocket handshake without an Origin header needs a session token in the \
             Authorization header",
        )),
    }
}

/// The answer to a path under the API prefix that is no route: with a trailing slash,
/// misspelled, or of another version.
async fn api_not_found() -> AppError {
    AppError::not_found("route")
}

/// The answer to a known path asked with a method it does not have. The router adds
/// the `Allow` header with the methods the path does have.
async fn method_not_allowed() -> AppError {
    AppError::method_not_allowed()
}

/// Compresses the JSON answers of the API as the client's `Accept-Encoding` asks: zstd,
/// brotli or gzip, the one it prefers (zstd on a tie), at the codecs' default levels.
/// Nothing else is compressed: an archive or a file is sent with its length, as it is,
/// and an error is not, as the request log rewrites its body to add the request's
/// identifier.
fn compression() -> CompressionLayer<impl Predicate> {
    CompressionLayer::new()
        .no_deflate()
        .compress_when(DefaultPredicate::new().and(is_compressed))
}

/// Whether an answer is compressed: JSON, by its `Content-Type`, that is no error.
fn is_compressed(_: StatusCode, _: Version, headers: &HeaderMap, extensions: &Extensions) -> bool {
    extensions.get::<ReportedError>().is_none()
        && headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("application/json"))
}

/// Drops from `Accept-Encoding` the entries that refuse the uncompressed answer
/// (`identity;q=0`, `*;q=0`). The compression layer would answer such a request whose
/// answer it does not compress with 406 after the handler ran, a change made and
/// reported as refused; an answer as it is serves the client better.
async fn identity_is_always_acceptable(mut request: Request, next: middleware::Next) -> Response {
    if let Some(accepted) = request
        .headers()
        .get(ACCEPT_ENCODING)
        .and_then(|value| value.to_str().ok())
        .and_then(without_refused_identity)
    {
        let headers = request.headers_mut();
        match HeaderValue::from_str(&accepted) {
            Ok(value) if !accepted.is_empty() => {
                headers.insert(ACCEPT_ENCODING, value);
            }
            _ => {
                headers.remove(ACCEPT_ENCODING);
            }
        }
    }
    next.run(request).await
}

/// `Accept-Encoding` without its entries that refuse `identity`, or `None` if it has
/// none of them.
fn without_refused_identity(accepted: &str) -> Option<String> {
    let refuses = |entry: &str| {
        let mut parts = entry.split(';').map(str::trim);
        let name = parts.next().unwrap_or_default();
        let refused = parts.any(|parameter| {
            parameter
                .strip_prefix("q=")
                .and_then(|q| q.parse::<f32>().ok())
                .is_some_and(|q| q <= 0.0)
        });
        refused && (name == "*" || name.eq_ignore_ascii_case("identity"))
    };
    if !accepted.split(',').any(refuses) {
        return None;
    }
    let kept: Vec<&str> = accepted
        .split(',')
        .filter(|entry| !refuses(entry))
        .map(str::trim)
        .collect();
    Some(kept.join(", "))
}

#[cfg(test)]
mod tests {
    use super::without_refused_identity;

    #[test]
    fn only_the_entries_that_refuse_identity_are_dropped() {
        for (input, expected) in [
            ("gzip, br", None),
            ("gzip, identity;q=0", Some("gzip")),
            ("deflate, *;q=0.000, br;q=0.5", Some("deflate, br;q=0.5")),
            ("Identity; q=0", Some("")),
            ("identity;q=0.1", None),
        ] {
            assert_eq!(
                without_refused_identity(input),
                expected.map(str::to_owned),
                "{input}"
            );
        }
    }
}
