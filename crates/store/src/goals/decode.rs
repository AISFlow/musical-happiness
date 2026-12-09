//! `FromRow` decoders for `goals`, `goal_key_results` and `goal_checkins`.

use fvoci_model::goal::{CheckinStatus, Goal, GoalCheckin, GoalStatus, KeyResult, KeyResultSource};

use crate::db::{FromRow, Row};
use crate::error::StoreError;

/// The columns of a goal, of the alias `g`, in the order [`Goal`] reads them.
pub(super) const GOAL_COLUMNS: &str = "g.id, g.workspace_id, g.parent_goal_id, g.owner_user_id, \
     g.created_by, g.title, g.description, g.period_label, g.start_date, g.due_date, g.status, \
     g.sort_order, g.archived_at, g.created_at, g.updated_at";

/// The columns of a key result, of the alias `k`, in the order [`KeyResult`] reads them.
pub(super) const KEY_RESULT_COLUMNS: &str = "k.id, k.goal_id, k.title, k.unit, k.start_value, \
     k.current_value, k.target_value, k.weight, k.source_kind, k.source_container_id, \
     k.synced_at, k.sort_order, k.created_at, k.updated_at, k.source_whole_workspace";

/// The columns of a check-in, of the alias `c`, in the order [`GoalCheckin`] reads them.
pub(super) const CHECKIN_COLUMNS: &str = "c.id, c.goal_id, c.author_id, c.status, \
     CAST(c.progress_percent AS BIGINT), c.progress_note, c.blockers_note, c.next_focus_note, \
     c.created_at";

fn corrupt(column: &'static str, reason: &dyn std::fmt::Display) -> StoreError {
    StoreError::Corrupt {
        column,
        reason: reason.to_string(),
    }
}

impl FromRow for Goal {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let status = row
            .text(10)?
            .parse::<GoalStatus>()
            .map_err(|error| corrupt("goals.status", &error))?;
        Ok(Self {
            id: row.id(0)?,
            workspace_id: row.id(1)?,
            parent_goal_id: row.opt_id(2)?,
            owner_user_id: row.id(3)?,
            created_by: row.id(4)?,
            title: row.text(5)?,
            description: row.text(6)?,
            period_label: row.text(7)?,
            start_date: row.opt_text(8)?,
            due_date: row.opt_text(9)?,
            status,
            sort_order: row.int(11)?,
            archived_at: row.opt_time(12)?,
            created_at: row.time(13)?,
            updated_at: row.time(14)?,
        })
    }
}

impl FromRow for KeyResult {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let source = row
            .text(8)?
            .parse::<KeyResultSource>()
            .map_err(|error| corrupt("goal_key_results.source_kind", &error))?;
        Ok(Self {
            id: row.id(0)?,
            goal_id: row.id(1)?,
            title: row.text(2)?,
            unit: row.text(3)?,
            start_value: row.float(4)?,
            current_value: row.float(5)?,
            target_value: row.float(6)?,
            weight: row.float(7)?,
            source,
            source_container_id: row.opt_id(9)?,
            synced_at: row.opt_time(10)?,
            sort_order: row.int(11)?,
            created_at: row.time(12)?,
            updated_at: row.time(13)?,
            whole_workspace: row.bool(14)?,
        })
    }
}

impl FromRow for GoalCheckin {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let status = row
            .text(3)?
            .parse::<CheckinStatus>()
            .map_err(|error| corrupt("goal_checkins.status", &error))?;
        let progress_percent = u8::try_from(row.int(4)?)
            .map_err(|error| corrupt("goal_checkins.progress_percent", &error))?;
        if progress_percent > 100 {
            return Err(corrupt("goal_checkins.progress_percent", &"over 100"));
        }
        Ok(Self {
            id: row.id(0)?,
            goal_id: row.id(1)?,
            author_id: row.id(2)?,
            status,
            progress_percent,
            progress_note: row.text(5)?,
            blockers_note: row.text(6)?,
            next_focus_note: row.text(7)?,
            created_at: row.time(8)?,
        })
    }
}
