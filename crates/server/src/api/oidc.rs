//! Signing in through an organization's `OpenID Connect` provider: what the login page
//! may know beforehand, the start, and the return from the provider.
//!
//! The start is a request of the login page, behind the API's defence against forgery:
//! it answers where the browser goes. The return is an address the provider sends the
//! browser to: it answers with a redirect (303), to the web app, or to the login page
//! with the name of what went wrong in its `oidc_error` parameter. The browser that
//! starts a sign-in gets a cookie of its own for it, and only the browser with that
//! cookie finishes it.

mod cookies;

use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::HeaderMap;
use axum::http::header::SET_COOKIE;
use axum::response::Response;
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use fvoci_model::{
    LoginOptions, OidcStart, OidcStartRequest, Problem, RefusalReason, Refusals, shown_name,
};

use self::cookies::{
    app_root, flow_cookie, flow_cookie_name, held_page, org_page, see_other, to_login_page,
    with_flow_cookie_cleared,
};
pub(super) use self::cookies::{browser_cookie, held_cookie_name};
use super::auth::{address_of, user_agent};
use super::contract::params::{
    AcceptLanguage, CallbackOrg, LoginEmail, LoginOrg, OidcCode, OidcError, OidcIssuer, OidcState,
    StartOrg,
};
use super::contract::tag;
use super::query::QueryParams;
use super::{ApiResult, accept_language, decode_json, json_object, json_response};
use crate::app::{
    App, BackTo, Callback, FinishedLogin, HELD_SIGN_IN_LIFETIME_MILLIS, LOGIN_FLOW_LIFETIME_MILLIS,
    StartedLogin,
};
use crate::auth::token::Credential;
use crate::client_address::ClientAddress;
use crate::error::AppError;
use crate::http_credentials::{self, cookie_value};

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct LoginOptionsQuery {
    org: Option<String>,
    email: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct OidcStartQuery {
    org: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct OidcCallbackQuery {
    state: String,
    code: String,
    error: Option<String>,
    iss: Option<String>,
}

/// The routes anyone may call: they come before there is a session.
pub(super) fn unauthenticated_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_login_options))
        .routes(routes!(handle_start))
        .routes(routes!(handle_callback))
        .merge(super::oidc_held::routes())
}

/// What the login page shows
///
/// The organization the login page is for, and whether people sign in through its
/// provider: the one `org` names, or without `org` the organization that holds a
/// verified SSO claim on `email`'s domain with an enabled provider, or without either
/// the only organization of a server that holds one. Its identifier, its name and
/// whether it has a provider that is on, and nothing else. An identifier that names no
/// organization in use, an email whose domain has no verified SSO claim or enabled
/// provider, and a server that takes in several organizations when neither is named all
/// answer as none (`organization` is `null`).
///
/// `registrationOpen` says whether `register` takes somebody without an invitation:
/// always on a server where everybody starts an organization of their own, and until
/// the first user registered on a server that holds one organization.
/// `emailVerification` says whether a registration waits for the link mailed to its
/// address (`completeEmailVerification`) before there is an account.
#[utoipa::path(
    get,
    path = "/login-options",
    operation_id = "getLoginOptions",
    tag = tag::AUTH,
    params(LoginOrg, LoginEmail),
    security(()),
    responses((status = 200, description = "What the login page shows.", body = LoginOptions)),
)]
async fn handle_login_options(
    State(app): State<App>,
    QueryParams(query): QueryParams<LoginOptionsQuery>,
) -> ApiResult {
    let options = app
        .login_options(query.org.as_deref(), query.email.as_deref())
        .await?;
    Ok(json_response(&options))
}

/// Start signing in through a provider
///
/// For the login page of the server, as a request of its own, not an address a browser
/// is sent to: like every request that changes something it needs the header
/// `X-Requested-With: XMLHttpRequest` and no foreign `Origin`, which a page of another
/// site cannot send, so that no such page can sign a browser in to an account of its
/// choosing. Starts a sign-in for the organization `org` and answers where the page
/// sends the browser (the provider), with a cookie that ties the sign-in to this
/// browser, and ten minutes to come back. 409 with the reason `oidc_unavailable` if
/// the organization has no provider that is on, or it cannot be reached; 429 when
/// this address made too many sign-ins of late.
///
/// With `linkPassword` in the body the sign-in links: it needs the session of the
/// browser's cookie (401 without; a bearer token does not do, as the browser comes back
/// with its cookie), whose account's password that is, and when the browser comes back, who the provider
/// vouches for is tied to that account in place of signing in (`getMyIdentities`);
/// after that the provider signs in to the account. No account is made and none is
/// joined to another: an identity that is another account's is refused
/// (`oidc_identity_taken`), and so is one whose email address, as the provider has
/// checked it, is not the account's own (`oidc_email_mismatch`): the password ties no
/// other person of the provider to the account. It ends only in the browser that started it and still has
/// the session it was started from (`oidc_state_invalid` otherwise). A wrong password
/// is 400 with the reason `invalid_credentials`, naming `/linkPassword`, counted as a
/// wrong one of `changePassword` is; an account without a password is 409 with the
/// reason `password_not_set`. The session need not open the organization. A body with
/// another member, or a `linkPassword` that is no text, is 400 naming it: what was
/// meant to link does not sign in instead.
#[utoipa::path(
    post,
    path = "/auth/oidc/start",
    operation_id = "startOidcLogin",
    tag = tag::AUTH,
    params(StartOrg),
    request_body(
        content = Option<OidcStartRequest>,
        description = "May be left out, to sign in.",
    ),
    security(()),
    responses(
        (
            status = 200,
            description = "Started: where the browser goes.",
            body = OidcStart,
            headers(("Set-Cookie" = String, description = "The cookie of the sign-in.")),
        ),
        (
            status = 400,
            description = "No organization named (`org`).",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "No provider that is on, or it cannot be reached.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 429,
            description = "Too many sign-ins from this address. `retryAfter`, and the `Retry-After` header, say how long to wait.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u64, description = "How many seconds to wait before trying again.")),
        ),
    ),
)]
async fn handle_start(
    State(app): State<App>,
    client: Option<Extension<ClientAddress>>,
    headers: HeaderMap,
    QueryParams(query): QueryParams<OidcStartQuery>,
    body: Bytes,
) -> ApiResult {
    let org_id = query.org;
    if org_id.is_empty() {
        return Err(AppError::bad_request("the query parameter org is required"));
    }
    let address = address_of(client);
    let started = match link_password(&body)? {
        None => app.start_oidc_login(&org_id, address).await?,
        Some(password) => {
            // Linking is the account's own doing, with a session of it, whatever
            // organization that session opens: the session of the browser's cookie,
            // which is the one the browser comes back with.
            let token = match http_credentials::session_credential(
                app.authenticator().session_cookie(),
                &headers,
            ) {
                Some(Credential::Cookie(token)) => token,
                Some(Credential::Bearer(_)) | None => {
                    return Err(AppError::unauthorized(
                        "linking needs the session of the browser's cookie",
                    ));
                }
            };
            let session = app.authenticator().find_session(&token).await?;
            if session.processing_suspended_at.is_some() {
                return Err(AppError::processing_suspended());
            }
            app.start_oidc_link(&org_id, &session, &password, address)
                .await?
        }
    };
    Ok(started_response(&app, started))
}

/// The answer to a start of a sign-in: where the browser goes, and the cookie that ties
/// the sign-in to it.
pub(super) fn started_response(app: &App, started: StartedLogin) -> Response {
    let mut response = json_response(&OidcStart {
        authorization_url: started.authorization_url,
    });
    let cookie = flow_cookie(
        app,
        &started.browser_secret,
        LOGIN_FLOW_LIFETIME_MILLIS / 1000,
    );
    response.headers_mut().append(SET_COOKIE, cookie);
    response
}

/// Come back from a provider
///
/// Where a provider sends the browser back to: each organization has an address of its
/// own, its provider's `redirectUri`, and a sign-in started for one organization does
/// not finish at another's address, nor with an `iss` (RFC 9207) other than the
/// provider's, before any code is exchanged. The sign-in is taken by its `state`, once, and only from the
/// browser that started it; another browser takes nothing. The code is
/// exchanged for an ID token, whose signature, issuer, audience, time and nonce are
/// checked. The person is known by the issuer and the subject: an account of theirs
/// signs in, and somebody who has none gets one, if the organization lets newcomers in
/// and no account has their email address. A registration that waits for that address
/// to be confirmed (`register`, `acceptInvitation`) stands in nobody's way. Where the
/// provider vouches for the address, one made by a link of this organization is
/// removed with the sign-in, new account or known: the use it took of the link is
/// given back, and the link mailed for it confirms nothing any more. A registration
/// of its own, or by a link of another organization, stays, and so does any at a
/// trial of pending settings and at a sign-in that carries over. The session comes in the `Set-Cookie`
/// header, and the browser goes to the web app (303). A sign-in that was started to
/// link sets no session: the browser goes to the web app with `oidc_linked=1` in the
/// query. A trial of the provider's pending settings (`startOidcTrial`) that ends well
/// makes them the provider's and sets the session, made through them, and the browser
/// goes to the organization's page (`/org/{orgId}`) with `oidc_pending=applied`; one
/// that fails changes nothing, and goes there with `oidc_pending_error` naming the
/// reason as `oidc_error` does (among them `oidc_trial_account` and
/// `oidc_trial_stale`).
///
/// Otherwise the browser goes to the login page of the organization (`/login?org=…`),
/// with the reason of what went wrong in `oidc_error`, by the name of its problem
/// (`oidc_state_invalid` as `oidc-state-invalid`): `oidc_state_invalid`, `oidc_denied`,
/// `oidc_token_refused`, `oidc_token_invalid`, `oidc_email_missing`,
/// `oidc_email_unverified`, `oidc_email_taken`, `oidc_join_closed`,
/// `oidc_identity_taken`, `oidc_email_mismatch`, `oidc_carry_over_refused`,
/// `oidc_unavailable` or `plan_limit` (a newcomer the organization's plan has no room for).
///
/// While the organization keeps the provider it moved away from (`former` of its
/// provider), a sign-in that vouches for somebody who has no account makes none: what
/// the provider said is held for this browser for ten minutes, under a cookie of its
/// own, and the browser goes to the login page with `oidc_held=1`, which asks whether
/// the person had an account: `startOidcCarryOver` if they had, `finishHeldOidcLogin`
/// if not. A sign-in through the former provider, which `startOidcCarryOver` starts,
/// comes back here too: it sets a session only by carrying the held sign-in over.
/// Where nothing is carried over it goes to the login page with
/// `oidc_carry_over_refused`, and where the sign-in itself failed (refused by the
/// former provider, its token not taken, not this browser's) with that reason, as
/// any sign-in does. An account that comes into the organization by the sign-in, as a
/// member, is given its welcome board unless it has one (`onboard` says more): in the
/// language of its settings, or else in the one `Accept-Language` prefers.
#[utoipa::path(
    get,
    path = "/auth/oidc/callback/{orgId}",
    operation_id = "finishOidcLogin",
    tag = tag::AUTH,
    params(CallbackOrg, OidcState, OidcCode, OidcError, OidcIssuer, AcceptLanguage),
    security(()),
    responses((
        status = 303,
        description = "To the web app, signed in or (with `oidc_linked=1`) linked; to the login page, with `oidc_error` for a sign-in that failed or `oidc_held=1` for one that is held; or to the organization's page after a trial.",
        headers(
            ("Location" = String, description = "Where the browser goes."),
            ("Set-Cookie" = String, description = "The session cookie, unless the sign-in linked, is held or failed; the cookie of the held sign-in, set where one is held and cleared where one was carried over or left behind; and the cookie of the sign-in cleared."),
        ),
    )),
)]
async fn handle_callback(
    State(app): State<App>,
    Path(org_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<OidcCallbackQuery>,
) -> ApiResult {
    let callback = Callback {
        state: query.state,
        code: query.code,
        error: query.error,
        browser_secret: cookie_value(&headers, flow_cookie_name(&app)).unwrap_or_default(),
        org_id,
        issuer: query.iss,
        // The session a browser comes back with is the one of its cookie.
        session_token: match http_credentials::session_credential(
            app.authenticator().session_cookie(),
            &headers,
        ) {
            Some(Credential::Cookie(token)) => Some(token),
            Some(Credential::Bearer(_)) | None => None,
        },
        held_secret: cookie_value(&headers, held_cookie_name(&app)),
        accept_language: accept_language(&headers).map(str::to_owned),
    };
    let came_with_held = callback.held_secret.is_some();
    let returned = app
        .finish_oidc_login(&callback, &user_agent(&headers))
        .await;
    let org_id = returned.org_id.as_deref();
    let signed_in = |location: &str, token: &str| {
        let mut response = see_other(location);
        let cookie =
            http_credentials::set_cookie_header(app.authenticator().session_cookie(), token);
        response.headers_mut().append(SET_COOKIE, cookie);
        response
    };
    let mut response = match (returned.result, org_id) {
        (Ok(FinishedLogin::SignedIn { token } | FinishedLogin::Applied { token }), None)
        | (Ok(FinishedLogin::SignedIn { token }), _) => signed_in(&app_root(&app), &token),
        // The session there goes on; the web app is told that the link is made.
        (Ok(FinishedLogin::Linked), _) => see_other(&format!("{}?oidc_linked=1", app_root(&app))),
        (Ok(FinishedLogin::Applied { token }), Some(org_id)) => signed_in(
            &format!("{}?oidc_pending=applied", org_page(&app, org_id)),
            &token,
        ),
        (Err(failure), Some(org_id)) if returned.back_to == BackTo::Organization => {
            see_other(&format!(
                "{}?oidc_pending_error={}",
                org_page(&app, org_id),
                failure.name()
            ))
        }
        // Held: the login page asks whether the person had an account, and the
        // browser keeps the cookie of what is held for it.
        (Ok(FinishedLogin::Held { secret }), org_id) => {
            let mut response = see_other(&held_page(&app, org_id));
            let seconds = HELD_SIGN_IN_LIFETIME_MILLIS / 1000;
            let cookie = browser_cookie(&app, held_cookie_name(&app), &secret, seconds);
            response.headers_mut().append(SET_COOKIE, cookie);
            return Ok(with_flow_cookie_cleared(&app, response));
        }
        (Err(failure), _) => to_login_page(&app, org_id, failure),
    };
    // A sign-in held for this browser before is over with this one: carried over, or
    // left behind by a sign-in that went another way.
    if came_with_held {
        let cleared = browser_cookie(&app, held_cookie_name(&app), "", 0);
        response.headers_mut().append(SET_COOKIE, cleared);
    }
    Ok(with_flow_cookie_cleared(&app, response))
}

/// The password of a request to start a sign-in that links; `None` for a body that is
/// left out or has no members, which starts a sign-in.
///
/// # Errors
///
/// Returns 400 naming the member for a `linkPassword` that is no text (`null` too) and
/// for any other member: a request that was meant to link must not sign in instead,
/// into whatever account the provider vouches for.
fn link_password(body: &Bytes) -> Result<Option<String>, AppError> {
    if body.is_empty() {
        return Ok(None);
    }
    let mut password = None;
    let mut refused = Refusals::new();
    for (name, value) in json_object(decode_json(body)?)? {
        match (name.as_str(), value) {
            ("linkPassword", serde_json::Value::String(text)) => password = Some(text),
            ("linkPassword", _) => refused.refuse(
                "linkPassword",
                RefusalReason::Invalid,
                "linkPassword must be a string",
            ),
            (other, _) => refused.refuse(
                other,
                RefusalReason::Unknown,
                format!("there is no member {:?}", shown_name(other)),
            ),
        }
    }
    refused.into_result()?;
    Ok(password)
}
