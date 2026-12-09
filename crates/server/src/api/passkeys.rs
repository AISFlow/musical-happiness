//! The passkeys of the session's account, stepping the session up, and signing in with
//! a passkey.
//!
//! A ceremony is two requests: the options, which carry a challenge the server gives
//! out once for five minutes, and the browser's answer to them. Binary members are
//! base64url without padding, as WebAuthn's JSON forms write them.

use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::HeaderMap;
use fvoci_model::Problem;
use fvoci_model::passkey::{
    NewPasskey, Passkey, PasskeyAssertion, PasskeyCreationOptions, PasskeyRename,
    PasskeyRequestOptions, StepUpState,
};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::{address_of, user_agent, with_session_cookie};
use super::contract::params::PasskeyId;
use super::contract::tag;
use super::session::RequiredSession;
use super::{ApiResult, created, decode_object, json_response, no_content};
use crate::app::App;
use crate::client_address::ClientAddress;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_my_passkeys, handle_register_passkey))
        .routes(routes!(handle_start_passkey_registration))
        .routes(routes!(handle_rename_passkey, handle_remove_passkey))
        .routes(routes!(handle_get_step_up))
        .routes(routes!(handle_start_passkey_step_up))
        .routes(routes!(handle_step_up_with_passkey))
        .routes(routes!(handle_start_passkey_login))
        .routes(routes!(handle_login_with_passkey))
}

/// The account's passkeys
///
/// The passkeys of the session's account, oldest first: their names, when they were
/// made and last used, and whether they are synced to the person's other devices.
#[utoipa::path(
    get,
    path = "/users/me/passkeys",
    operation_id = "getMyPasskeys",
    tag = tag::USERS,
    responses((status = 200, description = "The account's passkeys.", body = Vec<Passkey>)),
)]
async fn handle_get_my_passkeys(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
) -> ApiResult {
    Ok(json_response(&app.my_passkeys(&session).await?))
}

/// Start making a passkey
///
/// The options of `navigator.credentials.create()`, with a challenge for five minutes,
/// for the session's account. Asked of a session that stepped up (`confirmPassword` or
/// `stepUpWithPasskey`) in the last 15 minutes: otherwise 403 with the reason
/// `step_up_required`. An account that has no password and no passkey yet asks from a
/// session made through its provider in the last five minutes instead: otherwise 403
/// with the reason `sign_in_again`. 400 with the reason `too_many_passkeys` for an
/// account that has 20; 409 with the reason `passkeys_unavailable` on a server at an
/// address browsers make no passkeys for.
#[utoipa::path(
    post,
    path = "/users/me/passkeys/options",
    operation_id = "startPasskeyRegistration",
    tag = tag::USERS,
    responses((status = 200, description = "The options of the ceremony.", body = PasskeyCreationOptions)),
)]
async fn handle_start_passkey_registration(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
) -> ApiResult {
    Ok(json_response(
        &app.passkey_creation_options(&session).await?,
    ))
}

/// Keep a passkey
///
/// Keeps the passkey the browser made in answer to `startPasskeyRegistration`, under
/// `label`. An answer that does not hold (its challenge not given to this session or
/// used, another origin, an unverified person, a credential kept already) is 400 with
/// the reason `passkey_refused`, whatever is wrong with it.
#[utoipa::path(
    post,
    path = "/users/me/passkeys",
    operation_id = "registerPasskey",
    tag = tag::USERS,
    request_body = NewPasskey,
    responses((status = 201, description = "The passkey that was kept.", body = Passkey)),
)]
async fn handle_register_passkey(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    body: Bytes,
) -> ApiResult {
    let new: NewPasskey = decode_object(&body)?;
    Ok(created(&app.register_passkey(&session, &new).await?))
}

/// Rename a passkey
///
/// Gives a passkey of the account another name: 1 to 64 characters.
#[utoipa::path(
    patch,
    path = "/users/me/passkeys/{passkeyId}",
    operation_id = "renamePasskey",
    tag = tag::USERS,
    params(PasskeyId),
    request_body = PasskeyRename,
    responses((status = 204, description = "The passkey was renamed.")),
)]
async fn handle_rename_passkey(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(passkey_id): Path<String>,
    body: Bytes,
) -> ApiResult {
    let rename: PasskeyRename = decode_object(&body)?;
    app.rename_passkey(&session, &passkey_id, &rename).await?;
    Ok(no_content())
}

/// Remove a passkey
///
/// Removes a passkey of the account, from a session that stepped up in the last 15
/// minutes (otherwise 403, `step_up_required`), and ends the sessions signed in with
/// it. The account's last way in (no password, no provider's identity, no other
/// passkey) stays: 409 with the reason `last_sign_in`.
#[utoipa::path(
    delete,
    path = "/users/me/passkeys/{passkeyId}",
    operation_id = "removePasskey",
    tag = tag::USERS,
    params(PasskeyId),
    responses((status = 204, description = "The passkey was removed.")),
)]
async fn handle_remove_passkey(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(passkey_id): Path<String>,
) -> ApiResult {
    app.remove_passkey(&session, &passkey_id).await?;
    Ok(no_content())
}

/// The session's step-up
///
/// What the session can step up with (the account's password, a passkey), and when it
/// last did, if that stands: a step-up stands for 15 minutes (`windowMillis`).
#[utoipa::path(
    get,
    path = "/users/me/step-up",
    operation_id = "getStepUp",
    tag = tag::AUTH,
    responses((status = 200, description = "The session's step-up.", body = StepUpState)),
)]
async fn handle_get_step_up(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
) -> ApiResult {
    Ok(json_response(&app.step_up_state(&session).await?))
}

/// Start stepping up with a passkey
///
/// The options of `navigator.credentials.get()` that step the session up with one of
/// its account's passkeys, which they name. 404 for an account that has none.
#[utoipa::path(
    post,
    path = "/users/me/step-up/passkey/options",
    operation_id = "startPasskeyStepUp",
    tag = tag::AUTH,
    responses((status = 200, description = "The options of the ceremony.", body = PasskeyRequestOptions)),
)]
async fn handle_start_passkey_step_up(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
) -> ApiResult {
    Ok(json_response(&app.passkey_step_up_options(&session).await?))
}

/// Step up with a passkey
///
/// Steps the session up with a passkey's answer to `startPasskeyStepUp`: for 15
/// minutes it does what asks a recent step-up (the operator's console, making or
/// removing a passkey, deleting an organization). The session goes on under a new token,
/// in the cookie in place of the old one, as after `confirmPassword`. An answer that
/// does not hold is 400 with the reason `passkey_refused`.
#[utoipa::path(
    post,
    path = "/users/me/step-up/passkey",
    operation_id = "stepUpWithPasskey",
    tag = tag::AUTH,
    request_body = PasskeyAssertion,
    responses((
        status = 204,
        description = "The session stepped up.",
        headers(("Set-Cookie" = String, description = "The session cookie, with its new value.")),
    )),
)]
async fn handle_step_up_with_passkey(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    body: Bytes,
) -> ApiResult {
    let assertion: PasskeyAssertion = decode_object(&body)?;
    let token = app.step_up_with_passkey(&session, &assertion).await?;
    Ok(with_session_cookie(&app, &token, no_content()))
}

/// Start signing in with a passkey
///
/// The options of `navigator.credentials.get()` to sign in with whichever passkey the
/// authenticator has for the server: they name no account, and are the same for all
/// but their challenge. Counted by where the request comes from, as a login is: too
/// many are 429. 409 with the reason `passkeys_unavailable` where `passkeys` of
/// `getLoginOptions` is false.
#[utoipa::path(
    post,
    path = "/login/passkey/options",
    operation_id = "startPasskeyLogin",
    tag = tag::AUTH,
    security(()),
    responses(
        (status = 200, description = "The options of the ceremony.", body = PasskeyRequestOptions),
        (
            status = 429,
            description = "Too many attempts from where the request comes from.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u64, description = "How many seconds to wait before trying again.")),
        ),
    ),
)]
async fn handle_start_passkey_login(
    State(app): State<App>,
    client: Option<Extension<ClientAddress>>,
) -> ApiResult {
    Ok(json_response(
        &app.passkey_login_options(address_of(client)).await?,
    ))
}

/// Sign in with a passkey
///
/// Starts a session for the account of the passkey that answered
/// `startPasskeyLogin`, stepped up as it is made; it comes in the `Set-Cookie` header.
/// An answer that does not hold, for whatever reason (an unknown passkey among them),
/// is 400 with the reason `passkey_refused`, and counted with the failed logins from
/// where it comes.
#[utoipa::path(
    post,
    path = "/login/passkey",
    operation_id = "loginWithPasskey",
    tag = tag::AUTH,
    security(()),
    request_body = PasskeyAssertion,
    responses(
        (
            status = 204,
            description = "The user is signed in.",
            headers(("Set-Cookie" = String, description = "The session cookie.")),
        ),
        (
            status = 429,
            description = "Too many attempts from where the request comes from.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u64, description = "How many seconds to wait before trying again.")),
        ),
    ),
)]
async fn handle_login_with_passkey(
    State(app): State<App>,
    client: Option<Extension<ClientAddress>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let assertion: PasskeyAssertion = decode_object(&body)?;
    let token = app
        .login_with_passkey(&assertion, &user_agent(&headers), address_of(client))
        .await?;
    Ok(with_session_cookie(&app, &token, no_content()))
}
