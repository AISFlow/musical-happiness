//! `MOVE` and `COPY` handlers for `/dav/vault/**`, including atomic-save temp-file
//! promotion (`MOVE .draft.md.tmp` -> `Target.md`), cross-container transfers, and
//! container renames.

use axum::body::Body;
use axum::http::header::ETAG;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_webdav::{Depth, EntityTag, Method, Overwrite, ResourceKind};

use super::put::put_error_response;
use super::transfer_cross::transfer_cross_container_note;
use super::transfer_scratch::transfer_from_scratch;
use super::{
    TargetState, VaultContext, check_subtree_locks, check_write_preconditions,
    classify_vault_scratch, evaluate_vault_if, needs_target_etag,
};
use crate::api::dav::origin::{DavRoute, DestinationError, parse_destination};
use crate::api::dav::{DavReject, dav_error_response, header_error_response, reject};
use crate::app::dav_vault::lock_path::{LockPath, PageHalf};
use crate::app::dav_vault::tree::{
    ContainerTree, VaultContainerEntry, VaultFolderEntry, VaultNoteEntry,
};
use crate::app::dav_vault::write::VaultPutError;
use crate::app::dav_vault::{ATTACHMENTS_FOLDER, CollabFlush, TransferKind, is_markdown_filename};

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
    if ctx.segments == dst_segs {
        return StatusCode::FORBIDDEN.into_response();
    }
    let src_is_scratch = match classify_vault_scratch(ctx, &ctx.segments).await {
        Ok(c) => c.is_some(),
        Err(resp) => return resp.into_response(),
    };
    if src_is_scratch {
        return transfer_from_scratch(ctx, kind, req_headers, &dst_segs, overwrite).await;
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

/// Every path a transfer writes to, of those at its two ends: a `COPY` leaves its source.
#[must_use]
pub(super) fn written_paths(
    kind: TransferKind,
    src: Vec<LockPath>,
    dst: Vec<LockPath>,
) -> Vec<LockPath> {
    match kind {
        TransferKind::Move => [src, dst].concat(),
        TransferKind::Copy => dst,
    }
}

/// Checks `Depth`, `If` (untagged, of the source `src`), the write locks in the way of
/// writing to `written` and the `ETag` preconditions of a transfer, and returns the lock
/// tokens it submits.
pub(super) async fn check_transfer_guards(
    ctx: &VaultContext,
    kind: TransferKind,
    req_headers: &HeaderMap,
    (src, written): (&LockPath, &[LockPath]),
    src_state: TargetState<'_>,
) -> Result<Vec<String>, DavReject> {
    let (res_kind, src_etag) = match src_state {
        TargetState::Resource(e) => (ResourceKind::Resource, e),
        TargetState::Absent | TargetState::Collection => (ResourceKind::Collection, None),
    };
    check_transfer_depth(kind, res_kind, req_headers)?;
    let tokens = evaluate_vault_if(ctx, req_headers, src, src_etag, CollabFlush::Flush).await?;
    check_subtree_locks(ctx, written, &tokens).await?;
    check_write_preconditions(req_headers, src_state)?;
    Ok(tokens)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferScope {
    SameContainer,
    CrossContainer,
}

/// A `MOVE` or `COPY` of something inside a container to `dst_segs`, inside one too.
pub(super) struct ItemTransfer<'a> {
    pub(super) kind: TransferKind,
    pub(super) overwrite: Overwrite,
    pub(super) dst_segs: &'a [String],
    req_headers: &'a HeaderMap,
    scope: TransferScope,
    dst_path: LockPath,
}

impl ItemTransfer<'_> {
    /// Every path this writes to from `src_path`, the half `named` of an item of `src_tree`.
    ///
    /// Moving a Wiki page moves its note and its folder, whichever is named, so both names
    /// are given up at the source and taken at the destination. A destination that names a
    /// note by the caller's alias is two: where that note is listed, and the name itself,
    /// which a moved note takes. Another container is loaded later, and what is written
    /// there checked then ([`transfer_cross_container_note`]).
    fn written_paths(
        &self,
        src_tree: &ContainerTree,
        src_path: &LockPath,
        named: PageHalf,
    ) -> Vec<LockPath> {
        let both = |path: &LockPath| path.with_other_half(src_tree.container.kind, named);
        let mut dst = vec![self.dst_path.clone()];
        if self.scope == TransferScope::SameContainer {
            let named_path = LockPath::inside(&src_tree.container.id, &self.dst_segs[1..]);
            if named_path != self.dst_path {
                dst.push(named_path);
            }
            if self.kind == TransferKind::Move {
                dst = dst.iter().flat_map(both).collect();
            }
        }
        written_paths(self.kind, both(src_path), dst)
    }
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
    if ctx.segments.len() == 1 {
        return transfer_container(ctx, kind, req_headers, &src_container, dst_segs).await;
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
    let dst_path = match scope {
        TransferScope::SameContainer => ctx.vault.lock_path_of(&src_tree, dst_rest),
        TransferScope::CrossContainer => match ctx.resolve_lock_path(dst_segs).await {
            Ok(path) => path,
            Err(resp) => return resp.into_response(),
        },
    };
    let transfer = ItemTransfer {
        kind,
        overwrite,
        dst_segs,
        req_headers,
        scope,
        dst_path,
    };
    if let Some(folder) = src_tree.find_folder(src_rest) {
        return transfer_folder_entry(ctx, &transfer, &src_tree, folder).await;
    }
    let Some(src_note) = ctx.vault.find_note(&src_tree, src_rest) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    transfer_note_entry(ctx, &transfer, &src_tree, src_note).await
}

async fn transfer_folder_entry(
    ctx: &VaultContext,
    transfer: &ItemTransfer<'_>,
    src_tree: &ContainerTree,
    folder: &VaultFolderEntry,
) -> Response {
    let dst_rest = &transfer.dst_segs[1..];
    let src_path = LockPath::inside(&src_tree.container.id, &folder.rel_path);
    let written = transfer.written_paths(src_tree, &src_path, PageHalf::Folder);
    if let Err(resp) = check_transfer_guards(
        ctx,
        transfer.kind,
        transfer.req_headers,
        (&src_path, &written),
        TargetState::Collection,
    )
    .await
    {
        return resp.into_response();
    }
    if transfer.kind != TransferKind::Move || transfer.scope != TransferScope::SameContainer {
        return StatusCode::FORBIDDEN.into_response();
    }
    if src_tree.find_folder(dst_rest).is_some() {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    match ctx.vault.move_folder(src_tree, folder, dst_rest).await {
        Ok(()) => StatusCode::CREATED.into_response(),
        Err(err) => err.into_response(),
    }
}

async fn transfer_note_entry(
    ctx: &VaultContext,
    transfer: &ItemTransfer<'_>,
    src_tree: &ContainerTree,
    src_note: &VaultNoteEntry,
) -> Response {
    let dst_rest = &transfer.dst_segs[1..];
    let src_etag = if needs_target_etag(transfer.req_headers) {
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
    let src_path = LockPath::inside(&src_tree.container.id, &src_note.rel_path);
    let written = transfer.written_paths(src_tree, &src_path, PageHalf::Note);
    let tokens = match check_transfer_guards(
        ctx,
        transfer.kind,
        transfer.req_headers,
        (&src_path, &written),
        TargetState::Resource(src_etag.as_deref()),
    )
    .await
    {
        Ok(tokens) => tokens,
        Err(resp) => return resp.into_response(),
    };
    if !dst_rest.last().is_some_and(|f| is_markdown_filename(f)) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let (created, etag) = if transfer.scope == TransferScope::SameContainer {
        let done = match transfer.kind {
            TransferKind::Move => ctx
                .vault
                .move_note(src_tree, src_note, dst_rest, transfer.overwrite)
                .await
                .map_err(VaultPutError::App),
            TransferKind::Copy => {
                ctx.vault
                    .copy_note(src_tree, src_note, dst_rest, transfer.overwrite)
                    .await
            }
        };
        match done {
            Ok(created) => (created, None),
            Err(err) => return put_error_response(ctx, err).await,
        }
    } else {
        let src = (src_tree, src_note, &src_path);
        match transfer_cross_container_note(ctx, transfer, src, &tokens).await {
            Ok(put) => (put.created, Some(put.etag)),
            Err(resp) => return resp,
        }
    };
    if transfer.kind == TransferKind::Move && src_path != transfer.dst_path {
        ctx.return_lock(&src_path);
    }
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::NO_CONTENT
    };
    transfer_response(status, etag.as_deref())
}

async fn transfer_container(
    ctx: &VaultContext,
    kind: TransferKind,
    req_headers: &HeaderMap,
    src_container: &VaultContainerEntry,
    dst_segs: &[String],
) -> Response {
    let guards = async {
        let src_path = LockPath::resolve(&ctx.segments, Some(src_container));
        let dst_path = if dst_segs[0] == src_container.folder_name {
            LockPath::resolve(dst_segs, Some(src_container))
        } else {
            ctx.resolve_lock_path(dst_segs).await?
        };
        let written = written_paths(kind, vec![src_path.clone()], vec![dst_path]);
        let locks = (&src_path, written.as_slice());
        check_transfer_guards(ctx, kind, req_headers, locks, TargetState::Collection).await
    };
    match guards.await {
        Ok(_tokens) => rename_container_if_free(ctx, kind, src_container, dst_segs).await,
        Err(resp) => resp.into_response(),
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

pub(super) fn transfer_response(status: StatusCode, etag: Option<&str>) -> Response {
    let mut headers = HeaderMap::new();
    if let Some(raw) = etag
        && let Ok(tag) = EntityTag::strong(raw)
        && let Ok(v) = HeaderValue::from_str(&tag.to_string())
    {
        headers.insert(ETAG, v);
    }
    (status, headers, Body::empty()).into_response()
}
