//! Page and container appearance endpoints (`GET` / `PUT` / `DELETE` appearance & cover upload/serve).

use axum::body::{Body, Bytes};
use axum::extract::multipart::{Field, MultipartError, MultipartRejection};
use axum::extract::{DefaultBodyLimit, Multipart, Path};
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, ETAG};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::IntoResponse;
use fvoci_model::appearance::{
    AppearanceTargetKind, COVER_MAX_BYTES, CoverMime, PageAppearance, PutAppearanceRequest,
};
use fvoci_model::{BlobKey, Problem};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::bodies::{Binary, FileForm};
use super::contract::params::{
    AppearanceTargetId, AppearanceTargetKindParam, MemberWorkspaceId, SnapshotIfNoneMatch,
};
use super::contract::tag;
use super::etag::if_none_match_matches;
use super::files::NOT_MULTIPART;
use super::workspace::InContainer;
use super::{ApiResult, decode_object, json_response, limits, no_content};
use crate::app::{App, BlobCapture, CoverPlace, FILE, StreamingBlobSink};
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;
use crate::storage::StorageError;

const UPLOAD_FIELD: &str = "file";
const FORM_ALLOWANCE: u64 = 64 * 1024;
const MAGIC_SNIFF_BYTES: usize = 16;
const EDIT_DENIED: &str = "access denied to edit appearance";
const VIEW_DENIED: &str = "access denied to view appearance";

/// The routes of what dresses a page: its icon and cover, and the bookmark cards' unfurl.
pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .merge(super::bookmarks::routes())
        .routes(routes!(
            handle_get_appearance,
            handle_put_appearance,
            handle_delete_appearance,
        ))
        .routes(routes!(handle_get_appearance_cover))
}

/// The cover's upload. The multipart parser buffers a part's headers until they end and
/// reads past parts that are not the file, so the whole body is cut off at the image's
/// limit and the form's allowance, whether or not the request declares its length.
pub(super) fn upload_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_upload_appearance_cover))
        .layer(DefaultBodyLimit::max(
            usize::try_from(COVER_MAX_BYTES.saturating_add(FORM_ALLOWANCE)).unwrap_or(usize::MAX),
        ))
}

/// A failure to read the form, as the client is told it: a body past its limit is `413`.
fn multipart_failure(error: &MultipartError) -> AppError {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        AppError::payload_too_large(COVER_MAX_BYTES).with_reason(Reason::FileTooLarge)
    } else {
        AppError::bad_request(error.body_text())
    }
}

fn parse_target_kind(raw: &str) -> Result<AppearanceTargetKind, AppError> {
    raw.parse().map_err(|_| {
        AppError::bad_request("targetKind must be 'container' or 'block'")
            .with_parameter("targetKind")
    })
}

/// Read appearance (`icon`, gradient preset, or cover metadata) of a container or block.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/appearances/{targetKind}/{targetId}",
    operation_id = "getAppearance",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId, AppearanceTargetKindParam, AppearanceTargetId),
    responses(
        (status = 200, description = "Current appearance state (defaults when unset).", body = PageAppearance),
        (status = 404, description = "Target does not exist or caller cannot view it.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_get_appearance(
    InContainer(ws): InContainer,
    Path((_, target_kind_raw, target_id)): Path<(String, String, String)>,
) -> ApiResult {
    let target_kind = parse_target_kind(&target_kind_raw)?;
    ws.app
        .require_appearance_permission(
            &ws.workspace_id,
            &ws.caller.user_id,
            target_kind,
            &target_id,
            ContainerPermission::View,
            VIEW_DENIED,
        )
        .await?;
    let appearance = ws
        .app
        .get_appearance(&ws.workspace_id, target_kind, &target_id)
        .await?;
    Ok(json_response(&appearance))
}

/// Update appearance (`icon`, `coverKind`, `coverPreset`, `coverPosition`) of a container or block.
#[utoipa::path(
    put,
    path = "/w/{workspaceId}/appearances/{targetKind}/{targetId}",
    operation_id = "putAppearance",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId, AppearanceTargetKindParam, AppearanceTargetId),
    request_body = PutAppearanceRequest,
    responses(
        (status = 200, description = "Updated appearance state.", body = PageAppearance),
        (status = 400, description = "Invalid appearance fields.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Caller lacks edit permission on the owning container.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "Target does not exist or caller cannot view it.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_put_appearance(
    InContainer(ws): InContainer,
    Path((_, target_kind_raw, target_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let target_kind = parse_target_kind(&target_kind_raw)?;
    ws.app
        .require_appearance_permission(
            &ws.workspace_id,
            &ws.caller.user_id,
            target_kind,
            &target_id,
            ContainerPermission::ManageCards,
            EDIT_DENIED,
        )
        .await?;
    let req: PutAppearanceRequest = decode_object(&body)?;
    let appearance = ws
        .app
        .put_appearance(&ws.workspace_id, target_kind, &target_id, &req)
        .await?;
    Ok(json_response(&appearance))
}

/// Clear all custom appearance settings (and release any cover image blob) on a container or block.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/appearances/{targetKind}/{targetId}",
    operation_id = "deleteAppearance",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId, AppearanceTargetKindParam, AppearanceTargetId),
    responses(
        (status = 204, description = "Appearance cleared."),
        (status = 403, description = "Caller lacks edit permission on the owning container.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "Target does not exist or caller cannot view it.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_delete_appearance(
    InContainer(ws): InContainer,
    Path((_, target_kind_raw, target_id)): Path<(String, String, String)>,
) -> ApiResult {
    let target_kind = parse_target_kind(&target_kind_raw)?;
    ws.app
        .require_appearance_permission(
            &ws.workspace_id,
            &ws.caller.user_id,
            target_kind,
            &target_id,
            ContainerPermission::ManageCards,
            EDIT_DENIED,
        )
        .await?;
    ws.app
        .delete_appearance(&ws.workspace_id, target_kind, &target_id)
        .await?;
    Ok(no_content())
}

/// Upload a raster cover image (`<= 5 MiB`, PNG/JPEG/WebP/GIF/AVIF) via `StreamingBlobSink`.
#[utoipa::path(
    put,
    path = "/w/{workspaceId}/appearances/{targetKind}/{targetId}/cover",
    operation_id = "uploadAppearanceCover",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId, AppearanceTargetKindParam, AppearanceTargetId),
    request_body(content = inline(FileForm), content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "Cover uploaded and attached.", body = PageAppearance),
        (status = 400, description = "Missing file part or unsupported/non-raster image format (`unsupported_image_format`).", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Caller lacks edit permission on the owning container.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "Target does not exist or caller cannot view it.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "Cover image exceeds 5 MiB (`file_too_large`).", body = Problem, content_type = "application/problem+json"),
        (status = 507, description = "Organization storage quota is full.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_upload_appearance_cover(
    InContainer(ws): InContainer,
    Path((_, target_kind_raw, target_id)): Path<(String, String, String)>,
    headers: HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> ApiResult {
    let target_kind = parse_target_kind(&target_kind_raw)?;
    ws.app
        .require_appearance_permission(
            &ws.workspace_id,
            &ws.caller.user_id,
            target_kind,
            &target_id,
            ContainerPermission::ManageCards,
            EDIT_DENIED,
        )
        .await?;
    let mut multipart = multipart.map_err(|_| AppError::bad_request(NOT_MULTIPART))?;
    let declared = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|len| len > COVER_MAX_BYTES.saturating_add(FORM_ALLOWANCE)) {
        if !limits::waits_to_send(&headers) {
            limits::discard(&mut multipart, 0).await;
        }
        return Err(AppError::payload_too_large(COVER_MAX_BYTES).with_reason(Reason::FileTooLarge));
    }
    let result = stream_cover_multipart(
        &ws.app,
        &ws.workspace_id,
        target_kind,
        &target_id,
        &mut multipart,
    )
    .await;
    if result.is_err() {
        limits::discard(&mut multipart, 0).await;
    }
    result.map(|appearance| json_response(&appearance))
}

async fn stream_cover_multipart(
    app: &App,
    workspace_id: &str,
    target_kind: AppearanceTargetKind,
    target_id: &str,
    multipart: &mut Multipart,
) -> Result<PageAppearance, AppError> {
    loop {
        let field = tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, multipart.next_field())
            .await
            .map_err(|_| AppError::bad_request("cover upload timed out waiting for data"))?
            .map_err(|err| multipart_failure(&err))?;
        let Some(field) = field else {
            return Err(AppError::bad_request("missing `file` part").with_parameter(UPLOAD_FIELD));
        };
        if field.name() != Some(UPLOAD_FIELD) {
            continue;
        }
        return ingest_cover_field(app, workspace_id, target_kind, target_id, field).await;
    }
}

async fn ingest_cover_field(
    app: &App,
    workspace_id: &str,
    target_kind: AppearanceTargetKind,
    target_id: &str,
    mut field: Field<'_>,
) -> Result<PageAppearance, AppError> {
    let mut sink = StreamingBlobSink::begin(app.clone(), None, BlobCapture::Disabled).await?;
    let mut prefix = Vec::with_capacity(MAGIC_SNIFF_BYTES);
    let mut sniffed: Option<CoverMime> = None;
    let mut total: u64 = 0;
    while let Some(chunk) = tokio::time::timeout(crate::app::PART_IDLE_TIMEOUT, field.chunk())
        .await
        .map_err(|_| AppError::bad_request("cover upload timed out waiting for data"))?
        .map_err(|err| multipart_failure(&err))?
    {
        if chunk.is_empty() {
            continue;
        }
        total = total.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if total > COVER_MAX_BYTES {
            sink.abort().await;
            return Err(
                AppError::payload_too_large(COVER_MAX_BYTES).with_reason(Reason::FileTooLarge)
            );
        }
        if sniffed.is_none() {
            let need = MAGIC_SNIFF_BYTES.saturating_sub(prefix.len());
            prefix.extend_from_slice(&chunk[..chunk.len().min(need)]);
            if prefix.len() >= 12 {
                let Some(mime) = CoverMime::sniff(&prefix) else {
                    sink.abort().await;
                    return Err(AppError::bad_request(
                        "cover image must be PNG, JPEG, WebP, GIF, or AVIF",
                    )
                    .with_reason(Reason::UnsupportedImageFormat));
                };
                sniffed = Some(mime);
            }
        }
        sink.write(&chunk).await?;
    }
    let Some(mime) = sniffed.or_else(|| CoverMime::sniff(&prefix)) else {
        sink.abort().await;
        return Err(
            AppError::bad_request("cover image must be PNG, JPEG, WebP, GIF, or AVIF")
                .with_reason(Reason::UnsupportedImageFormat),
        );
    };
    let place = CoverPlace {
        workspace_id,
        target_kind,
        target_id,
        mime,
    };
    app.finish_appearance_cover(sink, place).await
}

/// Stream the uploaded cover image of a container or block (`nosniff`, sandboxed CSP, strong `ETag`).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/appearances/{targetKind}/{targetId}/cover",
    operation_id = "getAppearanceCover",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId, AppearanceTargetKindParam, AppearanceTargetId, SnapshotIfNoneMatch),
    responses(
        (status = 200, description = "Cover image stream.", body = inline(Binary), content_type = "application/octet-stream"),
        (status = 304, description = "Cover image matches `If-None-Match`."),
        (status = 404, description = "Target or blob cover does not exist, or caller cannot view it.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_get_appearance_cover(
    InContainer(ws): InContainer,
    Path((_, target_kind_raw, target_id)): Path<(String, String, String)>,
    method: Method,
    req_headers: HeaderMap,
) -> ApiResult {
    let target_kind = parse_target_kind(&target_kind_raw)?;
    ws.app
        .require_appearance_permission(
            &ws.workspace_id,
            &ws.caller.user_id,
            target_kind,
            &target_id,
            ContainerPermission::View,
            VIEW_DENIED,
        )
        .await?;
    let cover = ws
        .app
        .get_appearance_cover_blob(&ws.workspace_id, target_kind, &target_id)
        .await?;
    let etag = format!("\"cover-{}\"", cover.blob_id);
    let mut headers = HeaderMap::new();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static("default-src 'none'; sandbox; frame-ancestors 'none'"),
    );
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(cover.mime.as_str()));
    if let Ok(etag_val) = HeaderValue::from_str(&etag) {
        headers.insert(ETAG, etag_val);
    }
    if if_none_match_matches(&req_headers, &etag) {
        return Ok((StatusCode::NOT_MODIFIED, headers, Body::empty()).into_response());
    }
    let size = u64::try_from(cover.size).unwrap_or(0);
    headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
    if method == Method::HEAD || size == 0 {
        return Ok((StatusCode::OK, headers, Body::empty()).into_response());
    }
    let path = BlobKey::for_id(&cover.blob_id);
    let opened = ws
        .app
        .files()
        .open(&path, None)
        .await
        .map_err(|err| match err {
            StorageError::NotFound(_) | StorageError::InvalidPath(_) => AppError::not_found(FILE),
            other => other.into(),
        })?;
    Ok((StatusCode::OK, headers, Body::from_stream(opened.stream)).into_response())
}
