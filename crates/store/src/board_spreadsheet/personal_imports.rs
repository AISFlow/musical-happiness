//! Atomic board card appending (with iCalendar `UID` deduplication) and personal-space
//! diary entry + photo batch commits for external personal-productivity migrations.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    Block, BlockError, BlockPatch, BlockType, Body, BodyChange, CardPropertyDefinition, Container,
    ContainerError, ContainerKind, DiaryDate, DoneWhen, ENTRY_PLACE_FIELD, ENTRY_WEATHER_FIELD,
    FileRecord, NewDiaryEntry, OrgKind, new_id,
};
use serde_json::Value;

use crate::Store;
use crate::blocks::{self, Written, insert_new_cards};
use crate::body_versions::BodyWrite;
use crate::card_room;
use crate::containers;
use crate::db::{Id, Scope};
use crate::directory;
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::loose_objects::{self, BlobAccounting};
use crate::notification_noting::Telling;
use crate::webhook_outbox::Posting;

/// Field key stored in `blocks.fields` on cards imported from RFC 5545 `.ics` events.
pub const ICS_UID_FIELD: &str = "icsUid";

/// Planned card/block append onto an existing board, checked against its snapshot state.
#[derive(Debug, Clone)]
pub struct PersonalBoardPlan {
    /// Expected `card_properties` snapshot when the plan was constructed.
    pub expected_properties: Vec<CardPropertyDefinition>,
    /// Expected `due_date_property_id` snapshot.
    pub expected_due_date_property_id: Option<String>,
    /// Expected `done_when` snapshot.
    pub expected_done_when: Option<DoneWhen>,
    /// Updated `card_properties` after adding any missing properties/options.
    pub updated_properties: Vec<CardPropertyDefinition>,
    /// Updated `due_date_property_id` (set when recurring cards need board rules).
    pub updated_due_date_property_id: Option<String>,
    /// Updated `done_when` (set when recurring cards need board rules).
    pub updated_done_when: Option<DoneWhen>,
    /// Blocks to append (root cards, nested sub-cards, and card comments).
    pub blocks: Vec<Block>,
}

/// Outcome of attempting [`Store::append_personal_board_import`].
#[derive(Debug, Clone, PartialEq)]
pub enum PersonalBoardAppend {
    /// Blocks and optional board property updates were committed atomically.
    Stored(Box<PersonalBoardAppended>),
    /// Board properties or rules changed concurrently; replan against this fresh snapshot.
    Changed(Box<Container>),
}

/// Committed result of appending external calendar/task blocks onto an existing board.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonalBoardAppended {
    /// Board state after commit.
    pub board: Container,
    /// Whether `card_properties`, `due_date_property_id`, or `done_when` changed.
    pub board_changed: bool,
    /// Newly written blocks (cards and comments) in stored order.
    pub blocks: Vec<Block>,
    /// Existing cards on the board whose fractional `order` was renumbered.
    pub renumbered: Vec<Block>,
    /// `(ics_uid, card_title)` pairs skipped because a live card on the board already had `icsUid`.
    pub skipped_duplicates: Vec<(String, String)>,
}

/// One local calendar day's merged Day One content ready to create or append in a personal diary.
#[derive(Debug, Clone)]
pub struct DiaryDayImport {
    /// Exact local calendar date (`YYYY-MM-DD`) in the entry's recorded IANA time zone.
    pub date: DiaryDate,
    /// Body written when no entry exists yet for `date` (or an existing entry has no body).
    pub fresh_body: Body,
    /// Body appended after existing user text when `date` already has a non-empty entry body.
    pub append_body: Body,
    /// Optional weather note (`<= 100` chars, no NUL), applied only if the day has none.
    pub weather: String,
    /// Optional place note (`<= 100` chars, no NUL), applied only if the day has none.
    pub place: String,
}

/// Committed result of [`Store::import_diary_entries`].
#[derive(Debug, Clone, PartialEq)]
pub struct DiaryImportOutcome {
    /// Created and updated diary entry blocks for WebSocket broadcast.
    pub entries: Vec<Block>,
    /// Number of brand-new diary day entries created.
    pub created_entries: usize,
    /// Number of pre-existing diary day entries appended to without overwriting user text.
    pub merged_entries: usize,
}

/// What [`Store::import_diary_entries`] did.
#[derive(Debug, Clone)]
pub enum DiaryImport {
    /// Committed.
    Stored(DiaryImportOutcome),
    /// A day of the import has an entry the caller did not name, made since it read the
    /// days: nothing is written, and the days are handed back to read them again with.
    Changed(Vec<DiaryDayImport>),
}

impl Store {
    /// Appends external calendar or task blocks onto `board_id`, deduplicating `.ics`
    /// cards by [`ICS_UID_FIELD`] under the board row lock in one atomic transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board is absent or not a live `Board`,
    /// [`StoreError::InvalidBlock`] (`TooManyCards`) if the board lacks capacity, or
    /// database/validation errors.
    pub async fn append_personal_board_import(
        &self,
        board_id: &str,
        plan: PersonalBoardPlan,
        user_id: &str,
    ) -> Result<PersonalBoardAppend, StoreError> {
        self.transaction(async |scope| {
            containers::hold_container(scope, board_id).await?;
            let mut board = containers::get_container(scope, board_id).await?;
            if board.kind != ContainerKind::Board || board.deleted_at.is_some() {
                return Err(StoreError::not_found("boards"));
            }
            if board.card_properties != plan.expected_properties
                || board.due_date_property_id != plan.expected_due_date_property_id
                || board.done_when != plan.expected_done_when
            {
                return Ok(PersonalBoardAppend::Changed(Box::new(board)));
            }
            let existing_uids = read_existing_ics_uids(scope, board_id).await?;
            let (kept_blocks, skipped_duplicates) =
                filter_duplicate_ics_blocks(plan.blocks, &existing_uids);
            let card_count = kept_blocks
                .iter()
                .filter(|b| b.block_type == BlockType::Card)
                .count();
            let Some(first_card) = kept_blocks.iter().find(|b| b.block_type == BlockType::Card)
            else {
                return Ok(PersonalBoardAppend::Stored(Box::new(
                    PersonalBoardAppended {
                        board,
                        board_changed: false,
                        blocks: Vec::new(),
                        renumbered: Vec::new(),
                        skipped_duplicates,
                    },
                )));
            };
            card_room::check_room(scope, board_id, card_count, &first_card.id).await?;
            let board_changed = plan.updated_properties != board.card_properties
                || plan.updated_due_date_property_id != board.due_date_property_id
                || plan.updated_done_when != board.done_when;
            if board_changed {
                board.card_properties = plan.updated_properties;
                board.due_date_property_id = plan.updated_due_date_property_id;
                board.done_when = plan.updated_done_when;
                containers::insert_container(scope, &mut board, user_id).await?;
            }
            let written = write_appended_board_blocks(scope, &board, kept_blocks, user_id).await?;
            let renumbered =
                card_room::take_renumbered(scope, written.iter().map(|b| b.id.as_str())).await?;
            Ok(PersonalBoardAppend::Stored(Box::new(
                PersonalBoardAppended {
                    board,
                    board_changed,
                    blocks: written,
                    renumbered,
                    skipped_duplicates,
                },
            )))
        })
        .await
    }

    /// Returns existing `(entry_id, diary_id)` pairs for `days` (`YYYY-MM-DD`) in `diary_id`
    /// so open collaborative Yjs rooms can be flushed before [`Self::import_diary_entries`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the lookup fails.
    pub async fn diary_entry_rooms_for_days(
        &self,
        diary_id: &str,
        days: &[String],
    ) -> Result<Vec<(String, String)>, StoreError> {
        if days.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut found = Vec::new();
            for chunk in days.chunks(500) {
                let mut sql = scope.sql("SELECT entry_id FROM diary_days WHERE container_id = ");
                sql.bind(Id(diary_id)).push(" AND day IN (");
                sql.bind_list(chunk.iter().map(String::as_str)).push(")");
                for row in scope.fetch_all(sql).await? {
                    found.push((row.id(0)?, diary_id.to_owned()));
                }
            }
            Ok(found)
        })
        .await
    }

    /// Atomically imports Day One entries and pre-streamed photo blobs into `diary_id`,
    /// enforcing that `diary_id` belongs to a `Personal` organization's `Diary` container
    /// and appending onto existing dates without overwriting user diary text: onto the
    /// entries `known` names, whose rooms the caller replaces, else it is `Changed`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidContainer`] (`DiaryOffOwnSpace`) if the container is
    /// not in a personal organization, [`StoreError::NotFound`] if `diary_id` is not a
    /// live diary, [`StoreError::InvalidBlock`] (`TooManyEntries`) if `limit` would be
    /// exceeded, or body/database errors.
    pub async fn import_diary_entries(
        &self,
        diary_id: &str,
        days: Vec<DiaryDayImport>,
        files: &[FileRecord],
        limit: u32,
        user_id: &str,
        known: &[String],
    ) -> Result<DiaryImport, StoreError> {
        self.transaction(async |scope| {
            require_personal_diary_in_tx(scope, diary_id).await?;
            let existing_by_day = read_existing_diary_days(scope, diary_id).await?;
            let entry_of = |day: &DiaryDayImport| existing_by_day.get(&day.date.to_string());
            let unknown = |entry: &String| !known.contains(entry);
            if days.iter().filter_map(entry_of).any(unknown) {
                return Ok(DiaryImport::Changed(days));
            }
            loose_objects::stage_written_files(scope, files, "imported").await?;
            let added_days = days
                .iter()
                .filter(|d| !existing_by_day.contains_key(&d.date.to_string()))
                .count();
            if existing_by_day.len().saturating_add(added_days)
                > usize::try_from(limit).unwrap_or(usize::MAX)
            {
                return Err(StoreError::InvalidBlock {
                    id: new_id(),
                    source: BlockError::TooManyEntries { limit },
                });
            }
            let mut entries = Vec::with_capacity(days.len());
            let mut created_entries = 0_usize;
            let mut merged_entries = 0_usize;
            for day_import in days {
                let day_key = day_import.date.to_string();
                if let Some(entry_id) = existing_by_day.get(&day_key) {
                    let patched =
                        merge_into_existing_diary_entry(scope, entry_id, day_import, user_id)
                            .await?;
                    entries.push(patched);
                    merged_entries += 1;
                } else {
                    let created =
                        insert_imported_diary_entry(scope, diary_id, day_import, user_id).await?;
                    entries.push(created);
                    created_entries += 1;
                }
            }
            loose_objects::commit_written_files(
                scope,
                files,
                None,
                BlobAccounting::AlreadyCommitted,
            )
            .await?;
            Ok(DiaryImport::Stored(DiaryImportOutcome {
                entries,
                created_entries,
                merged_entries,
            }))
        })
        .await
    }
}

async fn read_existing_ics_uids(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<HashSet<String>, StoreError> {
    let mut sql = scope.sql("SELECT fields->>'icsUid' FROM blocks WHERE container_id = ");
    sql.bind(Id(board_id))
        .push_bind(" AND type = ", BlockType::Card.as_str())
        .push(" AND fields->>'icsUid' IS NOT NULL");
    let mut uids = HashSet::new();
    for row in scope.fetch_all(sql).await? {
        if let Some(uid) = row.opt_text(0)?.filter(|u| !u.is_empty()) {
            uids.insert(uid);
        }
    }
    Ok(uids)
}

fn filter_duplicate_ics_blocks(
    blocks: Vec<Block>,
    existing_uids: &HashSet<String>,
) -> (Vec<Block>, Vec<(String, String)>) {
    let mut skipped_ids = HashSet::new();
    let mut skipped_duplicates = Vec::new();
    let mut seen_in_batch = HashSet::new();
    let mut kept = Vec::with_capacity(blocks.len());
    for block in blocks {
        if block.block_type == BlockType::Card
            && let Some(uid) = block
                .fields
                .get(ICS_UID_FIELD)
                .and_then(Value::as_str)
                .filter(|u| !u.is_empty())
            && (existing_uids.contains(uid) || !seen_in_batch.insert(uid.to_owned()))
        {
            skipped_ids.insert(block.id);
            skipped_duplicates.push((uid.to_owned(), block.title));
            continue;
        }
        kept.push(block);
    }
    if !skipped_ids.is_empty() {
        loop {
            let before = kept.len();
            kept.retain(|block| {
                if !block.parent_id.is_empty() && skipped_ids.contains(&block.parent_id) {
                    skipped_ids.insert(block.id.clone());
                    false
                } else {
                    true
                }
            });
            if kept.len() == before {
                break;
            }
        }
    }
    (kept, skipped_duplicates)
}

async fn write_appended_board_blocks(
    scope: &mut Scope<'_>,
    board: &Container,
    blocks: Vec<Block>,
    user_id: &str,
) -> Result<Vec<Block>, StoreError> {
    let mut root_cards = Vec::new();
    let mut rest = Vec::new();
    for block in blocks {
        if block.block_type == BlockType::Card && block.parent_id.is_empty() {
            root_cards.push(block);
        } else {
            rest.push(block);
        }
    }
    let telling = Telling::of(scope);
    if !root_cards.is_empty() {
        insert_new_cards(
            scope,
            board,
            &mut root_cards,
            user_id,
            NewBodyFiles::Recorded,
            telling,
        )
        .await?;
    }
    if !rest.is_empty() {
        blocks::store_blocks(
            scope,
            &mut rest,
            user_id,
            (NewBodyFiles::Recorded, telling),
            Posting::Each,
            blocks::BlockCreators::Caller,
        )
        .await?;
    }
    root_cards.extend(rest);
    Ok(root_cards)
}

async fn require_personal_diary_in_tx(
    scope: &mut Scope<'_>,
    diary_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "SELECT o.kind FROM containers AS c \
         JOIN workspaces AS w ON w.id = c.workspace_id \
         JOIN organizations AS o ON o.id = w.org_id \
         WHERE c.id = ",
    );
    sql.bind(Id(diary_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Err(StoreError::not_found(format_args!("diary ID={diary_id}")));
    };
    if directory::org_kind(&row, 0)? != OrgKind::Personal {
        return Err(ContainerError::DiaryOffOwnSpace.into());
    }
    if containers::lock_container_of_kind(scope, diary_id).await? != Some(ContainerKind::Diary) {
        return Err(StoreError::not_found(format_args!("diary ID={diary_id}")));
    }
    Ok(())
}

async fn read_existing_diary_days(
    scope: &mut Scope<'_>,
    diary_id: &str,
) -> Result<HashMap<String, String>, StoreError> {
    let mut sql = scope.sql("SELECT day, entry_id FROM diary_days WHERE container_id = ");
    sql.bind(Id(diary_id));
    let mut by_day = HashMap::new();
    for row in scope.fetch_all(sql).await? {
        by_day.insert(row.text(0)?, row.id(1)?);
    }
    Ok(by_day)
}

async fn merge_into_existing_diary_entry(
    scope: &mut Scope<'_>,
    entry_id: &str,
    day_import: DiaryDayImport,
    user_id: &str,
) -> Result<Block, StoreError> {
    let existing = blocks::get_block(scope, entry_id).await?;
    let combined = if existing.body.is_some() {
        Body::append_to(existing.body.as_ref(), day_import.append_body).map_err(|source| {
            StoreError::InvalidBody {
                field: "appendBody",
                source,
            }
        })?
    } else {
        day_import.fresh_body
    };
    let mut patch = BlockPatch {
        body: BodyChange::Set(combined),
        ..BlockPatch::default()
    };
    for (field, incoming) in [
        (ENTRY_WEATHER_FIELD, day_import.weather),
        (ENTRY_PLACE_FIELD, day_import.place),
    ] {
        let had = existing
            .fields
            .get(field)
            .and_then(Value::as_str)
            .unwrap_or_default();
        if had.is_empty() && !incoming.is_empty() {
            patch
                .updated_fields
                .insert(field.to_owned(), Value::from(incoming));
        }
    }
    blocks::patch_block(
        scope,
        entry_id,
        &patch,
        user_id,
        BodyWrite::Whole,
        Telling::Nobody,
    )
    .await
}

async fn insert_imported_diary_entry(
    scope: &mut Scope<'_>,
    diary_id: &str,
    day_import: DiaryDayImport,
    user_id: &str,
) -> Result<Block, StoreError> {
    let day_str = day_import.date.to_string();
    let new_entry = NewDiaryEntry {
        date: day_str.clone(),
        mood: None,
        weather: day_import.weather,
        place: day_import.place,
    };
    let mut entry = Block {
        id: new_id(),
        container_id: diary_id.to_owned(),
        block_type: BlockType::Entry,
        title: day_str,
        fields: new_entry.into_fields(day_import.date),
        body: Some(day_import.fresh_body),
        ..Block::default()
    };
    let how = Written {
        new_files: NewBodyFiles::Recorded,
        body_write: BodyWrite::Whole,
        telling: Telling::Nobody,
    };
    blocks::insert_block_at(scope, &mut entry, user_id, None, how).await?;
    Ok(entry)
}
