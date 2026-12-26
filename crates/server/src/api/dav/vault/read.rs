//! `GET` and `HEAD` handlers for `/dav/vault/**`.
//!
//! Serves exact UTF-8 Markdown bytes (byte-identical to `PROPFIND`) and streams stored
//! attachments with `Cache-Control: private, no-store`, `Vary: Authorization`,
//! `Content-Security-Policy: sandbox; frame-ancestors 'none'`,
//! `X-Content-Type-Options: nosniff`, `Range` (`206`/`416`), and `If-Range`.

use std::sync::Arc;

use axum::body::Body;
use axum::http::header::{
    ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG,
    LAST_MODIFIED, RANGE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_model::CleanFilename;

use super::read_headers::{
    ByteRange, DateValidator, add_private_no_store_headers, check_collection_read_preconditions,
    empty_collection_response, if_range_matches, parse_single_range, range_unsatisfiable,
    read_preconditions,
};
use super::{
    LockPath, ScratchAccess, VaultContext, check_scratch_container_access, classify_vault_scratch,
    evaluate_vault_if,
};
use crate::api::dav::read_write::ReadKind;
use crate::api::disposition::{Disposition, content_disposition};
use crate::app::dav_vault::tree::VaultAttachmentEntry;
use crate::app::dav_vault::{ATTACHMENTS_FOLDER, CollabFlush, ScratchKind};
use crate::auth::now_millis;
use crate::error::AppError;

/// Handles `GET` and `HEAD` across notes, attachments, collections, and scratch entries.
pub(super) async fn handle_get_or_head(
    ctx: &VaultContext,
    kind: ReadKind,
    req_headers: &HeaderMap,
) -> Response {
    let path = ctx.vault_path();
    let is_scratch = match classify_vault_scratch(ctx, &ctx.segments).await {
        Ok(class) => class.is_some(),
        Err(resp) => return resp.into_response(),
    };
    if is_scratch {
        return serve_scratch(ctx, kind, req_headers, &path).await;
    }
    if ctx.segments.is_empty() {
        return serve_collection(ctx, req_headers, &LockPath::Root).await;
    }
    let entry = match ctx.vault.find_container(&ctx.segments[0]).await {
        Ok(Some(e)) => e,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(err) => return err.into_response(),
    };
    let rest = &ctx.segments[1..];
    let lock_path = LockPath::resolve(&ctx.segments, Some(&entry));
    if rest.is_empty() {
        return serve_collection(ctx, req_headers, &lock_path).await;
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
            return serve_collection(ctx, req_headers, &lock_path).await;
        }
        if rest.len() > 2 {
            return StatusCode::NOT_FOUND.into_response();
        }
        let Some(att) = tree.find_attachment(&rest[1]) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        return serve_attachment(ctx, kind, req_headers, &lock_path, att).await;
    }
    if tree.find_folder(rest).is_some() {
        return serve_collection(ctx, req_headers, &lock_path).await;
    }
    let Some(note) = tree.find_note(
        rest,
        ctx.vault.runtime(),
        &ctx.vault.org_id,
        &ctx.vault.workspace_id,
        &ctx.vault.user_id,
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
        &lock_path,
        InMemoryResource {
            bytes: InMemoryBytes::Owned(rendered.bytes),
            kind: InMemoryKind::MarkdownNote,
            etag: &rendered.etag,
            updated_at: rendered.updated_at,
        },
    )
    .await
}

async fn serve_collection(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    lock_path: &LockPath,
) -> Response {
    if let Err(resp) = evaluate_vault_if(ctx, req_headers, lock_path, None, CollabFlush::Skip).await
    {
        return resp.into_response();
    }
    if let Err(resp) = check_collection_read_preconditions(req_headers) {
        return resp;
    }
    empty_collection_response()
}

async fn serve_scratch(
    ctx: &VaultContext,
    kind: ReadKind,
    req_headers: &HeaderMap,
    path: &str,
) -> Response {
    let container =
        match check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Read).await {
            Ok(c) => c,
            Err(resp) => return resp.into_response(),
        };
    let lock_path = LockPath::resolve(&ctx.segments, container.as_ref());
    let Some(entry) = ctx.vault.runtime().get_scratch(ctx.scratch_key(path)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match entry.kind {
        ScratchKind::Collection => serve_collection(ctx, req_headers, &lock_path).await,
        ScratchKind::Resource { bytes, etag } => {
            serve_in_memory(
                ctx,
                kind,
                req_headers,
                &lock_path,
                InMemoryResource {
                    bytes: InMemoryBytes::Shared(bytes),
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

enum InMemoryBytes {
    Owned(Vec<u8>),
    Shared(Arc<[u8]>),
}

impl InMemoryBytes {
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Owned(v) => v.as_slice(),
            Self::Shared(arc) => arc.as_ref(),
        }
    }

    fn into_body(self) -> Body {
        match self {
            Self::Owned(v) => Body::from(v),
            Self::Shared(arc) => Body::from(bytes::Bytes::from_owner(arc)),
        }
    }
}

struct InMemoryResource<'a> {
    bytes: InMemoryBytes,
    kind: InMemoryKind,
    etag: &'a str,
    updated_at: i64,
}

async fn serve_in_memory(
    ctx: &VaultContext,
    kind: ReadKind,
    req_headers: &HeaderMap,
    lock_path: &LockPath,
    res: InMemoryResource<'_>,
) -> Response {
    if let Err(resp) = evaluate_vault_if(
        ctx,
        req_headers,
        lock_path,
        Some(res.etag),
        CollabFlush::Skip,
    )
    .await
    {
        return resp.into_response();
    }
    // Rendered Markdown notes depend on mentioned user names and linked note titles, not
    // only `block.updated_at`, so rely on byte-exact strong `ETag` for `304` rather than
    // `If-Modified-Since`.
    let date_validator = if res.kind == InMemoryKind::Scratch {
        DateValidator::Allowed
    } else {
        DateValidator::StrongEtagOnly
    };
    let (quoted_etag, modtime) =
        match read_preconditions(req_headers, res.etag, res.updated_at, date_validator) {
            Ok(v) => v,
            Err(resp) => return resp,
        };
    let mut headers = match build_in_memory_headers(ctx, res.kind, &quoted_etag, &modtime) {
        Ok(h) => h,
        Err(resp) => return resp,
    };
    let size = u64::try_from(res.bytes.as_slice().len()).unwrap_or(u64::MAX);
    if kind == ReadKind::Head {
        headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
        return (StatusCode::OK, headers, Body::empty()).into_response();
    }
    let now_ms = now_millis();
    let range_hdr = req_headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .filter(|_| {
            if_range_matches(
                req_headers,
                &quoted_etag,
                res.updated_at,
                now_ms,
                date_validator,
            )
        });
    match range_hdr.map(|r| parse_single_range(r, size)) {
        None | Some(ByteRange::Full) => {
            headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
            (StatusCode::OK, headers, res.bytes.into_body()).into_response()
        }
        Some(ByteRange::Slice { start, end }) => {
            let s = usize::try_from(start).unwrap_or(0);
            let e = usize::try_from(end).unwrap_or(0);
            let slice = res.bytes.as_slice()[s..=e].to_vec();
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

fn build_in_memory_headers(
    ctx: &VaultContext,
    kind: InMemoryKind,
    quoted_etag: &str,
    modtime: &str,
) -> Result<HeaderMap, Response> {
    let mut headers = HeaderMap::new();
    match kind {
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
                None => CleanFilename::parse("scratch.bin").map_err(|err| {
                    AppError::internal(format_args!("scratch fallback filename rejected: {err}"))
                        .into_response()
                })?,
            };
            let (name, val) = content_disposition(Disposition::Attachment, &clean)
                .map_err(IntoResponse::into_response)?;
            headers.insert(name, val);
        }
    }
    add_common_read_headers(&mut headers, quoted_etag, modtime);
    Ok(headers)
}

async fn serve_attachment(
    ctx: &VaultContext,
    kind: ReadKind,
    req_headers: &HeaderMap,
    lock_path: &LockPath,
    att: &VaultAttachmentEntry,
) -> Response {
    if let Err(resp) = evaluate_vault_if(
        ctx,
        req_headers,
        lock_path,
        Some(&att.etag),
        CollabFlush::Skip,
    )
    .await
    {
        return resp.into_response();
    }
    let updated_at = att.record.updated_at.unwrap_or(att.record.created_at);
    let (quoted_etag, modtime) =
        match read_preconditions(req_headers, &att.etag, updated_at, DateValidator::Allowed) {
            Ok(v) => v,
            Err(resp) => return resp,
        };
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(att.content_type));
    if let Ok(clean) = CleanFilename::parse(&att.display_name)
        && let Ok((name, val)) = content_disposition(Disposition::Attachment, &clean)
    {
        headers.insert(name, val);
    }
    add_common_read_headers(&mut headers, &quoted_etag, &modtime);
    let size = u64::try_from(att.record.size.max(0)).unwrap_or(0);
    if kind == ReadKind::Head {
        headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
        return (StatusCode::OK, headers, Body::empty()).into_response();
    }
    let now_ms = now_millis();
    let range_hdr = req_headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .filter(|_| {
            if_range_matches(
                req_headers,
                &quoted_etag,
                updated_at,
                now_ms,
                DateValidator::Allowed,
            )
        });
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

fn add_common_read_headers(headers: &mut HeaderMap, quoted_etag: &str, modtime: &str) {
    add_private_no_store_headers(headers);
    headers.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; frame-ancestors 'none'"),
    );
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(v) = HeaderValue::from_str(quoted_etag) {
        headers.insert(ETAG, v);
    }
    if let Ok(v) = HeaderValue::from_str(modtime) {
        headers.insert(LAST_MODIFIED, v);
    }
}
