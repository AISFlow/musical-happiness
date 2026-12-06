//! Cookies and redirect URL helpers for OpenID Connect sign-in flows.

use axum::http::header::{LOCATION, SET_COOKIE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::app::{App, LoginFailure};
use crate::auth::token::Https;

/// The cookie that ties a sign-in to the browser that started it, where the server is
/// reached over HTTPS: the `__Host-` prefix keeps other hosts of the domain from
/// planting one.
const FLOW_COOKIE_SECURE: &str = "__Host-fvoci_oidc";
/// The same cookie where the server is reached over plain HTTP.
const FLOW_COOKIE_PLAIN: &str = "fvoci_oidc";
/// The cookie of the sign-in held for a browser (`oidc_held.rs`), over HTTPS.
const HELD_COOKIE_SECURE: &str = "__Host-fvoci_oidc_held";
/// The same cookie where the server is reached over plain HTTP.
const HELD_COOKIE_PLAIN: &str = "fvoci_oidc_held";

/// `response` with the cookie of the sign-in cleared: the sign-in is over, whatever
/// came of it.
pub(super) fn with_flow_cookie_cleared(app: &App, mut response: Response) -> Response {
    response
        .headers_mut()
        .append(SET_COOKIE, flow_cookie(app, "", 0));
    response
}

/// The login page of the organization `org_id`, where it is an identifier, as it asks
/// whoever a sign-in is held for whether they had an account.
pub(super) fn held_page(app: &App, org_id: Option<&str>) -> String {
    let mut location = format!("{}login?", app_root(app));
    if let Some(org_id) = org_id.filter(|org_id| fvoci_model::is_id(org_id)) {
        location.push_str("org=");
        location.push_str(org_id);
        location.push('&');
    }
    location.push_str("oidc_held=1");
    location
}

/// A redirect to `location`, which the server made: always a valid header value.
pub(super) fn see_other(location: &str) -> Response {
    let mut response = StatusCode::SEE_OTHER.into_response();
    if let Ok(value) = HeaderValue::from_str(location) {
        response.headers_mut().insert(LOCATION, value);
    } else {
        tracing::error!("a redirect to an address that is no header value");
        *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
    }
    response
}

/// The address of the web app, from the server's own address.
pub(super) fn app_root(app: &App) -> String {
    app.settings().server_url().at("/")
}

/// The page of the organization `org_id` in the web app, where it is an identifier.
pub(super) fn org_page(app: &App, org_id: &str) -> String {
    if fvoci_model::is_id(org_id) {
        format!("{}org/{org_id}", app_root(app))
    } else {
        app_root(app)
    }
}

/// A redirect to the login page of the organization `org_id`, if one is known, with the
/// name of what went wrong.
pub(super) fn to_login_page(app: &App, org_id: Option<&str>, failure: LoginFailure) -> Response {
    let mut location = format!("{}login?", app_root(app));
    // The identifier goes back only if it is one: nothing of the request is repeated.
    if let Some(org_id) = org_id.filter(|org_id| fvoci_model::is_id(org_id)) {
        location.push_str("org=");
        location.push_str(org_id);
        location.push('&');
    }
    location.push_str("oidc_error=");
    location.push_str(&failure.name());
    see_other(&location)
}

pub(super) fn flow_cookie_name(app: &App) -> &'static str {
    if app.authenticator().origins().https() == Https::Yes {
        FLOW_COOKIE_SECURE
    } else {
        FLOW_COOKIE_PLAIN
    }
}

/// The name of the cookie of the sign-in held for a browser, as [`flow_cookie_name`]
/// names the one of a sign-in under way.
pub(in crate::api) fn held_cookie_name(app: &App) -> &'static str {
    if app.authenticator().origins().https() == Https::Yes {
        HELD_COOKIE_SECURE
    } else {
        HELD_COOKIE_PLAIN
    }
}

/// The cookie of a sign-in.
pub(super) fn flow_cookie(app: &App, secret: &str, max_age_seconds: i64) -> HeaderValue {
    browser_cookie(app, flow_cookie_name(app), secret, max_age_seconds)
}

/// A cookie that ties a sign-in, or a registration that waits, to this browser: not
/// readable by scripts, sent along with the browser's return from the provider (a
/// top-level navigation, which `SameSite=Lax` lets through), for the whole host as the
/// `__Host-` prefix wants.
pub(in crate::api) fn browser_cookie(
    app: &App,
    name: &str,
    secret: &str,
    max_age_seconds: i64,
) -> HeaderValue {
    let secure = if app.authenticator().origins().https() == Https::Yes {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!(
        "{name}={secret}; Max-Age={max_age_seconds}; Path=/; HttpOnly; SameSite=Lax{secure}"
    );
    // A secret is base64url text and the rest is fixed: always a valid header value.
    HeaderValue::from_str(&cookie).unwrap_or_else(|_| HeaderValue::from_static(""))
}
