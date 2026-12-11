//! The API's protection against cross-site request forgery.

use axum::extract::{MatchedPath, Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::app::App;
use crate::error::{AppError, Reason};

/// The header that shows a request was sent by a script of the server's own pages, and
/// its value. A browser does not let another site's page set it, which is one half of
/// the API's protection against cross-site request forgery; see
/// [`guard_against_forgery`].
const HEADER_REQUESTED_WITH: &str = "X-Requested-With";
const HEADER_REQUESTED_WITH_XML: &str = "XMLHttpRequest";

/// Refuses requests that another site's page may have made a browser send.
///
/// A browser sends the session cookie along by itself, so a request that comes with it
/// must show that the server's own pages sent it. Two things show that, and a request
/// that changes something needs both:
///
/// * If it has an `Origin` header, the origin is the server's own (or one of
///   `allowed_origins`). Browsers set the header on such requests and scripts cannot
///   change it.
/// * It has the header `X-Requested-With: XMLHttpRequest`, which a page of another site
///   cannot add without the server's leave, and no leave is given. A request with a
///   token in its `Authorization` header needs none: no browser adds that header by
///   itself.
///
/// `GET`, `HEAD` and `OPTIONS` requests change nothing and are not checked: an image or
/// a link can point at the API. A request without any session is checked like one with the cookie:
/// a forged login would sign the browser in to somebody else's account.
///
/// The MCP server ([`super::mcp`]) needs no header: it reads no cookie, so a browser sends it
/// nothing a page of another site could use, and a client that sends no token is told
/// so (401) as the transport has it. Its `Origin` is checked all the same.
/// The endpoints of the mail providers' events ([`super::mail_events`]) read no cookie either:
/// their requests are verified by their own signatures.
pub(crate) async fn guard_against_forgery(
    State(app): State<App>,
    request: Request,
    next: Next,
) -> Response {
    if is_safe(request.method()) {
        return next.run(request).await;
    }
    let headers = request.headers();
    if crate::http_credentials::foreign_origin(app.authenticator().origins(), headers).is_some() {
        tracing::debug!("a request from another origin was refused");
        return foreign_origin().into_response();
    }
    let reads_no_cookie = request
        .extensions()
        .get::<MatchedPath>()
        .is_some_and(|path| {
            path.as_str().ends_with(super::mcp::PATH)
                || super::mail_events::is_mail_event_path(path.as_str())
        });
    let sent_on_purpose = reads_no_cookie
        || crate::http_credentials::bearer_token(headers).is_some()
        || headers
            .get(HEADER_REQUESTED_WITH)
            .and_then(|value| value.to_str().ok())
            == Some(HEADER_REQUESTED_WITH_XML);
    if sent_on_purpose {
        next.run(request).await
    } else {
        tracing::debug!("a request without the X-Requested-With header was refused");
        AppError::forbidden("the X-Requested-With: XMLHttpRequest header is required")
            .with_reason(Reason::Csrf)
            .into_response()
    }
}

/// Whether a request of this method changes nothing.
fn is_safe(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// The refusal of a request, or of a websocket handshake, that a page of another origin
/// sent.
pub(crate) fn foreign_origin() -> AppError {
    AppError::forbidden("requests from this origin are not accepted")
        .with_reason(Reason::ForeignOrigin)
}
