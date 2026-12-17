//! `MKCOL` and `DELETE` handlers for `/dav/vault/**`.
//!
//! All user-content deletions move items to **FVOCI** Trash; unreferenced attachments are
//! deleted only when zero `file_refs` and zero revision seals reference them.

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_webdav::{Depth, Method, ResourceKind};

use super::{
    ScratchAccess, TargetState, VaultContext, check_scratch_container_access,
    check_vault_write_locks, check_write_preconditions, classify_vault_scratch, evaluate_vault_if,
    has_etag_precondition, needs_target_etag, scratch_err_response,
};
use crate::api::dav::{DavReject, header_error_response, read_bounded_xml};
use crate::app::dav_vault::tree::ContainerTree;
use crate::app::dav_vault::write::MkcolError;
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
        if let Err(resp) =
            check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Write).await
        {
            return resp.into_response();
        }
        let tokens =
            match evaluate_vault_if(ctx, req_headers, &path, None, CollabFlush::Flush).await {
                Ok(t) => t,
                Err(resp) => return resp.into_response(),
            };
        if let Err(resp) =
            check_vault_write_locks(ctx, &path, WriteLockScope::TargetAndParent, &tokens)
        {
            return resp.into_response();
        }
        if let Err(resp) = check_write_preconditions(req_headers, TargetState::Absent) {
            return resp.into_response();
        }
        return match ctx
            .vault
            .runtime()
            .mkcol_scratch(ctx.scratch_key(&path), now_millis())
        {
            Ok(()) => StatusCode::CREATED.into_response(),
            Err(err) => scratch_err_response(ctx, err),
        };
    }
    let tokens = match evaluate_vault_if(ctx, req_headers, &path, None, CollabFlush::Flush).await {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    if let Err(resp) = check_vault_write_locks(ctx, &path, WriteLockScope::TargetAndParent, &tokens)
    {
        return resp.into_response();
    }
    if let Err(resp) = check_write_preconditions(req_headers, TargetState::Absent) {
        return resp.into_response();
    }
    if ctx.segments.len() == 1 {
        return match ctx.vault.mkcol_container(&ctx.segments[0]).await {
            Ok(_) => StatusCode::CREATED.into_response(),
            Err(err) if err.status() == 409 => StatusCode::METHOD_NOT_ALLOWED.into_response(),
            Err(err) => err.into_response(),
        };
    }
    let entry = match ctx.vault.find_container(&ctx.segments[0]).await {
        Ok(Some(e)) => e,
        Ok(None) => return StatusCode::CONFLICT.into_response(),
        Err(err) => return err.into_response(),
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
        Err((MkcolError::StorageFull, _)) => scratch_err_response(ctx, ScratchError::StorageFull),
        Err((MkcolError::App, Some(err))) => err.into_response(),
        Err((MkcolError::App, None)) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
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
    let depth_hdr = req_headers.get("depth").map(HeaderValue::as_bytes);
    if ctx.segments.len() == 1 {
        if let Err(err) = Depth::for_method(Method::Delete, ResourceKind::Collection, depth_hdr) {
            return header_error_response(&err);
        }
        if let Err(resp) =
            check_delete_guards(ctx, req_headers, &path, TargetState::Collection).await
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
        return delete_attachment_item(ctx, req_headers, &path, &tree, rest, depth_hdr).await;
    }
    if let Some(folder) = tree.find_folder(rest) {
        if let Err(err) = Depth::for_method(Method::Delete, ResourceKind::Collection, depth_hdr) {
            return header_error_response(&err);
        }
        if let Err(resp) =
            check_delete_guards(ctx, req_headers, &path, TargetState::Collection).await
        {
            return resp.into_response();
        }
        return match ctx.vault.delete_folder(&tree, folder).await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(err) => err.into_response(),
        };
    }
    let Some(note) = tree.find_note(
        rest,
        ctx.vault.runtime(),
        &ctx.vault.org_id,
        &ctx.vault.workspace_id,
    ) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if let Err(err) = Depth::for_method(Method::Delete, ResourceKind::Resource, depth_hdr) {
        return header_error_response(&err);
    }
    let etag = if need_etag {
        let render_ctx = match ctx.vault.prepare_render_context(&tree, &[note]).await {
            Ok(r) => r,
            Err(err) => return err.into_response(),
        };
        Some(ctx.vault.render_note(&tree, note, &render_ctx).etag)
    } else {
        None
    };
    if let Err(resp) = check_delete_guards(
        ctx,
        req_headers,
        &path,
        TargetState::Resource(etag.as_deref()),
    )
    .await
    {
        return resp.into_response();
    }
    match ctx.vault.delete_note(&tree, note).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => err.into_response(),
    }
}

async fn delete_scratch_item(ctx: &VaultContext, req_headers: &HeaderMap, path: &str) -> Response {
    if let Err(resp) =
        check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Write).await
    {
        return resp.into_response();
    }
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
    if let Err(resp) = check_delete_guards(ctx, req_headers, path, target_state).await {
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
    path: &str,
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
        path,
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

async fn check_delete_guards(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
    path: &str,
    target: TargetState<'_>,
) -> Result<(), DavReject> {
    let etag = match target {
        TargetState::Resource(e) => e,
        TargetState::Absent | TargetState::Collection => None,
    };
    let tokens = evaluate_vault_if(ctx, req_headers, path, etag, CollabFlush::Flush).await?;
    check_vault_write_locks(ctx, path, WriteLockScope::SubtreeAndParent, &tokens)?;
    check_write_preconditions(req_headers, target)
}
