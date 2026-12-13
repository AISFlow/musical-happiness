//! Bounded keyset-paginated organization-scoped reads powering PIPA Art. 35
//! self-service portable data export (`GET /users/me/personal-data/export`): what the
//! requesting user wrote and recorded, and nothing another person did.

mod course_records;
mod made;
mod own;
mod trash;
mod trash_watermark;

use std::collections::HashMap;

use fvoci_model::{Block, BlockType};
use serde::Serialize;

pub use self::course_records::{
    ExamFrame, ExportedAttendance, ExportedExamScore, ExportedUnitNote, ExportedUnitProgress,
    ExportedUnitReview, MeetingFrame,
};
pub use self::made::MadeAt;
pub use self::own::{ExportedContainer, ExportedInlineComment, OWN_CONTAINER_PAGE_MAX};
#[cfg(any(test, feature = "test-util"))]
pub(crate) use self::trash::trashed_page_sql;
pub use self::trash::{
    ExportedTrashedContainer, TrashedAt, TrashedBlock, TrashedBlockPage, TrashedTripSnapshot,
};
pub use self::trash_watermark::{OwnTrashWatermark, WatermarkScope};
pub use crate::trips::{TripRawData, TripRecords};

use self::made::push_made_after;
use crate::Store;
use crate::blocks;
use crate::db::{Id, Scope, Sql, Time};
use crate::error::StoreError;
use crate::trips::notes::days::DAY_PLACE;

/// Rejects any non-UUID identifier before a read query runs (so malformed cursors or
/// keys cannot degrade into `Uuid::nil()` predicates).
pub(super) fn require_id(id: &str) -> Result<(), StoreError> {
    if fvoci_model::is_id(id) {
        Ok(())
    } else {
        Err(StoreError::InvalidId(id.to_owned()))
    }
}

/// The column of a row of [`Store::blocks_for_container_page`] past the block's own
/// ([`blocks::BLOCK_COLUMNS`], counted): how many blocks its page looked at before it
/// weighed their bodies.
const PAGE_SEEN: usize = columns_in(blocks::BLOCK_COLUMNS);

/// The column after [`PAGE_SEEN`]: when the block was made, to the microsecond.
const PAGE_MADE: usize = PAGE_SEEN + 1;

/// The column after [`PAGE_MADE`]: the block's place among its trip's days, if it is a
/// day of a trip.
const PAGE_DAY: usize = PAGE_MADE + 1;

/// How many columns the list `list` names: one more than its commas outside brackets.
const fn columns_in(list: &str) -> usize {
    let bytes = list.as_bytes();
    let (mut columns, mut depth, mut at) = (1, 0_usize, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => columns += 1,
            _ => {}
        }
        at += 1;
    }
    columns
}

/// The blocks of one type that one user wrote in one container: what a page of
/// [`Store::blocks_for_container_page`] is read from.
#[derive(Debug, Clone, Copy)]
pub struct OwnBlocks<'a> {
    /// The container the blocks are in.
    pub container_id: &'a str,
    /// Their type.
    pub block_type: BlockType,
    /// Who wrote them (`blocks.created_by`): blocks of anybody else are not read.
    pub written_by: &'a str,
}

/// A page of a container's blocks of one type ([`Store::blocks_for_container_page`]).
#[derive(Debug, Default)]
pub struct BlockPage {
    /// The blocks, in the order they were made.
    pub blocks: Vec<Block>,
    /// Whether there may be blocks after the last of them.
    pub more: bool,
    /// Whether the page stopped short of the blocks it looked at, for what their bodies
    /// weigh.
    pub cut: bool,
    /// When each of its blocks was made, at full microsecond precision, by identifier:
    /// where the page after one of them starts ([`BlockPage::made_at`]).
    pub made_at: HashMap<String, MadeAt>,
    /// The place of each of its blocks that is a day of a trip among the trip's days,
    /// from 1, by identifier: counted in the statement that read the page, as a trip's
    /// read counts them, so that a day made or moved since an earlier read is placed as
    /// the page finds it.
    pub day_places: HashMap<String, u32>,
}

impl BlockPage {
    /// Where the page after `block`, one of this page's, starts.
    #[must_use]
    pub fn made_at(&self, block: &Block) -> Option<MadeAt> {
        self.made_at.get(&block.id).cloned()
    }
}

/// Portable JSON row for one user-owned time entry in a PIPA Art. 35 export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedTimeEntry {
    /// Entry identifier.
    pub id: String,
    /// Optional workspace identifier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Kind (`lecture`, `study`, `work`, `other`).
    pub kind: String,
    /// Optional target kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_kind: Option<String>,
    /// Optional target container identifier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    /// Optional target block identifier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    /// Start timestamp in milliseconds since Unix epoch.
    pub started_at: i64,
    /// End timestamp in milliseconds since Unix epoch, if ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    /// Note text.
    pub note: String,
    /// Created timestamp in milliseconds since Unix epoch.
    pub created_at: i64,
}

/// Portable JSON row for one user-owned FSRS flashcard.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedFsrsCard {
    /// Card identifier.
    pub id: String,
    /// Workspace identifier.
    pub workspace_id: String,
    /// Front prompt.
    pub front: String,
    /// Back answer.
    pub back: String,
    /// Card state (`0..=3`).
    pub state: i64,
    /// Next due timestamp in milliseconds since Unix epoch.
    pub due_at: i64,
    /// Total repetitions.
    pub reps: i64,
    /// Total lapses.
    pub lapses: i64,
    /// Created timestamp in milliseconds since Unix epoch.
    pub created_at: i64,
}

impl Store {
    /// Reads one keyset-paginated page of the user's own `time_entries` in the handle's
    /// scoped organization (excluding entries belonging to trashed workspaces).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn export_user_time_entries_page(
        &self,
        user_id: &str,
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedTimeEntry>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT te.id, te.workspace_id, te.kind, te.target_kind, \
                 te.container_id, te.block_id, te.started_at, te.ended_at, \
                 te.note, te.created_at \
                 FROM time_entries AS te \
                 LEFT JOIN workspaces AS w ON w.org_id = te.org_id AND w.id = te.workspace_id \
                 WHERE (te.workspace_id IS NULL OR w.deleted_at IS NULL) AND te.user_id = ",
            );
            sql.bind(Id(user_id));
            if let Some(cursor) = after_id {
                sql.push_bind(" AND te.id > ", Id(cursor));
            }
            sql.push_bind(" ORDER BY te.id ASC LIMIT ", limit.clamp(1, 500));
            let rows = scope.fetch_all(sql).await?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(ExportedTimeEntry {
                    id: row.id(0)?,
                    workspace_id: row.opt_id(1)?,
                    kind: row.text(2)?,
                    target_kind: row.opt_text(3)?,
                    container_id: row.opt_id(4)?,
                    block_id: row.opt_id(5)?,
                    started_at: row.time(6)?,
                    ended_at: row.opt_time(7)?,
                    note: row.text(8)?,
                    created_at: row.time(9)?,
                });
            }
            Ok(out)
        })
        .await
    }

    /// Reads one keyset-paginated page of the user's own `fsrs_cards` in live workspaces.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn export_user_fsrs_cards_page(
        &self,
        user_id: &str,
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedFsrsCard>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT fc.id, fc.workspace_id, fc.front, fc.back, fc.state::bigint, \
                 fc.due_at, fc.reps::bigint, fc.lapses::bigint, fc.created_at \
                 FROM fsrs_cards AS fc \
                 JOIN workspaces AS w ON w.org_id = fc.org_id AND w.id = fc.workspace_id \
                 WHERE w.deleted_at IS NULL AND fc.user_id = ",
            );
            sql.bind(Id(user_id));
            if let Some(cursor) = after_id {
                sql.push_bind(" AND fc.id > ", Id(cursor));
            }
            sql.push_bind(" ORDER BY fc.id ASC LIMIT ", limit.clamp(1, 500));
            let rows = scope.fetch_all(sql).await?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(ExportedFsrsCard {
                    id: row.id(0)?,
                    workspace_id: row.id(1)?,
                    front: row.text(2)?,
                    back: row.text(3)?,
                    state: row.int(4)?,
                    due_at: row.time(5)?,
                    reps: row.int(6)?,
                    lapses: row.int(7)?,
                    created_at: row.time(8)?,
                });
            }
            Ok(out)
        })
        .await
    }

    /// Whether the session `session_id` is live at `now` as [`Store::get_session`] finds
    /// one: not past its `expires_at`, used after `idle_since`, and of a user who is not
    /// deactivated. Asked by its identifier, which stays as its token changes: for a
    /// download that runs for minutes, before each of its reads.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn session_is_live(
        &self,
        session_id: &str,
        now: i64,
        idle_since: i64,
    ) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT 1 FROM sessions WHERE id = ");
            sql.bind(Id(session_id))
                .push_bind(" AND expires_at > ", Time(now))
                .push_bind(" AND last_used_at > ", Time(idle_since))
                .push(
                    " AND EXISTS (SELECT 1 FROM users WHERE users.id = sessions.user_id \
                     AND users.deleted_at IS NULL)",
                );
            Ok(scope.fetch_optional(sql).await?.is_some())
        })
        .await
    }

    /// Reads one page of the live blocks `blocks` names (of one type, in one container, by
    /// one writer), those after `after` in the order they were made: at most `limit`
    /// (`1..=500`), and past the first only as many as keep their bodies, as JSON text,
    /// within `budget` bytes together. A body may be up to 8 MiB, so a page of them is
    /// bounded by what they weigh and not by how many they are; the first is read
    /// whatever it weighs, so that every page moves on. One statement, so that what is
    /// weighed is what is read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn blocks_for_container_page(
        &self,
        blocks: OwnBlocks<'_>,
        after: Option<&MadeAt>,
        limit: i64,
        budget: i64,
    ) -> Result<BlockPage, StoreError> {
        let limit = limit.clamp(1, 500);
        self.with_conn(async |scope| {
            let sql = page_sql(scope, blocks, after, limit, budget);
            let rows = scope.fetch_all(sql).await?;
            let seen = rows.first().map(|row| row.int(PAGE_SEEN)).transpose()?;
            let mut page = BlockPage::default();
            for row in &rows {
                let block = blocks::block_from_row(row)?;
                page.made_at.insert(
                    block.id.clone(),
                    MadeAt {
                        instant: row.time_micros(PAGE_MADE)?,
                        id: block.id.clone(),
                    },
                );
                if let Some(place) = row.opt_int(PAGE_DAY)? {
                    let place = u32::try_from(place).map_err(|_| StoreError::Corrupt {
                        column: "(the place of a day)",
                        reason: format!("{place} days"),
                    })?;
                    page.day_places.insert(block.id.clone(), place);
                }
                page.blocks.push(block);
            }
            page.cut = seen.is_some_and(|seen| {
                usize::try_from(seen).is_ok_and(|seen| page.blocks.len() < seen)
            });
            page.more = page.cut || seen == Some(limit);
            Ok(page)
        })
        .await
    }
}

/// The statement of [`Store::blocks_for_container_page`]: a page of `limit` (`1..=500`)
/// of the blocks `blocks` names after `after`, weighed in it, and of those the ones
/// within `budget` together past the first; each row with how many the page looked at
/// ([`PAGE_SEEN`]), when its block was made ([`PAGE_MADE`]) and its place among its
/// trip's days ([`PAGE_DAY`]).
pub(crate) fn page_sql(
    scope: &Scope<'_>,
    blocks: OwnBlocks<'_>,
    after: Option<&MadeAt>,
    limit: i64,
    budget: i64,
) -> Sql {
    let mut sql = scope.sql(
        "WITH page AS (SELECT id AS page_id, created_at AS page_at, \
         COALESCE(octet_length(body::text), 0)::bigint AS page_size \
         FROM blocks WHERE container_id = ",
    );
    sql.bind(Id(blocks.container_id))
        .push_bind(" AND type = ", blocks.block_type.as_str())
        .push_bind(" AND created_by = ", Id(blocks.written_by));
    // One row comparison, which the index on (container_id, type, created_at, id) starts
    // its scan at: the page reads no row of the pages before it. Another writer's blocks
    // are passed over in that scan, as many as the container holds at most.
    if let Some(after) = after {
        push_made_after(&mut sql, "(created_at, id) > (", after);
    }
    sql.push_bind(" ORDER BY created_at ASC, id ASC LIMIT ", limit)
        .push(
            "), weighed AS (SELECT page_id, page_size, count(*) OVER () AS page_seen, \
             sum(page_size) OVER (ORDER BY page_at, page_id) AS page_running \
             FROM page) SELECT ",
        )
        .push(blocks::BLOCK_COLUMNS)
        .push([", page_seen, blocks.created_at, ", DAY_PLACE])
        .push(" FROM blocks JOIN weighed ON blocks.id = weighed.page_id")
        .push_bind(" WHERE page_running <= ", budget)
        .push(" OR page_running = page_size ORDER BY blocks.created_at, blocks.id");
    sql
}
