//! `MOVE` and `COPY` from quarantined scratch for `/dav/vault/**`: to another scratch path,
//! or onto a live note or attachment (an editor's atomic save).

use std::io::Cursor;
use std::sync::Arc;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_webdav::Overwrite;

use super::lock_path::LockPath;
use super::put::attachment_locked_response;
use super::transfer::{check_transfer_guards, transfer_response};
use super::{
    ScratchAccess, TargetState, VaultContext, check_scratch_container_access,
    classify_vault_scratch, has_etag_precondition, scratch_err_response,
};
use crate::api::dav::{DavReject, dav_error_response};
use crate::app::dav_vault::write::{
    AttachmentLockCheck, AttachmentPutError, PutNoteOptions, VaultPutOutcome,
};
use crate::app::dav_vault::{
    ATTACHMENTS_FOLDER, CollabFlush, ScratchKind, ScratchTransfer, TransferKind, WriteLockScope,
    is_markdown_filename,
};
use crate::auth::now_millis;

/// Moves or copies the scratch entry of the request to `dst_segs`.
pub(super) async fn transfer_from_scratch(
    ctx: &VaultContext,
    kind: TransferKind,
    req_headers: &HeaderMap,
    dst_segs: &[String],
    overwrite: Overwrite,
) -> Response {
    let src_path = ctx.vault_path();
    let (src_lock_path, dst_lock_path, dst_is_scratch) =
        match resolve_transfer_locks(ctx, dst_segs).await {
            Ok(found) => found,
            Err(resp) => return resp.into_response(),
        };
    let src_key = ctx.scratch_key(&src_path);
    let Some(entry) = ctx.vault.runtime().get_scratch(src_key) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let src_state = match &entry.kind {
        ScratchKind::Resource { etag, .. } => TargetState::Resource(Some(etag.as_str())),
        ScratchKind::Collection => TargetState::Collection,
    };
    let tokens = match check_transfer_guards(
        ctx,
        kind,
        req_headers,
        (&src_lock_path, &dst_lock_path),
        src_state,
    )
    .await
    {
        Ok(tokens) => tokens,
        Err(resp) => return resp.into_response(),
    };
    let transfer = ScratchTransfer {
        kind,
        overwrite,
        expected_src_generation: has_etag_precondition(req_headers).then_some(entry.generation),
        src_lock_path: &src_lock_path.key(),
        dst_lock_path: &dst_lock_path.key(),
        submitted_tokens: &tokens,
    };
    let (created, etag) = if dst_is_scratch {
        let done = ctx.vault.runtime().transfer_scratch(
            src_key,
            &dst_segs.join("/"),
            &transfer,
            now_millis(),
        );
        match done {
            Ok(created) => (created, None),
            Err(err) => return scratch_err_response(ctx, err).await,
        }
    } else {
        let ScratchKind::Resource { bytes, .. } = entry.kind else {
            return StatusCode::FORBIDDEN.into_response();
        };
        let outcome = match promote_scratch_bytes(ctx, bytes, dst_segs, &transfer).await {
            Ok(outcome) => outcome,
            Err(resp) => return resp,
        };
        if kind == TransferKind::Move
            && !ctx
                .vault
                .runtime()
                .delete_promoted_scratch(src_key, entry.generation, &transfer)
        {
            // The destination is written: a source that is newer by now, locked by now or
            // gone stays as it is, the caller's own until it expires.
            tracing::debug!("a promoted vault scratch file changed and was left in place");
        }
        (outcome.created, Some(outcome.etag))
    };
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::NO_CONTENT
    };
    transfer_response(status, etag.as_deref())
}

/// The lock keys of the request's scratch source and of `dst_segs`, and whether that is
/// scratch too, once the caller may write into the containers either scratch path is in.
async fn resolve_transfer_locks(
    ctx: &VaultContext,
    dst_segs: &[String],
) -> Result<(LockPath, LockPath, bool), DavReject> {
    let src_container =
        check_scratch_container_access(ctx, &ctx.segments, ScratchAccess::Write).await?;
    let src_lock_path = LockPath::resolve(&ctx.segments, src_container.as_ref());
    let dst_is_scratch = classify_vault_scratch(ctx, dst_segs).await?.is_some();
    let dst_lock_path = if dst_is_scratch {
        let dst_container =
            check_scratch_container_access(ctx, dst_segs, ScratchAccess::Write).await?;
        LockPath::resolve(dst_segs, dst_container.as_ref())
    } else {
        ctx.resolve_lock_path(dst_segs).await?
    };
    Ok((src_lock_path, dst_lock_path, dst_is_scratch))
}

/// Writes the bytes of an atomic-save scratch file onto a live `.md` note (preserving the
/// block `id` of an existing one) or attachment at `dst_segs`.
///
/// Loading the container takes a while, in which another client may lock either end, so
/// the locks are checked again right before the write.
async fn promote_scratch_bytes(
    ctx: &VaultContext,
    bytes: Arc<[u8]>,
    dst_segs: &[String],
    transfer: &ScratchTransfer<'_>,
) -> Result<VaultPutOutcome, Response> {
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
        .load_container_tree(dst_container, CollabFlush::Flush)
        .await
        .map_err(IntoResponse::into_response)?;
    if let Err(err) = ctx
        .vault
        .runtime()
        .check_transfer_locks(ctx.scratch_key(&ctx.vault_path()), transfer)
    {
        return Err(scratch_err_response(ctx, err).await);
    }
    if dst_tree.find_folder(dst_rest).is_some() {
        return Err(StatusCode::METHOD_NOT_ALLOWED.into_response());
    }
    if dst_rest[0] == ATTACHMENTS_FOLDER {
        if dst_rest.len() != 2 {
            return Err(StatusCode::CONFLICT.into_response());
        }
        let existing = dst_tree.find_attachment(&dst_rest[1]);
        if existing.is_some() && transfer.overwrite != Overwrite::Allowed {
            return Err(StatusCode::PRECONDITION_FAILED.into_response());
        }
        let lock_check = AttachmentLockCheck {
            path: transfer.dst_lock_path,
            scope: WriteLockScope::SubtreeAndParent,
            submitted_tokens: transfer.submitted_tokens,
        };
        let mut cursor = Cursor::new(bytes);
        return match ctx
            .vault
            .put_attachment(&dst_tree, &dst_rest[1], existing, &mut cursor, lock_check)
            .await
        {
            Ok(outcome) => Ok(outcome),
            Err(AttachmentPutError::Locked { path, kind }) => {
                Err(attachment_locked_response(ctx, &path, kind).await)
            }
            Err(AttachmentPutError::App(e)) => Err(e.into_response()),
        };
    }
    if !dst_rest.last().is_some_and(|f| is_markdown_filename(f)) {
        return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response());
    }
    let existing = dst_tree.find_note(
        dst_rest,
        ctx.vault.runtime(),
        &ctx.vault.org_id,
        &ctx.vault.workspace_id,
        &ctx.vault.user_id,
    );
    if existing.is_some() && transfer.overwrite != Overwrite::Allowed {
        return Err(StatusCode::PRECONDITION_FAILED.into_response());
    }
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Err(dav_error_response(
            StatusCode::BAD_REQUEST,
            "atomic-save temp file is not valid UTF-8",
        ));
    };
    ctx.vault
        .put_markdown_note(
            &dst_tree,
            dst_rest,
            existing,
            text,
            PutNoteOptions::default(),
        )
        .await
        .map_err(IntoResponse::into_response)
}
