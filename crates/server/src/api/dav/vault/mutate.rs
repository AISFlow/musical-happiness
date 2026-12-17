//! `MKCOL`, `DELETE`, `MOVE`, and `COPY` handlers for `/dav/vault/**`.
//!
//! Includes atomic-save temp-file promotion (`MOVE .draft.md.tmp` -> `Target.md`,
//! preserving `Target.md`'s block `id` and clearing the temp entry on success) and
//! **FVOCI** Trash soft-deletion.

use axum::body::Body;
use axum::http::header::ETAG;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_webdav::{EntityTag, Overwrite};

use super::put::{promote_scratch_bytes, transfer_cross_container_note};
use super::{VaultContext, check_vault_write_locks, evaluate_vault_if, scratch_err_response};
use crate::api::dav::origin::{DavRoute, DestinationError, parse_destination};
use crate::api::dav::{
    DavReject, dav_error_response, header_error_response, read_bounded_xml, reject,
};
use crate::app::dav_vault::write::MkcolError;
use crate::app::dav_vault::{
    ATTACHMENTS_FOLDER, CollabFlush, ScratchKind, WriteLockScope, classify_scratch,
    is_markdown_filename,
};
use crate::auth::now_millis;

/// Whether a transfer copies (`Copy`) or moves (`Move`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TransferKind {
    Copy,
    Move,
}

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
    let tokens = match evaluate_vault_if(ctx, req_headers, &path, None) {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    if let Err(resp) = check_vault_write_locks(ctx, &path, WriteLockScope::TargetAndParent, &tokens)
    {
        return resp.into_response();
    }
    if classify_scratch(&ctx.segments).is_some() {
        return match ctx
            .vault
            .runtime()
            .mkcol_scratch(ctx.key(&path), now_millis())
        {
            Ok(()) => StatusCode::CREATED.into_response(),
            Err(err) => scratch_err_response(err),
        };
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
    let tokens = match evaluate_vault_if(ctx, req_headers, &path, None) {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    if let Err(resp) =
        check_vault_write_locks(ctx, &path, WriteLockScope::SubtreeAndParent, &tokens)
    {
        return resp.into_response();
    }
    if classify_scratch(&ctx.segments).is_some() {
        return if ctx.vault.runtime().delete_scratch(ctx.key(&path)) {
            StatusCode::NO_CONTENT.into_response()
        } else {
            StatusCode::NOT_FOUND.into_response()
        };
    }
    let entry = match ctx.vault.find_container(&ctx.segments[0]).await {
        Ok(Some(e)) => e,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(err) => return err.into_response(),
    };
    if ctx.segments.len() == 1 {
        return match ctx.vault.delete_container(&entry).await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(err) => err.into_response(),
        };
    }
    let rest = &ctx.segments[1..];
    let tree = match ctx
        .vault
        .load_container_tree(entry, CollabFlush::Skip)
        .await
    {
        Ok(t) => t,
        Err(err) => return err.into_response(),
    };
    if rest[0] == ATTACHMENTS_FOLDER {
        if rest.len() == 1 {
            return StatusCode::FORBIDDEN.into_response();
        }
        if rest.len() > 2 {
            return StatusCode::NOT_FOUND.into_response();
        }
        let Some(att) = tree.find_attachment(&rest[1]) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        return match ctx.vault.delete_attachment(&tree, att).await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(err) => err.into_response(),
        };
    }
    if let Some(folder) = tree.find_folder(rest) {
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
    match ctx.vault.delete_note(&tree, note).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => err.into_response(),
    }
}

/// Handles `MOVE` and `COPY`, including atomic-save temp-file promotion onto existing `.md`
/// notes (preserving block `id`) and attachments.
pub(super) async fn handle_transfer(
    ctx: &VaultContext,
    kind: TransferKind,
    req_headers: &HeaderMap,
) -> Response {
    if !ctx.vault.can_write || ctx.segments.is_empty() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let overwrite_hdr = req_headers.get("overwrite").map(HeaderValue::as_bytes);
    let overwrite = match Overwrite::from_header(overwrite_hdr) {
        Ok(o) => o,
        Err(err) => return header_error_response(&err),
    };
    let dst_segs = match parse_vault_destination(ctx, req_headers) {
        Ok(segs) => segs,
        Err(resp) => return resp.into_response(),
    };
    if dst_segs.is_empty() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let src_path = ctx.vault_path();
    let dst_path = dst_segs.join("/");
    let tokens = match evaluate_vault_if(ctx, req_headers, &src_path, None) {
        Ok(t) => t,
        Err(resp) => return resp.into_response(),
    };
    if kind == TransferKind::Move
        && let Err(resp) =
            check_vault_write_locks(ctx, &src_path, WriteLockScope::SubtreeAndParent, &tokens)
    {
        return resp.into_response();
    }
    if let Err(resp) =
        check_vault_write_locks(ctx, &dst_path, WriteLockScope::SubtreeAndParent, &tokens)
    {
        return resp.into_response();
    }
    if src_path == dst_path {
        return StatusCode::FORBIDDEN.into_response();
    }
    if classify_scratch(&ctx.segments).is_some() {
        return transfer_from_scratch(ctx, kind, &src_path, &dst_segs, &dst_path, overwrite).await;
    }
    if classify_scratch(&dst_segs).is_some() {
        return StatusCode::FORBIDDEN.into_response();
    }
    transfer_vault_item(ctx, kind, &dst_segs, overwrite).await
}

async fn transfer_from_scratch(
    ctx: &VaultContext,
    kind: TransferKind,
    src_path: &str,
    dst_segs: &[String],
    dst_path: &str,
    overwrite: Overwrite,
) -> Response {
    if classify_scratch(dst_segs).is_some() {
        let res = match kind {
            TransferKind::Move => ctx.vault.runtime().move_scratch(
                ctx.key(src_path),
                dst_path,
                overwrite,
                now_millis(),
            ),
            TransferKind::Copy => ctx.vault.runtime().copy_scratch(
                ctx.key(src_path),
                dst_path,
                overwrite,
                now_millis(),
            ),
        };
        return match res {
            Ok(created) => {
                let status = if created {
                    StatusCode::CREATED
                } else {
                    StatusCode::NO_CONTENT
                };
                transfer_response(status, None)
            }
            Err(err) => scratch_err_response(err),
        };
    }
    let Some(entry) = ctx.vault.runtime().get_scratch(ctx.key(src_path)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let ScratchKind::Resource { bytes, .. } = entry.kind else {
        return StatusCode::FORBIDDEN.into_response();
    };
    match promote_scratch_bytes(ctx, bytes, dst_segs, overwrite).await {
        Ok((created, etag)) => {
            if kind == TransferKind::Move {
                let _ = ctx.vault.runtime().delete_scratch(ctx.key(src_path));
            }
            let status = if created {
                StatusCode::CREATED
            } else {
                StatusCode::NO_CONTENT
            };
            transfer_response(status, Some(&etag))
        }
        Err(resp) => resp,
    }
}

async fn transfer_vault_item(
    ctx: &VaultContext,
    kind: TransferKind,
    dst_segs: &[String],
    overwrite: Overwrite,
) -> Response {
    let src_container = match ctx.vault.find_container(&ctx.segments[0]).await {
        Ok(Some(e)) => e,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(err) => return err.into_response(),
    };
    if ctx.segments.len() == 1 {
        return rename_container_if_free(ctx, kind, &src_container, dst_segs).await;
    }
    if dst_segs.len() < 2 {
        return StatusCode::FORBIDDEN.into_response();
    }
    let same_container = dst_segs[0] == src_container.folder_name;
    let src_tree = match ctx
        .vault
        .load_container_tree(src_container, CollabFlush::Flush)
        .await
    {
        Ok(t) => t,
        Err(err) => return err.into_response(),
    };
    let (src_rest, dst_rest) = (&ctx.segments[1..], &dst_segs[1..]);
    if src_rest[0] == ATTACHMENTS_FOLDER || dst_rest[0] == ATTACHMENTS_FOLDER {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(folder) = src_tree.find_folder(src_rest) {
        if kind != TransferKind::Move || !same_container {
            return StatusCode::FORBIDDEN.into_response();
        }
        if src_tree.find_folder(dst_rest).is_some() {
            return StatusCode::PRECONDITION_FAILED.into_response();
        }
        return match ctx.vault.move_folder(&src_tree, folder, dst_rest).await {
            Ok(()) => StatusCode::CREATED.into_response(),
            Err(err) => err.into_response(),
        };
    }
    let Some(src_note) = src_tree.find_note(
        src_rest,
        ctx.vault.runtime(),
        &ctx.vault.org_id,
        &ctx.vault.workspace_id,
    ) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !dst_rest.last().is_some_and(|f| is_markdown_filename(f)) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    if same_container {
        let res = match kind {
            TransferKind::Move => {
                ctx.vault
                    .move_note(&src_tree, src_note, dst_rest, overwrite)
                    .await
            }
            TransferKind::Copy => {
                ctx.vault
                    .copy_note(&src_tree, src_note, dst_rest, overwrite)
                    .await
            }
        };
        return match res {
            Ok(created) => {
                let status = if created {
                    StatusCode::CREATED
                } else {
                    StatusCode::NO_CONTENT
                };
                transfer_response(status, None)
            }
            Err(err) => err.into_response(),
        };
    }
    match transfer_cross_container_note(ctx, &src_tree, src_note, dst_segs, overwrite, kind).await {
        Ok((created, etag)) => {
            let status = if created {
                StatusCode::CREATED
            } else {
                StatusCode::NO_CONTENT
            };
            transfer_response(status, Some(&etag))
        }
        Err(resp) => resp,
    }
}

async fn rename_container_if_free(
    ctx: &VaultContext,
    kind: TransferKind,
    src_container: &crate::app::dav_vault::tree::VaultContainerEntry,
    dst_segs: &[String],
) -> Response {
    if kind != TransferKind::Move || dst_segs.len() != 1 {
        return StatusCode::FORBIDDEN.into_response();
    }
    if ctx
        .vault
        .find_container(&dst_segs[0])
        .await
        .ok()
        .flatten()
        .is_some()
    {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    match ctx
        .vault
        .rename_container(src_container, &dst_segs[0])
        .await
    {
        Ok(()) => StatusCode::CREATED.into_response(),
        Err(err) => err.into_response(),
    }
}

fn parse_vault_destination(
    ctx: &VaultContext,
    req_headers: &HeaderMap,
) -> Result<Vec<String>, DavReject> {
    let route = match parse_destination(&ctx.root_app, req_headers, ctx.peer) {
        Ok(r) => r,
        Err(DestinationError::BadRequest(msg)) => {
            return Err(reject(dav_error_response(StatusCode::BAD_REQUEST, &msg)));
        }
        Err(DestinationError::ForeignHost) => {
            return Err(reject(StatusCode::BAD_GATEWAY.into_response()));
        }
        Err(DestinationError::OutsideDav) => {
            return Err(reject(StatusCode::FORBIDDEN.into_response()));
        }
    };
    match route {
        DavRoute::VaultPersonal(segs) if ctx.is_personal => Ok(segs),
        DavRoute::VaultWorkspace {
            workspace_id,
            segments,
        } if !ctx.is_personal && workspace_id == ctx.vault.workspace_id => Ok(segments),
        _ => Err(reject(StatusCode::FORBIDDEN.into_response())),
    }
}

fn transfer_response(status: StatusCode, etag: Option<&str>) -> Response {
    let mut headers = HeaderMap::new();
    if let Some(raw) = etag
        && let Ok(tag) = EntityTag::strong(raw)
        && let Ok(v) = HeaderValue::from_str(&tag.to_string())
    {
        headers.insert(ETAG, v);
    }
    (status, headers, Body::empty()).into_response()
}
