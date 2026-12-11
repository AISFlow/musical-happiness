//! TUS v1.0.0 resumable upload endpoints (`creation`, `creation-with-upload`,
//! `checksum`, `expiration`, `termination`).

pub(crate) mod headers;
mod signed;

use std::collections::HashMap;

use axum::body::Body;
use axum::extract::Path;
use axum::http::header::{CACHE_CONTROL, LOCATION};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse as _;
use fvoci_model::{CleanFilename, Problem, Upload, UploadPurpose};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use self::headers::{
    HDR_FVOCI_UPLOAD_ID, HDR_TUS_CHECKSUM_ALGO, HDR_TUS_EXTENSION, HDR_TUS_MAX_SIZE,
    HDR_TUS_RESUMABLE, HDR_TUS_VERSION, HDR_UPLOAD_LENGTH, check_tus_version, header_value,
    is_offset_octet_stream, optional_content_length, parse_optional_checksum, parse_upload_length,
    parse_upload_metadata, parse_upload_offset, tus_base_headers,
};
use super::contract::bodies::Binary;
use super::contract::params::{
    MemberWorkspaceId, TusResumable, UploadChecksum, UploadId, UploadLength, UploadMetadata,
    UploadOffset,
};
use super::contract::tag;
use super::limits::discard;
use super::workspace::{InContainer, InWorkspace};
use super::{ApiResult, Delegated, PREFIX, Write, require_container_permission};
use crate::app::{
    App, CompletedTusFile, TUS_CHECKSUM_ALGORITHM, TUS_EXTENSIONS, TUS_RESUMABLE, TusCreateRequest,
};
use crate::auth::api_token;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

const DENIAL: &str = "access denied to make board changes";

pub(super) use signed::routes as signed_routes;

/// All TUS v1.0.0 upload routes (mounted outside the JSON body-size cap).
pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_tus_options, handle_tus_create))
        .routes(routes!(
            handle_tus_head,
            handle_tus_patch,
            handle_tus_terminate
        ))
}

/// Discover TUS v1.0.0 capabilities
///
/// Advertises supported TUS protocol version, extensions (`creation`,
/// `creation-with-upload`, `checksum`, `expiration`, `termination`), SHA-256 checksum
/// algorithm, and the organization's effective `Tus-Max-Size`.
#[utoipa::path(
    options,
    path = "/w/{workspaceId}/uploads",
    operation_id = "tusOptions",
    tag = tag::FILES,
    params(MemberWorkspaceId),
    responses((status = 204, description = "TUS server capabilities.")),
)]
async fn handle_tus_options(
    Delegated(InContainer(ws), ..): Delegated<Write, InContainer>,
    Path(_): Path<String>,
) -> ApiResult {
    let max_size = ws.app.file_limits().await?.largest_file;
    let mut headers = HeaderMap::new();
    headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
    headers.insert(HDR_TUS_VERSION, HeaderValue::from_static(TUS_RESUMABLE));
    headers.insert(HDR_TUS_EXTENSION, HeaderValue::from_static(TUS_EXTENSIONS));
    headers.insert(
        HDR_TUS_CHECKSUM_ALGO,
        HeaderValue::from_static(TUS_CHECKSUM_ALGORITHM),
    );
    headers.insert(HDR_TUS_MAX_SIZE, HeaderValue::from(max_size));
    Ok((StatusCode::NO_CONTENT, headers).into_response())
}

/// Create a TUS v1.0.0 upload session
///
/// Opens a resumable upload session (`creation`) and optionally accepts initial bytes in
/// the same request (`creation-with-upload` when `Content-Type: application/offset+octet-stream`).
/// Rejects declared `Upload-Length` over effective `maxFileBytes` / `maxImportBytes` with
/// `413` before reading any body bytes, and over organization storage quota with
/// `507 storage_full`.
#[utoipa::path(
    post, path = "/w/{workspaceId}/uploads", operation_id = "tusCreate", tag = tag::FILES,
    params(MemberWorkspaceId, TusResumable, UploadLength, UploadMetadata, UploadChecksum),
    request_body(content = inline(Binary), content_type = "application/offset+octet-stream"),
    responses(
        (status = 201, description = "TUS upload session created."),
        (status = 413, description = "Upload exceeds effective ceiling (`file_too_large` / `archive_too_large`).", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "Upload limit reached (`too_many_uploads`, `uploads_pending`, `server_uploads_pending`, or `uploads_busy`).", body = Problem, content_type = "application/problem+json"),
        (status = 507, description = "Organization storage quota is full (`reason` is `storage_full`).", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_tus_create(
    Delegated(InContainer(ws), ..): Delegated<Write, InContainer>,
    Path(workspace_id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult {
    if let Some(resp) = check_tus_version(&headers) {
        return Ok(resp);
    }
    let size = parse_upload_length(&headers)?;
    let meta = parse_upload_metadata(&headers)?;
    let req = validate_create_request(&ws, &workspace_id, size, meta).await?;
    let is_inline = is_offset_octet_stream(&headers);
    let checksum = if is_inline {
        parse_optional_checksum(&headers)?
    } else {
        None
    };
    let declared_body = optional_content_length(&headers);
    if is_inline && declared_body.is_some_and(|len| len > size) {
        discard(body.into_data_stream(), 0).await;
        return Err(AppError::too_large(
            "inline creation-with-upload body exceeds Upload-Length",
            size,
        ));
    }

    let upload = ws.app.create_tus_upload(&ws.caller.user_id, req).await?;
    let (mut offset, mut expires_at, mut completed) = (0_i64, upload.expires_at, None);
    if is_inline {
        let mut stream = body.into_data_stream();
        match ws
            .app
            .patch_tus_upload(
                &upload.id,
                &ws.caller.user_id,
                0,
                declared_body,
                checksum,
                &mut stream,
            )
            .await
        {
            Ok(outcome) => {
                offset = outcome.offset;
                expires_at = outcome.expires_at;
                completed = outcome.completed_file;
            }
            Err(error) => {
                discard(stream, 0).await;
                if let Err(term_err) = ws
                    .app
                    .terminate_tus_upload(&upload.id, &ws.caller.user_id)
                    .await
                {
                    tracing::warn!(
                        %term_err,
                        upload_id = upload.id,
                        "failed to terminate TUS upload after inline creation-with-upload error"
                    );
                }
                return Err(error);
            }
        }
    }

    let mut resp_headers = tus_base_headers(offset, expires_at, completed.as_ref())?;
    let location = format!("{PREFIX}/w/{workspace_id}/uploads/{}", upload.id);
    resp_headers.insert(LOCATION, header_value(&location)?);
    resp_headers.insert(HDR_FVOCI_UPLOAD_ID, header_value(&upload.id)?);
    Ok((StatusCode::CREATED, resp_headers).into_response())
}

/// Inspect a TUS v1.0.0 upload offset
///
/// Returns `Upload-Offset`, `Upload-Length`, and `Upload-Expires` for resumable recovery.
#[utoipa::path(
    head,
    path = "/w/{workspaceId}/uploads/{uploadId}",
    operation_id = "tusHead",
    tag = tag::FILES,
    params(MemberWorkspaceId, UploadId, TusResumable),
    responses((status = 200, description = "Current TUS upload state.")),
)]
async fn handle_tus_head(
    Delegated(InContainer(ws), ..): Delegated<Write, InContainer>,
    Path((_, upload_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> ApiResult {
    if let Some(resp) = check_tus_version(&headers) {
        return Ok(resp);
    }
    let upload = upload_of(&ws, &upload_id).await?;
    let completed = (!upload.completed_file_id.is_empty()).then(|| CompletedTusFile {
        file_id: upload.completed_file_id.clone(),
        name: upload.name.clone(),
    });
    let mut resp_headers = tus_base_headers(upload.offset, upload.expires_at, completed.as_ref())?;
    resp_headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp_headers.insert(HDR_UPLOAD_LENGTH, HeaderValue::from(upload.size));
    Ok((StatusCode::OK, resp_headers).into_response())
}

/// Append bytes to a TUS v1.0.0 upload session
///
/// Requires `Content-Type: application/offset+octet-stream` and matching `Upload-Offset`.
/// Concurrent `PATCH`es return `409 Conflict`; `Upload-Checksum` (`sha256 <base64>`)
/// mismatches return `460 Checksum Mismatch` before advancing the offset or flushing parts.
#[utoipa::path(
    patch, path = "/w/{workspaceId}/uploads/{uploadId}", operation_id = "tusPatch", tag = tag::FILES,
    params(MemberWorkspaceId, UploadId, TusResumable, UploadOffset, UploadChecksum),
    request_body(content = inline(Binary), content_type = "application/offset+octet-stream"),
    responses(
        (status = 204, description = "Upload offset advanced."),
        (status = 429, description = "Concurrent large-upload cap reached (`reason` is `uploads_busy`; retry after `Retry-After`).", body = Problem, content_type = "application/problem+json"),
        (status = 460, description = "Uploaded slice did not match `Upload-Checksum`.", body = Problem, content_type = "application/problem+json"),
        (status = 507, description = "Organization storage quota is full (`reason` is `storage_full`).", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_tus_patch(
    Delegated(InContainer(ws), ..): Delegated<Write, InContainer>,
    Path((_, upload_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult {
    if let Some(resp) = check_tus_version(&headers) {
        discard(body.into_data_stream(), 0).await;
        return Ok(resp);
    }
    if !is_offset_octet_stream(&headers) {
        discard(body.into_data_stream(), 0).await;
        return Ok((
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            [(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE))],
        )
            .into_response());
    }
    let mut stream = body.into_data_stream();
    let result = async {
        let offset = parse_upload_offset(&headers)?;
        let checksum = parse_optional_checksum(&headers)?;
        let declared_len = optional_content_length(&headers);
        let upload = upload_of(&ws, &upload_id).await?;
        if upload.purpose == UploadPurpose::File
            && upload.closed_at.is_none()
            && let Err(refusal) = require_container_permission(
                &ws.app,
                &ws.caller.user_id,
                &upload.container_id,
                ContainerPermission::ManageCards,
                DENIAL,
            )
            .await
        {
            if refusal.is_client_error()
                && let Err(term_err) = ws
                    .app
                    .terminate_tus_upload(&upload.id, &ws.caller.user_id)
                    .await
            {
                tracing::warn!(
                    %term_err,
                    upload_id = upload.id,
                    "failed to terminate TUS upload after permission refusal"
                );
            }
            return Err(refusal);
        }
        ws.app
            .patch_tus_upload(
                &upload.id,
                &ws.caller.user_id,
                offset,
                declared_len,
                checksum,
                &mut stream,
            )
            .await
    }
    .await;

    match result {
        Ok(outcome) => {
            let resp_headers = tus_base_headers(
                outcome.offset,
                outcome.expires_at,
                outcome.completed_file.as_ref(),
            )?;
            Ok((StatusCode::NO_CONTENT, resp_headers).into_response())
        }
        Err(error) => {
            discard(stream, 0).await;
            Err(error)
        }
    }
}

/// Terminate a TUS v1.0.0 upload session
///
/// Immediately releases reserved storage quota, aborts any S3 multipart upload, and
/// removes residual temporary files.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/uploads/{uploadId}",
    operation_id = "tusTerminate",
    tag = tag::FILES,
    params(MemberWorkspaceId, UploadId, TusResumable),
    responses((status = 204, description = "TUS upload terminated.")),
)]
async fn handle_tus_terminate(
    Delegated(InContainer(ws), ..): Delegated<Write, InContainer>,
    Path((_, upload_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> ApiResult {
    if let Some(resp) = check_tus_version(&headers) {
        return Ok(resp);
    }
    let upload = upload_of(&ws, &upload_id).await?;
    ws.app
        .terminate_tus_upload(&upload.id, &ws.caller.user_id)
        .await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE))],
    )
        .into_response())
}

async fn upload_of(ws: &InWorkspace, upload_id: &str) -> Result<Upload, AppError> {
    let upload = ws
        .app
        .workspace_upload(upload_id, &ws.caller.user_id)
        .await?;
    if upload.purpose == UploadPurpose::Import && ws.caller.delegation().is_some() {
        return Err(api_token::refused_as_session());
    }
    Ok(upload)
}

async fn validate_create_request(
    ws: &InWorkspace,
    workspace_id: &str,
    size: u64,
    meta: HashMap<String, String>,
) -> Result<TusCreateRequest, AppError> {
    let raw_name = meta.get("filename").map(String::as_str).ok_or_else(|| {
        AppError::bad_request("Upload-Metadata must include a filename")
            .with_header("Upload-Metadata")
    })?;
    let filename = CleanFilename::parse(raw_name).map_err(|unfit| {
        AppError::bad_request(format_args!("the upload filename {unfit}"))
            .with_header("Upload-Metadata")
    })?;
    let content_type = meta.get("contentType").cloned().unwrap_or_default();
    if content_type.len() > 255 {
        return Err(
            AppError::bad_request("contentType metadata must be at most 255 bytes")
                .with_header("Upload-Metadata"),
        );
    }
    let purpose = match meta.get("purpose").map_or("file", String::as_str) {
        "file" => UploadPurpose::File,
        "import" => UploadPurpose::Import,
        other => {
            return Err(AppError::bad_request(format_args!(
                "unsupported upload purpose {other:?}; expected 'file' or 'import'"
            ))
            .with_header("Upload-Metadata"));
        }
    };
    let (container_id, ws_id) = match purpose {
        UploadPurpose::File => {
            let cid = meta
                .get("containerId")
                .filter(|s| !s.is_empty())
                .cloned()
                .ok_or_else(|| {
                    AppError::bad_request(
                        "Upload-Metadata must include containerId for file uploads",
                    )
                    .with_header("Upload-Metadata")
                })?;
            require_container_permission(
                &ws.app,
                &ws.caller.user_id,
                &cid,
                ContainerPermission::ManageCards,
                DENIAL,
            )
            .await?;
            (cid, String::new())
        }
        UploadPurpose::Import => {
            if ws.caller.delegation().is_some() {
                return Err(api_token::refused_as_session());
            }
            if ws.role == fvoci_model::WorkspaceRole::Guest {
                return Err(AppError::not_found("workspace"));
            }
            (String::new(), workspace_id.to_owned())
        }
        UploadPurpose::Dav => {
            return Err(AppError::bad_request(
                "WebDAV uploads must be created on a /dav/ collection",
            ));
        }
    };
    Ok(TusCreateRequest {
        purpose,
        container_id,
        workspace_id: ws_id,
        filename,
        size,
        content_type,
    })
}
