//! User-managed WebDAV & library-sync device tokens (`/api/v1/users/me/dav-tokens`).
//!
//! Managed exclusively by an authenticated browser/app session (`RequiredSession`); personal
//! API tokens are refused with 403 as on every account-settings endpoint.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use fvoci_model::dav::{DavToken, IssuedDavToken, NewDavToken};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::DavTokenId;
use super::contract::tag;
use super::{ApiResult, RequiredSession, created, decode_object, json_response, no_content};
use crate::app::App;
use crate::auth::secret::token_digest;
use crate::error::AppError;
use crate::http_credentials;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_create_dav_token, handle_get_dav_tokens))
        .routes(routes!(handle_revoke_dav_token))
}

/// Issue a WebDAV device token
///
/// Creates a per-device WebDAV / library-sync token (`fvoci_dav_…`) and returns the raw
/// secret once. The raw secret is used as the HTTP Basic password for `/dav/…` clients
/// (macOS Finder, Windows `WebClient`, Zotero, rclone); only its SHA-256 digest is stored.
/// Optional `workspaceId` restricts the token to a single workspace root; omitting both
/// `orgId` and `workspaceId` binds the token to the caller's personal space. `access`
/// defaults to `read_write`; set `read_only` to restrict `/dav/…` requests to read
/// methods (`OPTIONS`, `GET`, `HEAD`, `PROPFIND`). Omitting `expiresInDays` issues a
/// non-expiring device token (no expiry). An account holds at most 25 live device tokens
/// in an organization (fewer if its plan says so), counted apart from its API tokens.
#[utoipa::path(
    post,
    path = "/users/me/dav-tokens",
    operation_id = "createDavToken",
    tag = tag::API_TOKENS,
    request_body = NewDavToken,
    responses((status = 201, description = "The issued device token, shown this once.", body = IssuedDavToken)),
)]
async fn handle_create_dav_token(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let Some(credential) =
        http_credentials::session_credential(app.authenticator().session_cookie(), &headers)
    else {
        return Err(AppError::unauthorized("no session token"));
    };
    let session_digest = token_digest(credential.token());
    let new: NewDavToken = decode_object(&body)?;
    let issued = app.create_dav_token(&session, &session_digest, new).await?;
    Ok(created(&issued))
}

/// List active WebDAV device tokens
///
/// Returns every live (unrevoked, unexpired) WebDAV device token owned by the session user
/// across their organizations, newest first. Never includes raw token secrets.
#[utoipa::path(
    get,
    path = "/users/me/dav-tokens",
    operation_id = "getDavTokens",
    tag = tag::API_TOKENS,
    responses((status = 200, description = "Active WebDAV device tokens.", body = Vec<DavToken>)),
)]
async fn handle_get_dav_tokens(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
) -> ApiResult {
    Ok(json_response(&app.list_dav_tokens(&session.user_id).await?))
}

/// Revoke a WebDAV device token
///
/// Immediately revokes the token so subsequent `/dav/…` and library-sync requests using it
/// receive 401. Returns 404 if the token does not belong to the caller or is already revoked.
#[utoipa::path(
    delete,
    path = "/users/me/dav-tokens/{tokenId}",
    operation_id = "revokeDavToken",
    tag = tag::API_TOKENS,
    params(DavTokenId),
    responses((status = 204, description = "The WebDAV device token has been revoked.")),
)]
async fn handle_revoke_dav_token(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    Path(token_id): Path<String>,
) -> ApiResult {
    app.revoke_dav_token(&session.user_id, &token_id).await?;
    Ok(no_content())
}
