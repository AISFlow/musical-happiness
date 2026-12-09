//! Block row persistence, batch parent ordering, and single-roundtrip block patching.

use std::collections::BTreeSet;

use fvoci_model::Container;

use super::{
    BLOCK_COLUMNS, BODY_SUMMARY_COLUMNS, BODY_VERSION, Before, Block, BlockPatch, Body, BodyWrite,
    CardRooms, HashSet, Id, NewBodyFiles, OptId, Param, Scope, Sql, StoreError, Telling, Written,
    block_derived, body_versions, card_hierarchy, card_numbers, card_room, card_values,
    comment_versions, containers, find_container_id, get_block, insert_block_among,
    insert_block_inner, notification_noting,
};
use crate::containers_and_blocks::{StreamAbort, StreamBatch};
use crate::db::Time;
use crate::members;
use crate::webhook_outbox::{self, Posting};

/// Stores the change of `existing` to `block`. Where the change completes a card that
/// repeats, its next card is stored on the board too, by another way than `rooms`, which
/// then reads the board's room again.
pub(super) async fn update_existing_block_row(
    scope: &mut Scope<'_>,
    existing: &Block,
    block: &mut Block,
    user_id: &str,
    now: i64,
    how: Written<'_>,
    rooms: &mut CardRooms,
) -> Result<(), StoreError> {
    // Every change of a block moves its `updatedAt` on, also within one millisecond
    // and when the clock steps back: a writer that read the block before this
    // change is told so (`readAt`). The stored `created_by` column is left untouched
    // in SQL while leaving the caller's in-memory `block.created_by` field as passed.
    block.created_at = existing.created_at;
    block.updated_at = now.max(existing.updated_at.saturating_add(1));
    crate::diaries::stamp_entry_body_time(block, Some(existing));
    let next =
        crate::card_recurrence::settle_change(scope, existing, block, how.telling, user_id).await?;
    // A block stays on its board: the update is keyed by the board too, and a block
    // of that identifier on another board is not this block.
    let mut sql = scope.sql("UPDATE blocks SET ");
    sql.push_bind("parent_id = ", OptId(&block.parent_id))
        .push_bind(", modified_by = ", OptId(&block.modified_by))
        .push_bind(", title = ", &block.title)
        .push_bind(", fields = ", Param::jsonb(&block.fields)?)
        .push_bind(", number = ", card_numbers::number_param(block.number))
        .push_bind(", updated_at = ", Time(block.updated_at));
    push_body(&mut sql, block.body.as_ref(), BodyColumns::Assign)?;
    sql.push_bind(" WHERE id = ", Id(&block.id))
        .push_bind(" AND container_id = ", Id(&block.container_id));
    if scope.execute(sql).await? == 0 {
        return Err(StoreError::not_found(format_args!(
            "block ID={} on board {}",
            block.id, block.container_id
        )));
    }
    block.edited_at = if comment_versions::record_change(scope, existing, block, user_id).await? {
        block.updated_at
    } else {
        existing.edited_at
    };
    // Before the files are put down: what the body before showed is still shown
    // by its version.
    body_versions::record_change(scope, existing, block, user_id, how.body_write).await?;
    block_derived::refresh(scope, block, Before::Stored(existing), how.new_files).await?;
    crate::card_events::note_changes(scope, existing, block, user_id, how.telling).await?;
    crate::webhook_outbox::note_changed(scope, existing, block, user_id).await?;
    if let Some(next) = next {
        Box::pin(crate::card_recurrence::make_next(
            scope, block, next, user_id,
        ))
        .await?;
        rooms.forget(&block.container_id);
    }
    notification_noting::note_named(scope, block, Some(existing), user_id, how.telling).await
}

/// Inserts a block row with every column as `block` has it. For a new block, and for
/// one that comes back from the trash; its body's files are asked as `new_files` says.
pub(crate) async fn insert_block_row(
    scope: &mut Scope<'_>,
    block: &Block,
    new_files: NewBodyFiles,
) -> Result<(), StoreError> {
    let mut sql = scope.sql([
        "INSERT INTO blocks (",
        BLOCK_COLUMNS,
        ", ",
        BODY_SUMMARY_COLUMNS,
        ") VALUES (",
    ]);
    sql.bind(Id(&block.id))
        .push_bind(", ", OptId(&block.parent_id))
        .push_bind(", ", OptId(&block.created_by))
        .push_bind(", ", OptId(&block.modified_by))
        .push_bind(", ", block.block_type.as_str())
        .push_bind(", ", &block.title)
        .push_bind(", ", Param::jsonb(&block.fields)?)
        .push_bind(", ", Time(block.created_at))
        .push_bind(", ", Time(block.updated_at))
        .push_bind(", ", Id(&block.container_id))
        .push_bind(", ", card_numbers::number_param(block.number));
    push_body(&mut sql, block.body.as_ref(), BodyColumns::List)?;
    sql.push(")");
    scope.execute(sql).await?;
    block_derived::refresh(scope, block, Before::Absent, new_files).await
}

/// How [`push_body`] writes the body's columns.
#[derive(Debug, Clone, Copy)]
pub(super) enum BodyColumns {
    /// As `, column = value` for an `UPDATE`.
    Assign,
    /// As `, value` in the order of [`BLOCK_COLUMNS`]' `body` and then
    /// [`BODY_SUMMARY_COLUMNS`], for an `INSERT`.
    List,
}

/// Appends the body and what is worked out from it (`body_version`, `body_text`,
/// `body_tasks_total`, `body_tasks_done`, `body_first_image`).
pub(super) fn push_body(
    sql: &mut Sql,
    body: Option<&Body>,
    how: BodyColumns,
) -> Result<(), StoreError> {
    let tasks = body.map_or_default(Body::tasks);
    let first_image = body.and_then(Body::first_image_file_id).map(str::to_owned);
    let values = [
        (", body = ", Param::opt_jsonb(body.map(Body::document))?),
        (
            ", body_version = ",
            Param::OptInt(body.map(|_| BODY_VERSION)),
        ),
        (", body_text = ", Param::OptText(body.map(Body::text))),
        (", body_tasks_total = ", Param::Int(i64::from(tasks.total))),
        (", body_tasks_done = ", Param::Int(i64::from(tasks.done))),
        (", body_first_image = ", Param::OptText(first_image)),
    ];
    for (assign, value) in values {
        match how {
            BodyColumns::Assign => sql.push_bind(assign, value),
            BodyColumns::List => sql.push_bind(", ", value),
        };
    }
    Ok(())
}

/// Who is recorded as a new block's creator versus the authenticated caller who wrote it
/// (`modified_by`, `card_events.actor_id`, webhooks, notifications).
#[derive(Debug, Clone, Copy)]
pub(crate) struct BlockActor<'a> {
    pub(crate) created_by: &'a str,
    pub(crate) modified_by: &'a str,
}

impl<'a> BlockActor<'a> {
    pub(crate) const fn same(user_id: &'a str) -> Self {
        Self {
            created_by: user_id,
            modified_by: user_id,
        }
    }
}

/// Whether [`store_blocks`] stamps `user_id` on every block or preserves non-empty
/// workspace-validated `block.created_by` values from an author-mapped migration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockCreators {
    Caller,
    Prevalidated,
}

/// Stores `blocks` as [`crate::Store::insert_blocks`] describes, each as it is stored
/// when the write ends, its place too.
pub(crate) async fn insert_blocks(
    scope: &mut Scope<'_>,
    blocks: &mut [Block],
    user_id: &str,
    new_files: NewBodyFiles,
    telling: Telling,
) -> Result<(), StoreError> {
    store_blocks(
        scope,
        blocks,
        user_id,
        (new_files, telling),
        Posting::Each,
        BlockCreators::Caller,
    )
    .await
}

/// Stores `blocks` as [`insert_blocks`] does, posted to the webhooks as `posting` says:
/// one by one, or not at all for those made with their board (a copy's, a template's, an
/// archive's).
pub(crate) async fn store_blocks(
    scope: &mut Scope<'_>,
    blocks: &mut [Block],
    user_id: &str,
    (new_files, telling): (NewBodyFiles, Telling),
    posting: Posting,
    creators: BlockCreators,
) -> Result<(), StoreError> {
    for block in blocks.iter() {
        block
            .validate()
            .map_err(|source| StoreError::InvalidBlock {
                id: block.id.clone(),
                source,
            })?;
    }
    card_hierarchy::check_batch_cycles(blocks)?;
    containers::lock_containers(
        scope,
        blocks.iter().map(|block| block.container_id.as_str()),
    )
    .await?;
    let now = scope.now_millis();
    let mut named = Vec::new();
    let mut rooms = CardRooms::default();
    let holding = webhook_outbox::hold_changes(scope);
    for index in parents_first(blocks) {
        let block = &mut blocks[index];
        let creator = if creators == BlockCreators::Prevalidated && !block.created_by.is_empty() {
            block.created_by.clone()
        } else {
            user_id.to_owned()
        };
        let actor = BlockActor {
            created_by: &creator,
            modified_by: user_id,
        };
        named.extend(
            insert_block_among(
                scope,
                block,
                actor,
                Some(now),
                Written {
                    new_files,
                    body_write: BodyWrite::Whole,
                    telling,
                },
                &mut rooms,
                posting,
            )
            .await?,
        );
    }
    webhook_outbox::note_held_changes(scope, holding).await?;
    // A card added after others of the write may have numbered them anew.
    card_room::refresh_renumbered(scope, blocks).await?;
    card_values::check_named_cards(scope, &named).await
}

/// Inserts streamed block batches inside an active `create_containers` transaction,
/// keeping `user_id` as `modified_by`/event actor and collecting preserved block creators
/// for in-transaction workspace membership verification.
pub(crate) async fn stream_block_batches<E>(
    scope: &mut Scope<'_>,
    containers: &[Container],
    user_id: &str,
    (new_files, creators): (NewBodyFiles, BlockCreators),
    mut batches: tokio::sync::mpsc::Receiver<StreamBatch<E>>,
    mapped_authors: &mut BTreeSet<(String, String)>,
    abort: &mut Option<StreamAbort<E>>,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let mut named = Vec::new();
    let mut finished = false;
    let mut rooms = CardRooms::default();
    while let Some(next) = batches.recv().await {
        let mut batch = match next {
            StreamBatch::Batch(batch) => batch,
            StreamBatch::Done => {
                finished = true;
                break;
            }
            StreamBatch::Err(error) => {
                *abort = Some(StreamAbort::Producer(error));
                return Err(StoreError::NoRows);
            }
        };
        if batch.is_empty() {
            continue;
        }
        for block in &batch {
            block
                .validate()
                .map_err(|source| StoreError::InvalidBlock {
                    id: block.id.clone(),
                    source,
                })?;
        }
        if creators == BlockCreators::Prevalidated {
            let mut batch_authors = BTreeSet::new();
            members::collect_mapped_authors(containers, &batch, user_id, &mut batch_authors);
            for (ws, uid) in batch_authors {
                if mapped_authors.insert((ws.clone(), uid.clone())) {
                    members::check_mapped_author(scope, &ws, &uid).await?;
                }
            }
        }
        for index in parents_first(&batch) {
            let block = &mut batch[index];
            let creator = if creators == BlockCreators::Prevalidated && !block.created_by.is_empty()
            {
                block.created_by.clone()
            } else {
                user_id.to_owned()
            };
            let actor = BlockActor {
                created_by: &creator,
                modified_by: user_id,
            };
            named.extend(
                insert_block_among(
                    scope,
                    block,
                    actor,
                    Some(now),
                    Written {
                        new_files,
                        body_write: BodyWrite::Whole,
                        telling: Telling::Nobody,
                    },
                    &mut rooms,
                    Posting::WithTheirBoard,
                )
                .await?,
            );
        }
    }
    if !finished {
        *abort = Some(StreamAbort::Incomplete);
        return Err(StoreError::NoRows);
    }
    card_values::check_named_cards(scope, &named).await
}

/// The positions of the blocks in an order in which every block comes after its parent,
/// if the parent is among them. Blocks that are in a cycle of parents come last, in the
/// order they were given; they have no order that would work.
pub(crate) fn parents_first(blocks: &[Block]) -> Vec<usize> {
    let position: std::collections::HashMap<&str, usize> = blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (block.id.as_str(), index))
        .collect();
    let mut placed: HashSet<usize> = HashSet::with_capacity(blocks.len());
    let mut order = Vec::with_capacity(blocks.len());
    loop {
        let before = order.len();
        for (index, block) in blocks.iter().enumerate() {
            if placed.contains(&index) {
                continue;
            }
            let waits_for_parent = position
                .get(block.parent_id.as_str())
                .is_some_and(|parent| *parent != index && !placed.contains(parent));
            if !waits_for_parent {
                placed.insert(index);
                order.push(index);
            }
        }
        if order.len() == blocks.len() {
            return order;
        }
        if order.len() == before {
            order.extend((0..blocks.len()).filter(|index| !placed.contains(index)));
            return order;
        }
    }
}

/// `existing` as `patch` leaves it, checked as a whole as the write of it checks it
/// ([`Block::validate`]): what a patch of a block makes of it, before anything is
/// read. The rules of a board ask it of a card before they write it.
///
/// # Errors
///
/// Returns [`StoreError::InvalidBlock`] if the block it leaves fails validation.
pub(crate) fn patched(existing: &Block, patch: &BlockPatch) -> Result<Block, StoreError> {
    let mut block = existing.clone();
    block.drop_malformed_fields();
    patch.apply(&mut block);
    block
        .validate()
        .map_err(|source| StoreError::InvalidBlock {
            id: block.id.clone(),
            source,
        })?;
    Ok(block)
}

/// Applies a patch to a block and returns the updated block; the versions of a card's
/// body are kept as `body_write` says, and the people the patched block newly names told
/// as `telling` says.
pub(crate) async fn patch_block(
    scope: &mut Scope<'_>,
    block_id: &str,
    patch: &BlockPatch,
    user_id: &str,
    body_write: BodyWrite<'_>,
    telling: Telling,
) -> Result<Block, StoreError> {
    let (block, named) =
        patch_block_naming(scope, block_id, patch, user_id, body_write, telling).await?;
    card_values::check_named_cards(scope, &named).await?;
    Ok(block)
}

/// Applies a patch to a block as [`patch_block`] does, and returns with it the cards its
/// relation values newly name, unchecked: a write of several cards checks them once
/// every card is written ([`card_values::check_named_cards`]), so that a Gantt
/// dependency turned around by two of its cards closes no cycle between the two.
pub(crate) async fn patch_block_naming(
    scope: &mut Scope<'_>,
    block_id: &str,
    patch: &BlockPatch,
    user_id: &str,
    body_write: BodyWrite<'_>,
    telling: Telling,
) -> Result<(Block, Vec<card_values::NamedCards>), StoreError> {
    let container_id = find_container_id(scope, block_id)
        .await?
        .ok_or_else(|| StoreError::not_found(format_args!("block ID={block_id}")))?;
    let Some(kind) = containers::lock_container_of_kind(scope, &container_id).await? else {
        return Err(StoreError::not_found(format_args!(
            "board ID={container_id} of block {block_id}"
        )));
    };
    let existing = get_block(scope, block_id).await?;
    let (min_read_at, stored_updated_at) = crate::diaries::read_at_window(&existing);
    let mut block = patched(&existing, patch)?;
    if let Some(read_at) = patch.read_at
        && !(min_read_at..=stored_updated_at).contains(&read_at)
    {
        return Err(StoreError::Stale {
            id: block.id,
            read_at,
            updated_at: stored_updated_at,
        });
    }
    let how = Written {
        new_files: NewBodyFiles::Recorded,
        body_write,
        telling,
    };
    let named = insert_block_inner(
        scope,
        &mut block,
        BlockActor::same(user_id),
        None,
        how,
        Some((kind, existing)),
        &mut CardRooms::default(),
        Posting::Each,
    )
    .await?;
    Ok((block, named))
}

/// The most blocks whose times one statement of [`keep_times`] writes: three placeholders
/// each, far under the 65,535 a statement of PostgreSQL may have.
const TIMES_PER_STATEMENT: usize = 1_000;

/// When a block was made and last changed where it came from, in milliseconds since the
/// Unix epoch.
#[derive(Debug, Clone, Copy)]
struct CameWith<'a> {
    id: &'a str,
    created_at: i64,
    updated_at: i64,
}

impl crate::Store {
    /// Makes the boards and blocks of `made`, with `files` committed beforehand, as
    /// [`crate::Store::create_containers`] does them, and in the same transaction gives
    /// each block that came with a time of its own (`created_at`, as the notes of an
    /// export do) the times it came with, held to what can be: neither after the
    /// transaction's time nor changed before made. The blocks of `made` are left with the
    /// times stored.
    ///
    /// # Errors
    ///
    /// The errors of [`crate::Store::create_containers`], and
    /// [`StoreError::TimeOutOfRange`] for a time PostgreSQL does not hold; nothing is made
    /// then.
    pub async fn create_containers_keeping_times(
        &self,
        made: &mut fvoci_model::ContainersAndBlocks,
        files: &[fvoci_model::FileRecord],
        user_id: &str,
    ) -> Result<Vec<fvoci_model::ContainerMember>, StoreError> {
        for file in files {
            crate::files::check_new_path(&file.path)?;
        }
        let came_with: Vec<(String, i64, i64)> = made
            .blocks
            .iter()
            .filter(|block| block.created_at > 0)
            .map(|block| (block.id.clone(), block.created_at, block.updated_at))
            .collect();
        let (members, now) = self
            .transaction(async |scope| {
                let new = crate::NewContainers::whole(made).recording_committed_blobs(files);
                let members =
                    crate::containers_and_blocks::create_whole(scope, new, user_id).await?;
                let now = scope.now_millis();
                let times = came_with.iter().map(|(id, created_at, updated_at)| {
                    let created_at = (*created_at).min(now);
                    let updated_at = (*updated_at).clamp(created_at, now);
                    CameWith {
                        id,
                        created_at,
                        updated_at,
                    }
                });
                keep_times(scope, &times.collect::<Vec<_>>()).await?;
                Ok((members, now))
            })
            .await?;
        let came: std::collections::HashMap<&str, (i64, i64)> = came_with
            .iter()
            .map(|(id, created_at, updated_at)| (id.as_str(), (*created_at, *updated_at)))
            .collect();
        for block in &mut made.blocks {
            if let Some(&(created_at, updated_at)) = came.get(block.id.as_str()) {
                block.created_at = created_at.min(now);
                block.updated_at = updated_at.clamp(block.created_at, now);
            }
        }
        Ok(members)
    }
}

/// Writes over the times of the blocks of `times` the times they came with.
async fn keep_times(scope: &mut Scope<'_>, times: &[CameWith<'_>]) -> Result<(), StoreError> {
    for chunk in times.chunks(TIMES_PER_STATEMENT) {
        let mut sql = scope.sql(
            "UPDATE blocks AS b SET created_at = v.created_at, updated_at = v.updated_at \
             FROM (VALUES ",
        );
        // When a block was made says nothing of who may see it.
        sql.changing_no_access();
        for (index, kept) in chunk.iter().enumerate() {
            sql.push(if index == 0 { "(" } else { ", (" })
                .bind(Id(kept.id))
                .push_bind("::uuid, ", Time(kept.created_at))
                .push_bind("::timestamptz, ", Time(kept.updated_at))
                .push("::timestamptz)");
        }
        sql.push(") AS v (id, created_at, updated_at) WHERE b.id = v.id");
        scope.execute(sql).await?;
    }
    Ok(())
}
