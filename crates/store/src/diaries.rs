//! Diaries: making one in the workspace of a user's own space, the entry of a day, the
//! days that have one, and the trash of a diary's entries.
//!
//! An entry is a block ([`BlockType::Entry`]) that says its day among its fields. The
//! table `diary_days` has that day beside the block, a row per entry that is among the
//! blocks: [`refresh`] puts it down wherever a block is stored (`block_derived`), and
//! it goes with its block by its key. What asks for the entries of a day, or for the
//! days that are written, reads those rows and not the diary's entries; and the key of
//! the table is what holds a diary to one entry a day, whatever stores an entry.

mod days;
mod places;

pub(crate) use days::refresh;
pub(crate) use places::{check_place, hold_place_of_deleted};

use fvoci_model::{
    Block, BlockError, BlockType, Body, BodyChange, Container, ContainerKind, ContainerMember,
    DeletedDiaryEntry, DiaryDate, DiaryEntryPatch, DiaryMaking, ENTRY_BODY_UPDATED_AT_FIELD,
    NewDiaryEntry, entry_date, entry_mood, is_empty_entry, new_id,
};
use serde_json::Value;

use crate::block_derived;
use crate::blocks::{self, Paging};
use crate::body_versions::BodyWrite;
use crate::db::Id;
use crate::notification_noting::Telling;
use crate::trash::{self, block_from_json, block_not_in_trash, take_blocks_out_of_trash};
use crate::{Store, StoreError, containers, org_admin, workspace_membership};
use days::entry_of_day;
use places::{check_room, oldest_diary};

/// What [`Store::create_diary`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct DiaryMade {
    /// The diary: the one made, or the oldest the space had.
    pub diary: Container,
    /// The membership of its maker, if it was made now.
    pub made: Option<ContainerMember>,
}

/// What [`Store::create_diary_entry`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryMade {
    /// The entry of the day: the one made, or the one the day had.
    pub entry: Block,
    /// Whether it was made now.
    pub made: bool,
}

impl Store {
    /// Makes `diary` in its workspace with `user_id` as its admin, as `making` says.
    /// The workspace is held from before its diaries are counted, so two made at once
    /// are counted one after the other.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such workspace in use, and
    /// [`StoreError::InvalidContainer`] if the container may not be stored as a diary,
    /// the workspace is not of a user's own space
    /// ([`ContainerError::DiaryOffOwnSpace`]), or the space has as many diaries as it
    /// may ([`ContainerError::TooManyDiaries`]).
    ///
    /// [`ContainerError::DiaryOffOwnSpace`]: fvoci_model::ContainerError::DiaryOffOwnSpace
    /// [`ContainerError::TooManyDiaries`]: fvoci_model::ContainerError::TooManyDiaries
    pub async fn create_diary(
        &self,
        mut diary: Container,
        user_id: &str,
        making: DiaryMaking,
    ) -> Result<DiaryMade, StoreError> {
        self.transaction(async |scope| {
            // The organization's first, as whatever holds a workspace takes them.
            org_admin::hold_organization_row(scope).await?;
            if !workspace_membership::hold_workspace(scope, &diary.workspace_id).await? {
                return Err(StoreError::not_found("workspace"));
            }
            if making == DiaryMaking::IfNone
                && let Some(oldest) = oldest_diary(scope, &diary.workspace_id).await?
            {
                return Ok(DiaryMade {
                    diary: oldest,
                    made: None,
                });
            }
            diary.kind = ContainerKind::Diary;
            let member =
                containers::insert_container_with_admin(scope, &mut diary, user_id).await?;
            Ok(DiaryMade {
                diary,
                made: Some(member),
            })
        })
        .await
    }

    /// Makes the entry of the day `date` of the diary as `new` says, unless the day has
    /// one: then that entry is answered as it is, and nothing of `new` is stored. The
    /// diary is held while the day is asked for, so of two entries made of one day at
    /// once one is made and the other request is answered with it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such diary, and
    /// [`StoreError::InvalidBlock`] if the diary has as many entries as `limit`
    /// ([`BlockError::TooManyEntries`]) or the entry may not be stored.
    pub async fn create_diary_entry(
        &self,
        diary_id: &str,
        date: DiaryDate,
        new: NewDiaryEntry,
        limit: u32,
        user_id: &str,
    ) -> Result<EntryMade, StoreError> {
        self.transaction(async |scope| {
            if containers::lock_container_of_kind(scope, diary_id).await?
                != Some(ContainerKind::Diary)
            {
                return Err(StoreError::not_found(format_args!("diary ID={diary_id}")));
            }
            if let Some(entry_id) = entry_of_day(scope, diary_id, &date.to_string()).await? {
                let entry = blocks::get_block(scope, &entry_id).await?;
                return Ok(EntryMade { entry, made: false });
            }
            let mut entry = Block {
                id: new_id(),
                container_id: diary_id.to_owned(),
                block_type: BlockType::Entry,
                title: date.to_string(),
                fields: new.into_fields(date),
                ..Block::default()
            };
            check_room(scope, &entry, limit).await?;
            blocks::insert_block(scope, &mut entry, user_id).await?;
            Ok(EntryMade { entry, made: true })
        })
        .await
    }

    /// The entries of the diary in the trash, the last deleted first and then by
    /// identifier: the page `paging` names, or every one without it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_deleted_diary_entries(
        &self,
        diary_id: &str,
        paging: Option<Paging>,
    ) -> Result<Vec<DeletedDiaryEntry>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT block, deleted_by, deleted_at FROM deleted_blocks WHERE container_id = ",
            );
            sql.bind(Id(diary_id))
                .push_bind(" AND block_type = ", BlockType::Entry.as_str())
                .push(" ORDER BY deleted_at DESC, id");
            sql.push_page(paging);
            let mut entries = Vec::new();
            for row in &scope.fetch_all(sql).await? {
                let block = match block_from_json(row, 0) {
                    Ok(block) => block,
                    Err(StoreError::Corrupt { column, reason }) => {
                        tracing::error!(
                            diary_id,
                            column,
                            %reason,
                            "skipping corrupt deleted diary entry in trash listing"
                        );
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                entries.push(DeletedDiaryEntry {
                    date: entry_date(&block).map_or_default(|date| date.to_string()),
                    mood: entry_mood(&block),
                    id: block.id,
                    deleted_at: row.time(2)?,
                    deleted_by: row.id(1)?,
                });
            }
            Ok(entries)
        })
        .await
    }

    /// Brings an entry of the diary back from the trash to its day, held to `limit`,
    /// and marks it as modified by `user_id` now. The diary is held while its days are
    /// asked for, so the day is still free when the entry is back on it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the trash of the diary has no such entry,
    /// [`StoreError::NotRestorable`] with [`BlockError::DayTaken`] if the day has an
    /// entry since, and [`StoreError::InvalidBlock`] with
    /// [`BlockError::TooManyEntries`] if the diary has as many entries as `limit`.
    pub async fn undelete_diary_entry(
        &self,
        diary_id: &str,
        entry_id: &str,
        limit: u32,
        _user_id: &str,
    ) -> Result<Block, StoreError> {
        self.transaction(async |scope| {
            // The diary first, then the trash read under its lock.
            if containers::lock_container_of_kind(scope, diary_id).await?
                != Some(ContainerKind::Diary)
            {
                return Err(block_not_in_trash());
            }
            let mut sql = scope.sql("SELECT deletion_id, block FROM deleted_blocks WHERE id = ");
            sql.bind(Id(entry_id))
                .push_bind(" AND container_id = ", Id(diary_id));
            let row = scope
                .fetch_optional(sql)
                .await?
                .ok_or_else(block_not_in_trash)?;
            let entry = block_from_json(&row, 1)?;
            if entry.block_type != BlockType::Entry {
                return Err(block_not_in_trash());
            }
            if let Some(date) = entry_date(&entry)
                && entry_of_day(scope, diary_id, &date.to_string())
                    .await?
                    .is_some()
            {
                return Err(StoreError::NotRestorable {
                    id: entry.id,
                    source: BlockError::DayTaken {
                        date: date.to_string(),
                    },
                });
            }
            check_room(scope, &entry, limit).await?;
            let now = scope.now_millis();
            let restored = take_blocks_out_of_trash(scope, &row.id(0)?, now, |block| {
                if block.block_type == BlockType::Entry {
                    block
                        .fields
                        .insert(ENTRY_BODY_UPDATED_AT_FIELD.to_owned(), Value::from(now));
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

    /// Applies `patch` to an entry of `diary_id` inside one transaction under the
    /// diary's lock. When `patch.append_body` is present, its blocks are appended to
    /// the entry's current body and validated against the body limits before writing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the diary or entry does not exist,
    /// [`StoreError::InvalidBody`] if appending exceeds body limits,
    /// [`StoreError::Stale`] if `read_at` predates the last body change, and the
    /// errors of [`Store::patch_block`].
    pub async fn patch_diary_entry(
        &self,
        diary_id: &str,
        entry_id: &str,
        patch: &DiaryEntryPatch,
        user_id: &str,
    ) -> Result<Block, StoreError> {
        self.transaction(async |scope| {
            if containers::lock_container_of_kind(scope, diary_id).await?
                != Some(ContainerKind::Diary)
            {
                return Err(StoreError::not_found(format_args!("diary ID={diary_id}")));
            }
            let existing = blocks::get_block(scope, entry_id).await?;
            if existing.container_id != diary_id || existing.block_type != BlockType::Entry {
                return Err(StoreError::not_found(format_args!(
                    "entry ID={entry_id} on diary {diary_id}"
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
            blocks::patch_block(
                scope,
                entry_id,
                &block_patch,
                user_id,
                BodyWrite::Whole,
                telling,
            )
            .await
        })
        .await
    }

    /// Deletes an entry of `diary_id`. A completely empty entry (no body, no mood, no
    /// weather and no place) is removed for good without entering the trash; an entry
    /// with any content or metadata moves to the diary's trash so it can be restored.
    /// Returns whether an entry was deleted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn delete_diary_entry(
        &self,
        diary_id: &str,
        entry_id: &str,
        user_id: &str,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            if containers::lock_container_of_kind(scope, diary_id).await?
                != Some(ContainerKind::Diary)
            {
                return Ok(false);
            }
            let Some(block) = blocks::find_block(scope, entry_id).await? else {
                return Ok(false);
            };
            if block.container_id != diary_id || block.block_type != BlockType::Entry {
                return Ok(false);
            }
            if is_empty_entry(&block)
                && !crate::body_docs::has_unwritten_body(scope, entry_id).await?
            {
                let mut sql = scope.sql("DELETE FROM blocks WHERE id = ");
                sql.bind(Id(entry_id))
                    .push_bind(" AND container_id = ", Id(diary_id));
                scope.execute(sql).await?;
                block_derived::forget_block(scope, entry_id, diary_id).await?;
                return Ok(true);
            }
            let deleted = trash::delete_block(scope, entry_id, user_id).await?;
            Ok(!deleted.is_empty())
        })
        .await
    }
}
