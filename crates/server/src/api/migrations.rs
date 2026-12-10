//! Soft-Landing Migration Wizard HTTP endpoints (`/w/{workspaceId}/migrations/{inspect,commit}`).

use axum::body::{Body, Bytes};
use axum::extract::multipart::{Field, MultipartError};
use axum::extract::{DefaultBodyLimit, FromRequest as _, Multipart, Request};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use bytes::BytesMut;
use futures_util::StreamExt as _;
use fvoci_model::Problem;
use tokio::io::{AsyncWriteExt as _, BufWriter};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::body::decode_object;
use super::contract::bodies::FileForm;
use super::contract::params::{AcceptLanguage, WorkspaceId};
use super::contract::tag;
use super::file_part::file_name_of;
use super::files::NOT_MULTIPART;
use super::limits;
use super::wikis::read_text_field_bounded;
use super::workspace::InContainer;
use super::{ApiResult, accept_language, json_response};
use crate::app::{
    App, CommitMigrationRequest, CommitMigrationResponse, InspectMigrationRequest,
    InspectMigrationResponse, InspectScratch, MAX_INSPECT_MULTIPART_BYTES,
};
use crate::error::{AppError, Reason};

pub(super) mod import_form;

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

/// Buffer size used while streaming a multipart inspect payload directly to scratch disk.
const SCRATCH_WRITE_BUF_BYTES: usize = 64 * 1024;

/// JSON routes for the migration wizard (`/migrations/commit`).
pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_commit_migration))
}

/// Upload-capable routes for the migration wizard (`/migrations/inspect`), and the
/// reader's imports of a file (`/reader/import-opml`, `/reader/import-bookmarks`).
///
/// The multipart parser buffers a part's headers until they end, so the body it reads
/// is cut off at the file's limit and the form's allowance whatever the request
/// declares; the JSON form of the route reads its body itself ([`read_json_body`]).
pub(super) fn upload_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_inspect_migration))
        .layer(DefaultBodyLimit::max(
            usize::try_from(MAX_INSPECT_MULTIPART_BYTES.saturating_add(FORM_ALLOWANCE))
                .unwrap_or(usize::MAX),
        ))
        // Merged after the layer above, which is the inspection's alone: each of the
        // reader's imports bounds its own form ([`import_form::body_limit`]).
        .merge(super::reader::upload_routes())
}

/// Dry-run inspect a migration archive or document
///
/// Sniffs and dry-runs an external export or archive read-only with zero database or
/// storage mutations. Accepts either a JSON body `{ "uploadId": "..." }` naming a
/// completed TUS `purpose=import` upload session (which remains open for a subsequent
/// `commitMigration` call) or a `multipart/form-data` form carrying a `file` part of at
/// most 64 MiB (streamed to bounded scratch storage).
///
/// Supported formats include native `.fvoci` archives, Notion Markdown & CSV `.zip`
/// exports (including nested `.zip` archives), Obsidian / Markdown `.zip` vaults, Trello
/// board `.json` exports, `.hwp` / `.hwpx` / `.docx` documents, and `.xlsx` / `.csv` /
/// `.tsv` spreadsheets. Enforces bounded decompression, entry count, compression ratio,
/// filename, concurrency slot, and JSON safety limits, and returns matching workspace
/// members alongside `availableMembers`. For non-guest members of the workspace (`session`
/// only).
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
            description = "Read-only format detection, concept bridge key, item estimates, author suggestions, available workspace members, and dry-run warnings.",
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
        (
            status = 429,
            description = "An import or inspection is already running for this user or the server (`import_running` or `server_imports_busy`).",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn handle_inspect_migration(InContainer(ws): InContainer, request: Request) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let org_role = ws.actor().org;
    if is_multipart(request.headers()) {
        ws.app
            .require_import_workspace(&ws.workspace_id, &ws.caller.user_id)
            .await?;
        let declared = request
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok());
        let waits = limits::waits_to_send(request.headers());
        if declared
            .is_some_and(|len| len > MAX_INSPECT_MULTIPART_BYTES.saturating_add(FORM_ALLOWANCE))
        {
            if !waits {
                limits::discard(request.into_body().into_data_stream(), 0).await;
            }
            return Err(AppError::payload_too_large(MAX_INSPECT_MULTIPART_BYTES)
                .with_reason(Reason::FileTooLarge));
        }
        let slot = ws.app.start_import(&ws.caller.user_id)?;
        let (file_name, byte_len, scratch) = stream_inspect_multipart(request, &ws.app).await?;
        let inspected = ws
            .app
            .inspect_migration_scratch(
                scratch,
                &file_name,
                byte_len,
                &ws.caller.user_id,
                &ws.workspace_id,
                org_role,
                slot,
            )
            .await?;
        return Ok(json_response(&inspected));
    }

    let body = read_json_body(request.into_body(), ws.app.config().max_request_bytes).await?;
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
/// Returns the structured `MigrationSummary` together with `createdContainers` carrying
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

/// Reads the JSON body of an inspection by `uploadId`: 413 past `limit` bytes, 400 for a
/// body that could not be read.
async fn read_json_body(body: Body, limit: u64) -> Result<Bytes, AppError> {
    let mut stream = body.into_data_stream();
    let mut read = BytesMut::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| {
            tracing::debug!(%error, "an inspection request body could not be read");
            AppError::bad_request("the request body could not be read")
        })?;
        let length = u64::try_from(read.len().saturating_add(chunk.len())).unwrap_or(u64::MAX);
        if length > limit {
            return Err(AppError::payload_too_large(limit).with_reason(Reason::RequestTooLarge));
        }
        read.extend_from_slice(&chunk);
    }
    Ok(read.freeze())
}

/// A failure of the multipart form: 413 where the body passed the route's limit.
fn multipart_error(error: &MultipartError, unreadable: &str) -> AppError {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        AppError::payload_too_large(MAX_INSPECT_MULTIPART_BYTES).with_reason(Reason::FileTooLarge)
    } else {
        tracing::debug!(%error, "a multipart inspection form could not be read");
        AppError::bad_request(unreadable)
    }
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

async fn stream_inspect_multipart(
    request: Request,
    app: &App,
) -> Result<(String, u64, InspectScratch), AppError> {
    let mut multipart = Multipart::from_request(request, app)
        .await
        .map_err(|_| AppError::bad_request(NOT_MULTIPART))?;
    match extract_multipart_to_scratch(&mut multipart, app).await {
        Ok(file) => Ok(file),
        Err(error) => {
            limits::discard(&mut multipart, 0).await;
            Err(error)
        }
    }
}

async fn extract_multipart_to_scratch(
    multipart: &mut Multipart,
    app: &App,
) -> Result<(String, u64, InspectScratch), AppError> {
    let mut found: Option<(String, u64, InspectScratch)> = None;
    let mut fields_seen = 0_usize;
    loop {
        let field = tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, multipart.next_field())
            .await
            .map_err(|_| AppError::bad_request("the upload timed out waiting for data"))?
            .map_err(|error| multipart_error(&error, &error.to_string()))?;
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
            let (byte_len, scratch) =
                stream_file_field_to_scratch(field, app, MAX_INSPECT_MULTIPART_BYTES).await?;
            found = Some((name.into_string(), byte_len, scratch));
        } else {
            let _ = read_text_field_bounded(field, MAX_TEXT_FIELD_BYTES, "field").await?;
        }
    }
    found.ok_or_else(|| AppError::bad_request(NO_FILE_PART).with_parameter(FILE_FIELD))
}

async fn stream_file_field_to_scratch(
    mut field: Field<'_>,
    app: &App,
    max_bytes: u64,
) -> Result<(u64, InspectScratch), AppError> {
    let (scratch, file) = app.open_inspect_scratch().await?;
    let mut writer = BufWriter::with_capacity(SCRATCH_WRITE_BUF_BYTES, file);
    let mut received = 0_u64;
    while let Some(chunk) = tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, field.chunk())
        .await
        .map_err(|_| AppError::bad_request("the upload timed out waiting for data"))?
        .map_err(|error| multipart_error(&error, "the file could not be read"))?
    {
        received = received.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if received > max_bytes {
            return Err(AppError::payload_too_large(max_bytes).with_reason(Reason::FileTooLarge));
        }
        writer.write_all(&chunk).await.map_err(|e| {
            AppError::internal(format_args!("cannot write inspect scratch file: {e}"))
        })?;
    }
    writer
        .flush()
        .await
        .map_err(|e| AppError::internal(format_args!("cannot flush inspect scratch file: {e}")))?;
    writer
        .shutdown()
        .await
        .map_err(|e| AppError::internal(format_args!("cannot close inspect scratch file: {e}")))?;
    Ok((received, scratch))
}
