//! Soft-Landing Migration Wizard HTTP endpoints (`/w/{workspaceId}/migrations/{inspect,commit}`).

use axum::body::{Bytes, to_bytes};
use axum::extract::{FromRequest as _, Multipart, Request};
use axum::http::HeaderMap;
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use fvoci_model::Problem;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::body::decode_object;
use super::contract::bodies::FileForm;
use super::contract::params::{AcceptLanguage, WorkspaceId};
use super::contract::tag;
use super::file_part::file_name_of;
use super::files::NOT_MULTIPART;
use super::limits;
use super::wikis::{read_file_field_bounded, read_text_field_bounded};
use super::workspace::InContainer;
use super::{ApiResult, accept_language, json_response};
use crate::app::{
    App, CommitMigrationRequest, CommitMigrationResponse, InspectMigrationRequest,
    InspectMigrationResponse, MAX_INSPECT_MULTIPART_BYTES,
};
use crate::error::{AppError, Reason};

/// Multipart field holding the uploaded archive or document for standalone inspection.
const FILE_FIELD: &str = "file";

/// Refusal when a multipart inspection request omits a named `file` part.
const NO_FILE_PART: &str = "the request has no part named `file` with a file name";

/// Multipart framing allowance above [`MAX_INSPECT_MULTIPART_BYTES`].
const FORM_ALLOWANCE: u64 = 128 * 1024;

/// Maximum form fields read in a multipart inspection request.
const MAX_FORM_FIELDS: usize = 8;

/// Maximum bytes read from an auxiliary text field in a multipart inspection request.
const MAX_TEXT_FIELD_BYTES: usize = 4096;

/// JSON routes for the migration wizard (`/migrations/commit`).
pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_commit_migration))
}

/// Upload-capable routes for the migration wizard (`/migrations/inspect`).
pub(super) fn upload_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_inspect_migration))
}

/// Dry-run inspect a migration archive or document
///
/// Sniffs and dry-runs an external export or archive read-only with zero database or
/// storage mutations. Accepts either a JSON body `{ "uploadId": "..." }` naming a
/// completed TUS `purpose=import` upload session (which remains open for a subsequent
/// `commitMigration` call) or a `multipart/form-data` form carrying a `file` part of at
/// most 64 MiB.
///
/// Supported formats include native `.fvoci` archives, Notion Markdown & CSV `.zip`
/// exports (including nested `.zip` archives), Obsidian / Markdown `.zip` vaults, Trello
/// board `.json` exports, `.hwp` / `.hwpx` / `.docx` documents, and `.xlsx` / `.csv` /
/// `.tsv` spreadsheets. Enforces bounded decompression, entry count, compression ratio,
/// filename, and JSON safety limits, and suggests matching workspace members for
/// discovered external authors. For non-guest members of the workspace (`session` only).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/migrations/inspect",
    operation_id = "inspectMigration",
    tag = tag::ARCHIVES,
    params(WorkspaceId),
    request_body(
        content(
            (InspectMigrationRequest = "application/json"),
            (FileForm = "multipart/form-data"),
        ),
    ),
    responses(
        (
            status = 200,
            description = "Read-only format detection, concept bridge key, item estimates, author suggestions, and dry-run warnings.",
            body = InspectMigrationResponse,
        ),
        (
            status = 413,
            description = "Payload or unpacked archive exceeds safety bounds (`file_too_large`, `archive_too_large`, or `archive_entry_too_large`).",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "Document or spreadsheet cannot be parsed (`document_encrypted`, `document_unreadable`, `spreadsheet_unreadable`, etc.).",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn handle_inspect_migration(InContainer(ws): InContainer, request: Request) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let org_role = ws.actor().org;
    if is_multipart(request.headers()) {
        let (file_name, bytes) = read_inspect_multipart(request, &ws.app).await?;
        let inspected = ws
            .app
            .inspect_migration_bytes(
                bytes,
                &file_name,
                &ws.caller.user_id,
                &ws.workspace_id,
                org_role,
            )
            .await?;
        return Ok(json_response(&inspected));
    }

    let max_json = usize::try_from(ws.app.config().max_request_bytes).unwrap_or(usize::MAX);
    let body = to_bytes(request.into_body(), max_json).await.map_err(|_| {
        AppError::too_large(
            format_args!("request body exceeds {max_json} bytes"),
            u64::try_from(max_json).unwrap_or(u64::MAX),
        )
        .with_reason(Reason::RequestTooLarge)
    })?;
    let InspectMigrationRequest { upload_id } = decode_object(&body)?;
    let inspected = ws
        .app
        .inspect_migration_upload(&upload_id, &ws.caller.user_id, &ws.workspace_id, org_role)
        .await?;
    Ok(json_response(&inspected))
}

/// Commit a migration upload into the workspace
///
/// Claims and imports a completed TUS `purpose=import` upload into the workspace,
/// applying optional external-author -> workspace-member mappings (`authorMap`) with
/// fallback attribution notes (`"가져옴: <name>"`) and optional duplicate-title container
/// skipping (`skipDuplicates`). Always cleans up the TUS upload session afterward unless
/// refused before claiming (`400` on `authorMap` or `429` when an import is already
/// running).
///
/// Returns the structured `ImportSummary` together with `createdContainers` carrying
/// direct 1-click navigation paths, `sourceProduct`, and `conceptBridgeKey` for the
/// post-import Soft-Landing Launchpad. For non-guest members of the workspace (`session`
/// only).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/migrations/commit",
    operation_id = "commitMigration",
    tag = tag::ARCHIVES,
    params(WorkspaceId, AcceptLanguage),
    request_body = CommitMigrationRequest,
    responses(
        (
            status = 200,
            description = "Summary of imported items and direct links to newly created containers.",
            body = CommitMigrationResponse,
        ),
        (
            status = 507,
            description = "Organization storage quota is full (`reason` is `storage_full`).",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn handle_commit_migration(
    InContainer(ws): InContainer,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let req: CommitMigrationRequest = decode_object(&body)?;
    let committed = ws
        .app
        .commit_migration_upload(
            &ws.workspace_id,
            &ws.caller.user_id,
            ws.role,
            req,
            accept_language(&headers),
        )
        .await?;
    Ok(json_response(&committed))
}

fn is_multipart(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|ct| {
            ct.trim_start()
                .get(..19)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("multipart/form-data"))
        })
}

async fn read_inspect_multipart(
    request: Request,
    app: &App,
) -> Result<(String, Vec<u8>), AppError> {
    let declared = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let waits = limits::waits_to_send(request.headers());
    if declared.is_some_and(|len| len > MAX_INSPECT_MULTIPART_BYTES.saturating_add(FORM_ALLOWANCE))
    {
        if !waits {
            limits::discard(request.into_body().into_data_stream(), 0).await;
        }
        return Err(AppError::payload_too_large(MAX_INSPECT_MULTIPART_BYTES)
            .with_reason(Reason::FileTooLarge));
    }
    let mut multipart = Multipart::from_request(request, app)
        .await
        .map_err(|_| AppError::bad_request(NOT_MULTIPART))?;
    match extract_multipart_file(&mut multipart).await {
        Ok(file) => Ok(file),
        Err(error) => {
            limits::discard(&mut multipart, 0).await;
            Err(error)
        }
    }
}

async fn extract_multipart_file(multipart: &mut Multipart) -> Result<(String, Vec<u8>), AppError> {
    let mut found: Option<(String, Vec<u8>)> = None;
    let mut fields_seen = 0_usize;
    loop {
        let field = tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, multipart.next_field())
            .await
            .map_err(|_| AppError::bad_request("the upload timed out waiting for data"))?
            .map_err(|error| AppError::bad_request(error.to_string()))?;
        let Some(field) = field else {
            break;
        };
        fields_seen += 1;
        if fields_seen > MAX_FORM_FIELDS {
            return Err(AppError::bad_request("too many multipart form fields"));
        }
        if field.name() == Some(FILE_FIELD) {
            if found.is_some() {
                return Err(
                    AppError::bad_request("the form carries more than one `file` part")
                        .with_parameter(FILE_FIELD),
                );
            }
            let Some(name) = file_name_of(&field, FILE_FIELD)? else {
                return Err(AppError::bad_request(NO_FILE_PART).with_parameter(FILE_FIELD));
            };
            let bytes = read_file_field_bounded(field, MAX_INSPECT_MULTIPART_BYTES).await?;
            found = Some((name.into_string(), bytes));
        } else {
            let _ = read_text_field_bounded(field, MAX_TEXT_FIELD_BYTES, "field").await?;
        }
    }
    found.ok_or_else(|| AppError::bad_request(NO_FILE_PART).with_parameter(FILE_FIELD))
}
