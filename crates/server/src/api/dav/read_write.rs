//! WebDAV `GET`, `HEAD`, and streaming `PUT` handlers.

use std::time::Duration;

use axum::body::Body;
use axum::http::header::{
    ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_MATCH, IF_MODIFIED_SINCE,
    IF_NONE_MATCH, IF_RANGE, IF_UNMODIFIED_SINCE, LAST_MODIFIED, LOCATION, RANGE,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt as _;
use fvoci_model::CleanFilename;
use fvoci_model::dav::{DavNode, DavNodeKind};
use fvoci_webdav::EntityTag;

use super::if_guard::{LockTarget, Taken, check_if_and_locks, evaluate_if_only};
use super::propfind::millis_to_http_time;
use super::{DavContext, DavReject, ancestor_href_map, dav_error_response, href_for_node, reject};
use crate::api::disposition::{Disposition, content_disposition};
use crate::api::etag::if_none_match_matches;
use crate::app::dav::{DavEmptyResource, DavPutResult};
use crate::app::{BlobCapture, DavPutTarget, StreamingBlobSink};
use crate::error::AppError;
use crate::metrics::UploadAbortReason;

/// Whether a read request serves the body (`Get`) or headers only (`Head`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadKind {
    Get,
    Head,
}

/// Handles `GET` and `HEAD` with strong `ETag`, `Last-Modified`, `Range` (206/416),
/// `If-Range`, `CSP: sandbox`, `X-Content-Type-Options: nosniff`, `Content-Disposition`,
/// and a 0-byte empty-blob fast path that never reads S3.
pub(super) async fn handle_get_or_head(
    ctx: &DavContext,
    kind: ReadKind,
    req_headers: &HeaderMap,
) -> Response {
    let resolved = match ctx.resolve_target().await {
        Ok(r) => r,
        Err(resp) => return resp.into_response(),
    };
    if let Err(resp) = evaluate_if_only(ctx, req_headers, &resolved).await {
        return resp.into_response();
    }
    let Some(node) = resolved.node else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let etag = match EntityTag::strong(&node.etag) {
        Ok(tag) => tag.to_string(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let modtime_str = millis_to_http_time(node.updated_at).to_string();

    if !check_if_match(req_headers, &etag) {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    if let Some(since) = req_headers
        .get(IF_UNMODIFIED_SINCE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| httpdate::parse_http_date(s).ok())
        && millis_to_secs(node.updated_at) > system_time_secs(since)
    {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    if if_none_match_matches(req_headers, &etag) || is_not_modified(req_headers, node.updated_at) {
        let mut h = HeaderMap::new();
        if let Ok(v) = HeaderValue::from_str(&etag) {
            h.insert(ETAG, v);
        }
        if let Ok(v) = HeaderValue::from_str(&modtime_str) {
            h.insert(LAST_MODIFIED, v);
        }
        return (StatusCode::NOT_MODIFIED, h, Body::empty()).into_response();
    }

    let mut headers = match download_headers(&node, &etag, &modtime_str) {
        Ok(h) => h,
        Err(err) => return err.into_response(),
    };
    if node.kind == DavNodeKind::Collection {
        headers.insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
        return (StatusCode::OK, headers, Body::empty()).into_response();
    }

    let size = u64::try_from(node.size.max(0)).unwrap_or(0);
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if kind == ReadKind::Head {
        headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
        return (StatusCode::OK, headers, Body::empty()).into_response();
    }

    let range_hdr = req_headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .filter(|_| if_range_matches(req_headers, &etag, node.updated_at));
    serve_resource_bytes(ctx, &node, size, range_hdr, headers).await
}

async fn serve_resource_bytes(
    ctx: &DavContext,
    node: &DavNode,
    size: u64,
    range_hdr: Option<&str>,
    mut headers: HeaderMap,
) -> Response {
    match range_hdr.map(|r| parse_single_range(r, size)) {
        None | Some(ByteRange::Full) => {
            headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
            if size == 0 {
                return (StatusCode::OK, headers, Body::empty()).into_response();
            }
            let Some(blob_id) = node.blob_id.as_deref() else {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            };
            match ctx.org_app().open_dav_blob(blob_id, None).await {
                Ok(opened) => {
                    (StatusCode::OK, headers, Body::from_stream(opened.stream)).into_response()
                }
                Err(err) => err.into_response(),
            }
        }
        Some(ByteRange::Slice { start, end }) => {
            let Some(blob_id) = node.blob_id.as_deref() else {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            };
            let opened = match ctx
                .org_app()
                .open_dav_blob(blob_id, Some(start..end + 1))
                .await
            {
                Ok(o) => o,
                Err(err) => return err.into_response(),
            };
            let len = end - start + 1;
            headers.insert(CONTENT_LENGTH, HeaderValue::from(len));
            if let Ok(cr) = HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")) {
                headers.insert(CONTENT_RANGE, cr);
            }
            (
                StatusCode::PARTIAL_CONTENT,
                headers,
                Body::from_stream(opened.stream),
            )
                .into_response()
        }
        Some(ByteRange::NotSatisfiable) => {
            let mut h = HeaderMap::new();
            if let Ok(cr) = HeaderValue::from_str(&format!("bytes */{size}")) {
                h.insert(CONTENT_RANGE, cr);
            }
            (StatusCode::RANGE_NOT_SATISFIABLE, h, Body::empty()).into_response()
        }
        Some(ByteRange::Invalid) => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
    }
}

/// Handles `PUT`: rejects `Content-Range` with 400 before touching storage, fast-paths
/// 0-byte uploads without writing to S3, and pipes all non-empty bodies directly into
/// `StreamingBlobSink`.
pub(super) async fn handle_put(ctx: &DavContext, req_headers: &HeaderMap, body: Body) -> Response {
    if !ctx.root_access.can_write {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req_headers.contains_key(CONTENT_RANGE) {
        return dav_error_response(
            StatusCode::BAD_REQUEST,
            "Content-Range is not supported on PUT",
        );
    }
    let Some(name) = ctx.segments.last() else {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    };
    let resolved = match ctx.resolve_target().await {
        Ok(r) => r,
        Err(resp) => return resp.into_response(),
    };
    if let Some(refused) = put_refusal(req_headers, resolved.node.as_ref()) {
        return refused.into_response();
    }
    let Some(parent) = &resolved.parent else {
        return StatusCode::CONFLICT.into_response();
    };
    let fallback_href = match href_for_node(ctx, &ctx.segments, DavNodeKind::Resource) {
        Ok(h) => h,
        Err(resp) => return resp.into_response(),
    };
    let lock_target = LockTarget {
        taken: Taken::Place,
        ancestor_ids: &resolved.ancestor_ids,
        node: resolved.node.as_ref(),
        check_subtree: false,
        check_parent_membership: resolved.node.is_none(),
        href_map: ancestor_href_map(
            ctx,
            &resolved.ancestor_ids,
            resolved.node.as_ref().map(|n| (n, &fallback_href)),
        ),
        fallback_href,
        name,
    };
    let checks = match check_if_and_locks(ctx, req_headers, &resolved, &[lock_target]).await {
        Ok(checks) => checks,
        Err(resp) => return resp.into_response(),
    };
    let targets = checks.targets();
    let guard = checks.guard(&targets);

    let content_type = put_content_type(req_headers);
    let declared_len = req_headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());

    let outcome = if declared_len == Some(0) {
        match ctx
            .org_app()
            .put_dav_empty_resource(DavEmptyResource {
                parent_id: &parent.id,
                name,
                content_type: &content_type,
                actor_id: &ctx.verified.user_id,
                mtime: None,
                guard,
            })
            .await
        {
            Ok(out) => out,
            Err(err) => return ctx.write_failed(err),
        }
    } else {
        let target = DavPutTarget {
            parent_id: &parent.id,
            name,
            content_type: &content_type,
            actor_id: &ctx.verified.user_id,
            mtime: None,
            guard,
        };
        // The file replaced gives its bytes back as the new ones are counted.
        let replaced = resolved
            .node
            .as_ref()
            .map_or(0, |node| node.size.unsigned_abs());
        match stream_put_into_sink(ctx, target, (declared_len, replaced), body).await {
            Ok(out) => out,
            Err(resp) => return resp.into_response(),
        }
    };
    put_response(ctx, &outcome)
}

/// What refuses a `PUT` before its locks are read: a collection is not written over, and
/// `If-Match` and `If-None-Match` are held to the file there, or to there being none.
fn put_refusal(req_headers: &HeaderMap, existing: Option<&DavNode>) -> Option<StatusCode> {
    let Some(existing) = existing else {
        return req_headers
            .contains_key(IF_MATCH)
            .then_some(StatusCode::PRECONDITION_FAILED);
    };
    if existing.kind == DavNodeKind::Collection {
        return Some(StatusCode::METHOD_NOT_ALLOWED);
    }
    let tag = EntityTag::strong(&existing.etag).ok()?.to_string();
    (!check_if_match(req_headers, &tag) || if_none_match_matches(req_headers, &tag))
        .then_some(StatusCode::PRECONDITION_FAILED)
}

fn put_response(ctx: &DavContext, outcome: &DavPutResult) -> Response {
    let mut headers = HeaderMap::new();
    if let Ok(etag) = EntityTag::strong(&outcome.node.etag)
        && let Ok(val) = HeaderValue::from_str(&etag.to_string())
    {
        headers.insert(ETAG, val);
    }
    if outcome.created {
        if let Ok(href) = href_for_node(ctx, &ctx.segments, DavNodeKind::Resource)
            && let Ok(val) = HeaderValue::from_str(href.as_str())
        {
            headers.insert(LOCATION, val);
        }
        (StatusCode::CREATED, headers, Body::empty()).into_response()
    } else {
        (StatusCode::NO_CONTENT, headers, Body::empty()).into_response()
    }
}

/// The media type a `PUT` stores: its `Content-Type`, if it is one to keep.
fn put_content_type(headers: &HeaderMap) -> String {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 255 && !s.chars().any(char::is_control))
        .unwrap_or("application/octet-stream")
        .to_owned()
}

async fn stream_put_into_sink(
    ctx: &DavContext,
    target: DavPutTarget<'_>,
    (declared_len, replaced): (Option<u64>, u64),
    body: Body,
) -> Result<DavPutResult, DavReject> {
    let app = ctx.org_app().clone();
    let sink =
        StreamingBlobSink::begin_replacing(app, declared_len, BlobCapture::Disabled, replaced)
            .await
            .map_err(|err| reject(err.into_response()))?;
    let sink = write_body_into_sink(sink, body, crate::app::PART_IDLE_TIMEOUT).await?;
    sink.finish_dav(target)
        .await
        .map_err(|err| reject(ctx.write_failed(err)))
}

pub(super) async fn write_body_into_sink(
    mut sink: StreamingBlobSink,
    body: Body,
    idle_timeout: Duration,
) -> Result<StreamingBlobSink, DavReject> {
    let mut stream = body.into_data_stream();
    loop {
        match tokio::time::timeout(idle_timeout, stream.next()).await {
            Ok(Some(Ok(chunk))) => {
                if let Err(err) = sink.write(&chunk).await {
                    return Err(reject(err.into_response()));
                }
            }
            Ok(Some(Err(_))) => {
                sink.abort_with_reason(UploadAbortReason::ClientDisconnect)
                    .await;
                return Err(reject(StatusCode::BAD_REQUEST.into_response()));
            }
            Ok(None) => return Ok(sink),
            Err(_) => {
                sink.abort_with_reason(UploadAbortReason::ClientDisconnect)
                    .await;
                return Err(reject(StatusCode::REQUEST_TIMEOUT.into_response()));
            }
        }
    }
}

fn download_headers(node: &DavNode, etag: &str, modtime_str: &str) -> Result<HeaderMap, AppError> {
    let mut headers = HeaderMap::new();
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static("sandbox; frame-ancestors 'none'"),
    );
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    if let Ok(v) = HeaderValue::from_str(etag) {
        headers.insert(ETAG, v);
    }
    if let Ok(v) = HeaderValue::from_str(modtime_str) {
        headers.insert(LAST_MODIFIED, v);
    }
    if node.kind == DavNodeKind::Resource {
        let ct = HeaderValue::from_str(&node.content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
        headers.insert(CONTENT_TYPE, ct);
        if let Ok(clean) = CleanFilename::parse(&node.name) {
            let (name, val) = content_disposition(Disposition::Attachment, &clean)?;
            headers.insert(name, val);
        }
    }
    Ok(headers)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ByteRange {
    Full,
    Slice { start: u64, end: u64 },
    NotSatisfiable,
    Invalid,
}

fn parse_single_range(header: &str, size: u64) -> ByteRange {
    // A range unit other than `bytes` is not understood, and so ignored (RFC 9110 §14.2).
    let Some((unit, spec_list)) = header.trim().split_once('=') else {
        return ByteRange::Full;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return ByteRange::Full;
    }
    let specs: Vec<&str> = spec_list
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if specs.is_empty() {
        return ByteRange::Invalid;
    }
    if specs.len() > 1 || size == 0 {
        return ByteRange::Full;
    }
    let Some((start_s, end_s)) = specs[0].split_once('-') else {
        return ByteRange::Invalid;
    };
    if start_s.is_empty() {
        let Ok(suffix) = end_s.parse::<u64>() else {
            return ByteRange::Invalid;
        };
        if suffix == 0 {
            return ByteRange::NotSatisfiable;
        }
        return ByteRange::Slice {
            start: size.saturating_sub(suffix),
            end: size - 1,
        };
    }
    let Ok(start) = start_s.parse::<u64>() else {
        return ByteRange::Invalid;
    };
    if start >= size {
        return ByteRange::NotSatisfiable;
    }
    let end = if end_s.is_empty() {
        size - 1
    } else {
        match end_s.parse::<u64>() {
            Ok(e) => e.min(size - 1),
            Err(_) => return ByteRange::Invalid,
        }
    };
    if end < start {
        ByteRange::Invalid
    } else {
        ByteRange::Slice { start, end }
    }
}

fn check_if_match(headers: &HeaderMap, current_etag: &str) -> bool {
    let mut vals = headers.get_all(IF_MATCH).iter();
    let Some(first) = vals.next() else {
        return true;
    };
    std::iter::once(first)
        .chain(vals)
        .filter_map(|v| v.to_str().ok())
        .any(|list| {
            let trimmed = list.trim();
            trimmed == "*" || trimmed.split(',').map(str::trim).any(|t| t == current_etag)
        })
}

fn if_range_matches(headers: &HeaderMap, current_etag: &str, updated_at: i64) -> bool {
    let mut vals = headers.get_all(IF_RANGE).iter();
    let Some(first) = vals.next() else {
        return true;
    };
    if vals.next().is_some() {
        return false;
    }
    let Ok(raw) = first.to_str() else {
        return false;
    };
    let trimmed = raw.trim();
    if trimmed.starts_with('"') {
        return trimmed == current_etag;
    }
    httpdate::parse_http_date(trimmed)
        .is_ok_and(|dt| millis_to_secs(updated_at) == system_time_secs(dt))
}

fn is_not_modified(headers: &HeaderMap, updated_at: i64) -> bool {
    if headers.contains_key(IF_NONE_MATCH) {
        return false;
    }
    headers
        .get(IF_MODIFIED_SINCE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| httpdate::parse_http_date(s).ok())
        .is_some_and(|since| millis_to_secs(updated_at) <= system_time_secs(since))
}

fn millis_to_secs(ms: i64) -> u64 {
    u64::try_from(ms.max(0)).unwrap_or(0) / 1_000
}

fn system_time_secs(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
