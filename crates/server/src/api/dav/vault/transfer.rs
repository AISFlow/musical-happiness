//! `MOVE` and `COPY` handlers for `/dav/vault/**`, including atomic-save temp-file
//! promotion (`MOVE .draft.md.tmp` -> `Target.md`), cross-container transfers, and
//! container renames.

use axum::body::Body;
use axum::http::header::ETAG;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_webdav::{Depth, EntityTag, Method, Overwrite, ResourceKind};

use super::transfer_cross::{promote_scratch_bytes, transfer_cross_container_note};
use super::{
    ScratchAccess, TargetState, VaultContext, check_scratch_container_access,
    check_vault_write_locks, check_write_preconditions, classify_vault_scratch,
    container_lock_path, evaluate_vault_if, has_etag_precondition, needs_target_etag,
    scratch_err_response, scratch_lock_path,
};
use crate::api::dav::origin::{DavRoute, DestinationError, parse_destination};
use crate::api::dav::{DavReject, dav_error_response, header_error_response, reject};
use crate::app::dav_vault::tree::{ContainerTree, VaultContainerEntry, VaultNoteEntry};
use crate::app::dav_vault::{
    ATTACHMENTS_FOLDER, CollabFlush, ScratchKind, WriteLockScope, is_markdown_filename,
};
use crate::auth::now_millis;

/// Whether a transfer copies (`Copy`) or moves (`Move`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TransferKind {
    Copy,
    Move,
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
    if src_path == dst_path {
        return StatusCode::FORBIDDEN.into_response();
    }
    let src_is_scratch = match classify_vault_scratch(ctx, &ctx.segments).await {
        Ok(c) => c.is_some(),
        Err(resp) => return resp.into_response(),
    };
    if src_is_scratch {
        return transfer_from_scratch(
            ctx,
            kind,
            req_headers,
            &src_path,
            &dst_segs,
            &dst_path,
            overwrite,
        )
        .await;
    }
    let dst_is_scratch = match classify_vault_scratch(ctx, &dst_segs).await {
        Ok(c) => c.is_some(),
        Err(resp) => return resp.into_response(),
    };
    if dst_is_scratch {
        return StatusCode::FORBIDDEN.into_response();
    }
    transfer_vault_item(ctx, kind, req_headers, &dst_segs, overwrite).await
}

fn check_transfer_depth(
    kind: TransferKind,
    res_kind: ResourceKind,
    req_headers: &HeaderMap,
) -> Result<(), DavReject> {
    let depth_hdr = req_headers.get("depth").map(HeaderValue::as_bytes);
    let method = match kind {
        TransferKind::Move => Method::Move,
        TransferKind::Copy => Method::Copy,
    };
    Depth::for_method(method, res_kind, depth_hdr)
        .map(|_| ())
        .map_err(|err| reject(header_error_response(&err)))
}

async fn check_transfer_guards(
    ctx: &VaultContext,
    kind: TransferKind,
    req_headers: &HeaderMap,
    (src_lock_path, dst_lock_path): (&str, &str),
    src_state: TargetState<'_>,
) -> Result<(), DavReject> {
    let (res_kind, src_etag) = match src_state {
        TargetState::Resource(e) => (ResourceKind::Resource, e),
        TargetState::Absent | TargetState::Collection => (ResourceKind::Collection, None),
    };
    check_transfer_depth(kind, res_kind, req_headers)?;
    let tokens = evaluate_vault_if(
        ctx,
        req_headers,
        src_lock_path,
        src_etag,
        CollabFlush::Flush,
    )
    .await?;
    if kind == TransferKind::Move {
        check_vault_write_locks(
            ctx,
            src_lock_path,
            WriteLockScope::SubtreeAndParent,
            &tokens,
        )
        .await?;
    }
    check_vault_write_locks(
        ctx,
        dst_lock_path,
        WriteLockScope::SubtreeAndParent,
        &tokens,
    )
    .await?;
    check_write_preconditions(req_headers, src_state)
}

async fn transfer_from_scratch(
    ctx: &VaultContext,
    kind: TransferKind,
    req_headers: &HeaderMap,
    src_path: &str,
    dst_segs: &[String],
    dst_path: &str,
    overwrite: Overwrite,
) -> Response {
    let src_container =
        match check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Write).await {
            Ok(c) => c,
            Err(resp) => return resp.into_response(),
        };
    let src_lock_path = scratch_lock_path(src_container.as_ref(), &ctx.segments, src_path);
    let dst_is_scratch = match classify_vault_scratch(ctx, dst_segs).await {
        Ok(c) => c.is_some(),
        Err(resp) => return resp.into_response(),
    };
    let dst_lock_path = if dst_is_scratch {
        let dst_container =
            match check_scratch_container_access(ctx, dst_segs, ScratchAccess::Write).await {
                Ok(c) => c,
                Err(resp) => return resp.into_response(),
            };
        scratch_lock_path(dst_container.as_ref(), dst_segs, dst_path)
    } else {
        match ctx.resolve_lock_path(dst_segs).await {
            Ok(p) => p,
            Err(resp) => return resp.into_response(),
        }
    };
    let Some(entry) = ctx.vault.runtime().get_scratch(ctx.scratch_key(src_path)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let src_generation = entry.generation;
    let src_state = match &entry.kind {
        ScratchKind::Resource { etag, .. } => TargetState::Resource(Some(etag.as_str())),
        ScratchKind::Collection => TargetState::Collection,
    };
    if let Err(resp) = check_transfer_guards(
        ctx,
        kind,
        req_headers,
        (&src_lock_path, &dst_lock_path),
        src_state,
    )
    .await
    {
        return resp.into_response();
    }
    if dst_is_scratch {
        let expected_gen = has_etag_precondition(req_headers).then_some(src_generation);
        return transfer_scratch_to_scratch(ctx, kind, src_path, dst_path, overwrite, expected_gen)
            .await;
    }
    let ScratchKind::Resource { bytes, .. } = entry.kind else {
        return StatusCode::FORBIDDEN.into_response();
    };
    match promote_scratch_bytes(ctx, bytes, dst_segs, overwrite).await {
        Ok((created, etag)) => {
            if kind == TransferKind::Move {
                let _ = ctx
                    .vault
                    .runtime()
                    .delete_scratch_if_generation(ctx.scratch_key(src_path), src_generation);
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

async fn transfer_scratch_to_scratch(
    ctx: &VaultContext,
    kind: TransferKind,
    src_path: &str,
    dst_path: &str,
    overwrite: Overwrite,
    expected_gen: Option<u64>,
) -> Response {
    let res = match kind {
        TransferKind::Move => ctx.vault.runtime().move_scratch(
            ctx.scratch_key(src_path),
            dst_path,
            overwrite,
            expected_gen,
            now_millis(),
        ),
        TransferKind::Copy => ctx.vault.runtime().copy_scratch(
            ctx.scratch_key(src_path),
            dst_path,
            overwrite,
            expected_gen,
            now_millis(),
        ),
    };
    match res {
        Ok(created) => transfer_response(
            if created {
                StatusCode::CREATED
            } else {
                StatusCode::NO_CONTENT
            },
            None,
        ),
        Err(err) => scratch_err_response(ctx, err).await,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferScope {
    SameContainer,
    CrossContainer,
}

async fn transfer_vault_item(
    ctx: &VaultContext,
    kind: TransferKind,
    req_headers: &HeaderMap,
    dst_segs: &[String],
    overwrite: Overwrite,
) -> Response {
    let src_container = match ctx.vault.find_container(&ctx.segments[0]).await {
        Ok(Some(e)) => e,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(err) => return err.into_response(),
    };
    let src_lock_path = container_lock_path(&src_container.container.id, &ctx.segments[1..]);
    let dst_lock_path = if dst_segs[0] == src_container.folder_name {
        container_lock_path(&src_container.container.id, &dst_segs[1..])
    } else {
        match ctx.resolve_lock_path(dst_segs).await {
            Ok(p) => p,
            Err(resp) => return resp.into_response(),
        }
    };
    let locks = (src_lock_path.as_str(), dst_lock_path.as_str());
    if ctx.segments.len() == 1 {
        if let Err(resp) =
            check_transfer_guards(ctx, kind, req_headers, locks, TargetState::Collection).await
        {
            return resp.into_response();
        }
        return rename_container_if_free(ctx, kind, &src_container, dst_segs).await;
    }
    if dst_segs.len() < 2 {
        return StatusCode::FORBIDDEN.into_response();
    }
    let scope = if dst_segs[0] == src_container.folder_name {
        TransferScope::SameContainer
    } else {
        TransferScope::CrossContainer
    };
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
        if let Err(resp) =
            check_transfer_guards(ctx, kind, req_headers, locks, TargetState::Collection).await
        {
            return resp.into_response();
        }
        if kind != TransferKind::Move || scope != TransferScope::SameContainer {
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
        &ctx.vault.user_id,
    ) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    transfer_note_entry(
        ctx,
        kind,
        req_headers,
        (&src_tree, src_note),
        (&src_lock_path, dst_segs, &dst_lock_path),
        scope,
        overwrite,
    )
    .await
}

async fn transfer_note_entry(
    ctx: &VaultContext,
    kind: TransferKind,
    req_headers: &HeaderMap,
    (src_tree, src_note): (&ContainerTree, &VaultNoteEntry),
    (src_path, dst_segs, dst_path): (&str, &[String], &str),
    scope: TransferScope,
    overwrite: Overwrite,
) -> Response {
    let dst_rest = &dst_segs[1..];
    let src_etag = if needs_target_etag(req_headers) {
        let render_ctx = match ctx
            .vault
            .prepare_render_context(src_tree, &[src_note])
            .await
        {
            Ok(r) => r,
            Err(err) => return err.into_response(),
        };
        Some(ctx.vault.render_note(src_tree, src_note, &render_ctx).etag)
    } else {
        None
    };
    if let Err(resp) = check_transfer_guards(
        ctx,
        kind,
        req_headers,
        (src_path, dst_path),
        TargetState::Resource(src_etag.as_deref()),
    )
    .await
    {
        return resp.into_response();
    }
    if !dst_rest.last().is_some_and(|f| is_markdown_filename(f)) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    if scope == TransferScope::SameContainer {
        let res = match kind {
            TransferKind::Move => {
                ctx.vault
                    .move_note(src_tree, src_note, dst_rest, overwrite)
                    .await
            }
            TransferKind::Copy => {
                ctx.vault
                    .copy_note(src_tree, src_note, dst_rest, overwrite)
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
    match transfer_cross_container_note(ctx, src_tree, src_note, dst_segs, overwrite, kind).await {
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
    src_container: &VaultContainerEntry,
    dst_segs: &[String],
) -> Response {
    if kind != TransferKind::Move || dst_segs.len() != 1 {
        return StatusCode::FORBIDDEN.into_response();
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
