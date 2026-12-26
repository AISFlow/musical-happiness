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
use fvoci_webdav::Overwrite;

use super::VaultContext;
use crate::api::dav::dav_error_response;
use crate::app::dav_vault::parse::title_from_filename;
use crate::app::dav_vault::tree::{ContainerTree, VaultNoteEntry};
use crate::app::dav_vault::write::{PutNoteOptions, VaultPutOutcome};
use crate::app::dav_vault::{
    CollabFlush, PreconditionMode, TransferKind, compatible_board_properties,
    ensure_no_complex_blocks,
};
use crate::permissions::ContainerPermission;

/// Copies or moves `src_note` into a different destination container at `dst_segs`.
///
/// `COPY` with `Overwrite: T` replaces an existing note in its one transaction; `MOVE`
/// never does (`409`, see the module's documentation).
pub(super) async fn transfer_cross_container_note(
    ctx: &VaultContext,
    src_tree: &ContainerTree,
    src_note: &VaultNoteEntry,
    dst_segs: &[String],
    overwrite: Overwrite,
    kind: TransferKind,
) -> Result<VaultPutOutcome, Response> {
    validate_cross_source(ctx, src_tree, src_note, kind).await?;
    let dst_tree = load_writable_destination_tree(ctx, &dst_segs[0]).await?;
    let dst_rest = &dst_segs[1..];
    let Some((dst_file, dst_parent_rel)) = dst_rest.split_last() else {
        return Err(StatusCode::BAD_REQUEST.into_response());
    };
    if dst_tree.find_folder(dst_rest).is_some() {
        return Err(StatusCode::METHOD_NOT_ALLOWED.into_response());
    }
    if dst_tree.parent_id_for_folder(dst_parent_rel).is_none() {
        return Err(StatusCode::CONFLICT.into_response());
    }
    let existing_dst = dst_tree.find_note(
        dst_rest,
        ctx.vault.runtime(),
        &ctx.vault.org_id,
        &ctx.vault.workspace_id,
        &ctx.vault.user_id,
    );
    if existing_dst.is_some() && overwrite != Overwrite::Allowed {
        return Err(StatusCode::PRECONDITION_FAILED.into_response());
    }
    if let Some(dst) = existing_dst {
        if kind == TransferKind::Move {
            return Err(dav_error_response(
                StatusCode::CONFLICT,
                "cannot move a note onto an existing note of another container: \
                 delete the destination first",
            ));
        }
        ensure_no_complex_blocks(dst.block.body.as_ref()).map_err(IntoResponse::into_response)?;
    }
    let dst_title = existing_dst.map_or_else(
        || title_from_filename(dst_tree.container.kind, dst_file, None),
        |d| d.block.title.clone(),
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
    let board_properties = compatible_board_properties(src_tree, &dst_tree, src_note);
    let put = ctx
        .vault
        .put_markdown_note(
            &dst_tree,
            dst_rest,
            existing_dst,
            &text,
            PutNoteOptions {
                precondition: PreconditionMode::Unconditional,
                board_properties,
                title_override: Some(dst_title),
            },
        )
        .await
        .map_err(IntoResponse::into_response)?;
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
