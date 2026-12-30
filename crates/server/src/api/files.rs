//! File upload and download, including byte-range and conditional request handling.

mod content;

use axum::extract::multipart::{Field, MultipartRejection};
use axum::extract::{Multipart, Path};
use axum::http::header::CONTENT_LENGTH;
use axum::http::{HeaderMap, Method};
use fvoci_model::{CleanFilename, FileRecord, Problem};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use self::content::serve_content;
#[cfg(test)]
use self::content::{RangeResult, parse_range};
use super::contract::bodies::{Binary, FileForm};
use super::contract::params::{ContainerId, FileId, MemberWorkspaceId};
use super::contract::tag;
use super::file_part::file_name_of;
use super::limits;
use super::workspace::InContainer;
use super::{ApiResult, created, json_response, require_container_permission, require_granted};
use super::{Delegated, Read, Write};
use crate::app::{App, BlobCapture, FILE, StreamingBlobSink};
use crate::error::AppError;
use crate::metrics::UploadAbortReason;
use crate::permissions::ContainerPermission;
use crate::storage::StorageError;

/// The refusal of an upload whose body is no multipart form.
pub(super) const NOT_MULTIPART: &str = "the body must be a multipart/form-data form";

/// The multipart form field the uploaded file is sent in.
const UPLOAD_FIELD: &str = "file";

/// The refusal of an upload that carries no part with the file.
const NO_FILE_PART: &str = "the request has no part named `file` with a file name";

/// What an upload answers: the name the file is asked for by, and the name it is kept
/// under.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct UploadedFile {
    /// The identifier of the file: what `getFile` and `getFileRecord` take, and what an
    /// attachment block, an image or a file block of a body names in its `fileId`.
    pub(super) file_id: String,
    /// The name the file is kept under: the name it was sent with, read as a file's name
    /// is (its last segment, composed, cut to 255 bytes between graphemes before its
    /// extension). An attachment of it is shown and saved under it.
    pub(super) name: String,
}

/// The routes that read files.
pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_serve_file))
        .routes(routes!(handle_get_file_record))
}

/// The route that takes a file, whose size has a limit of its own.
pub(super) fn upload_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_upload_file))
}

/// A file
///
/// The content of a file of the board, for the board's members. A file is asked for
/// through its own board only: through another board it is not there.
///
/// Every file is sent as `application/octet-stream` and offered as a download
/// (`Content-Disposition: attachment`) under the name it was uploaded with, which
/// `getFileRecord` has, as every system takes it: `< > : " / \ | ? *` are `_`, the spaces
/// and dots at its end go, and a name Windows keeps for a device (`NUL.pdf`) is prefixed
/// with `_`. `filename*` carries that name in UTF-8 (NFC), and `filename`, for a reader
/// that knows no `filename*`, the same name with each run of characters outside ASCII one
/// `_`. A file whose record has no name is offered under its `fileId`. The answer honours
/// `Range` with one range, subject to `If-Range` (strong `ETag` or HTTP-date match; a mismatch serves the
/// full file). It carries a strong `ETag` derived from the stored version and a
/// `Last-Modified` from when the current version was written, and may be cached by the browser of who
/// asked but must be revalidated (`Cache-Control: private, no-cache`): an authorised request
/// whose `If-None-Match` matches the `ETag` (or whose `If-Modified-Since` is not before
/// `Last-Modified` when `If-None-Match` is absent) receives `304 Not Modified` with no body.
/// A `HEAD` is answered from the record without reading the file: the headers of the
/// whole file, whatever `Range` it carries.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/containers/{containerId}/files/{fileId}",
    operation_id = "getFile",
    tag = tag::FILES,
    params(MemberWorkspaceId, ContainerId, FileId),
    responses(
        (status = 200, description = "The file.", body = inline(Binary), content_type = "application/octet-stream"),
        (status = 206, description = "The range of the file that was asked for.", body = inline(Binary), content_type = "application/octet-stream"),
        (status = 304, description = "The request's `If-None-Match` matches the file's `ETag` (or is `*`), or `If-None-Match` is absent and `If-Modified-Since` is not before `Last-Modified`. No body."),
        (status = 412, description = "The request has an `If-Match` that does not name the file's `ETag` (compared strongly: a weak tag names none) and is not `*`; or it has no `If-Match`, and an `If-Unmodified-Since` before `Last-Modified`.", body = Problem, content_type = "application/problem+json"),
        (status = 416, description = "The range is not in the file, or is no range. A range that is not in the file is answered with a `Content-Range` that tells the file's length.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_serve_file(
    Delegated(InContainer(ws), ..): Delegated<Read, InContainer>,
    Path((_, container_id, file_id)): Path<(String, String, String)>,
    method: Method,
    headers: HeaderMap,
) -> ApiResult {
    require_file_reader(&ws.app, &ws.caller.user_id, &container_id).await?;
    let asked = FileRequest {
        method: &method,
        headers: &headers,
    };
    serve_container_file(&ws.app, &container_id, &file_id, asked).await
}

/// What a request for the bytes of a file asks besides the file: its method (a `HEAD`
/// reads none) and its headers (the conditions and the `Range`).
#[derive(Debug, Clone, Copy)]
pub(super) struct FileRequest<'a> {
    /// The method, `GET` or `HEAD`.
    pub(super) method: &'a Method,
    /// The headers of the request.
    pub(super) headers: &'a HeaderMap,
}

/// Checks that the user may read the files of the board.
pub(super) async fn require_file_reader(
    app: &App,
    user_id: &str,
    container_id: &str,
) -> Result<(), AppError> {
    let grant = app.container_grant(user_id, container_id).await?;
    require_granted(grant, ContainerPermission::View, "access denied to board")
}

/// Sends a file of the board, as `getFile` describes it.
pub(super) async fn serve_container_file(
    app: &App,
    container_id: &str,
    file_id: &str,
    asked: FileRequest<'_>,
) -> ApiResult {
    // A file is its board's. Through another board it is as missing as a file that
    // does not exist: the answers must not tell the two apart.
    let Some(record) = app.file_record(container_id, file_id).await? else {
        return Err(AppError::not_found(FILE));
    };
    let modified_at = record.updated_at.unwrap_or(record.created_at);
    serve_stored(app, &record, &record.path, record.size, modified_at, asked).await
}

/// Answers with the bytes stored at `path`, as the file `record`: its newest version, or
/// an older one. Validates the storage path and DB-recorded byte size in memory so
/// `HEAD`, conditional (`304`, `412`) and invalid `Range` (`416`) requests answer without
/// touching object storage, issuing a single `GET` only when streaming bytes (`200`,
/// `206`). Returns 404 if the path is invalid, the size is negative, or the object is
/// absent, and 500 if the object is not as long as the record says.
pub(super) async fn serve_stored(
    app: &App,
    record: &FileRecord,
    path: &str,
    db_size: i64,
    created_at: i64,
    asked: FileRequest<'_>,
) -> ApiResult {
    if !fvoci_model::is_storage_path(path) {
        return Err(AppError::not_found(FILE));
    }
    let Ok(size) = u64::try_from(db_size) else {
        return Err(AppError::not_found(FILE));
    };
    serve_content(app, &saved_as(record)?, path, size, created_at, asked).await
}

/// The name a download of `record` is saved under: the name the file was uploaded with,
/// or its stored name where its record has none that is the name of a file.
fn saved_as(record: &FileRecord) -> Result<CleanFilename, AppError> {
    CleanFilename::parse(&record.name)
        .or_else(|unfit| {
            // A record is written with a name of a file: one that is none is the server's.
            tracing::warn!(%unfit, file_id = %record.id, "offering file under stored name");
            CleanFilename::parse(&record.stored_name)
        })
        .map_err(|unfit| {
            AppError::internal(format_args!(
                "the stored name {:?} of a file {unfit}",
                record.stored_name
            ))
        })
}

/// What is known about a file
///
/// The name a file was uploaded under, its size and when it was uploaded. For the
/// board's members.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/containers/{containerId}/files/{fileId}/info",
    operation_id = "getFileRecord",
    tag = tag::FILES,
    params(MemberWorkspaceId, ContainerId, FileId),
    responses((status = 200, description = "What is known about the file.", body = FileRecord)),
)]
async fn handle_get_file_record(
    Delegated(InContainer(ws), ..): Delegated<Read, InContainer>,
    Path((_, container_id, file_id)): Path<(String, String, String)>,
) -> ApiResult {
    require_file_reader(&ws.app, &ws.caller.user_id, &container_id).await?;
    Ok(json_response(
        &container_file_record(&ws.app, &container_id, file_id.as_str()).await?,
    ))
}

/// What is known about a file of the board; 404 for no record, and for the record of
/// another board's file.
pub(super) async fn container_file_record(
    app: &App,
    container_id: &str,
    file_id: &str,
) -> Result<FileRecord, AppError> {
    app.file_record(container_id, file_id)
        .await?
        .ok_or_else(|| AppError::not_found(FILE))
}

/// Upload a file
///
/// Stores a file with the board via constant-memory streaming (`StreamingBlobSink`).
/// The request is a `multipart/form-data` form whose part `file` carries the file and its
/// name (`CleanFilename`). A file over the effective `maxFileBytes` is refused with `413`
/// (`file_too_large`) before reading when declared, or mid-stream at the first byte over
/// the ceiling. Storing over the organization's storage quota is refused with `507`
/// (`storage_full`). Concurrent large uploads over the server or organization cap return
/// `429` with `Retry-After`. For editors.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/containers/{containerId}/files",
    operation_id = "uploadFile",
    tag = tag::FILES,
    params(MemberWorkspaceId, ContainerId),
    request_body(content = FileForm, content_type = "multipart/form-data"),
    responses(
        (status = 201, description = "The file is stored.", body = UploadedFile),
        (status = 413, description = "The file exceeds effective `maxFileBytes` (`reason` is `file_too_large`).", body = Problem, content_type = "application/problem+json"),
        (status = 507, description = "Organization storage quota is full (`reason` is `storage_full`).", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_upload_file(
    Delegated(InContainer(ws), ..): Delegated<Write, InContainer>,
    Path((_, container_id)): Path<(String, String)>,
    headers: HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> ApiResult {
    let user_id = ws.caller.user_id.as_str();
    require_container_permission(
        &ws.app,
        user_id,
        &container_id,
        ContainerPermission::ManageCards,
        "access denied to make board changes",
    )
    .await?;
    let file_limits = ws.app.file_limits().await?;
    let mut multipart = multipart.map_err(|_| AppError::bad_request(NOT_MULTIPART))?;
    let declared = headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared
        .is_some_and(|length| length > file_limits.largest_file.saturating_add(FORM_ALLOWANCE))
    {
        if !limits::waits_to_send(&headers) {
            limits::discard(&mut multipart, 0).await;
        }
        return Err(file_limits.file_too_large());
    }
    let part_u64 = u64::try_from(fvoci_model::BLOB_PART_BYTES).unwrap_or(10 * 1024 * 1024);
    let mut pre_slot = if declared.is_some_and(|length| length > part_u64) {
        match ws.app.try_acquire_large_upload_slot() {
            Ok(slot) => Some(slot),
            Err(error) => {
                if !limits::waits_to_send(&headers) {
                    limits::discard(&mut multipart, 0).await;
                }
                return Err(error);
            }
        }
    } else {
        None
    };

    let mut fields_seen = 0_usize;
    let stored = loop {
        let field = tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, multipart.next_field())
            .await
            .map_err(|_| AppError::bad_request("the upload timed out waiting for data"))?
            .map_err(|error| AppError::bad_request(error.to_string()))?;
        let Some(field) = field else {
            break Err(AppError::bad_request(NO_FILE_PART).with_parameter(UPLOAD_FIELD));
        };
        fields_seen += 1;
        if fields_seen > MAX_FORM_FIELDS {
            break Err(AppError::bad_request("too many multipart form fields"));
        }
        if field.name() != Some(UPLOAD_FIELD) {
            continue;
        }
        let filename = match file_name_of(&field, UPLOAD_FIELD) {
            Ok(Some(filename)) => filename,
            Ok(None) => {
                break Err(AppError::bad_request(NO_FILE_PART).with_parameter(UPLOAD_FIELD));
            }
            Err(refusal) => break Err(refusal),
        };
        // The stored name is what a reader asks for the file by; it stays out of the log.
        tracing::debug!(%filename, "uploadFile");
        break store_field(
            &ws.app,
            &container_id,
            &filename,
            field,
            user_id,
            pre_slot.take(),
        )
        .await
        .map(|file_id| UploadedFile {
            file_id,
            name: filename.into_string(),
        });
    };
    match stored {
        Ok(uploaded) => Ok(created(&uploaded)),
        Err(error) => {
            // The client may still be sending; it reads the refusal once it is done.
            limits::discard(&mut multipart, 0).await;
            Err(error)
        }
    }
}

/// What a form may carry besides the file: the boundaries and the part's headers. A
/// request that declares more than the file's limit and this is refused unread.
const FORM_ALLOWANCE: u64 = 64 * 1024;

/// The most fields an upload's form may have, the file among them, as the other forms.
const MAX_FORM_FIELDS: usize = 8;

/// Streams a multipart form field directly into [`StreamingBlobSink`] with O(1) memory,
/// enforcing `max_file_bytes` at the first byte over the ceiling and cleaning up
/// multipart parts, temp files, and storage reservations on any error or client disconnect.
async fn store_field(
    app: &App,
    container_id: &str,
    filename: &CleanFilename,
    mut field: Field<'_>,
    user_id: &str,
    large_slot: Option<crate::app::LargeUploadSlot>,
) -> Result<String, AppError> {
    let mut sink = StreamingBlobSink::begin(app.clone(), None, BlobCapture::Enabled).await?;
    sink.set_large_slot(large_slot);
    loop {
        match tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, field.chunk()).await {
            Ok(Ok(Some(chunk))) => sink.write(&chunk).await?,
            Ok(Ok(None)) => break,
            Ok(Err(_)) => {
                sink.abort_with_reason(UploadAbortReason::ClientDisconnect)
                    .await;
                return Err(AppError::bad_request("the file could not be read"));
            }
            Err(_) => {
                sink.abort_with_reason(UploadAbortReason::ClientDisconnect)
                    .await;
                return Err(AppError::bad_request(
                    "the upload timed out waiting for data",
                ));
            }
        }
    }
    sink.finish_file(container_id, filename, user_id).await
}

/// Opens a stored object stream, mapping missing or invalid paths to 404, and refuses
/// with a 500 an object that is not `size` bytes long, the length its record gives and
/// the answer's headers promise: its bytes would end before the body does, or go on past
/// it, and the client would get a cut file.
async fn read_stored(
    app: &App,
    path: &str,
    range: Option<std::ops::Range<u64>>,
    size: u64,
) -> Result<crate::storage::FileStream, AppError> {
    let opened = app
        .files()
        .open(path, range)
        .await
        .map_err(|error| match error {
            StorageError::NotFound(_) | StorageError::InvalidPath(_) => AppError::not_found(FILE),
            other => other.into(),
        })?;
    if opened.size != size {
        tracing::error!(
            path,
            recorded = size,
            stored = opened.size,
            "the stored file is not as long as its record says"
        );
        return Err(AppError::internal(format_args!(
            "the stored file at {path} is {} bytes long, its record says {size}",
            opened.size
        )));
    }
    Ok(opened.stream)
}

#[cfg(test)]
mod tests;
