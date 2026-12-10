//! Bounded keyset-paginated organization-scoped reads powering PIPA Art. 35
//! self-service portable data export (`GET /users/me/personal-data/export`).

mod trip_expenses;

use fvoci_model::{Block, BlockType};
use serde::Serialize;

use crate::Store;
use crate::blocks;
use crate::db::{Id, Time};
use crate::error::StoreError;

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

/// Portable JSON row for one user-owned course unit progress entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedUnitProgress {
    /// Course container identifier.
    pub container_id: String,
    /// Unit block identifier.
    pub unit_id: String,
    /// Completion timestamp, if completed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
    /// Personal planned date, if set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_date: Option<String>,
    /// Last recorded position string.
    pub last_position: String,
    /// Updated timestamp in milliseconds since Unix epoch.
    pub updated_at: i64,
}

/// Portable JSON row for one user-owned spaced-repetition review entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedUnitReview {
    /// Review identifier.
    pub id: String,
    /// Course container identifier.
    pub container_id: String,
    /// Unit block identifier.
    pub unit_id: String,
    /// Scheduled review date (`YYYY-MM-DD`).
    pub scheduled_date: String,
    /// Interval in days.
    pub interval_days: i64,
    /// Completion timestamp, if completed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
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

    /// Reads one keyset-paginated page of the user's own `unit_progress` rows in live
    /// courses of the handle's scoped organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn export_user_unit_progress_page(
        &self,
        user_id: &str,
        after_unit_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedUnitProgress>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT up.container_id, up.unit_id, up.completed_at, up.planned_date, \
                 up.last_position, up.updated_at \
                 FROM unit_progress AS up \
                 JOIN containers AS c ON c.org_id = up.org_id AND c.id = up.container_id \
                 JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id \
                 WHERE w.deleted_at IS NULL AND up.user_id = ",
            );
            sql.bind(Id(user_id));
            if let Some(cursor) = after_unit_id {
                sql.push_bind(" AND up.unit_id > ", Id(cursor));
            }
            sql.push_bind(" ORDER BY up.unit_id ASC LIMIT ", limit.clamp(1, 500));
            let rows = scope.fetch_all(sql).await?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(ExportedUnitProgress {
                    container_id: row.id(0)?,
                    unit_id: row.id(1)?,
                    completed_at: row.opt_time(2)?,
                    planned_date: row.opt_text(3)?,
                    last_position: row.opt_text(4)?.unwrap_or_default(),
                    updated_at: row.time(5)?,
                });
            }
            Ok(out)
        })
        .await
    }

    /// Reads one keyset-paginated page of the user's own `unit_reviews` in live courses.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn export_user_unit_reviews_page(
        &self,
        user_id: &str,
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedUnitReview>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT ur.id, ur.container_id, ur.unit_id, ur.scheduled_date, \
                 ur.interval_days::bigint, ur.completed_at, ur.created_at \
                 FROM unit_reviews AS ur \
                 JOIN containers AS c ON c.org_id = ur.org_id AND c.id = ur.container_id \
                 JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id \
                 WHERE w.deleted_at IS NULL AND ur.user_id = ",
            );
            sql.bind(Id(user_id));
            if let Some(cursor) = after_id {
                sql.push_bind(" AND ur.id > ", Id(cursor));
            }
            sql.push_bind(" ORDER BY ur.id ASC LIMIT ", limit.clamp(1, 500));
            let rows = scope.fetch_all(sql).await?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(ExportedUnitReview {
                    id: row.id(0)?,
                    container_id: row.id(1)?,
                    unit_id: row.id(2)?,
                    scheduled_date: row.text(3)?,
                    interval_days: row.int(4)?,
                    completed_at: row.opt_time(5)?,
                    created_at: row.time(6)?,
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

    /// Reads one keyset-paginated page of live blocks of `block_type` in `container_id`
    /// ordered by `(created_at ASC, id ASC)` via `blocks_container_type_created_at_idx`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn blocks_for_container_page(
        &self,
        container_id: &str,
        block_type: BlockType,
        after: Option<(i64, &str)>,
        limit: i64,
    ) -> Result<Vec<Block>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = blocks::select_blocks(scope);
            sql.push_bind(" WHERE container_id = ", Id(container_id))
                .push_bind(" AND type = ", block_type.as_str());
            if let Some((created_at, block_id)) = after {
                sql.push_bind(" AND (created_at > ", Time(created_at))
                    .push_bind(" OR (created_at = ", Time(created_at))
                    .push_bind(" AND id > ", Id(block_id))
                    .push("))");
            }
            sql.push_bind(
                " ORDER BY created_at ASC, id ASC LIMIT ",
                limit.clamp(1, 500),
            );
            blocks::fetch_blocks(scope, sql).await
        })
        .await
    }
}
