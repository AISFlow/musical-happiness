//! Atomic move, optional rename, and optional destination replacement for course units
//! and chapters.

use fvoci_model::{Block, BlockError, ContainerKind, UnitKind, UnitMove};

use super::course_outline;
use crate::pages::{Written, write_place};
use crate::{Store, StoreError, blocks, containers};

impl Store {
    /// Moves a unit or chapter of `course_id` to the place `to` names, returning it with
    /// any siblings numbered anew. Moving a chapter keeps its child units below it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the course has no such unit or chapter, and
    /// [`StoreError::InvalidBlock`] if a chapter names a parent, a unit's parent is not a
    /// chapter of the course or is itself, or `after` is no other sibling of that parent.
    pub async fn move_unit(
        &self,
        course_id: &str,
        unit_id: &str,
        to: &UnitMove,
        user_id: &str,
    ) -> Result<Written, StoreError> {
        let (written, _) = self
            .move_unit_with_options(course_id, unit_id, Some(to), None, None, user_id)
            .await?;
        Ok(written)
    }

    /// Atomically moves (when `to` is `Some`), optionally renames, and optionally trashes
    /// an overwritten unit in one PostgreSQL transaction under the course's lock.
    /// When `to` is `None`, keeps the unit's current parent and sibling order untouched.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] or [`StoreError::InvalidBlock`] on invalid moves.
    pub async fn move_unit_with_options(
        &self,
        course_id: &str,
        unit_id: &str,
        to: Option<&UnitMove>,
        new_title: Option<&str>,
        replace_unit_id: Option<&str>,
        user_id: &str,
    ) -> Result<(Written, Vec<Block>), StoreError> {
        self.transaction(async |scope| {
            let not_found = || StoreError::not_found(format_args!("unit ID={unit_id}"));
            if containers::lock_container_of_kind(scope, course_id).await?
                != Some(ContainerKind::Course)
            {
                return Err(not_found());
            }
            let Some((mut unit, kind)) =
                blocks::find_block(scope, unit_id).await?.and_then(|block| {
                    let kind = UnitKind::of_block(&block.block_type)?;
                    (block.container_id == course_id).then_some((block, kind))
                })
            else {
                return Err(not_found());
            };
            let invalid = |source| StoreError::InvalidBlock {
                id: unit_id.to_owned(),
                source,
            };
            let title_changed = match new_title {
                Some(t) if t != unit.title => {
                    t.clone_into(&mut unit.title);
                    unit.validate().map_err(invalid)?;
                    true
                }
                _ => false,
            };
            let mut outline = course_outline(scope, course_id).await?;
            if let Some(target) = to {
                outline
                    .check_parent(kind, &target.parent_id, Some(unit_id))
                    .map_err(invalid)?;
            }
            let mut trashed = Vec::new();
            if let Some(dst_id) = replace_unit_id
                && dst_id != unit_id
            {
                if !outline.tree.contains(dst_id) {
                    return Err(StoreError::not_found(format_args!("unit ID={dst_id}")));
                }
                let target_parent = to.map_or(unit.parent_id.as_str(), |m| m.parent_id.as_str());
                let doomed_ids = outline.tree.below(dst_id);
                if doomed_ids.contains(&unit_id)
                    || (!target_parent.is_empty() && doomed_ids.contains(&target_parent))
                {
                    return Err(invalid(BlockError::ParentBelowBlock));
                }
                trashed = crate::trash::delete_block(scope, dst_id, user_id).await?;
                outline = course_outline(scope, course_id).await?;
            }
            let same_place = match to {
                None => true,
                Some(target) => {
                    unit.parent_id == target.parent_id
                        && outline
                            .tree
                            .is_at(unit_id, &target.parent_id, target.after.as_deref())
                            .map_err(invalid)?
                }
            };
            if same_place && !title_changed {
                return Ok((Written::of(unit, Vec::new()), trashed));
            }
            let renumbered = match to {
                Some(target) if !same_place => {
                    let place = outline
                        .tree
                        .place(&target.parent_id, target.after.as_deref(), unit_id)
                        .map_err(invalid)?;
                    unit.parent_id.clone_from(&target.parent_id);
                    write_place(scope, &mut unit, place).await?
                }
                _ => Vec::new(),
            };
            blocks::insert_block(scope, &mut unit, user_id).await?;
            Ok((Written::of(unit, renumbered), trashed))
        })
        .await
    }
}
