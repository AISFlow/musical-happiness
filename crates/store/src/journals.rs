//! Journals: reverse-chronological multi-entry logbooks (`ContainerKind::Journal`,
//! `BlockType::JournalEntry`) with keyset pagination, date/tag filtering, trash, and copy.

mod queries;

use fvoci_model::journal::{
    DeletedJournalEntry, JOURNAL_BODY_UPDATED_AT_FIELD, ValidatedJournalEntryPatch,
    ValidatedNewJournalEntry, journal_entry_body_updated_at, journal_entry_recorded_at,
    journal_entry_tags,
};
use fvoci_model::{
    Block, BlockError, BlockType, Body, BodyChange, ContainerKind, ContainerMember,
    ContainersAndBlocks, DuplicateAs, ENTRY_BODY_UPDATED_AT_FIELD, entry_body_updated_at, new_id,
};
use serde_json::Value;

use crate::block_derived::Refreshing;
use crate::blocks::{self, CopyChanges, CopyTitles, Paging};
use crate::body_versions::{AgentOfHandle, BodyWrite, ByAgent};
use crate::containers_and_blocks::duplicate_container;
use crate::db::{Id, Scope, Time};
use crate::notification_noting::Telling;
use crate::trash::{self, block_from_json, block_not_in_trash, take_blocks_out_of_trash};
use crate::{Store, StoreError, containers};

pub use fvoci_model::journal::JournalEntryFilter;

impl Store {
    /// Creates a new [`BlockType::JournalEntry`] on `journal_id` under its container lock.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `journal_id` is not a live journal, and
    /// [`StoreError::InvalidBlock`] if the journal reached `limit` or validation fails.
    pub async fn create_journal_entry(
        &self,
        journal_id: &str,
        new: ValidatedNewJournalEntry,
        limit: u32,
        user_id: &str,
    ) -> Result<Block, StoreError> {
        self.transaction(async |scope| {
            if containers::lock_container_of_kind(scope, journal_id).await?
                != Some(ContainerKind::Journal)
            {
                return Err(StoreError::not_found(format_args!(
                    "journal ID={journal_id}"
                )));
            }
            let fields = new.fields();
            let mut entry = Block {
                id: new_id(),
                container_id: journal_id.to_owned(),
                block_type: BlockType::JournalEntry,
                title: new.title,
                fields,
                body: new.body,
                ..Block::default()
            };
            check_room(scope, &entry.id, journal_id, limit).await?;
            blocks::insert_block(scope, &mut entry, user_id).await?;
            Ok(entry)
        })
        .await
    }

    /// Applies `patch` to an entry of `journal_id` inside one transaction under the
    /// journal's lock. Supports both whole-body writes and transactional `appendBody`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the journal or entry does not exist,
    /// [`StoreError::InvalidBody`] if appending exceeds body limits,
    /// [`StoreError::Stale`] if `read_at` predates the last body change, and the errors
    /// of [`Store::patch_block`].
    pub async fn patch_journal_entry(
        &self,
        journal_id: &str,
        entry_id: &str,
        patch: &ValidatedJournalEntryPatch,
        user_id: &str,
        agent: Option<ByAgent<'_>>,
    ) -> Result<Block, StoreError> {
        let by_agent_store = match agent {
            Some(by) if self.agent.is_none() => Some(self.by_agent(by)),
            _ => None,
        };
        let store = by_agent_store.as_ref().unwrap_or(self);
        let body_write = agent
            .or_else(|| self.agent.as_deref().map(AgentOfHandle::by))
            .map_or(BodyWrite::Whole, BodyWrite::ByAgent);
        store
            .transaction(async |scope| {
                if containers::lock_container_of_kind(scope, journal_id).await?
                    != Some(ContainerKind::Journal)
                {
                    return Err(StoreError::not_found(format_args!(
                        "journal ID={journal_id}"
                    )));
                }
                let existing = blocks::get_block(scope, entry_id).await?;
                if existing.container_id != journal_id
                    || existing.block_type != BlockType::JournalEntry
                {
                    return Err(StoreError::not_found(format_args!(
                        "journal entry ID={entry_id} on journal {journal_id}"
                    )));
                }
                let mut block_patch = patch.clone().into_block_patch();
                if let Some(extra) = patch.append_body.clone() {
                    let combined =
                        Body::append_to(existing.body.as_ref(), extra).map_err(|source| {
                            StoreError::InvalidBody {
                                field: "appendBody",
                                source,
                            }
                        })?;
                    block_patch.body = BodyChange::Set(combined);
                }
                let telling = Telling::of(scope);
                blocks::patch_block(scope, entry_id, &block_patch, user_id, body_write, telling)
                    .await
            })
            .await
    }

    /// Moves a journal entry to the journal's trash. Returns whether an entry was deleted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn delete_journal_entry(
        &self,
        journal_id: &str,
        entry_id: &str,
        user_id: &str,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            if containers::lock_container_of_kind(scope, journal_id).await?
                != Some(ContainerKind::Journal)
            {
                return Ok(false);
            }
            let Some(block) = blocks::find_block(scope, entry_id).await? else {
                return Ok(false);
            };
            if block.container_id != journal_id || block.block_type != BlockType::JournalEntry {
                return Ok(false);
            }
            let deleted = trash::delete_block(scope, entry_id, user_id).await?;
            Ok(!deleted.is_empty())
        })
        .await
    }

    /// Lists deleted journal entries in `journal_id`'s trash, most recently deleted first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_deleted_journal_entries(
        &self,
        journal_id: &str,
        paging: Option<Paging>,
    ) -> Result<Vec<DeletedJournalEntry>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT block, deleted_by, deleted_at FROM deleted_blocks WHERE container_id = ",
            );
            sql.bind(Id(journal_id))
                .push_bind(" AND block_type = ", BlockType::JournalEntry.as_str())
                .push(" ORDER BY deleted_at DESC, id");
            sql.push_page(paging);
            let mut entries = Vec::new();
            for row in &scope.fetch_all(sql).await? {
                let block = match block_from_json(row, 0) {
                    Ok(block) => block,
                    Err(StoreError::Corrupt { column, reason }) => {
                        tracing::error!(
                            journal_id,
                            column,
                            %reason,
                            "skipping corrupt deleted journal entry in trash listing"
                        );
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                entries.push(DeletedJournalEntry {
                    recorded_at: journal_entry_recorded_at(&block),
                    tags: journal_entry_tags(&block),
                    title: block.title,
                    id: block.id,
                    deleted_at: row.time(2)?,
                    deleted_by: row.id(1)?,
                });
            }
            Ok(entries)
        })
        .await
    }

    /// Restores a deleted entry of `journal_id` from the trash, enforcing `limit`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the entry is not in the journal's trash, and
    /// [`StoreError::InvalidBlock`] if the journal reached `limit`.
    pub async fn undelete_journal_entry(
        &self,
        journal_id: &str,
        entry_id: &str,
        limit: u32,
        user_id: &str,
    ) -> Result<Block, StoreError> {
        self.transaction(async |scope| {
            if containers::lock_container_of_kind(scope, journal_id).await?
                != Some(ContainerKind::Journal)
            {
                return Err(block_not_in_trash());
            }
            let mut sql = scope.sql("SELECT deletion_id, block FROM deleted_blocks WHERE id = ");
            sql.bind(Id(entry_id))
                .push_bind(" AND container_id = ", Id(journal_id));
            let row = scope
                .fetch_optional(sql)
                .await?
                .ok_or_else(block_not_in_trash)?;
            let entry = block_from_json(&row, 1)?;
            if entry.block_type != BlockType::JournalEntry {
                return Err(block_not_in_trash());
            }
            check_room(scope, &entry.id, journal_id, limit).await?;
            let now = scope.now_millis();
            let restored = take_blocks_out_of_trash(scope, &row.id(0)?, user_id, now, |block| {
                if block.block_type == BlockType::JournalEntry {
                    block
                        .fields
                        .insert(JOURNAL_BODY_UPDATED_AT_FIELD.to_owned(), Value::from(now));
                }
            })
            .await?;
            restored
                .into_iter()
                .find(|block| block.id == entry_id)
                .ok_or_else(block_not_in_trash)
        })
        .await
    }

    /// Copies a journal with all live entries into `to_workspace` (or the same workspace).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the journal or target workspace does not exist,
    /// or [`StoreError::InvalidBlock`] if the journal exceeds `limit`.
    pub async fn duplicate_journal(
        &self,
        journal_id: &str,
        user_id: &str,
        to_workspace: Option<&str>,
        limit: u32,
        titles: &CopyTitles,
    ) -> Result<(ContainersAndBlocks, Vec<ContainerMember>), StoreError> {
        self.transaction(async |scope| {
            if containers::lock_container_of_kind(scope, journal_id).await?
                != Some(ContainerKind::Journal)
            {
                return Err(StoreError::not_found(format_args!(
                    "journal ID={journal_id}"
                )));
            }
            let mut sql = scope
                .sql("SELECT CAST(COUNT(*) AS BIGINT) FROM journal_entries WHERE container_id = ");
            sql.bind(Id(journal_id));
            let count: i64 = scope.first(sql).await?.unwrap_or(0);
            if count > i64::from(limit) {
                return Err(StoreError::InvalidBlock {
                    id: journal_id.to_owned(),
                    source: BlockError::TooManyJournalEntries { limit },
                });
            }
            duplicate_container(
                scope,
                journal_id,
                user_id,
                to_workspace,
                DuplicateAs::Copy,
                titles,
                CopyChanges::default(),
            )
            .await
        })
        .await
    }
}

/// Stamps the server-managed body-change timestamp on diary and journal entry blocks so
/// metadata-only edits (`mood`, `tags`, `title`, `recordedAt`) never break body `readAt`.
pub(crate) fn stamp_entry_body_time(block: &mut Block, existing: Option<&Block>) {
    let field = match block.block_type {
        BlockType::Entry => ENTRY_BODY_UPDATED_AT_FIELD,
        BlockType::JournalEntry => JOURNAL_BODY_UPDATED_AT_FIELD,
        _ => return,
    };
    let body_at = match existing {
        Some(before) if block.body == before.body => match block.block_type {
            BlockType::Entry => entry_body_updated_at(before),
            BlockType::JournalEntry => journal_entry_body_updated_at(before),
            _ => block.updated_at,
        },
        Some(_) => block.updated_at,
        None => block.created_at,
    };
    block.fields.insert(field.to_owned(), Value::from(body_at));
}

/// Inclusive `(min_read_at, updated_at)` range accepted for conditional body writes.
pub(crate) fn read_at_window(block: &Block) -> (i64, i64) {
    match block.block_type {
        BlockType::Entry => (entry_body_updated_at(block), block.updated_at),
        BlockType::JournalEntry => (journal_entry_body_updated_at(block), block.updated_at),
        _ => (block.updated_at, block.updated_at),
    }
}

/// Synchronizes `journal_entries` and `journal_entry_tags` derived rows for `block`.
pub(crate) async fn refresh(
    scope: &mut Scope<'_>,
    block: &Block,
    _: Refreshing,
) -> Result<(), StoreError> {
    if block.block_type != BlockType::JournalEntry {
        return Ok(());
    }
    let recorded_at = journal_entry_recorded_at(block);
    let mut upsert =
        scope.sql("INSERT INTO journal_entries (container_id, entry_id, recorded_at) VALUES (");
    upsert
        .bind(Id(&block.container_id))
        .push_bind(", ", Id(&block.id))
        .push_bind(", ", Time(recorded_at))
        .push(") ON CONFLICT (org_id, entry_id) DO UPDATE SET recorded_at = EXCLUDED.recorded_at");
    scope.execute(upsert).await?;

    let mut desired = journal_entry_tags(block);
    desired.sort();
    desired.dedup();

    let mut current_sql = scope.sql("SELECT tag FROM journal_entry_tags WHERE entry_id = ");
    current_sql.bind(Id(&block.id)).push(" ORDER BY tag");
    let current: Vec<String> = scope.all(current_sql).await?;
    if current == desired {
        return Ok(());
    }
    if !current.is_empty() {
        let mut del = scope.sql("DELETE FROM journal_entry_tags WHERE entry_id = ");
        del.bind(Id(&block.id));
        scope.execute(del).await?;
    }
    if !desired.is_empty() {
        let mut ins =
            scope.sql("INSERT INTO journal_entry_tags (container_id, entry_id, tag) VALUES ");
        for (idx, tag) in desired.iter().enumerate() {
            if idx > 0 {
                ins.push(", ");
            }
            ins.push("(")
                .bind(Id(&block.container_id))
                .push_bind(", ", Id(&block.id))
                .push_bind(", ", tag)
                .push(")");
        }
        ins.push(" ON CONFLICT DO NOTHING");
        scope.execute(ins).await?;
    }
    Ok(())
}

async fn check_room(
    scope: &mut Scope<'_>,
    entry_id: &str,
    journal_id: &str,
    limit: u32,
) -> Result<(), StoreError> {
    let mut sql =
        scope.sql("SELECT CAST(COUNT(*) AS BIGINT) FROM journal_entries WHERE container_id = ");
    sql.bind(Id(journal_id));
    let entries: i64 = scope.first(sql).await?.unwrap_or(0);
    if entries >= i64::from(limit) {
        return Err(StoreError::InvalidBlock {
            id: entry_id.to_owned(),
            source: BlockError::TooManyJournalEntries { limit },
        });
    }
    Ok(())
}
