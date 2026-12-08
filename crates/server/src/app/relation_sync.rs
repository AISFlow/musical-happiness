//! Server-layer permission enforcement and orchestration for cross-board and two-way
//! board relations.

use std::collections::BTreeSet;

use fvoci_model::{
    Container, ContainerKind, ContainerPatch, JsonMap, PropertyType, RefusalReason, Refusals, is_id,
};

use super::App;
use crate::error::{AppError, OrMissing};
use crate::permissions::ContainerPermission;

/// Refusal when the caller can see a paired board but lacks edit/property permission on it.
const PAIRED_BOARD_PROPERTIES_DENIED: &str = "access denied to modifying paired board properties";
/// Refusal when the caller can see a paired board but lacks card-editing permission on it.
const PAIRED_BOARD_CARDS_DENIED: &str = "access denied to syncing cards on paired board";

impl App {
    /// Rejects cross-board or two-way pairing metadata on a brand-new board request:
    /// two-way pairings must be configured via `patchContainer` once both boards exist.
    ///
    /// # Errors
    ///
    /// Returns 400 Bad Request pointing at `/cardProperties` if any definition names a
    /// `pairedBoardId` or `pairedPropertyId`.
    pub(crate) fn reject_relation_pairings_on_create(board: &Container) -> Result<(), AppError> {
        if board
            .card_properties
            .iter()
            .any(|p| p.paired_board_id.is_some() || p.paired_property_id.is_some())
        {
            let mut refused = Refusals::new();
            refused.refuse(
                "cardProperties",
                RefusalReason::Invalid,
                "configure cross-board or two-way relations after creating the board",
            );
            return Err(refused.into());
        }
        Ok(())
    }

    /// Patches `container_id`, enforcing `ManageProperties` (Edit) on BOTH source and
    /// every referenced or disconnected target board in the same workspace whenever
    /// cross-board or two-way relation pairings are touched.
    ///
    /// Returns `(updated_board, reciprocally_updated_boards)`.
    ///
    /// # Errors
    ///
    /// Returns 404 `"board"` if the board or a paired target board is not visible to
    /// `user_id` or belongs to another workspace, 403 if `user_id` sees the paired board
    /// without `ManageProperties`, or the store's error.
    pub(super) async fn patch_container_with_relations(
        &self,
        patch: &ContainerPatch,
        container_id: &str,
        user_id: &str,
    ) -> Result<(Container, Vec<Container>), AppError> {
        let before = self
            .store()
            .get_container(container_id)
            .await
            .or_missing("board")?;
        let touched_targets = touched_paired_boards(&before, patch);
        let touches_self_pairing = touches_any_pairing(&before, patch);
        if touched_targets.is_empty() && !touches_self_pairing {
            let updated = self
                .store()
                .patch_container(container_id, patch, user_id)
                .await?;
            return Ok((updated, Vec::new()));
        }

        if before.kind != ContainerKind::Board || before.is_template {
            let mut refused = Refusals::new();
            refused.refuse(
                "updatedCardProperties",
                RefusalReason::Invalid,
                "two-way or cross-board relations require a non-template board",
            );
            return Err(refused.into());
        }

        for target_id in &touched_targets {
            self.require_paired_board_permission(
                user_id,
                &before.workspace_id,
                target_id,
                ContainerPermission::ManageProperties,
                PAIRED_BOARD_PROPERTIES_DENIED,
            )
            .await?;
        }

        let result = self
            .store()
            .patch_container_syncing_relations(container_id, patch, user_id)
            .await?;
        Ok(result)
    }

    /// Broadcasts container changes for every reciprocally updated paired board.
    pub(super) async fn broadcast_reciprocal_containers(&self, containers: &[Container]) {
        for other in containers {
            self.ws()
                .broadcast_container_change(&other.workspace_id, other)
                .await;
        }
    }

    /// Checks batch-patch paired relation permissions for `batch` on `board`.
    pub(crate) async fn check_batch_relation_permissions(
        &self,
        user_id: &str,
        board: &Container,
        batch: &fvoci_model::CardBatchPatch,
    ) -> Result<(), AppError> {
        self.check_card_relation_permissions(
            user_id,
            board,
            &batch.updated_properties,
            &batch.deleted_properties,
        )
        .await
    }

    /// Checks that `user_id` holds sufficient permission on every paired target board
    /// whose relation property is being written (`updated`) or cleared (`deleted`) on
    /// `board`:
    /// - two-way (`paired_property_id.is_some()`): requires `ManageCards` (Edit) on target,
    /// - one-way cross-board: requires `View` on target.
    ///
    /// # Errors
    ///
    /// Returns 404 `"board"` if the paired target board is not visible in the same
    /// workspace, or 403 if the caller lacks the required permission on the target board.
    pub(crate) async fn check_card_relation_permissions(
        &self,
        user_id: &str,
        board: &Container,
        updated: &JsonMap,
        deleted: &[String],
    ) -> Result<(), AppError> {
        if updated.is_empty() && deleted.is_empty() {
            return Ok(());
        }
        let mut checked: BTreeSet<(&str, bool)> = BTreeSet::new();
        for prop in &board.card_properties {
            if prop.property_type != PropertyType::Relation {
                continue;
            }
            let Some(target_board_id) = prop.paired_board_id.as_deref() else {
                continue;
            };
            if target_board_id == board.id {
                continue;
            }
            let touched = updated.contains_key(&prop.id) || deleted.iter().any(|d| d == &prop.id);
            if !touched {
                continue;
            }
            let needs_edit = prop.paired_property_id.is_some();
            if !checked.insert((target_board_id, needs_edit)) {
                continue;
            }
            let (perm, denial) = if needs_edit {
                (ContainerPermission::ManageCards, PAIRED_BOARD_CARDS_DENIED)
            } else {
                (ContainerPermission::View, "access denied to paired board")
            };
            self.require_paired_board_permission(
                user_id,
                &board.workspace_id,
                target_board_id,
                perm,
                denial,
            )
            .await?;
        }
        Ok(())
    }

    async fn require_paired_board_permission(
        &self,
        user_id: &str,
        workspace_id: &str,
        target_board_id: &str,
        permission: ContainerPermission,
        denial: &str,
    ) -> Result<(), AppError> {
        if !is_id(target_board_id) {
            return Err(AppError::not_found("board"));
        }
        let Some(access) = self.container_access(user_id, target_board_id).await? else {
            return Err(AppError::not_found("board"));
        };
        if !access.grant.sees()
            || access.container.workspace_id != workspace_id
            || access.container.kind != ContainerKind::Board
            || access.container.is_template
        {
            return Err(AppError::not_found("board"));
        }
        if access.grant.hides(permission) {
            return Err(AppError::not_found("board"));
        }
        if !access.grant.allows(permission) {
            return Err(AppError::forbidden(denial));
        }
        Ok(())
    }
}

fn touches_any_pairing(before: &Container, patch: &ContainerPatch) -> bool {
    if patch
        .updated_card_properties
        .iter()
        .any(|p| p.paired_board_id.is_some() || p.paired_property_id.is_some())
    {
        return true;
    }
    before.card_properties.iter().any(|old| {
        (old.paired_board_id.is_some() || old.paired_property_id.is_some())
            && (patch.deleted_card_properties.contains(&old.id)
                || patch.updated_card_properties.iter().any(|u| u.id == old.id))
    })
}

fn touched_paired_boards(before: &Container, patch: &ContainerPatch) -> BTreeSet<String> {
    let mut targets = BTreeSet::new();
    for prop in &patch.updated_card_properties {
        if let Some(target) = &prop.paired_board_id
            && target != &before.id
        {
            targets.insert(target.clone());
        }
    }
    for old in &before.card_properties {
        let Some(old_target) = &old.paired_board_id else {
            continue;
        };
        if old_target == &before.id {
            continue;
        }
        let deleted = patch.deleted_card_properties.contains(&old.id);
        let modified = patch
            .updated_card_properties
            .iter()
            .find(|u| u.id == old.id);
        let unchanged = modified.is_none() && !deleted
            || modified.is_some_and(|new_prop| {
                new_prop.property_type == PropertyType::Relation
                    && new_prop.paired_board_id == old.paired_board_id
                    && new_prop.paired_property_id == old.paired_property_id
            });
        if !unchanged {
            targets.insert(old_target.clone());
        }
    }
    targets
}
