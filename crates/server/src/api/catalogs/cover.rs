//! The cover photo of an entry: put as the body of a request (at most 10 MiB of a JPEG,
//! PNG, WebP, GIF or AVIF image, known by its leading bytes), served as it was stored,
//! and taken off.
//!
//! The photo streams into the organization's storage as a file does
//! ([`StreamingBlobSink`]), its bytes reserved against the organization's quota as they
//! come; the transaction that commits the blob also puts it on the entry and gives back
//! the cover it replaces, so that no reference is counted without an entry that holds it.

use axum::body::{Body, BodyDataStream};
use axum::extract::Path;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, ETAG, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse as _;
use bytes::Bytes;
use futures_util::StreamExt as _;
use fvoci_model::catalog::{
    CATALOG_COVER_MAX_BYTES, COVER_SNIFF_BYTES, CatalogCoverTarget, CatalogEntry, CoverImageType,
};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::entries::ENTRY;
use super::{CATALOG, InWorkerWorkspace, checked_id};
use crate::api::contract::bodies::Binary;
use crate::api::contract::params::{
    CatalogCoverVersion, CatalogEntryId, CatalogId, WorkerWorkspaceId,
};
use crate::api::contract::tag;
use crate::api::etag;
use crate::api::{ApiResult, json_response};
use crate::app::{App, BlobCapture, PART_IDLE_TIMEOUT, StoredCover, StreamingBlobSink};
use crate::error::{AppError, Reason};
use crate::metrics::UploadAbortReason;
use crate::storage::StorageError;

/// The routes that serve a cover, and take one off.
pub(super) fn read_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(
        handle_get_catalog_entry_cover,
        handle_delete_catalog_entry_cover
    ))
}

/// The route that takes a photo.
pub(super) fn upload_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_put_catalog_entry_cover))
}

/// A photo past [`CATALOG_COVER_MAX_BYTES`].
fn too_large() -> AppError {
    AppError::payload_too_large(CATALOG_COVER_MAX_BYTES).with_reason(Reason::FileTooLarge)
}

/// How long the body says it is, if it says.
fn declared_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
}

/// Leading chunks read to sniff magic bytes before reserving quota or opening a sink.
struct SniffedCover {
    content_type: CoverImageType,
    initial: Vec<Bytes>,
    total: u64,
    stream: BodyDataStream,
}

/// Reads at least [`COVER_SNIFF_BYTES`] (or until EOF) and verifies the image magic bytes
/// before reserving org storage quota or buffering/hashing up to 10 MiB.
async fn sniff_photo(body: Body) -> Result<SniffedCover, AppError> {
    let mut head = Vec::with_capacity(COVER_SNIFF_BYTES);
    let mut initial = Vec::new();
    let mut total: u64 = 0;
    let mut stream = body.into_data_stream();
    while head.len() < COVER_SNIFF_BYTES {
        match tokio::time::timeout(PART_IDLE_TIMEOUT, stream.next()).await {
            Ok(Some(Ok(chunk))) => {
                total = total.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
                if total > CATALOG_COVER_MAX_BYTES {
                    return Err(too_large());
                }
                let wanted = COVER_SNIFF_BYTES
                    .saturating_sub(head.len())
                    .min(chunk.len());
                head.extend_from_slice(&chunk[..wanted]);
                if !chunk.is_empty() {
                    initial.push(chunk);
                }
            }
            Ok(None) => break,
            Ok(Some(Err(_))) => return Err(AppError::bad_request("the photo could not be read")),
            Err(_) => {
                return Err(AppError::bad_request(
                    "the upload timed out waiting for data",
                ));
            }
        }
    }
    let Some(content_type) = CoverImageType::sniff(&head).filter(|_| total > 0) else {
        return Err(AppError::unprocessable_entity(
            "the cover must be a JPEG, PNG, WebP, GIF or AVIF image",
        )
        .with_reason(Reason::UnsupportedImageFormat));
    };
    Ok(SniffedCover {
        content_type,
        initial,
        total,
        stream,
    })
}

/// Streams the already-sniffed chunks and the rest of `sniffed.stream` into `sink`, at
/// most [`CATALOG_COVER_MAX_BYTES`]. The sink is aborted on every error.
async fn stream_photo(
    sink: &mut Option<StreamingBlobSink>,
    sniffed: SniffedCover,
) -> Result<(), AppError> {
    for chunk in sniffed.initial {
        let Some(open) = sink.as_mut() else {
            return Err(AppError::internal("the cover's sink is gone"));
        };
        if let Err(error) = open.write(&chunk).await {
            // The sink aborted itself.
            sink.take();
            return Err(error);
        }
    }
    let mut total = sniffed.total;
    let mut stream = sniffed.stream;
    loop {
        let failure = match tokio::time::timeout(PART_IDLE_TIMEOUT, stream.next()).await {
            Ok(Some(Ok(chunk))) => {
                total = total.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
                if total > CATALOG_COVER_MAX_BYTES {
                    (UploadAbortReason::PayloadTooLarge, too_large())
                } else {
                    let Some(open) = sink.as_mut() else {
                        return Err(AppError::internal("the cover's sink is gone"));
                    };
                    if let Err(error) = open.write(&chunk).await {
                        // The sink aborted itself.
                        sink.take();
                        return Err(error);
                    }
                    continue;
                }
            }
            Ok(None) => return Ok(()),
            Ok(Some(Err(_))) => (
                UploadAbortReason::ClientDisconnect,
                AppError::bad_request("the photo could not be read"),
            ),
            Err(_) => (
                UploadAbortReason::ClientDisconnect,
                AppError::bad_request("the upload timed out waiting for data"),
            ),
        };
        if let Some(open) = sink.take() {
            open.abort_with_reason(failure.0).await;
        }
        return Err(failure.1);
    }
}

/// Put a cover photo on an entry
///
/// The body is the photo: a JPEG, PNG, WebP, GIF or AVIF image of at most 10 MiB (413
/// `file_too_large` past it), known by its leading bytes whatever `Content-Type` says;
/// anything else, SVG included, is refused (422 `unsupported_image_format`). Its bytes count
/// against the organization's storage (507 `storage_full`). The cover the entry had is
/// replaced and given back. Any member who works in the workspace may.
#[utoipa::path(
    put,
    path = "/w/{workspaceId}/catalogs/{catalogId}/entries/{entryId}/cover",
    operation_id = "putCatalogEntryCover",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId, CatalogEntryId),
    request_body(content = inline(Binary), content_type = "application/octet-stream"),
    responses((status = 200, description = "The entry with its new cover.", body = CatalogEntry)),
)]
async fn handle_put_catalog_entry_cover(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id, entry_id)): Path<(String, String, String)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    checked_id(&entry_id, ENTRY)?;
    let declared = declared_length(&headers);
    if declared.is_some_and(|length| length > CATALOG_COVER_MAX_BYTES) {
        return Err(too_large());
    }
    // Not one byte is stored for an entry that is not there.
    ws.app
        .catalog_entry(&ws.workspace_id, &catalog_id, &entry_id)
        .await?;
    let sniffed = sniff_photo(body).await?;
    let content_type = sniffed.content_type;
    let mut sink =
        Some(StreamingBlobSink::begin(ws.app.clone(), declared, BlobCapture::Disabled).await?);
    stream_photo(&mut sink, sniffed).await?;
    let Some(sink) = sink else {
        return Err(AppError::internal("the cover's sink is gone"));
    };
    let target = CatalogCoverTarget {
        workspace_id: ws.workspace_id.clone(),
        catalog_id: catalog_id.clone(),
        entry_id: entry_id.clone(),
        user_id: ws.caller.user_id.clone(),
        content_type,
    };
    let entry = ws.app.attach_catalog_cover(sink, &target).await?;
    Ok(json_response(&entry))
}

/// Read the cover photo of an entry
///
/// The photo as it was stored, with its format's `Content-Type` and an `ETag` that
/// changes with it; 404 for an entry without one.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/catalogs/{catalogId}/entries/{entryId}/cover",
    operation_id = "getCatalogEntryCover",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId, CatalogEntryId, CatalogCoverVersion),
    responses((status = 200, description = "The photo.", body = inline(Binary), content_type = "application/octet-stream")),
)]
async fn handle_get_catalog_entry_cover(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id, entry_id)): Path<(String, String, String)>,
    request: HeaderMap,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    checked_id(&entry_id, ENTRY)?;
    let StoredCover { path, size, kind } = ws
        .app
        .catalog_cover(&ws.workspace_id, &catalog_id, &entry_id)
        .await?
        .ok_or_else(|| AppError::not_found("cover"))?;
    let tag = etag::strong(&[path.as_bytes()]);
    let mut headers = HeaderMap::new();
    headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static("default-src 'none'; sandbox; frame-ancestors 'none'"),
    );
    headers.insert(
        ETAG,
        HeaderValue::from_str(&tag).map_err(|_| AppError::internal("entity tag"))?,
    );
    if etag::if_none_match_matches(&request, &tag) {
        return Ok((StatusCode::NOT_MODIFIED, headers, Body::empty()).into_response());
    }
    let opened = ws
        .app
        .files()
        .open(&path, None)
        .await
        .map_err(|error| match error {
            StorageError::NotFound(_) | StorageError::InvalidPath(_) => {
                AppError::not_found("cover")
            }
            other => other.into(),
        })?;
    if opened.size != size {
        return Err(AppError::internal(format_args!(
            "the stored cover at {path} is {} bytes long, its blob says {size}",
            opened.size
        )));
    }
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(kind.mime()));
    headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
    Ok((StatusCode::OK, headers, Body::from_stream(opened.stream)).into_response())
}

/// Take the cover photo off an entry
///
/// Takes the cover off and gives it back to the organization's storage; an entry without
/// one is answered as it is. Any member who works in the workspace may.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/catalogs/{catalogId}/entries/{entryId}/cover",
    operation_id = "deleteCatalogEntryCover",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId, CatalogEntryId),
    responses((status = 200, description = "The entry without a cover.", body = CatalogEntry)),
)]
async fn handle_delete_catalog_entry_cover(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id, entry_id)): Path<(String, String, String)>,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    checked_id(&entry_id, ENTRY)?;
    let entry = ws
        .app
        .remove_catalog_cover(&ws.workspace_id, &catalog_id, &entry_id, &ws.caller.user_id)
        .await?;
    Ok(json_response(&entry))
}
