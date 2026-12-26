//! `PUT` handlers for `/dav/vault/**`: scratch quarantine, O(1)-memory streaming
//! `attachments/` uploads (with in-place `add_file_version` promotion), and live `.md`
//! note writes.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

use axum::body::Body;
use axum::http::header::{ETAG, IF_MATCH, IF_NONE_MATCH};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt as _;
use fvoci_model::BODY_MAX_BYTES;
use fvoci_webdav::{EntityTag, Precondition};
use tokio_util::io::StreamReader;

use super::{
    LockPath, ScratchAccess, TargetState, VaultContext, check_scratch_container_access,
    check_vault_write_locks, check_write_preconditions, classify_vault_scratch, evaluate_vault_if,
    has_bracketed_if_etag, has_etag_precondition, header_has_wildcard, needs_target_etag,
    parse_etag_match_spec, scratch_err_response,
};
use crate::api::dav::{DavReject, dav_error_response, dav_precondition_response, reject};
use crate::app::PART_IDLE_TIMEOUT;
use crate::app::dav_vault::tree::{ContainerTree, VaultContainerEntry, VaultNoteEntry};
use crate::app::dav_vault::write::{
    AttachmentLockCheck, PutNoteOptions, VaultPutError, VaultPutOutcome,
};
use crate::app::dav_vault::{
    ATTACHMENTS_FOLDER, CollabFlush, ExpectedGeneration, PreconditionMode, ScratchClass,
    ScratchKind, ScratchPutGuard, WriteLockScope, is_markdown_filename,
};
use crate::auth::now_millis;
use crate::error::ErrorKind;
use crate::permissions::ContainerPermission;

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
    let scratch_class = match classify_vault_scratch(ctx, &ctx.segments).await {
        Ok(c) => c,
        Err(resp) => return resp.into_response(),
    };
    if let Some(class) = scratch_class {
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
    // Enforce container write RBAC BEFORE flushing collab rooms or buffering up to 8 MiB.
    let on = match ctx
        .vault
        .app
        .reach(&ctx.vault.user_id, &entry.container.id)
        .await
    {
        Ok(r) => r,
        Err(err) => return err.into_response(),
    };
    if let Err(err) = on.require(
        ContainerPermission::ManageCards,
        "access denied to write vault resource",
    ) {
        return err.into_response();
    }
    let rest = &ctx.segments[1..];
    let lock_path = LockPath::resolve(&ctx.segments, Some(&entry));
    if rest[0] == ATTACHMENTS_FOLDER {
        return handle_put_attachment(ctx, req_headers, body, entry, &rest[1..], &lock_path).await;
    }
    handle_put_markdown(ctx, req_headers, body, entry, rest).await
}

async fn handle_put_scratch(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    body: Body,
    path: &str,
    class: ScratchClass,
) -> Response {
    let container =
        match check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Write).await {
            Ok(c) => c,
            Err(resp) => return resp.into_response(),
        };
    let lock_path = LockPath::resolve(&ctx.segments, container.as_ref());
    let existing = ctx.vault.runtime().get_scratch(ctx.scratch_key(path));
    let (current_etag, target_state) = match existing.as_ref().map(|e| &e.kind) {
        None => (None, TargetState::Absent),
        Some(ScratchKind::Collection) => (None, TargetState::Collection),
        Some(ScratchKind::Resource { etag, .. }) => (
            Some(etag.as_str()),
            TargetState::Resource(Some(etag.as_str())),
        ),
    };
    let tokens = match evaluate_vault_if(
        ctx,
        req_headers,
        &lock_path,
        current_etag,
        CollabFlush::Flush,
    )
    .await
    {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    let scope = if existing.is_none() {
        WriteLockScope::TargetAndParent
    } else {
        WriteLockScope::TargetOnly
    };
    if let Err(resp) = check_vault_write_locks(ctx, &lock_path, scope, &tokens).await {
        return resp.into_response();
    }
    if let Err(resp) = check_write_preconditions(req_headers, target_state) {
        return resp.into_response();
    }
    let bytes = match read_bounded_bytes(body, class.max_bytes()).await {
        Ok(b) => b,
        Err(resp) => return resp.into_response(),
    };
    let expected_generation = if has_bracketed_if_etag(req_headers) {
        existing.as_ref().map_or(ExpectedGeneration::Absent, |e| {
            ExpectedGeneration::Generation(e.generation)
        })
    } else {
        ExpectedGeneration::Any
    };
    let lock_key = lock_path.key();
    let guard = ScratchPutGuard {
        if_match: parse_etag_match_spec(req_headers, &IF_MATCH),
        if_none_match: parse_etag_match_spec(req_headers, &IF_NONE_MATCH),
        expected_generation,
        lock_path: Some(&lock_key),
        submitted_tokens: &tokens,
    };
    match ctx
        .vault
        .runtime()
        .put_scratch(ctx.scratch_key(path), class, bytes, now_millis(), &guard)
    {
        Ok((created, etag)) => put_response(
            if created {
                StatusCode::CREATED
            } else {
                StatusCode::NO_CONTENT
            },
            &etag,
        ),
        Err(err) => scratch_err_response(ctx, err).await,
    }
}

async fn handle_put_attachment(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    body: Body,
    entry: VaultContainerEntry,
    after_attachments: &[String],
    lock_path: &LockPath,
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
    let target_state = existing.map_or(TargetState::Absent, |a| {
        TargetState::Resource(Some(a.etag.as_str()))
    });
    let tokens = match evaluate_vault_if(
        ctx,
        req_headers,
        lock_path,
        current_etag,
        CollabFlush::Flush,
    )
    .await
    {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    let scope = if existing.is_none() {
        WriteLockScope::TargetAndParent
    } else {
        WriteLockScope::TargetOnly
    };
    if let Err(resp) = check_vault_write_locks(ctx, lock_path, scope, &tokens).await {
        return resp.into_response();
    }
    if let Err(resp) = check_write_preconditions(req_headers, target_state) {
        return resp.into_response();
    }
    let (timed_stream, timed_out) = TimedBodyStream::new(body);
    let mut reader = StreamReader::new(timed_stream);
    let lock_key = lock_path.key();
    let lock_check = AttachmentLockCheck {
        path: &lock_key,
        scope,
        submitted_tokens: &tokens,
    };
    match ctx
        .vault
        .put_attachment(&tree, filename, existing, &mut reader, lock_check)
        .await
    {
        Ok(outcome) => put_outcome_response(&outcome),
        Err(VaultPutError::App(_)) if timed_out.load(Ordering::Acquire) => {
            StatusCode::REQUEST_TIMEOUT.into_response()
        }
        Err(VaultPutError::App(err))
            if has_etag_precondition(req_headers)
                && err.kind() == ErrorKind::Conflict
                && err.reason().is_none() =>
        {
            StatusCode::PRECONDITION_FAILED.into_response()
        }
        Err(err) => put_error_response(ctx, err).await,
    }
}

async fn handle_put_markdown(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    body: Body,
    entry: VaultContainerEntry,
    rel_segments: &[String],
) -> Response {
    let tree = match ctx
        .vault
        .load_container_tree(entry, CollabFlush::Flush)
        .await
    {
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
    let existing = if header_has_wildcard(req_headers, IF_NONE_MATCH) {
        tree.find_canonical_note(rel_segments)
    } else {
        ctx.vault.find_note(&tree, rel_segments)
    };
    let listed = existing.map_or(rel_segments, |note| &note.rel_path);
    let lock_path = &LockPath::inside(&tree.container.id, listed);
    let current_etag = match resolve_note_etag_if_needed(ctx, &tree, existing, req_headers).await {
        Ok(etag) => etag,
        Err(resp) => return resp,
    };
    let target_state = if existing.is_some() {
        TargetState::Resource(current_etag.as_deref())
    } else {
        TargetState::Absent
    };
    let tokens = match evaluate_vault_if(
        ctx,
        req_headers,
        lock_path,
        current_etag.as_deref(),
        CollabFlush::Flush,
    )
    .await
    {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    let scope = if existing.is_none() {
        WriteLockScope::TargetAndParent
    } else {
        WriteLockScope::TargetOnly
    };
    if let Err(resp) = check_vault_write_locks(ctx, lock_path, scope, &tokens).await {
        return resp.into_response();
    }
    if let Err(resp) = check_write_preconditions(req_headers, target_state) {
        return resp.into_response();
    }
    let raw_text = match read_utf8_markdown(body).await {
        Ok(t) => t,
        Err(resp) => return resp,
    };
    // Re-check active write locks after receiving the full body to close the lock race window.
    if let Err(resp) = check_vault_write_locks(ctx, lock_path, scope, &tokens).await {
        return resp.into_response();
    }
    let options = PutNoteOptions {
        precondition: if has_etag_precondition(req_headers) {
            PreconditionMode::Conditional
        } else {
            PreconditionMode::Unconditional
        },
        board_properties: None,
        title_override: None,
        submitted_tokens: &tokens,
    };
    match ctx
        .vault
        .put_markdown_note(&tree, rel_segments, existing, &raw_text, options)
        .await
    {
        Ok(outcome) => put_outcome_response(&outcome),
        Err(err) => put_error_response(ctx, err).await,
    }
}

async fn resolve_note_etag_if_needed(
    ctx: &VaultContext,
    tree: &ContainerTree,
    existing: Option<&VaultNoteEntry>,
    req_headers: &HeaderMap,
) -> Result<Option<String>, Response> {
    let Some(note) = existing else {
        return Ok(None);
    };
    if !needs_target_etag(req_headers) {
        return Ok(None);
    }
    let render_ctx = ctx
        .vault
        .prepare_render_context(tree, &[note])
        .await
        .map_err(IntoResponse::into_response)?;
    Ok(Some(ctx.vault.render_note(tree, note, &render_ctx).etag))
}

fn put_outcome_response(outcome: &VaultPutOutcome) -> Response {
    let status = if outcome.created {
        StatusCode::CREATED
    } else {
        StatusCode::NO_CONTENT
    };
    put_response(status, &outcome.etag)
}

async fn read_utf8_markdown(body: Body) -> Result<String, Response> {
    let raw_bytes = read_bounded_bytes(body, BODY_MAX_BYTES)
        .await
        .map_err(DavReject::into_response)?;
    String::from_utf8(raw_bytes).map_err(|_| {
        dav_error_response(
            StatusCode::BAD_REQUEST,
            "Markdown note body must be valid UTF-8",
        )
    })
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

/// Answers a refused `PUT`, or a write of the same kind by `COPY` or `MOVE`.
pub(super) async fn put_error_response(ctx: &VaultContext, err: VaultPutError) -> Response {
    match err {
        VaultPutError::Locked { path, kind } => match ctx.lock_error_href(&path, kind).await {
            Ok(href) => dav_precondition_response(
                StatusCode::LOCKED,
                &Precondition::LockTokenSubmitted(href),
            ),
            Err(resp) => resp.into_response(),
        },
        VaultPutError::App(err) => err.into_response(),
    }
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
    fn new(body: Body) -> (Self, Arc<AtomicBool>) {
        let timed_out = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&timed_out);
        let stream = futures_util::stream::unfold(body.into_data_stream(), move |mut s| {
            let flag = Arc::clone(&flag);
            async move {
                match tokio::time::timeout(PART_IDLE_TIMEOUT, s.next()).await {
                    Ok(Some(Ok(chunk))) => Some((Ok(chunk), s)),
                    Ok(Some(Err(err))) => Some((Err(std::io::Error::other(err.to_string())), s)),
                    Ok(None) => None,
                    Err(_) => {
                        flag.store(true, Ordering::Release);
                        Some((
                            Err(std::io::Error::new(
                                std::io::ErrorKind::TimedOut,
                                "upload stream timed out",
                            )),
                            s,
                        ))
                    }
                }
            }
        });
        (
            Self {
                inner: Box::pin(stream),
            },
            timed_out,
        )
    }
}

impl futures_util::Stream for TimedBodyStream {
    type Item = std::io::Result<bytes::Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}
