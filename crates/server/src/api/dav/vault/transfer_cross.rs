//! Cross-container `COPY` and `MOVE` execution for `/dav/vault/**` with child-item
//! protection, attachment-collision refusal, destination title preservation, and
//! rollback on source-delete failure.
//!
//! A `MOVE` onto a note that exists in another container is refused (`409 Conflict`),
//! whatever its `Overwrite`: writing the destination and trashing the source are two
//! transactions, and a failure between them would leave the destination's own text and
//! properties overwritten by a `MOVE` that is answered as failed. The client deletes the
//! destination first, which keeps it in the Trash, or uses `COPY` and then `DELETE`.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use super::VaultContext;
use super::guard::check_subtree_locks;
use super::put::put_error_response;
use super::transfer::ItemTransfer;
use crate::api::dav::{DavReject, dav_error_response};
use crate::app::dav_vault::lock_path::{LockPath, PageHalf};
use crate::app::dav_vault::parse::title_from_filename;
use crate::app::dav_vault::tree::{ContainerTree, VaultNoteEntry};
use crate::app::dav_vault::write::{PutNoteOptions, VaultPutOutcome};
use crate::app::dav_vault::{
    CollabFlush, NoteDestination, PreconditionMode, TransferKind, compatible_board_properties,
    ensure_no_complex_blocks,
};
use crate::permissions::ContainerPermission;

/// Copies or moves `src_note` into a different destination container.
///
/// `COPY` with `Overwrite: T` replaces an existing note in its one transaction; `MOVE`
/// never does (`409`, see the module's documentation).
///
/// Loading the destination and rendering the source take a while, in which another client
/// may lock either end, so the locks are checked again right before the write.
pub(super) async fn transfer_cross_container_note(
    ctx: &VaultContext,
    transfer: &ItemTransfer<'_>,
    (src_tree, src_note, src_path): (&ContainerTree, &VaultNoteEntry, &LockPath),
    submitted_tokens: &[String],
) -> Result<VaultPutOutcome, Response> {
    let kind = transfer.kind;
    validate_cross_source(ctx, src_tree, src_note, kind).await?;
    let dst_tree = load_writable_destination_tree(ctx, &transfer.dst_segs[0]).await?;
    let dst_rest = &transfer.dst_segs[1..];
    let dst = cross_destination(ctx, transfer, &dst_tree)?;
    let dst_title = dst.replaced.map_or_else(
        || title_from_filename(dst_tree.container.kind, dst.file, None),
        |replaced| replaced.block.title.clone(),
    );
    let render_ctx = ctx
        .vault
        .prepare_render_context(src_tree, &[src_note])
        .await
        .map_err(IntoResponse::into_response)?;
    let rendered = ctx.vault.render_note(src_tree, src_note, &render_ctx);
    let Ok(text) = String::from_utf8(rendered.bytes) else {
        return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
    };
    let dst_path = ctx.vault.lock_path_of(&dst_tree, dst_rest);
    let written = match kind {
        TransferKind::Copy => vec![dst_path],
        TransferKind::Move => [(src_path, src_tree), (&dst_path, &dst_tree)]
            .into_iter()
            .flat_map(|(path, tree)| path.with_other_half(tree.container.kind, PageHalf::Note))
            .collect(),
    };
    check_subtree_locks(ctx, &written, submitted_tokens)
        .await
        .map_err(DavReject::into_response)?;
    let options = PutNoteOptions {
        precondition: PreconditionMode::Unconditional,
        board_properties: compatible_board_properties(src_tree, &dst_tree, src_note),
        title_override: Some(dst_title),
        submitted_tokens,
    };
    let put = match ctx
        .vault
        .put_markdown_note(&dst_tree, dst_rest, dst.replaced, &text, options)
        .await
    {
        Ok(put) => put,
        Err(err) => return Err(put_error_response(ctx, err).await),
    };
    if kind == TransferKind::Move
        && let Err(del_err) = ctx.vault.delete_note(src_tree, src_note).await
    {
        ctx.vault
            .remove_failed_move_target(&dst_tree, &put.block_id)
            .await;
        return Err(del_err.into_response());
    }
    Ok(put)
}

/// Where the transfer writes its note in `dst_tree`, refusing to `MOVE` onto one.
fn cross_destination<'a>(
    ctx: &VaultContext,
    transfer: &ItemTransfer<'a>,
    dst_tree: &'a ContainerTree,
) -> Result<NoteDestination<'a>, Response> {
    let dst_rest = &transfer.dst_segs[1..];
    // Nothing of `dst_tree` is moved: the source is another container's.
    let dst = ctx
        .vault
        .note_destination(dst_tree, None, dst_rest, transfer.overwrite)
        .map_err(IntoResponse::into_response)?;
    if let Some(replaced) = dst.replaced {
        if transfer.kind == TransferKind::Move {
            return Err(dav_error_response(
                StatusCode::CONFLICT,
                "cannot move a note onto an existing note of another container: \
                 delete the destination first",
            ));
        }
        ensure_no_complex_blocks(replaced.block.body.as_ref())
            .map_err(IntoResponse::into_response)?;
    }
    Ok(dst)
}

async fn validate_cross_source(
    ctx: &VaultContext,
    src_tree: &ContainerTree,
    src_note: &VaultNoteEntry,
    kind: TransferKind,
) -> Result<(), Response> {
    if kind == TransferKind::Move {
        let src_on = ctx
            .vault
            .app
            .reach(&ctx.vault.user_id, &src_tree.container.id)
            .await
            .map_err(IntoResponse::into_response)?;
        src_on
            .require(
                ContainerPermission::ManageCards,
                "access denied to move note out of source container",
            )
            .map_err(IntoResponse::into_response)?;
        if src_tree
            .notes
            .iter()
            .any(|n| n.block.parent_id == src_note.block.id)
        {
            return Err(dav_error_response(
                StatusCode::CONFLICT,
                "cannot move note with child items across containers",
            ));
        }
    }
    ensure_no_complex_blocks(src_note.block.body.as_ref()).map_err(IntoResponse::into_response)?;
    if src_note
        .block
        .body
        .as_ref()
        .is_some_and(|b| !b.file_ids().is_empty())
    {
        return Err(dav_error_response(
            StatusCode::CONFLICT,
            "cannot copy or move note with container attachments across containers",
        ));
    }
    Ok(())
}

async fn load_writable_destination_tree(
    ctx: &VaultContext,
    dst_folder: &str,
) -> Result<ContainerTree, Response> {
    let dst_container = match ctx.vault.find_container(dst_folder).await {
        Ok(Some(e)) => e,
        Ok(None) => return Err(StatusCode::CONFLICT.into_response()),
        Err(err) => return Err(err.into_response()),
    };
    let dst_on = ctx
        .vault
        .app
        .reach(&ctx.vault.user_id, &dst_container.container.id)
        .await
        .map_err(IntoResponse::into_response)?;
    dst_on
        .require(
            ContainerPermission::ManageCards,
            "access denied to write into destination container",
        )
        .map_err(IntoResponse::into_response)?;
    ctx.vault
        .load_container_tree(dst_container, CollabFlush::Flush)
        .await
        .map_err(IntoResponse::into_response)
}
