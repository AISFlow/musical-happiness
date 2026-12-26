//! `MKCOL` and `DELETE` handlers for `/dav/vault/**`.
//!
//! All user-content deletions move items to **FVOCI** Trash; unreferenced attachments are
//! deleted only when zero `file_refs` and zero revision seals reference them.

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_webdav::{Depth, Method, ResourceKind};

use super::{
    LockPath, ScratchAccess, TargetState, VaultContext, check_scratch_container_access,
    check_subtree_locks, check_vault_write_locks, check_write_preconditions,
    classify_vault_scratch, evaluate_vault_if, has_etag_precondition, needs_target_etag,
    scratch_err_response,
};
use crate::api::dav::{DavReject, header_error_response, read_bounded_xml};
use crate::app::dav_vault::lock_path::PageHalf;
use crate::app::dav_vault::mkcol::MkcolError;
use crate::app::dav_vault::tree::{ContainerTree, VaultNoteEntry};
use crate::app::dav_vault::{
    ATTACHMENTS_FOLDER, CollabFlush, PreconditionMode, ScratchError, ScratchKind, WriteLockScope,
};
use crate::auth::now_millis;

/// Handles `MKCOL` (scratch folder, new root `Wiki` container, Wiki subfolder, or Course chapter).
pub(super) async fn handle_mkcol(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    body: Body,
) -> Response {
    if !ctx.vault.can_write {
        return StatusCode::FORBIDDEN.into_response();
    }
    let raw = match read_bounded_xml(body).await {
        Ok(b) => b,
        Err(resp) => return resp.into_response(),
    };
    if !raw.is_empty() {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    if ctx.segments.is_empty() {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = ctx.vault_path();
    let is_scratch = match classify_vault_scratch(ctx, &ctx.segments).await {
        Ok(c) => c.is_some(),
        Err(resp) => return resp.into_response(),
    };
    if is_scratch {
        let container =
            match check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Write).await {
                Ok(c) => c,
                Err(resp) => return resp.into_response(),
            };
        let lock_path = LockPath::resolve(&ctx.segments, container.as_ref());
        if let Err(resp) = check_mkcol_guards(ctx, req_headers, &lock_path).await {
            return resp.into_response();
        }
        return match ctx
            .vault
            .runtime()
            .mkcol_scratch(ctx.scratch_key(&path), now_millis())
        {
            Ok(()) => StatusCode::CREATED.into_response(),
            Err(err) => scratch_err_response(ctx, err).await,
        };
    }
    let existing_container = match ctx.vault.find_container(&ctx.segments[0]).await {
        Ok(e) => e,
        Err(err) => return err.into_response(),
    };
    let lock_path = LockPath::resolve(&ctx.segments, existing_container.as_ref());
    if let Err(resp) = check_mkcol_guards(ctx, req_headers, &lock_path).await {
        return resp.into_response();
    }
    if ctx.segments.len() == 1 {
        return match ctx.vault.mkcol_container(&ctx.segments[0]).await {
            Ok(_) => StatusCode::CREATED.into_response(),
            Err(err) if err.status() == 409 => StatusCode::METHOD_NOT_ALLOWED.into_response(),
            Err(err) => err.into_response(),
        };
    }
    let Some(entry) = existing_container else {
        return StatusCode::CONFLICT.into_response();
    };
    let tree = match ctx
        .vault
        .load_container_tree(entry, CollabFlush::Skip)
        .await
    {
        Ok(t) => t,
        Err(err) => return err.into_response(),
    };
    match ctx
        .vault
        .mkcol_in_container(&tree, &ctx.segments[1..])
        .await
    {
        Ok(()) => StatusCode::CREATED.into_response(),
        Err((MkcolError::AlreadyExists, _)) => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        Err((MkcolError::MissingParent, _)) => StatusCode::CONFLICT.into_response(),
        Err((MkcolError::Forbidden, _)) => StatusCode::FORBIDDEN.into_response(),
        Err((MkcolError::StorageFull, _)) => {
            scratch_err_response(ctx, ScratchError::StorageFull).await
        }
        Err((MkcolError::App, Some(err))) => err.into_response(),
        Err((MkcolError::App, None)) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn check_mkcol_guards(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    lock_path: &LockPath,
) -> Result<(), DavReject> {
    let tokens = evaluate_vault_if(ctx, req_headers, lock_path, None, CollabFlush::Flush).await?;
    check_vault_write_locks(ctx, lock_path, WriteLockScope::TargetAndParent, &tokens).await?;
    check_write_preconditions(req_headers, TargetState::Absent)
}

/// Handles `DELETE`: removes scratch items, unreferenced attachments (`409` if referenced),
/// or soft-deletes notes, folders, and containers into **FVOCI** Trash.
pub(super) async fn handle_delete(ctx: &VaultContext, req_headers: &HeaderMap) -> Response {
    if !ctx.vault.can_write || ctx.segments.is_empty() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let path = ctx.vault_path();
    let is_scratch = match classify_vault_scratch(ctx, &ctx.segments).await {
        Ok(c) => c.is_some(),
        Err(resp) => return resp.into_response(),
    };
    if is_scratch {
        return delete_scratch_item(ctx, req_headers, &path).await;
    }
    let entry = match ctx.vault.find_container(&ctx.segments[0]).await {
        Ok(Some(e)) => e,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(err) => return err.into_response(),
    };
    let lock_path = LockPath::resolve(&ctx.segments, Some(&entry));
    let depth_hdr = req_headers.get("depth").map(HeaderValue::as_bytes);
    if ctx.segments.len() == 1 {
        if let Err(err) = Depth::for_method(Method::Delete, ResourceKind::Collection, depth_hdr) {
            return header_error_response(&err);
        }
        if let Err(resp) =
            check_delete_guards(ctx, req_headers, &lock_path, TargetState::Collection).await
        {
            return resp.into_response();
        }
        return match ctx.vault.delete_container(&entry).await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(err) => err.into_response(),
        };
    }
    let rest = &ctx.segments[1..];
    let need_etag = needs_target_etag(req_headers);
    let flush = if need_etag && rest[0] != ATTACHMENTS_FOLDER {
        CollabFlush::Flush
    } else {
        CollabFlush::Skip
    };
    let tree = match ctx.vault.load_container_tree(entry, flush).await {
        Ok(t) => t,
        Err(err) => return err.into_response(),
    };
    if rest[0] == ATTACHMENTS_FOLDER {
        return delete_attachment_item(ctx, req_headers, &lock_path, &tree, rest, depth_hdr).await;
    }
    if let Some(folder) = tree.find_folder(rest) {
        if let Err(err) = Depth::for_method(Method::Delete, ResourceKind::Collection, depth_hdr) {
            return header_error_response(&err);
        }
        if let Err(resp) =
            check_delete_guards(ctx, req_headers, &lock_path, TargetState::Collection).await
        {
            return resp.into_response();
        }
        return match ctx.vault.delete_folder(&tree, folder).await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(err) => err.into_response(),
        };
    }
    let Some(note) = ctx.vault.find_note(&tree, rest) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    delete_note_item(ctx, req_headers, &tree, note, depth_hdr).await
}

async fn delete_note_item(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    tree: &ContainerTree,
    note: &VaultNoteEntry,
    depth_hdr: Option<&[u8]>,
) -> Response {
    if let Err(err) = Depth::for_method(Method::Delete, ResourceKind::Resource, depth_hdr) {
        return header_error_response(&err);
    }
    let etag = if needs_target_etag(req_headers) {
        let render_ctx = match ctx.vault.prepare_render_context(tree, &[note]).await {
            Ok(r) => r,
            Err(err) => return err.into_response(),
        };
        Some(ctx.vault.render_note(tree, note, &render_ctx).etag)
    } else {
        None
    };
    let lock_path = LockPath::inside(&tree.container.id, &note.rel_path);
    let guards = async {
        let target = TargetState::Resource(etag.as_deref());
        let tokens = check_delete_guards(ctx, req_headers, &lock_path, target).await?;
        // A Wiki page is trashed with the pages below it, which lie in the folder beside it.
        let folder = lock_path.other_half(tree.container.kind, PageHalf::Note);
        check_subtree_locks(ctx, &folder, &tokens).await
    };
    if let Err(resp) = guards.await {
        return resp.into_response();
    }
    match ctx.vault.delete_note(tree, note).await {
        Ok(()) => {
            ctx.return_lock(&lock_path);
            StatusCode::NO_CONTENT.into_response()
        }
        Err(err) => err.into_response(),
    }
}

async fn delete_scratch_item(ctx: &VaultContext, req_headers: &HeaderMap, path: &str) -> Response {
    let container =
        match check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Write).await {
            Ok(c) => c,
            Err(resp) => return resp.into_response(),
        };
    let lock_path = LockPath::resolve(&ctx.segments, container.as_ref());
    let Some(entry) = ctx.vault.runtime().get_scratch(ctx.scratch_key(path)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (res_kind, target_state) = match &entry.kind {
        ScratchKind::Collection => (ResourceKind::Collection, TargetState::Collection),
        ScratchKind::Resource { etag, .. } => (
            ResourceKind::Resource,
            TargetState::Resource(Some(etag.as_str())),
        ),
    };
    let depth_hdr = req_headers.get("depth").map(HeaderValue::as_bytes);
    if let Err(err) = Depth::for_method(Method::Delete, res_kind, depth_hdr) {
        return header_error_response(&err);
    }
    if let Err(resp) = check_delete_guards(ctx, req_headers, &lock_path, target_state).await {
        return resp.into_response();
    }
    if ctx.vault.runtime().delete_scratch(ctx.scratch_key(path)) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn delete_attachment_item(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    lock_path: &LockPath,
    tree: &ContainerTree,
    rest: &[String],
    depth_hdr: Option<&[u8]>,
) -> Response {
    if rest.len() == 1 {
        return StatusCode::FORBIDDEN.into_response();
    }
    if rest.len() > 2 {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(att) = tree.find_attachment(&rest[1]) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if let Err(err) = Depth::for_method(Method::Delete, ResourceKind::Resource, depth_hdr) {
        return header_error_response(&err);
    }
    if let Err(resp) = check_delete_guards(
        ctx,
        req_headers,
        lock_path,
        TargetState::Resource(Some(&att.etag)),
    )
    .await
    {
        return resp.into_response();
    }
    let precondition = if has_etag_precondition(req_headers) {
        PreconditionMode::Conditional
    } else {
        PreconditionMode::Unconditional
    };
    match ctx.vault.delete_attachment(tree, att, precondition).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => err.into_response(),
    }
}

/// Checks `If`, write locks and `ETag` preconditions of a `DELETE`, and returns the lock
/// tokens it submits.
async fn check_delete_guards(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    lock_path: &LockPath,
    target: TargetState<'_>,
) -> Result<Vec<String>, DavReject> {
    let etag = match target {
        TargetState::Resource(e) => e,
        TargetState::Absent | TargetState::Collection => None,
    };
    let tokens = evaluate_vault_if(ctx, req_headers, lock_path, etag, CollabFlush::Flush).await?;
    check_vault_write_locks(ctx, lock_path, WriteLockScope::SubtreeAndParent, &tokens).await?;
    check_write_preconditions(req_headers, target)?;
    Ok(tokens)
}
