//! The accounting data module of a workspace (`/api/v1/w/{workspaceId}/accounting-data`):
//! a read-only bridge to the operator's accounting data service, for the members of a
//! workspace whose organization the server's operator turned the module on for.
//!
//! Every route is entered through [`AccountingWorkspace`], before its body is read: a
//! request without a session, of somebody who is no member or a guest of the workspace,
//! or of a workspace whose organization has the module off, is answered as a path no
//! route has (404 `route not found`), never 401 or 403: who may not use the module cannot
//! tell it is there.

use axum::extract::FromRequestParts;
use axum::http::header::CONTENT_TYPE;
use axum::http::request::Parts;
use axum::response::{IntoResponse as _, Response};
use bytes::Bytes;
use fvoci_model::accounting_data::{
    AccountingDataStatus, AccountingDocument, AccountingExport, AccountingExportRequest,
    AccountingLineageRequest, AccountingPreviewRequest, InvalidAccountingRequest,
};
use fvoci_model::{CleanFilename, ContainerKind, NewCardAttachment, WorkspaceRole, is_id};
use serde_json::json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::cards::create_card_from;
use super::contract::params::MemberWorkspaceId;
use super::contract::tag;
use super::workspace::InWorkspace;
use super::{ApiResult, created, decode_object};
use crate::app::{App, ChangeNotification};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_status))
        .routes(routes!(handle_dictionary))
        .routes(routes!(handle_preview))
        .routes(routes!(handle_export))
        .routes(routes!(handle_lineage))
}

/// What may not store an export on the board it names.
const EXPORT_DENIED: &str = "access denied to add files to the board";

/// A workspace whose organization has the accounting data module on, for a member of it
/// who is no guest, by a session.
pub(crate) struct AccountingWorkspace(InWorkspace);

impl FromRequestParts<App> for AccountingWorkspace {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
        // Whatever kept the asker out, they are told what a path of no route tells.
        let ws = InWorkspace::from_request_parts(parts, app)
            .await
            .map_err(|_| no_route())?;
        if ws.role == WorkspaceRole::Guest || !ws.app.accounting_enabled().await? {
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
/// health and the release it serves, as the service answered them. 503
/// (`accounting_bridge_unavailable`) if the configured service fails. 404, as for no
/// route, unless the workspace's organization has the module on and the session's user
/// is a member of the workspace who is no guest.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/accounting-data/status",
    operation_id = "getAccountingDataStatus",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId),
    responses((status = 200, description = "The service's status.", body = AccountingDataStatus)),
)]
async fn handle_status(AccountingWorkspace(ws): AccountingWorkspace) -> ApiResult {
    Ok(passed_on(ws.app.accounting_status().await?))
}

/// The variable dictionary
///
/// The variables the accounting data service serves, with their units, sources, licence
/// classes and definitions, as the service answered them. 503
/// (`accounting_bridge_unavailable`) if the service is not configured or fails. 404 as
/// `getAccountingDataStatus`.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/accounting-data/dictionary",
    operation_id = "getAccountingDictionary",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId),
    responses((status = 200, description = "The dictionary.", body = AccountingDocument)),
)]
async fn handle_dictionary(AccountingWorkspace(ws): AccountingWorkspace) -> ApiResult {
    Ok(passed_on(ws.app.accounting_dictionary().await?))
}

/// Preview an extraction
///
/// Up to `limit` (1-500) rows of the extraction, with its schema, licence class,
/// provenance columns and canonical TOML specification, as the service answered them.
/// Nothing but the extraction is sent to the service. 400 for a request that is not as
/// it must be, and `accounting_request_refused` for one the service refused; 503 and 404
/// as `getAccountingDictionary`.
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
    Ok(passed_on(ws.app.accounting_preview(&request).await?))
}

/// Store an extraction with a board
///
/// Streams the whole extraction from the service, as CSV or Parquet, into a new file of
/// the board `containerId` (constant memory, counted against the organization's
/// storage), and makes a card on the board, named by the file, that has it attached.
/// For the board's editors (403 otherwise; 404 for a board that is not there). The
/// format's extension is added to `fileName` where it is missing. 413 if the extraction
/// is over 50 MiB or the file limit, 507 `storage_full`, and 400, 503 and 404 as
/// `previewAccountingExtraction`.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/accounting-data/export-to-drive",
    operation_id = "exportAccountingExtraction",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId),
    request_body = AccountingExportRequest,
    responses((status = 201, description = "The stored file.", body = AccountingExport)),
)]
async fn handle_export(AccountingWorkspace(ws): AccountingWorkspace, body: Bytes) -> ApiResult {
    let request: AccountingExportRequest = decode_object(&body)?;
    request.extraction.check().map_err(refused)?;
    let name = export_name(&request)?;
    if !is_id(&request.container_id) {
        return Err(AppError::not_found("board").with_field("containerId"));
    }
    let user_id = ws.caller.user_id.clone();
    let on = ws.app.reach(&user_id, &request.container_id).await?;
    on.require(ContainerPermission::ManageCards, EXPORT_DENIED)?;
    // Everything the card asks of its board, before the service is asked: a refusal
    // after the file is stored would leave the file behind.
    let is_a_board_here = on.container().is_some_and(|board| {
        board.kind == ContainerKind::Board && board.workspace_id == ws.workspace_id
    });
    if !is_a_board_here {
        return Err(AppError::not_found("board").with_field("containerId"));
    }
    let stored = ws.app.accounting_export(&user_id, &request, &name).await?;
    let title = Bytes::from(json!({ "title": name.as_str() }).to_string());
    let notification = ChangeNotification::Send;
    let card = create_card_from(&ws, &request.container_id, &title, notification).await?;
    let attachment = NewCardAttachment {
        file_id: stored.file_id.clone(),
    };
    ws.app
        .create_card_attachment(&on, &card.id, &attachment, notification)
        .await?;
    Ok(created(&AccountingExport {
        file_id: stored.file_id,
        container_id: request.container_id,
        card_id: card.id,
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
/// `allowLicensed` asks. 400, 503 and 404 as `previewAccountingExtraction`.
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
    Ok(passed_on(ws.app.accounting_lineage(&request).await?))
}
