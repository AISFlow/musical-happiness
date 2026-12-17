//! `PUT` handlers for `/dav/vault/**`: scratch quarantine, O(1)-memory streaming
//! `attachments/` uploads (with in-place `add_file_version` promotion), and live `.md`
//! note writes.

use std::io::Cursor;
use std::pin::Pin;
use std::task::{Context, Poll};

use axum::body::Body;
use axum::http::header::{CONTENT_TYPE, ETAG, IF_MATCH, IF_NONE_MATCH};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt as _;
use fvoci_model::BODY_MAX_BYTES;
use fvoci_webdav::{EntityTag, Overwrite};
use tokio_util::io::StreamReader;

use super::mutate::TransferKind;
use super::{
    VaultContext, check_vault_write_locks, check_write_preconditions, evaluate_vault_if,
    scratch_err_response,
};
use crate::api::dav::{DavReject, dav_error_response, reject};
use crate::app::PART_IDLE_TIMEOUT;
use crate::app::dav_vault::tree::{ContainerTree, VaultContainerEntry, VaultNoteEntry};
use crate::app::dav_vault::{
    ATTACHMENTS_FOLDER, CollabFlush, ScratchClass, ScratchKind, WriteLockScope, classify_scratch,
    is_markdown_filename,
};
use crate::auth::now_millis;

/// Handles `PUT` across scratch quarantine, streaming `attachments/`, and live `.md` notes.
pub(super) async fn handle_put(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    body: Body,
) -> Response {
    if !ctx.vault.can_write {
        return StatusCode::FORBIDDEN.into_response();
    }
    let path = ctx.vault_path();
    if let Some(class) = classify_scratch(&ctx.segments) {
        return handle_put_scratch(ctx, req_headers, body, &path, class).await;
    }
    if ctx.segments.len() < 2 {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let entry = match ctx.vault.find_container(&ctx.segments[0]).await {
        Ok(Some(e)) => e,
        Ok(None) => return StatusCode::CONFLICT.into_response(),
        Err(err) => return err.into_response(),
    };
    let rest = &ctx.segments[1..];
    if rest[0] == ATTACHMENTS_FOLDER {
        return handle_put_attachment(ctx, req_headers, body, entry, &rest[1..], &path).await;
    }
    handle_put_markdown(ctx, req_headers, body, entry, rest, &path).await
}

async fn handle_put_scratch(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    body: Body,
    path: &str,
    class: ScratchClass,
) -> Response {
    let existing = ctx.vault.runtime().get_scratch(ctx.key(path));
    let current_etag = existing.as_ref().and_then(|e| match &e.kind {
        ScratchKind::Resource { etag, .. } => Some(etag.as_str()),
        ScratchKind::Collection => None,
    });
    let tokens = match evaluate_vault_if(ctx, req_headers, path, current_etag) {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    let scope = if existing.is_none() {
        WriteLockScope::TargetAndParent
    } else {
        WriteLockScope::TargetOnly
    };
    if let Err(resp) = check_vault_write_locks(ctx, path, scope, &tokens) {
        return resp.into_response();
    }
    if let Err(resp) = check_write_preconditions(req_headers, current_etag) {
        return resp.into_response();
    }
    let bytes = match read_bounded_bytes(body, class.max_bytes()).await {
        Ok(b) => b,
        Err(resp) => return resp.into_response(),
    };
    let ct = req_headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    match ctx
        .vault
        .runtime()
        .put_scratch(ctx.key(path), class, ct, bytes, now_millis())
    {
        Ok((created, etag)) => {
            let status = if created {
                StatusCode::CREATED
            } else {
                StatusCode::NO_CONTENT
            };
            put_response(status, &etag)
        }
        Err(err) => scratch_err_response(err),
    }
}

async fn handle_put_attachment(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    body: Body,
    entry: VaultContainerEntry,
    after_attachments: &[String],
    path: &str,
) -> Response {
    if after_attachments.is_empty() {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    if after_attachments.len() > 1 {
        return StatusCode::CONFLICT.into_response();
    }
    let filename = &after_attachments[0];
    let tree = match ctx
        .vault
        .load_container_tree(entry, CollabFlush::Skip)
        .await
    {
        Ok(t) => t,
        Err(err) => return err.into_response(),
    };
    let existing = tree.find_attachment(filename);
    let current_etag = existing.map(|a| a.etag.as_str());
    let tokens = match evaluate_vault_if(ctx, req_headers, path, current_etag) {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    let scope = if existing.is_none() {
        WriteLockScope::TargetAndParent
    } else {
        WriteLockScope::TargetOnly
    };
    if let Err(resp) = check_vault_write_locks(ctx, path, scope, &tokens) {
        return resp.into_response();
    }
    if let Err(resp) = check_write_preconditions(req_headers, current_etag) {
        return resp.into_response();
    }
    let timed_stream = TimedBodyStream::new(body);
    let mut reader = StreamReader::new(timed_stream);
    match ctx
        .vault
        .put_attachment(&tree, filename, existing, &mut reader)
        .await
    {
        Ok(outcome) => {
            let status = if outcome.created {
                StatusCode::CREATED
            } else {
                StatusCode::NO_CONTENT
            };
            put_response(status, &outcome.etag)
        }
        Err(err) => err.into_response(),
    }
}

async fn handle_put_markdown(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    body: Body,
    entry: VaultContainerEntry,
    rel_segments: &[String],
    path: &str,
) -> Response {
    let flush = if req_headers.contains_key(IF_MATCH)
        || req_headers.contains_key(IF_NONE_MATCH)
        || req_headers.contains_key("if")
    {
        CollabFlush::Flush
    } else {
        CollabFlush::Skip
    };
    let tree = match ctx.vault.load_container_tree(entry, flush).await {
        Ok(t) => t,
        Err(err) => return err.into_response(),
    };
    if tree.find_folder(rel_segments).is_some() {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let Some(file_name) = rel_segments.last() else {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    };
    if !is_markdown_filename(file_name) {
        return dav_error_response(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "only .md Markdown notes may be stored outside attachments/",
        );
    }
    let existing = tree.find_note(
        rel_segments,
        ctx.vault.runtime(),
        &ctx.vault.org_id,
        &ctx.vault.workspace_id,
    );
    let current_etag = if let Some(note) = existing
        && flush == CollabFlush::Flush
    {
        let render_ctx = tree.render_context();
        match ctx.vault.render_note(&tree, note, &render_ctx).await {
            Ok(r) => Some(r.etag),
            Err(err) => return err.into_response(),
        }
    } else {
        None
    };
    let tokens = match evaluate_vault_if(ctx, req_headers, path, current_etag.as_deref()) {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    let scope = if existing.is_none() {
        WriteLockScope::TargetAndParent
    } else {
        WriteLockScope::TargetOnly
    };
    if let Err(resp) = check_vault_write_locks(ctx, path, scope, &tokens) {
        return resp.into_response();
    }
    if let Err(resp) = check_write_preconditions(req_headers, current_etag.as_deref()) {
        return resp.into_response();
    }
    let raw_bytes = match read_bounded_bytes(body, BODY_MAX_BYTES).await {
        Ok(b) => b,
        Err(resp) => return resp.into_response(),
    };
    let Ok(raw_text) = String::from_utf8(raw_bytes) else {
        return dav_error_response(
            StatusCode::BAD_REQUEST,
            "Markdown note body must be valid UTF-8",
        );
    };
    match ctx
        .vault
        .put_markdown_note(&tree, rel_segments, existing, &raw_text)
        .await
    {
        Ok(outcome) => {
            let status = if outcome.created {
                StatusCode::CREATED
            } else {
                StatusCode::NO_CONTENT
            };
            put_response(status, &outcome.etag)
        }
        Err(err) => err.into_response(),
    }
}

fn put_response(status: StatusCode, unquoted_etag: &str) -> Response {
    let mut headers = HeaderMap::new();
    if let Ok(tag) = EntityTag::strong(unquoted_etag)
        && let Ok(v) = HeaderValue::from_str(&tag.to_string())
    {
        headers.insert(ETAG, v);
    }
    (status, headers, Body::empty()).into_response()
}

async fn read_bounded_bytes(body: Body, max_bytes: usize) -> Result<Vec<u8>, DavReject> {
    let mut out = Vec::new();
    let mut stream = body.into_data_stream();
    loop {
        let chunk = match tokio::time::timeout(PART_IDLE_TIMEOUT, stream.next()).await {
            Ok(Some(Ok(chunk))) => chunk,
            Ok(Some(Err(_))) => return Err(reject(StatusCode::BAD_REQUEST.into_response())),
            Ok(None) => return Ok(out),
            Err(_) => return Err(reject(StatusCode::REQUEST_TIMEOUT.into_response())),
        };
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(reject(dav_error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request payload exceeds allowed size limit",
            )));
        }
        out.extend_from_slice(&chunk);
    }
}

/// Adapts an axum [`Body`] data stream into an `io::Result<Bytes>` stream with per-chunk
/// idle timeouts so `StreamReader` feeds `App::save_file_by` in O(1) memory.
struct TimedBodyStream {
    inner: Pin<Box<dyn futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send>>,
}

impl TimedBodyStream {
    fn new(body: Body) -> Self {
        let stream = futures_util::stream::unfold(body.into_data_stream(), |mut s| async move {
            match tokio::time::timeout(PART_IDLE_TIMEOUT, s.next()).await {
                Ok(Some(Ok(chunk))) => Some((Ok(chunk), s)),
                Ok(Some(Err(err))) => Some((Err(std::io::Error::other(err.to_string())), s)),
                Ok(None) => None,
                Err(_) => Some((
                    Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "upload stream timed out",
                    )),
                    s,
                )),
            }
        });
        Self {
            inner: Box::pin(stream),
        }
    }
}

impl futures_util::Stream for TimedBodyStream {
    type Item = std::io::Result<bytes::Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

/// Promotes raw bytes from a quarantined atomic-save scratch file onto a live `.md` note
/// (preserving existing block `id`) or attachment inside `dst_segs`.
pub(super) async fn promote_scratch_bytes(
    ctx: &VaultContext,
    bytes: Vec<u8>,
    dst_segs: &[String],
    overwrite: Overwrite,
) -> Result<(bool, String), Response> {
    if dst_segs.len() < 2 {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    let dst_container = match ctx.vault.find_container(&dst_segs[0]).await {
        Ok(Some(e)) => e,
        Ok(None) => return Err(StatusCode::CONFLICT.into_response()),
        Err(err) => return Err(err.into_response()),
    };
    let dst_rest = &dst_segs[1..];
    let dst_tree = ctx
        .vault
        .load_container_tree(dst_container, CollabFlush::Skip)
        .await
        .map_err(IntoResponse::into_response)?;
    let outcome = if dst_rest[0] == ATTACHMENTS_FOLDER {
        if dst_rest.len() != 2 {
            return Err(StatusCode::CONFLICT.into_response());
        }
        let existing = dst_tree.find_attachment(&dst_rest[1]);
        if existing.is_some() && overwrite != Overwrite::Allowed {
            return Err(StatusCode::PRECONDITION_FAILED.into_response());
        }
        let mut cursor = Cursor::new(bytes);
        ctx.vault
            .put_attachment(&dst_tree, &dst_rest[1], existing, &mut cursor)
            .await
    } else {
        if !dst_rest.last().is_some_and(|f| is_markdown_filename(f)) {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response());
        }
        let existing = dst_tree.find_note(
            dst_rest,
            ctx.vault.runtime(),
            &ctx.vault.org_id,
            &ctx.vault.workspace_id,
        );
        if existing.is_some() && overwrite != Overwrite::Allowed {
            return Err(StatusCode::PRECONDITION_FAILED.into_response());
        }
        let Ok(text) = String::from_utf8(bytes) else {
            return Err(dav_error_response(
                StatusCode::BAD_REQUEST,
                "atomic-save temp file is not valid UTF-8",
            ));
        };
        ctx.vault
            .put_markdown_note(&dst_tree, dst_rest, existing, &text)
            .await
    };
    outcome
        .map(|res| (res.created, res.etag))
        .map_err(IntoResponse::into_response)
}

/// Copies or moves `src_note` into a different destination container at `dst_segs`.
pub(super) async fn transfer_cross_container_note(
    ctx: &VaultContext,
    src_tree: &ContainerTree,
    src_note: &VaultNoteEntry,
    dst_segs: &[String],
    overwrite: Overwrite,
    kind: TransferKind,
) -> Result<(bool, String), Response> {
    let dst_container = match ctx.vault.find_container(&dst_segs[0]).await {
        Ok(Some(e)) => e,
        Ok(None) => return Err(StatusCode::CONFLICT.into_response()),
        Err(err) => return Err(err.into_response()),
    };
    let dst_rest = &dst_segs[1..];
    let dst_tree = ctx
        .vault
        .load_container_tree(dst_container, CollabFlush::Skip)
        .await
        .map_err(IntoResponse::into_response)?;
    let existing_dst = dst_tree.find_note(
        dst_rest,
        ctx.vault.runtime(),
        &ctx.vault.org_id,
        &ctx.vault.workspace_id,
    );
    if existing_dst.is_some() && overwrite != Overwrite::Allowed {
        return Err(StatusCode::PRECONDITION_FAILED.into_response());
    }
    let render_ctx = src_tree.render_context();
    let rendered = ctx
        .vault
        .render_note(src_tree, src_note, &render_ctx)
        .await
        .map_err(IntoResponse::into_response)?;
    let Ok(text) = String::from_utf8(rendered.bytes) else {
        return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
    };
    let put = ctx
        .vault
        .put_markdown_note(&dst_tree, dst_rest, existing_dst, &text)
        .await
        .map_err(IntoResponse::into_response)?;
    if kind == TransferKind::Move {
        ctx.vault
            .delete_note(src_tree, src_note)
            .await
            .map_err(IntoResponse::into_response)?;
    }
    Ok((put.created, put.etag))
}
