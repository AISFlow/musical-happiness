//! Single-note `COPY` and compatible Board property extraction for `/dav/vault/**`.

use std::collections::HashMap;

use fvoci_model::knowledge::frontmatter_of;
use fvoci_model::{
    Block, BlockPatch, BodyChange, ContainerKind, JsonMap, NewPage, PAGE_ICON_FIELD, PagePatch,
    PropertyType,
};
use fvoci_webdav::Overwrite;

use super::parse::title_from_filename;
use super::tree::{ContainerTree, VaultNoteEntry};
use super::write::PutNoteOptions;
use super::{PreconditionMode, VaultWorkspace};
use crate::app::ChangeNotification;
use crate::app::body_markdown::ensure_no_complex_blocks;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

impl VaultWorkspace {
    /// Copies a `.md` note within `tree`. Returns `true` if newly created (`201`), `false`
    /// if an existing destination was overwritten (`204`).
    ///
    /// # Errors
    ///
    /// Returns `403`, `405` if destination is a folder, `409` on missing parent or
    /// complex blocks, `412`, or store errors.
    pub(crate) async fn copy_note(
        &self,
        tree: &ContainerTree,
        src: &VaultNoteEntry,
        dst_rel: &[String],
        overwrite: Overwrite,
    ) -> Result<bool, AppError> {
        self.require_write()?;
        if tree.find_folder(dst_rel).is_some() {
            return Err(AppError::method_not_allowed());
        }
        let (dst_file, dst_parent_rel) = dst_rel
            .split_last()
            .ok_or_else(|| AppError::bad_request("missing destination filename"))?;
        let dst_parent_id = tree
            .parent_id_for_folder(dst_parent_rel)
            .ok_or_else(|| AppError::conflict("destination parent does not exist"))?;
        let on = self.app.reach(&self.user_id, &tree.container.id).await?;
        on.require(
            ContainerPermission::ManageCards,
            "access denied to copy note",
        )?;
        let existing_dst = tree.find_note(
            dst_rel,
            self.runtime(),
            &self.org_id,
            &self.workspace_id,
            &self.user_id,
        );
        if existing_dst.is_some() && overwrite != Overwrite::Allowed {
            return Err(AppError::precondition_failed("destination already exists"));
        }
        if tree.container.kind == ContainerKind::Wiki {
            return self
                .copy_wiki_single_page(&on, tree, src, dst_file, dst_parent_id, existing_dst)
                .await;
        }
        ensure_no_complex_blocks(src.block.body.as_ref())?;
        let board_properties = (tree.container.kind == ContainerKind::Board)
            .then(|| src.block.card_values().cloned())
            .flatten();
        let render_ctx = self.prepare_render_context(tree, &[src]).await?;
        let rendered = self.render_note(tree, src, &render_ctx);
        let text = String::from_utf8(rendered.bytes)
            .map_err(|_| AppError::internal("rendered note was not valid UTF-8"))?;
        let dst_title = existing_dst.map_or_else(
            || title_from_filename(tree.container.kind, dst_file, None),
            |dst| dst.block.title.clone(),
        );
        let outcome = self
            .put_markdown_note(
                tree,
                dst_rel,
                existing_dst,
                &text,
                PutNoteOptions {
                    precondition: PreconditionMode::Unconditional,
                    board_properties,
                    title_override: Some(dst_title),
                },
            )
            .await?;
        Ok(outcome.created)
    }

    /// Copies only the single Wiki `.md` page `src` (preserving rich blocks, icon, and
    /// frontmatter without duplicating any descendant subpages), committing body and
    /// frontmatter atomically in one transaction.
    async fn copy_wiki_single_page(
        &self,
        on: &crate::app::Reached,
        tree: &ContainerTree,
        src: &VaultNoteEntry,
        dst_file: &str,
        dst_parent_id: String,
        existing_dst: Option<&VaultNoteEntry>,
    ) -> Result<bool, AppError> {
        let cid = &tree.container.id;
        let block = self.app.page_of(cid, &src.block.id).await?;
        let title = existing_dst.map_or_else(
            || title_from_filename(ContainerKind::Wiki, dst_file, None),
            |dst| dst.block.title.clone(),
        );
        let icon = block
            .fields
            .get(PAGE_ICON_FIELD)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let fm = frontmatter_of(&block.fields);
        let body = match block.body.clone() {
            Some(b) => BodyChange::Set(b),
            None => BodyChange::Clear,
        };
        if let Some(dst) = existing_dst {
            let dst_block = self.app.page_of(cid, &dst.block.id).await?;
            let patch = PagePatch {
                title: Some(title),
                icon: Some(icon),
                body,
                read_at: Some(dst_block.updated_at),
            };
            self.app
                .patch_page_with_frontmatter(on, &dst_block, patch, Some(fm), None)
                .await?;
            return Ok(false);
        }
        let new_page = NewPage {
            title,
            icon,
            parent_id: dst_parent_id,
            after: None,
        };
        self.app
            .create_page_with_content(on, &new_page, block.body.clone(), Some(fm))
            .await?;
        Ok(true)
    }

    /// Compensates a destination note write during a failed cross-container `MOVE`:
    /// trashes a newly created block, or restores an overwritten block's pre-write snapshot
    /// (`title`, `body`, and `fields`).
    pub(crate) async fn rollback_cross_container_write(
        &self,
        dst_tree: &ContainerTree,
        written_block_id: &str,
        previous: Option<&Block>,
    ) {
        self.runtime().clear_put_aliases_for_block(
            &self.org_id,
            &self.workspace_id,
            &dst_tree.container.id,
            written_block_id,
        );
        let Some(prev) = previous else {
            if let Err(err) = self
                .app
                .delete_block(written_block_id, &self.user_id, ChangeNotification::Send)
                .await
            {
                tracing::error!(
                    block_id = written_block_id,
                    error = %err,
                    "failed to roll back newly created cross-container MOVE target"
                );
            }
            return;
        };
        let current_fields = match self.app.block(&prev.id).await {
            Ok(b) => b.fields,
            Err(err) => {
                tracing::warn!(
                    block_id = %prev.id,
                    error = %err,
                    "failed to read overwritten block fields before rollback; restoring snapshot fields"
                );
                JsonMap::new()
            }
        };
        let deleted_fields: Vec<String> = current_fields
            .keys()
            .filter(|k| !prev.fields.contains_key(*k))
            .cloned()
            .collect();
        let patch = BlockPatch {
            title: Some(prev.title.clone()),
            body: match prev.body.clone() {
                Some(b) => BodyChange::Set(b),
                None => BodyChange::Clear,
            },
            updated_fields: prev.fields.clone(),
            deleted_fields,
            ..BlockPatch::default()
        };
        if let Err(err) = self
            .app
            .patch_block_as(
                &prev.id,
                &patch,
                &self.user_id,
                ChangeNotification::Send,
                None,
            )
            .await
        {
            tracing::error!(
                block_id = %prev.id,
                error = %err,
                "failed to restore overwritten cross-container MOVE target snapshot"
            );
        }
    }
}

/// Extracts non-relation Board card properties from `src_note` that share both property
/// ID and [`PropertyType`] with `dst_tree` when transferring between Board containers.
#[must_use]
pub(crate) fn compatible_board_properties(
    src_tree: &ContainerTree,
    dst_tree: &ContainerTree,
    src_note: &VaultNoteEntry,
) -> Option<JsonMap> {
    if src_tree.container.kind != ContainerKind::Board
        || dst_tree.container.kind != ContainerKind::Board
    {
        return None;
    }
    let src_props = src_note.block.card_values()?;
    if src_props.is_empty() {
        return None;
    }
    let dst_types: HashMap<&str, PropertyType> = dst_tree
        .container
        .card_properties
        .iter()
        .map(|d| (d.id.as_str(), d.property_type))
        .collect();
    let mut kept = JsonMap::new();
    for def in &src_tree.container.card_properties {
        if def.property_type == PropertyType::Relation {
            continue;
        }
        if dst_types.get(def.id.as_str()) == Some(&def.property_type)
            && let Some(val) = src_props.get(&def.id)
        {
            kept.insert(def.id.clone(), val.clone());
        }
    }
    (!kept.is_empty()).then_some(kept)
}
