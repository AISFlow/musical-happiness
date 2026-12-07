//! Unified TUS v1.0.0 oCIS resumable uploads over WebDAV (`POST` on target collections
//! and `HEAD` / `PATCH` / `DELETE` on `/dav/_tus/{upload_id}`), sharing 24B's atomic quota
//! reservation, fenced `patch_lease`, `460` checksum verification, and strict `10 MiB`
//! non-trailing S3 multipart engine.

use std::collections::BTreeSet;

use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, ETAG, LOCATION};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::dav::DavNodeKind;
use fvoci_model::{CleanFilename, UploadPurpose, new_id};
use fvoci_webdav::{DavSegment, EntityTag, IfHeader, Precondition};

use super::if_guard::{LockTarget, check_if_and_locks, first_unsatisfied_lock_node};
use super::origin::ExternalOrigin;
use super::{
    DavContext, DavReject, ancestor_href_map, dav_error_response, dav_precondition_response,
    header_error_response, href_for_node, reject,
};
use crate::api::uploads::headers::{
    HDR_TUS_RESUMABLE, HDR_UPLOAD_EXPIRES, HDR_UPLOAD_LENGTH, HDR_UPLOAD_OFFSET, check_tus_version,
    header_value, http_date_header, is_offset_octet_stream, optional_content_length,
    parse_optional_checksum, parse_upload_length, parse_upload_metadata, parse_upload_offset,
};
use crate::app::dav::{DavEmptyResource, VerifiedDavToken};
use crate::app::{TUS_RESUMABLE, TusCreateRequest};
use crate::auth::now_millis;

/// Handles oCIS TUS v1.0.0 `POST` on a target WebDAV collection, returning `201 Created`
/// with an absolute `Location: <origin><base_path>/dav/_tus/<upload_id>`.
///
/// For 0-byte uploads (`Upload-Length: 0`), commits the empty `dav_nodes` resource
/// immediately so clients like `rclone` (which skip `PATCH` when `size == 0`) see the file
/// right away without touching S3.
pub(super) async fn handle_tus_create(
    ctx: &DavContext,
    req_headers: &HeaderMap,
    body: Body,
) -> Response {
    if !ctx.root_access.can_write {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req_headers.get(&HDR_TUS_RESUMABLE).is_none() {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    if let Some(resp) = check_tus_version(req_headers) {
        return resp;
    }
    let upload_len = match parse_upload_length(req_headers) {
        Ok(len) => len,
        Err(err) => return err.into_response(),
    };
    let meta = match parse_dav_tus_metadata(req_headers) {
        Ok(m) => m,
        Err(resp) => return resp.into_response(),
    };

    let parent_resolved = match ctx.resolve_target().await {
        Ok(r) => r,
        Err(resp) => return resp.into_response(),
    };
    let Some(parent) = parent_resolved.node else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if parent.kind != DavNodeKind::Collection {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }

    let mut child_segments = ctx.segments.clone();
    child_segments.push(meta.filename.as_str().to_owned());
    let child_resolved = match ctx
        .org_app()
        .resolve_dav_path(&ctx.root_access.root, &child_segments)
        .await
    {
        Ok(r) => r,
        Err(err) => return err.into_response(),
    };
    if child_resolved
        .node
        .as_ref()
        .is_some_and(|n| n.kind == DavNodeKind::Collection)
    {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let child_href = match href_for_node(ctx, &child_segments, DavNodeKind::Resource) {
        Ok(h) => h,
        Err(resp) => return resp.into_response(),
    };
    let lock_target = LockTarget {
        ancestor_ids: &child_resolved.ancestor_ids,
        node: child_resolved.node.as_ref(),
        check_subtree: false,
        check_parent_membership: child_resolved.node.is_none(),
        href_map: ancestor_href_map(
            ctx,
            &child_resolved.ancestor_ids,
            child_resolved.node.as_ref().map(|n| (n, &child_href)),
        ),
        fallback_href: child_href,
    };
    if let Err(resp) = check_if_and_locks(ctx, req_headers, &child_resolved, &[lock_target]).await {
        return resp.into_response();
    }

    let origin = ExternalOrigin::from_request(&ctx.root_app, req_headers, ctx.peer);
    if upload_len == 0 {
        return create_zero_byte_tus(ctx, &parent.id, &meta, &origin).await;
    }
    create_non_empty_tus(
        ctx,
        &parent.id,
        upload_len,
        meta,
        req_headers,
        body,
        &origin,
    )
    .await
}

/// Handles `HEAD`, `PATCH` (including `POST` with `X-HTTP-Method-Override: PATCH`), and
/// `DELETE` on `/dav/_tus/{upload_id}`.
pub(super) async fn handle_tus_endpoint(
    verified: &VerifiedDavToken,
    upload_id: &str,
    method: &str,
    req_headers: &HeaderMap,
    body: Body,
) -> Response {
    if let Some(resp) = check_tus_version(req_headers) {
        return resp;
    }
    match method {
        "HEAD" => handle_tus_head(verified, upload_id).await,
        "PATCH" => handle_tus_patch(verified, upload_id, req_headers, body).await,
        "DELETE" => handle_tus_delete(verified, upload_id).await,
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

struct DavTusMetadata {
    filename: CleanFilename,
    content_type: String,
    client_mtime: Option<i64>,
}

fn parse_dav_tus_metadata(headers: &HeaderMap) -> Result<DavTusMetadata, DavReject> {
    let meta = parse_upload_metadata(headers).map_err(|err| reject(err.into_response()))?;
    let raw_name = meta.get("filename").map_or_default(String::as_str);
    let seg = DavSegment::parse_name_write(raw_name).map_err(|err| {
        reject(dav_error_response(
            StatusCode::BAD_REQUEST,
            &err.to_string(),
        ))
    })?;
    let filename = CleanFilename::parse(seg.as_str()).map_err(|err| {
        reject(dav_error_response(
            StatusCode::BAD_REQUEST,
            &err.to_string(),
        ))
    })?;
    let content_type = meta
        .get("filetype")
        .or_else(|| meta.get("contenttype"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && s.len() <= 255 && !s.chars().any(char::is_control))
        .unwrap_or("application/octet-stream")
        .to_owned();
    let client_mtime = meta.get("mtime").and_then(|s| parse_mtime_millis(s));
    Ok(DavTusMetadata {
        filename,
        content_type,
        client_mtime,
    })
}

fn parse_mtime_millis(raw: &str) -> Option<i64> {
    let val = raw.trim().parse::<i64>().ok()?;
    if val <= 0 {
        return None;
    }
    // rclone sends Unix seconds (`strconv.FormatInt(t.Unix(), 10)`); tolerate ms too.
    if val < 100_000_000_000 {
        val.checked_mul(1_000)
    } else {
        Some(val)
    }
}

async fn create_zero_byte_tus(
    ctx: &DavContext,
    parent_id: &str,
    meta: &DavTusMetadata,
    origin: &ExternalOrigin,
) -> Response {
    let outcome = match ctx
        .org_app()
        .put_dav_empty_resource(DavEmptyResource {
            parent_id,
            name: meta.filename.as_str(),
            content_type: &meta.content_type,
            actor_id: &ctx.verified.user_id,
            mtime: meta.client_mtime,
        })
        .await
    {
        Ok(out) => out,
        Err(err) => return err.into_response(),
    };
    let location = origin.url_for(&format!("/dav/_tus/{}", new_id()));
    let mut headers = HeaderMap::new();
    headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
    headers.insert(HDR_UPLOAD_OFFSET, HeaderValue::from(0_i64));
    if let Ok(loc) = header_value(&location) {
        headers.insert(LOCATION, loc);
    }
    if let Ok(etag) = EntityTag::strong(&outcome.node.etag)
        && let Ok(val) = header_value(&etag.to_string())
    {
        headers.insert(ETAG, val);
    }
    (StatusCode::CREATED, headers, Body::empty()).into_response()
}

async fn create_non_empty_tus(
    ctx: &DavContext,
    parent_id: &str,
    upload_len: u64,
    meta: DavTusMetadata,
    req_headers: &HeaderMap,
    body: Body,
    origin: &ExternalOrigin,
) -> Response {
    let upload = match ctx
        .org_app()
        .create_dav_tus_upload(
            &ctx.verified.user_id,
            TusCreateRequest {
                purpose: UploadPurpose::Dav,
                container_id: parent_id.to_owned(),
                workspace_id: ctx.verified.workspace_id.clone().unwrap_or_default(),
                filename: meta.filename,
                size: upload_len,
                content_type: meta.content_type,
            },
            meta.client_mtime,
        )
        .await
    {
        Ok(u) => u,
        Err(err) => return err.into_response(),
    };

    let mut final_offset = 0_i64;
    let mut final_expires = upload.expires_at;
    let mut completed_etag: Option<String> = None;

    if is_offset_octet_stream(req_headers) && optional_content_length(req_headers) != Some(0) {
        let checksum = match parse_optional_checksum(req_headers) {
            Ok(c) => c,
            Err(err) => return err.into_response(),
        };
        let declared = optional_content_length(req_headers);
        let stream = body.into_data_stream();
        match ctx
            .org_app()
            .patch_tus_upload(
                &upload.id,
                &ctx.verified.user_id,
                0,
                declared,
                checksum,
                stream,
            )
            .await
        {
            Ok(outcome) => {
                final_offset = outcome.offset;
                final_expires = outcome.expires_at;
                completed_etag = outcome.completed_dav_etag;
            }
            Err(err) => return err.into_response(),
        }
    }

    let location = origin.url_for(&format!("/dav/_tus/{}", upload.id));
    let mut headers = HeaderMap::new();
    headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
    headers.insert(HDR_UPLOAD_OFFSET, HeaderValue::from(final_offset));
    if let Ok(exp) = http_date_header(final_expires) {
        headers.insert(HDR_UPLOAD_EXPIRES, exp);
    }
    if let Ok(loc) = header_value(&location) {
        headers.insert(LOCATION, loc);
    }
    if let Some(etag_raw) = completed_etag
        && let Ok(etag) = EntityTag::strong(&etag_raw)
        && let Ok(val) = header_value(&etag.to_string())
    {
        headers.insert(ETAG, val);
    }
    (StatusCode::CREATED, headers, Body::empty()).into_response()
}

async fn handle_tus_head(verified: &VerifiedDavToken, upload_id: &str) -> Response {
    let upload = match verified
        .app
        .get_tus_upload(upload_id, &verified.user_id)
        .await
    {
        Ok(u) if u.purpose == UploadPurpose::Dav => u,
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(err) => return err.into_response(),
    };
    let mut headers = HeaderMap::new();
    headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
    headers.insert(HDR_UPLOAD_OFFSET, HeaderValue::from(upload.offset));
    headers.insert(HDR_UPLOAD_LENGTH, HeaderValue::from(upload.size));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(exp) = http_date_header(upload.expires_at) {
        headers.insert(HDR_UPLOAD_EXPIRES, exp);
    }
    (StatusCode::OK, headers, Body::empty()).into_response()
}

async fn handle_tus_patch(
    verified: &VerifiedDavToken,
    upload_id: &str,
    req_headers: &HeaderMap,
    body: Body,
) -> Response {
    if !is_offset_octet_stream(req_headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let offset = match parse_upload_offset(req_headers) {
        Ok(o) => o,
        Err(err) => return err.into_response(),
    };
    let checksum = match parse_optional_checksum(req_headers) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let declared = optional_content_length(req_headers);

    let upload = match verified
        .app
        .get_tus_upload(upload_id, &verified.user_id)
        .await
    {
        Ok(u) if u.purpose == UploadPurpose::Dav => u,
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(err) => return err.into_response(),
    };
    if let Some(resp) = check_patch_target_locks(verified, &upload, req_headers).await {
        return resp;
    }

    let stream = body.into_data_stream();
    let outcome = match verified
        .app
        .patch_tus_upload(
            &upload.id,
            &verified.user_id,
            offset,
            declared,
            checksum,
            stream,
        )
        .await
    {
        Ok(out) => out,
        Err(err) => return err.into_response(),
    };
    let mut headers = HeaderMap::new();
    headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
    headers.insert(HDR_UPLOAD_OFFSET, HeaderValue::from(outcome.offset));
    if let Ok(exp) = http_date_header(outcome.expires_at) {
        headers.insert(HDR_UPLOAD_EXPIRES, exp);
    }
    if let Some(etag_raw) = outcome.completed_dav_etag
        && let Ok(etag) = EntityTag::strong(&etag_raw)
        && let Ok(val) = header_value(&etag.to_string())
    {
        headers.insert(ETAG, val);
    }
    (StatusCode::NO_CONTENT, headers, Body::empty()).into_response()
}

async fn check_patch_target_locks(
    verified: &VerifiedDavToken,
    upload: &fvoci_model::Upload,
    req_headers: &HeaderMap,
) -> Option<Response> {
    let submitted: BTreeSet<String> = match req_headers.get("if") {
        Some(raw) => match IfHeader::try_from(raw.as_bytes()) {
            Ok(hdr) => hdr.submitted().map(|t| t.id().to_owned()).collect(),
            Err(err) => return Some(header_error_response(&err)),
        },
        None => BTreeSet::new(),
    };
    let locks = match verified
        .app
        .list_locks_blocking_dav_target(&upload.container_id, &upload.name, now_millis())
        .await
    {
        Ok(l) => l,
        Err(err) => return Some(err.into_response()),
    };
    if first_unsatisfied_lock_node(&locks, &submitted).is_some() {
        let href = fvoci_webdav::Href::resource(["dav", "_tus", upload.id.as_str()])
            .unwrap_or_else(|_| fvoci_webdav::Href::collection(["dav"]).expect("dav href"));
        return Some(dav_precondition_response(
            StatusCode::LOCKED,
            &Precondition::LockTokenSubmitted(href),
        ));
    }
    None
}

async fn handle_tus_delete(verified: &VerifiedDavToken, upload_id: &str) -> Response {
    match verified
        .app
        .get_tus_upload(upload_id, &verified.user_id)
        .await
    {
        Ok(u) if u.purpose == UploadPurpose::Dav => {}
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(err) => return err.into_response(),
    }
    match verified
        .app
        .terminate_tus_upload(upload_id, &verified.user_id)
        .await
    {
        Ok(()) => {
            let mut headers = HeaderMap::new();
            headers.insert(HDR_TUS_RESUMABLE, HeaderValue::from_static(TUS_RESUMABLE));
            (StatusCode::NO_CONTENT, headers, Body::empty()).into_response()
        }
        Err(err) => err.into_response(),
    }
}
