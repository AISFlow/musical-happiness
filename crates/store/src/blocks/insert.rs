//! Block inserts, patches, parent-hierarchy validation, and bulk body replacement.

use fvoci_model::{Block, BlockError, BlockPatch, BlockPatchBatch, BlockType, Body, ContainerKind};

use super::Written;
use super::read::{find_block, get_block};
use super::write::{self, BlockActor, BodyColumns, insert_block_row, push_body};
use crate::Store;
use crate::block_derived::{self, Before};
use crate::board_automations;
use crate::body_versions::BodyWrite;
use crate::card_hierarchy::{self, ParentInfo};
use crate::card_numbers;
use crate::card_room::{self, CardRooms};
use crate::card_values::{self, NamedCards};
use crate::comment_places;
use crate::containers;
use crate::db::{Id, Scope};
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::{self, Telling};
use crate::page_places;
use crate::webhook_outbox::Posting;

impl Store {
    /// Writes the fields of a block as they are, without any check: for tests that need
    /// a block as an older server stored it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    #[cfg(feature = "test-util")]
    pub async fn set_block_fields_unchecked(
        &self,
        block_id: &str,
        fields: impl Into<fvoci_model::JsonMapRef<'_>>,
    ) -> Result<(), StoreError> {
        let fields = fields.into().0;
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE blocks SET fields = ");
            sql.bind(crate::db::Param::jsonb(fields)?)
                .push_bind(" WHERE id = ", Id(block_id));
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Inserts `block`, or updates the block that already has its identifier.
    ///
    /// `block` is updated to what was stored: `user_id` as modifier and the current time
    /// as modification time and, for a new block, `user_id` as creator and the current
    /// time as creation time, whatever the caller put there: a block is created when it
    /// is stored, also one that is imported or copied. An update leaves the stored board,
    /// creator and creation time alone.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidBlock`] if the block fails
    /// [`Block::validate`](fvoci_model::Block::validate), its parent is not a block of
    /// its board, or the update would put it below itself; and [`StoreError::NotFound`]
    /// if its board does not exist or a block with the identifier exists on another
    /// board.
    pub async fn insert_block(&self, block: &mut Block, user_id: &str) -> Result<(), StoreError> {
        self.insert_block_renumbering(block, user_id).await?;
        Ok(())
    }

    /// Inserts or updates every block as [`Store::insert_block`] does, all or none. A
    /// block may name another block of the same call as its parent, wherever in the
    /// list the two are.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidBlock`] for the first block that fails validation;
    /// nothing is written in that case.
    pub async fn insert_blocks(
        &self,
        blocks: &mut [Block],
        user_id: &str,
    ) -> Result<(), StoreError> {
        self.insert_blocks_renumbering(blocks, user_id).await?;
        Ok(())
    }

    /// Applies `patch` to the block with the given identifier and returns the updated
    /// block as stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such block and
    /// [`StoreError::InvalidBlock`] if the patched block fails validation.
    pub async fn patch_block(
        &self,
        block_id: &str,
        patch: &BlockPatch,
        user_id: &str,
    ) -> Result<Block, StoreError> {
        let (block, _) = self
            .patch_block_renumbering(block_id, patch, user_id, None)
            .await?;
        Ok(block)
    }

    /// Gives blocks of a board the bodies in `bodies` (by block identifier; `None` for
    /// none), all or none, as the rest of a write that made them: no one's change, so the
    /// blocks keep who changed them last and when, and a comment gets no version. An
    /// import points the images of the bodies it stored at the files it stored after them
    /// so. The files the blocks show are put down again.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board, or one of the blocks on it, is not
    /// there.
    pub async fn replace_bodies_as_written(
        &self,
        container_id: &str,
        bodies: Vec<(String, Option<Body>)>,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            if !containers::lock_container(scope, container_id).await? {
                return Err(StoreError::not_found(format_args!(
                    "board ID={container_id}"
                )));
            }
            for (block_id, body) in bodies {
                if let Some(body) = &body {
                    body.check_size()
                        .map_err(|source| StoreError::InvalidBody {
                            field: "body",
                            source,
                        })?;
                }
                let mut sql = scope.sql("UPDATE blocks SET updated_at = updated_at");
                push_body(&mut sql, body.as_ref(), BodyColumns::Assign)?;
                sql.push_bind(" WHERE id = ", Id(&block_id))
                    .push_bind(" AND container_id = ", Id(container_id));
                if scope.execute(sql).await? == 0 {
                    return Err(StoreError::not_found(format_args!(
                        "block ID={block_id} on board {container_id}"
                    )));
                }
                let block = get_block(scope, &block_id).await?;
                block_derived::refresh(scope, &block, Before::Unknown, NewBodyFiles::Recorded)
                    .await?;
            }
            Ok(())
        })
        .await
    }

    /// Applies each patch of `batch` to the block at the same position, all or none. The
    /// cards the patches' relation values name are checked once every patch is applied.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidContainersAndBlocks`] if the batch has more identifiers
    /// than patches, and otherwise the errors of [`Store::patch_block`].
    pub async fn patch_blocks(
        &self,
        batch: &BlockPatchBatch,
        user_id: &str,
    ) -> Result<(), StoreError> {
        self.patch_blocks_renumbering(batch, user_id).await?;
        Ok(())
    }
}

/// Whether the block `block_id` is `ancestor_id` or below it, at any depth.
async fn is_below(
    scope: &mut Scope<'_>,
    block_id: &str,
    ancestor_id: &str,
) -> Result<bool, StoreError> {
    // `UNION` and not `UNION ALL`: it also ends the walk if parents ever form a cycle.
    let mut sql = scope
        .sql("WITH RECURSIVE up(id, parent_id) AS (SELECT id, parent_id FROM blocks WHERE id = ");
    sql.bind(Id(block_id))
        .push(
            " UNION SELECT b.id, b.parent_id FROM blocks AS b JOIN up ON b.id = up.parent_id) \
             SELECT 1 FROM up WHERE id = ",
        )
        .bind(Id(ancestor_id));
    scope.exists(sql).await
}

pub(crate) async fn insert_block(
    scope: &mut Scope<'_>,
    block: &mut Block,
    user_id: &str,
) -> Result<(), StoreError> {
    let how = Written {
        new_files: NewBodyFiles::Recorded,
        body_write: BodyWrite::Whole,
        telling: Telling::of(scope),
    };
    let named = insert_block_at(scope, block, user_id, None, how).await?;
    // The next card of one it completes may have numbered the board anew.
    card_room::refresh_renumbered(scope, std::slice::from_mut(block)).await?;
    card_values::check_named_cards(scope, &named).await
}

/// Info about the parent of `block`, `None` for a block directly on its container.
/// Asked before the block is written, so that a parent that is none, or another
/// board's, is the request's mistake and not a constraint the database reports.
async fn info_of_parent(
    scope: &mut Scope<'_>,
    block: &Block,
) -> Result<Option<ParentInfo>, StoreError> {
    if block.parent_id.is_empty() {
        return Ok(None);
    }
    if block.parent_id == block.id {
        let source = if block.block_type == BlockType::Card {
            BlockError::ParentBelowBlock
        } else {
            BlockError::ParentNotOnContainer
        };
        return Err(StoreError::InvalidBlock {
            id: block.id.clone(),
            source,
        });
    }
    let found = card_hierarchy::parent_on_container(scope, &block.parent_id, &block.container_id);
    found
        .await?
        .ok_or_else(|| StoreError::InvalidBlock {
            id: block.id.clone(),
            source: BlockError::ParentNotOnContainer,
        })
        .map(Some)
}

/// Stores a block as created or changed at `at`, or now, once its board is held, if
/// that is `None`. The files its body names newly are asked, the versions of a card's
/// body kept, and the people it newly names told as `how` says. Returns the cards its
/// relation values newly name, which the caller asks for once the write is stored
/// ([`card_values::check_named_cards`]).
pub(crate) async fn insert_block_at(
    scope: &mut Scope<'_>,
    block: &mut Block,
    user_id: &str,
    at: Option<i64>,
    how: Written<'_>,
) -> Result<Vec<NamedCards>, StoreError> {
    let mut rooms = CardRooms::default();
    let actor = BlockActor::same(user_id);
    insert_block_among(scope, block, actor, at, how, &mut rooms, Posting::Each).await
}

/// Stores a block as [`insert_block_at`] does, one of many blocks of one write: the room
/// of a board for the cards they add is read once, in `rooms`. A new card or comment is
/// posted to the webhooks as `posting` says.
pub(crate) async fn insert_block_among(
    scope: &mut Scope<'_>,
    block: &mut Block,
    actor: BlockActor<'_>,
    at: Option<i64>,
    how: Written<'_>,
    rooms: &mut CardRooms,
    posting: Posting,
) -> Result<Vec<NamedCards>, StoreError> {
    insert_block_inner(scope, block, actor, at, how, None, rooms, posting).await
}

#[expect(
    clippy::too_many_arguments,
    reason = "what one write of a block is, beside the block: its writer, time, way, board, \
              room and webhooks"
)]
pub(super) async fn insert_block_inner(
    scope: &mut Scope<'_>,
    block: &mut Block,
    actor: BlockActor<'_>,
    at: Option<i64>,
    how: Written<'_>,
    preloaded: Option<(ContainerKind, Block)>,
    rooms: &mut CardRooms,
    posting: Posting,
) -> Result<Vec<NamedCards>, StoreError> {
    let invalid = |block: &Block, source| StoreError::InvalidBlock {
        id: block.id.clone(),
        source,
    };
    block.validate().map_err(|source| invalid(block, source))?;
    let (kind, existing) = if let Some((kind, existing)) = preloaded {
        (kind, Some(existing))
    } else {
        // One writer per board at a time, from before anything is read: the parent
        // that is found below is still there when the block is stored.
        let Some(kind) = containers::lock_container_of_kind(scope, &block.container_id).await?
        else {
            return Err(StoreError::not_found(format_args!(
                "board ID={} of block {}",
                block.container_id, block.id
            )));
        };
        let existing = find_block(scope, &block.id).await?;
        (kind, existing)
    };
    let parent = info_of_parent(scope, block).await?;
    if let Some(before) = &existing
        && block.block_type != before.block_type
    {
        return Err(invalid(block, BlockError::TypeChanges));
    }
    let parent_type = parent.as_ref().map(|info| &info.block_type);
    let now = at.unwrap_or_else(|| scope.now_millis());
    block.updated_at = now;
    block.deleted_at = None;
    actor.modified_by.clone_into(&mut block.modified_by);

    page_places::check(block, kind, parent_type)?;
    comment_places::check(block, parent_type, existing.as_ref())?;
    comment_places::sign(block, existing.as_ref(), scope.agent(), scope.rule());
    // Checked before card hierarchy rules so moving onto a descendant reports `ParentBelowBlock`.
    if let Some(before) = &existing
        && !block.parent_id.is_empty()
        && block.parent_id != before.parent_id
        && is_below(scope, &block.parent_id, &block.id).await?
    {
        return Err(invalid(block, BlockError::ParentBelowBlock));
    }
    card_hierarchy::check_write(scope, block, kind, parent.as_ref(), existing.as_ref()).await?;
    let named = card_values::check_written(scope, block, existing.as_ref()).await?;
    card_numbers::number_written(scope, block, existing.as_ref()).await?;
    if let Some(stored) = &existing {
        card_room::keep_stored_order(block, stored);
    }
    if card_room::adds_card(block, existing.as_ref()) {
        rooms.take(scope, block).await?;
    }
    let modifier = actor.modified_by;
    if let Some(existing) = &existing {
        write::update_existing_block_row(scope, existing, block, modifier, now, how, rooms).await?;
    } else {
        actor.created_by.clone_into(&mut block.created_by);
        block.created_at = now;
        block.edited_at = 0;
        crate::journals::stamp_entry_body_time(block, None);
        crate::card_recurrence::settle_new(scope, block, how.telling).await?;
        insert_block_row(scope, block, how.new_files).await?;
        crate::card_events::note_created(scope, block, modifier).await?;
        let made = std::slice::from_ref(block);
        crate::webhook_outbox::note_made(scope, made, modifier, posting).await?;
        notification_noting::note_named(scope, block, None, modifier, how.telling).await?;
    }
    board_automations::note_written(scope, kind, existing.as_ref(), block, how.telling);
    Ok(named)
}
