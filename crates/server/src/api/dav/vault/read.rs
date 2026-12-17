//! `GET` and `HEAD` handlers for `/dav/vault/**`.
//!
//! Serves exact UTF-8 Markdown bytes (byte-identical to `PROPFIND`) and streams stored
//! attachments with `Content-Security-Policy: sandbox; frame-ancestors 'none'`,
//! `X-Content-Type-Options: nosniff`, `Range` (`206`/`416`), and `If-Range`.

use axum::body::Body;
use axum::http::header::{
    ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG,
    IF_MODIFIED_SINCE, IF_NONE_MATCH, IF_RANGE, IF_UNMODIFIED_SINCE, LAST_MODIFIED, RANGE,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::CleanFilename;
use fvoci_webdav::EntityTag;

use super::{
    ScratchAccess, VaultContext, check_scratch_container_access, evaluate_vault_if,
    if_match_matches,
};
use crate::api::dav::propfind::millis_to_http_time;
use crate::api::dav::read_write::ReadKind;
use crate::api::disposition::{Disposition, content_disposition};
use crate::api::etag::if_none_match_matches;
use crate::app::dav_vault::tree::VaultAttachmentEntry;
use crate::app::dav_vault::{ATTACHMENTS_FOLDER, CollabFlush, ScratchKind, classify_scratch};
use crate::error::AppError;

/// Handles `GET` and `HEAD` across notes, attachments, collections, and scratch entries.
pub(super) async fn handle_get_or_head(
    ctx: &VaultContext,
    kind: ReadKind,
    req_headers: &HeaderMap,
) -> Response {
    let path = ctx.vault_path();
    if classify_scratch(&ctx.segments).is_some() {
        return serve_scratch(ctx, kind, req_headers, &path).await;
    }
    if ctx.segments.is_empty() {
        if let Err(resp) = evaluate_vault_if(ctx, req_headers, &path, None).await {
            return resp.into_response();
        }
        return empty_collection_response();
    }
    let entry = match ctx.vault.find_container(&ctx.segments[0]).await {
        Ok(Some(e)) => e,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(err) => return err.into_response(),
    };
    let rest = &ctx.segments[1..];
    if rest.is_empty() {
        if let Err(resp) = evaluate_vault_if(ctx, req_headers, &path, None).await {
            return resp.into_response();
        }
        return empty_collection_response();
    }
    let is_attachment = rest[0] == ATTACHMENTS_FOLDER;
    let flush = if is_attachment {
        CollabFlush::Skip
    } else {
        CollabFlush::Flush
    };
    let tree = match ctx.vault.load_container_tree(entry, flush).await {
        Ok(t) => t,
        Err(err) => return err.into_response(),
    };
    if is_attachment {
        if rest.len() == 1 {
            if let Err(resp) = evaluate_vault_if(ctx, req_headers, &path, None).await {
                return resp.into_response();
            }
            return empty_collection_response();
        }
        if rest.len() > 2 {
            return StatusCode::NOT_FOUND.into_response();
        }
        let Some(att) = tree.find_attachment(&rest[1]) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        return serve_attachment(ctx, kind, req_headers, &path, att).await;
    }
    if tree.find_folder(rest).is_some() {
        if let Err(resp) = evaluate_vault_if(ctx, req_headers, &path, None).await {
            return resp.into_response();
        }
        return empty_collection_response();
    }
    let Some(note) = tree.find_note(
        rest,
        ctx.vault.runtime(),
        &ctx.vault.org_id,
        &ctx.vault.workspace_id,
    ) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let render_ctx = match ctx.vault.prepare_render_context(&tree, &[note]).await {
        Ok(r) => r,
        Err(err) => return err.into_response(),
    };
    let rendered = ctx.vault.render_note(&tree, note, &render_ctx);
    serve_in_memory(
        ctx,
        kind,
        req_headers,
        &path,
        InMemoryResource {
            bytes: rendered.bytes,
            kind: InMemoryKind::MarkdownNote,
            etag: &rendered.etag,
            updated_at: rendered.updated_at,
        },
    )
    .await
}

async fn serve_scratch(
    ctx: &VaultContext,
    kind: ReadKind,
    req_headers: &HeaderMap,
    path: &str,
) -> Response {
    if let Err(resp) = check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Read).await
    {
        return resp.into_response();
    }
    let Some(entry) = ctx.vault.runtime().get_scratch(ctx.scratch_key(path)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match entry.kind {
        ScratchKind::Collection => {
            if let Err(resp) = evaluate_vault_if(ctx, req_headers, path, None).await {
                return resp.into_response();
            }
            empty_collection_response()
        }
        ScratchKind::Resource { bytes, etag } => {
            serve_in_memory(
                ctx,
                kind,
                req_headers,
                path,
                InMemoryResource {
                    bytes,
                    kind: InMemoryKind::Scratch,
                    etag: &etag,
                    updated_at: entry.updated_at,
                },
            )
            .await
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InMemoryKind {
    MarkdownNote,
    Scratch,
}

struct InMemoryResource<'a> {
    bytes: Vec<u8>,
    kind: InMemoryKind,
    etag: &'a str,
    updated_at: i64,
}

async fn serve_in_memory(
    ctx: &VaultContext,
    kind: ReadKind,
    req_headers: &HeaderMap,
    path: &str,
    res: InMemoryResource<'_>,
) -> Response {
    if let Err(resp) = evaluate_vault_if(ctx, req_headers, path, Some(res.etag)).await {
        return resp.into_response();
    }
    let (quoted_etag, modtime) = match read_preconditions(req_headers, res.etag, res.updated_at) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut headers = HeaderMap::new();
    match res.kind {
        InMemoryKind::MarkdownNote => {
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("text/markdown; charset=utf-8"),
            );
        }
        InMemoryKind::Scratch => {
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            let clean = match ctx
                .segments
                .last()
                .and_then(|s| CleanFilename::parse(s).ok())
            {
                Some(name) => name,
                None => match CleanFilename::parse("scratch.bin") {
                    Ok(name) => name,
                    Err(err) => {
                        return AppError::internal(format_args!(
                            "scratch fallback filename rejected: {err}"
                        ))
                        .into_response();
                    }
                },
            };
            match content_disposition(Disposition::Attachment, &clean) {
                Ok((name, val)) => {
                    headers.insert(name, val);
                }
                Err(err) => return err.into_response(),
            }
        }
    }
    headers.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; frame-ancestors 'none'"),
    );
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(v) = HeaderValue::from_str(&quoted_etag) {
        headers.insert(ETAG, v);
    }
    if let Ok(v) = HeaderValue::from_str(&modtime) {
        headers.insert(LAST_MODIFIED, v);
    }
    let size = u64::try_from(res.bytes.len()).unwrap_or(u64::MAX);
    if kind == ReadKind::Head {
        headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
        return (StatusCode::OK, headers, Body::empty()).into_response();
    }
    let range_hdr = req_headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .filter(|_| if_range_matches(req_headers, &quoted_etag, res.updated_at));
    match range_hdr.map(|r| parse_single_range(r, size)) {
        None | Some(ByteRange::Full) => {
            headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
            (StatusCode::OK, headers, Body::from(res.bytes)).into_response()
        }
        Some(ByteRange::Slice { start, end }) => {
            let s = usize::try_from(start).unwrap_or(0);
            let e = usize::try_from(end).unwrap_or(0);
            let slice = res.bytes[s..=e].to_vec();
            let slice_len = u64::try_from(slice.len()).unwrap_or(u64::MAX);
            headers.insert(CONTENT_LENGTH, HeaderValue::from(slice_len));
            if let Ok(cr) = HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")) {
                headers.insert(CONTENT_RANGE, cr);
            }
            (StatusCode::PARTIAL_CONTENT, headers, Body::from(slice)).into_response()
        }
        Some(ByteRange::NotSatisfiable) => range_unsatisfiable(size),
        Some(ByteRange::Invalid) => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
    }
}

async fn serve_attachment(
    ctx: &VaultContext,
    kind: ReadKind,
    req_headers: &HeaderMap,
    path: &str,
    att: &VaultAttachmentEntry,
) -> Response {
    if let Err(resp) = evaluate_vault_if(ctx, req_headers, path, Some(&att.etag)).await {
        return resp.into_response();
    }
    let updated_at = att.record.updated_at.unwrap_or(att.record.created_at);
    let (quoted_etag, modtime) = match read_preconditions(req_headers, &att.etag, updated_at) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(att.content_type));
    headers.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; frame-ancestors 'none'"),
    );
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(clean) = CleanFilename::parse(&att.display_name)
        && let Ok((name, val)) = content_disposition(Disposition::Attachment, &clean)
    {
        headers.insert(name, val);
    }
    if let Ok(v) = HeaderValue::from_str(&quoted_etag) {
        headers.insert(ETAG, v);
    }
    if let Ok(v) = HeaderValue::from_str(&modtime) {
        headers.insert(LAST_MODIFIED, v);
    }
    let size = u64::try_from(att.record.size.max(0)).unwrap_or(0);
    if kind == ReadKind::Head {
        headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
        return (StatusCode::OK, headers, Body::empty()).into_response();
    }
    let range_hdr = req_headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .filter(|_| if_range_matches(req_headers, &quoted_etag, updated_at));
    match range_hdr.map(|r| parse_single_range(r, size)) {
        None | Some(ByteRange::Full) => {
            headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
            if size == 0 {
                return (StatusCode::OK, headers, Body::empty()).into_response();
            }
            match ctx.vault.open_attachment_stream(&att.record, None).await {
                Ok(stream) => (StatusCode::OK, headers, Body::from_stream(stream)).into_response(),
                Err(err) => err.into_response(),
            }
        }
        Some(ByteRange::Slice { start, end }) => {
            let stream = match ctx
                .vault
                .open_attachment_stream(&att.record, Some(start..end + 1))
                .await
            {
                Ok(s) => s,
                Err(err) => return err.into_response(),
            };
            headers.insert(CONTENT_LENGTH, HeaderValue::from(end - start + 1));
            if let Ok(cr) = HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")) {
                headers.insert(CONTENT_RANGE, cr);
            }
            (
                StatusCode::PARTIAL_CONTENT,
                headers,
                Body::from_stream(stream),
            )
                .into_response()
        }
        Some(ByteRange::NotSatisfiable) => range_unsatisfiable(size),
        Some(ByteRange::Invalid) => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
    }
}

fn read_preconditions(
    req_headers: &HeaderMap,
    unquoted_etag: &str,
    updated_at: i64,
) -> Result<(String, String), Response> {
    let quoted_etag = EntityTag::strong(unquoted_etag)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?
        .to_string();
    let modtime = millis_to_http_time(updated_at).to_string();
    if !if_match_matches(req_headers, &quoted_etag) {
        return Err(StatusCode::PRECONDITION_FAILED.into_response());
    }
    if let Some(since) = req_headers
        .get(IF_UNMODIFIED_SINCE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| httpdate::parse_http_date(s).ok())
        && millis_to_secs(updated_at) > system_time_secs(since)
    {
        return Err(StatusCode::PRECONDITION_FAILED.into_response());
    }
    let not_modified = if_none_match_matches(req_headers, &quoted_etag)
        || (!req_headers.contains_key(IF_NONE_MATCH)
            && req_headers
                .get(IF_MODIFIED_SINCE)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| httpdate::parse_http_date(s).ok())
                .is_some_and(|since| millis_to_secs(updated_at) <= system_time_secs(since)));
    if not_modified {
        let mut h = HeaderMap::new();
        if let Ok(v) = HeaderValue::from_str(&quoted_etag) {
            h.insert(ETAG, v);
        }
        if let Ok(v) = HeaderValue::from_str(&modtime) {
            h.insert(LAST_MODIFIED, v);
        }
        return Err((StatusCode::NOT_MODIFIED, h, Body::empty()).into_response());
    }
    Ok((quoted_etag, modtime))
}

fn empty_collection_response() -> Response {
    (
        StatusCode::OK,
        [(CONTENT_LENGTH, HeaderValue::from_static("0"))],
        Body::empty(),
    )
        .into_response()
}

fn range_unsatisfiable(size: u64) -> Response {
    let mut h = HeaderMap::new();
    if let Ok(cr) = HeaderValue::from_str(&format!("bytes */{size}")) {
        h.insert(CONTENT_RANGE, cr);
    }
    (StatusCode::RANGE_NOT_SATISFIABLE, h, Body::empty()).into_response()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ByteRange {
    Full,
    Slice { start: u64, end: u64 },
    NotSatisfiable,
    Invalid,
}

fn parse_single_range(header: &str, size: u64) -> ByteRange {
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
    if specs.len() > 1 {
        return ByteRange::Full;
    }
    if size == 0 {
        return ByteRange::NotSatisfiable;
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

fn if_range_matches(headers: &HeaderMap, quoted_etag: &str, updated_at: i64) -> bool {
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
        return trimmed == quoted_etag;
    }
    httpdate::parse_http_date(trimmed)
        .is_ok_and(|dt| millis_to_secs(updated_at) == system_time_secs(dt))
}

fn millis_to_secs(ms: i64) -> u64 {
    u64::try_from(ms.max(0)).unwrap_or(0) / 1_000
}

fn system_time_secs(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
