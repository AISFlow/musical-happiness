//! `FromRow` of the rows of `routines` and `routine_logs` and their counts.

use std::fmt::Display;

use fvoci_model::routine::{Routine, RoutineDay, RoutineTeamCount, RoutineWeek};

use crate::db::{FromRow, Row};
use crate::error::StoreError;

fn corrupt(column: &'static str, reason: &impl Display) -> StoreError {
    StoreError::Corrupt {
        column,
        reason: reason.to_string(),
    }
}

fn count<T: TryFrom<i64>>(row: &Row, index: usize, column: &'static str) -> Result<T, StoreError> {
    let raw = row.int(index)?;
    T::try_from(raw).map_err(|_| corrupt(column, &format!("{raw} is out of range")))
}

impl FromRow for Routine {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            id: row.id(0)?,
            workspace_id: row.id(1)?,
            created_by: row.opt_id(2)?,
            title: row.text(3)?,
            icon: row.text(4)?,
            color: row
                .text(5)?
                .parse()
                .map_err(|e| corrupt("routines.color", &e))?,
            kind: row
                .text(6)?
                .parse()
                .map_err(|e| corrupt("routines.kind", &e))?,
            unit: row.text(7)?,
            target_value: row.float(8)?,
            target_days_per_week: count(row, 9, "routines.target_days_per_week")?,
            sort_order: count(row, 10, "routines.sort_order")?,
            archived_at: row.opt_time(11)?,
            created_at: row.time(12)?,
            updated_at: row.time(13)?,
        })
    }
}

impl FromRow for RoutineDay {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            routine_id: row.id(0)?,
            user_id: row.id(1)?,
            date: row.text(2)?,
            value: row.float(3)?,
            note: row.text(4)?,
        })
    }
}

impl FromRow for RoutineWeek {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            routine_id: row.id(0)?,
            monday: row.text(1)?,
            done_days: count(row, 2, "routine_logs.done_days")?,
        })
    }
}

impl FromRow for RoutineTeamCount {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            routine_id: row.id(0)?,
            participants: count(row, 1, "routine_logs.participants")?,
            checked_in_today: count(row, 2, "routine_logs.checked_in_today")?,
        })
    }
}
