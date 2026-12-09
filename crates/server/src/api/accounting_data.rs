//! The accounting data module of a workspace (`/api/v1/w/{workspaceId}/accounting-data`):
//! a read-only bridge to the operator's accounting data service, for the members of a
//! workspace whose organization the server's operator turned the module on for.
//!
//! Every request under `/w/{workspaceId}/accounting-data/{*rest}` is gated BEFORE method
//! routing, CSRF checks, body-size limits, or session-cookie renewal: an unauthenticated
//! request, a non-member, a guest, a personal space, an SSO-walled session, or a regular
//! organization with the module off receives the exact no-route 404 response (`route not
//! found`) for any HTTP method, headers, or body size.

use axum::Router;
use axum::extract::{DefaultBodyLimit, Extension, FromRequestParts, RawPathParams, Request, State};
use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use axum::http::request::Parts;
use axum::middleware;
use axum::response::{IntoResponse as _, Response};
use axum::routing::any;
use bytes::Bytes;
use fvoci_model::accounting_data::{
    AccountingDataStatus, AccountingDocument, AccountingExport, AccountingExportRequest,
    AccountingLineageRequest, AccountingPreviewRequest, InvalidAccountingRequest,
};
use fvoci_model::{CleanFilename, ContainerKind, OrgKind, WorkspaceRole, is_id};
use tower::ServiceExt as _;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::MemberWorkspaceId;
use super::contract::tag;
use super::limits::{SessionBodyLimit, limit_session_request_body};
use super::session;
use super::workspace::InWorkspace;
use super::{ApiResult, created, decode_object, guard_against_forgery};
use crate::app::{App, Caller};
use crate::error::{AppError, ErrorKind};
use crate::http_credentials;
use crate::permissions::ContainerPermission;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_status))
        .routes(routes!(handle_dictionary))
        .routes(routes!(handle_preview))
        .routes(routes!(handle_export))
        .routes(routes!(handle_lineage))
}

/// The inner router of the accounting module, reached only after [`gate_check`] confirms
/// a non-guest member of a shared organization with `secret_accounting_enabled`.
#[derive(Clone)]
struct AccountingInner(Router);

/// Mounts the accounting data routes behind a wildcard pre-middleware gate so unmatched
/// callers receive a bit-for-bit identical no-route 404 before method matching, CSRF,
/// body-size checks, or session-cookie renewal can run.
pub(super) fn gated_router(
    app: &App,
    routes: OpenApiRouter<App>,
    session_limit: SessionBodyLimit,
) -> Router<App> {
    let inner = Router::from(routes)
        .layer(middleware::from_fn_with_state(
            session_limit,
            limit_session_request_body,
        ))
        .route_layer(middleware::from_fn_with_state(
            app.clone(),
            session::renew_session_cookie,
        ))
        .layer(DefaultBodyLimit::disable())
        .route_layer(middleware::from_fn_with_state(
            app.clone(),
            guard_against_forgery,
        ))
        .route_layer(middleware::from_fn(session::mark_safe_reads))
        .fallback(|| async { no_route() })
        .method_not_allowed_fallback(|| async { AppError::method_not_allowed() })
        .with_state(app.clone());
    Router::new()
        .route("/w/{workspaceId}/accounting-data/{*rest}", any(dispatch))
        .layer(Extension(AccountingInner(inner)))
        .layer(DefaultBodyLimit::disable())
}

/// What may not store an export on the board it names.
const EXPORT_DENIED: &str = "access denied to add files to the board";

/// The path parameter naming the workspace.
const WORKSPACE_ID: &str = "workspaceId";

/// Whether `error` represents an internal/database outage that must not be masked as 404.
fn is_backend_outage(error: &AppError) -> bool {
    matches!(
        error.kind(),
        ErrorKind::Internal | ErrorKind::ServiceUnavailable
    )
}

/// Pre-middleware authorization gate: checks the session without recording session use
/// (so denied callers never get `Set-Cookie`), verifies shared-org non-guest membership
/// (by the organization's rule of which sessions open it) and `secret_accounting_enabled`,
/// and returns `no_route()` for every non-outage refusal. An export asks it again before
/// it stores anything.
async fn gate_check(headers: &HeaderMap, app: &App, workspace_id: &str) -> Result<(), AppError> {
    let Some(credential) =
        http_credentials::session_credential(app.authenticator().session_cookie(), headers)
    else {
        return Err(no_route());
    };
    let session = match app.authenticator().find_session(credential.token()).await {
        Ok(session) => session,
        Err(error) if is_backend_outage(&error) => return Err(error),
        Err(_) => return Err(no_route()),
    };
    if session.processing_suspended_at.is_some() {
        return Err(no_route());
    }
    let ws = match InWorkspace::enter_as(app, Caller::from(session), workspace_id.to_owned()).await
    {
        Ok(ws) => ws,
        Err(error) if is_backend_outage(&error) => return Err(error),
        Err(_) => return Err(no_route()),
    };
    if ws.kind != OrgKind::Shared || ws.role == WorkspaceRole::Guest {
        return Err(no_route());
    }
    if !ws.app.accounting_enabled().await? {
        return Err(no_route());
    }
    Ok(())
}

/// Dispatches `/w/{workspaceId}/accounting-data/{*rest}` through [`gate_check`] first,
/// forwarding to the inner router only when the caller's organization has the module on.
async fn dispatch(
    State(app): State<App>,
    Extension(inner): Extension<AccountingInner>,
    request: Request,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let Ok(params) = RawPathParams::from_request_parts(&mut parts, &app).await else {
        return no_route().into_response();
    };
    let Some(workspace_id) = params
        .iter()
        .find(|(name, _)| *name == WORKSPACE_ID)
        .map(|(_, value)| value.to_owned())
    else {
        return no_route().into_response();
    };
    if let Err(error) = gate_check(&parts.headers, &app, &workspace_id).await {
        return error.into_response();
    }
    let Ok(response) = inner
        .0
        .clone()
        .oneshot(Request::from_parts(parts, body))
        .await;
    response
}

/// A workspace whose organization has the accounting data module on, for a member of it
/// who is no guest, by a session.
pub(crate) struct AccountingWorkspace(InWorkspace);

impl FromRequestParts<App> for AccountingWorkspace {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
        let ws = match InWorkspace::from_request_parts(parts, app).await {
            Ok(ws) => ws,
            Err(error) if is_backend_outage(&error) => return Err(error),
            Err(_) => return Err(no_route()),
        };
        if ws.kind != OrgKind::Shared
            || ws.role == WorkspaceRole::Guest
            || !ws.app.accounting_enabled().await?
        {
            return Err(no_route());
        }
        Ok(Self(ws))
    }
}

/// The answer to a path no route has (`api_not_found`).
fn no_route() -> AppError {
    AppError::not_found("route")
}

/// A request member that is not as it must be, as a 400 naming it.
fn refused(invalid: InvalidAccountingRequest) -> AppError {
    AppError::bad_request(invalid.message).with_field(invalid.field)
}

/// A JSON object the service answered, passed on as it is.
fn passed_on(document: Bytes) -> Response {
    ([(CONTENT_TYPE, "application/json")], document).into_response()
}

/// Whether the accounting data service is there
///
/// Whether the server's operator configured the accounting data service, and if so its
/// health and the release it serves, as the service answered them. 503 if the configured
/// service fails; 429 if concurrency caps are exceeded. 404, as for no route, unless the
/// workspace's organization has the module on and the session's user is a member of the
/// workspace who is no guest.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/accounting-data/status",
    operation_id = "getAccountingDataStatus",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId),
    responses((status = 200, description = "The service's status.", body = AccountingDataStatus)),
)]
async fn handle_status(AccountingWorkspace(ws): AccountingWorkspace) -> ApiResult {
    Ok(passed_on(
        ws.app.accounting_status(&ws.caller.user_id).await?,
    ))
}

/// The variable dictionary
///
/// The variables the accounting data service serves, with their units, sources, licence
/// classes and definitions, as the service answered them. 503 if the service is not
/// configured or fails; 429 if busy. 404 as `getAccountingDataStatus`.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/accounting-data/dictionary",
    operation_id = "getAccountingDictionary",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId),
    responses((status = 200, description = "The dictionary.", body = AccountingDocument)),
)]
async fn handle_dictionary(AccountingWorkspace(ws): AccountingWorkspace) -> ApiResult {
    Ok(passed_on(
        ws.app.accounting_dictionary(&ws.caller.user_id).await?,
    ))
}

/// Preview an extraction
///
/// Up to `limit` (1-500) rows of the extraction, with its schema, licence class,
/// provenance columns and canonical TOML specification, as the service answered them.
/// Nothing but the extraction is sent to the service. 400 for a request that is not as
/// it must be or one the service refused; 429, 503 and 404 as `getAccountingDictionary`.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/accounting-data/preview",
    operation_id = "previewAccountingExtraction",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId),
    request_body = AccountingPreviewRequest,
    responses((status = 200, description = "The preview.", body = AccountingDocument)),
)]
async fn handle_preview(AccountingWorkspace(ws): AccountingWorkspace, body: Bytes) -> ApiResult {
    let request: AccountingPreviewRequest = decode_object(&body)?;
    request.check().map_err(refused)?;
    Ok(passed_on(
        ws.app
            .accounting_preview(&ws.caller.user_id, &request)
            .await?,
    ))
}

/// Store an extraction with a board
///
/// Streams the whole extraction from the service, as CSV or Parquet, into a new file of
/// the non-template board `containerId` (constant memory, counted against the
/// organization's storage), and atomically makes a card on the board, named by the file,
/// with it attached. For the board's editors (403 otherwise; 404 for a missing or
/// template board). The format's extension is added to `fileName` where it is missing.
/// The session is asked again, as for any route of the module, once the extraction is in
/// and before anything is stored: 404 as for no route if it no longer opens the module.
/// 413 if the extraction is over 50 MiB or the file limit, 507 `storage_full`, and 400,
/// 429, 503 and 404 as `previewAccountingExtraction`.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/accounting-data/export-to-drive",
    operation_id = "exportAccountingExtraction",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId),
    request_body = AccountingExportRequest,
    responses((status = 201, description = "The stored file.", body = AccountingExport)),
)]
async fn handle_export(
    State(app): State<App>,
    headers: HeaderMap,
    AccountingWorkspace(ws): AccountingWorkspace,
    body: Bytes,
) -> ApiResult {
    let request: AccountingExportRequest = decode_object(&body)?;
    request.extraction.check().map_err(refused)?;
    let name = export_name(&request)?;
    if !is_id(&request.container_id) {
        return Err(AppError::not_found("board").with_field("containerId"));
    }
    let user_id = ws.caller.user_id.clone();
    let on = ws.app.reach(&user_id, &request.container_id).await?;
    on.require(ContainerPermission::ManageCards, EXPORT_DENIED)?;
    let is_a_board_here = on.container().is_some_and(|board| {
        board.kind == ContainerKind::Board
            && !board.is_template
            && board.workspace_id == ws.workspace_id
    });
    if !is_a_board_here {
        return Err(AppError::not_found("board").with_field("containerId"));
    }
    let streamed = ws.app.accounting_stream_export(&user_id, &request).await?;
    // The session may have ended, or the organization come to refuse it (its provider
    // made the only way in), while the extraction streamed.
    if let Err(refused) = gate_check(&headers, &app, &ws.workspace_id).await {
        streamed.give_up().await;
        return Err(refused);
    }
    let stored = ws
        .app
        .accounting_store_export(
            &ws.workspace_id,
            &user_id,
            &request.container_id,
            streamed,
            &name,
        )
        .await?;
    Ok(created(&AccountingExport {
        file_id: stored.file_id,
        container_id: request.container_id,
        card_id: stored.card_id,
        name: name.into_string(),
        size: stored.size,
        format: request.format,
        release_id: stored.release_id,
        license_class: stored.license_class,
        spec_sha256: stored.spec_sha256,
        rows: stored.rows,
    }))
}

/// The name an export is stored under: `fileName`, checked as a filename first so an
/// empty, blank, dot or directory-only name is refused, with the format's extension
/// added where it is missing.
fn export_name(request: &AccountingExportRequest) -> Result<CleanFilename, AppError> {
    let base = CleanFilename::parse(&request.file_name)
        .map_err(|unfit| AppError::bad_request(unfit.to_string()).with_field("fileName"))?;
    let extension = request.format.extension();
    if base.as_str().to_ascii_lowercase().ends_with(extension) {
        return Ok(base);
    }
    let named = format!("{}{extension}", base.as_str());
    CleanFilename::parse(&named)
        .map_err(|unfit| AppError::bad_request(unfit.to_string()).with_field("fileName"))
}

/// Where a value came from
///
/// The lineage of an observation (`table`, `obsId`) or of raw bytes (`rawId`,
/// `locator`, `resolver`): the raw document, the locator and the snippet of its bytes,
/// as the service answered it. Licensed sources are shown only when
/// `allowLicensed` asks. 400, 429, 503 and 404 as `previewAccountingExtraction`.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/accounting-data/lineage",
    operation_id = "resolveAccountingLineage",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId),
    request_body = AccountingLineageRequest,
    responses((status = 200, description = "The lineage.", body = AccountingDocument)),
)]
async fn handle_lineage(AccountingWorkspace(ws): AccountingWorkspace, body: Bytes) -> ApiResult {
    let request: AccountingLineageRequest = decode_object(&body)?;
    request.check().map_err(refused)?;
    Ok(passed_on(
        ws.app
            .accounting_lineage(&ws.caller.user_id, &request)
            .await?,
    ))
}
