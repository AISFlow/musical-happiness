//! The rows of the today queries: a card due soon to the reminders, and a card of a
//! today list, with when its due day ends where its board's due property says.

use fvoci_model::scheduling::deadline::card_deadline_mode;
use fvoci_model::{BlockFields, Recurrence, TodayCardItem, TodayWorkspaceMeta, days_between};

use super::DueSoonCardCandidate;
use crate::card_numbers;
use crate::containers::card_properties_from_json;
use crate::db::Row;
use crate::directory::org_kind;
use crate::error::StoreError;

pub(super) fn candidate_from_row(row: &Row) -> Result<DueSoonCardCandidate, StoreError> {
    Ok(DueSoonCardCandidate {
        org_id: row.id(0)?,
        org_kind: org_kind(row, 1)?,
        workspace_id: row.id(2)?,
        board_id: row.id(3)?,
        board_title: row.text(4)?,
        card_id: row.id(5)?,
        card_title: row.text(6)?,
        user_id: row.id(7)?,
        user_email: row.text(8)?,
        due_date: row.text(9)?,
        due_millis: row.opt_time(10)?,
        user_time_zone: row.text(11)?,
        user_language: row.text(12)?,
    })
}

pub(super) fn today_card_from_row<F>(
    row: &Row,
    workspace: &TodayWorkspaceMeta,
    today_str: &str,
    soon_date: &str,
    day_of_millis: &F,
) -> Result<Option<TodayCardItem>, StoreError>
where
    F: Fn(i64) -> Option<String>,
{
    let fields = row.json_map(3, "fields")?;
    if fields.says_template() {
        return Ok(None);
    }
    let stored_due_date = row.text(7)?;
    let due_at_millis = row.opt_time(8)?;
    let due_date = match due_at_millis {
        Some(ms) => day_of_millis(ms).unwrap_or(stored_due_date),
        None => stored_due_date,
    };
    if due_date.as_str() > soon_date {
        return Ok(None);
    }
    let delta = days_between(&due_date, today_str).unwrap_or(0);
    let overdue_days = i32::try_from(delta).unwrap_or(if delta > 0 { i32::MAX } else { i32::MIN });
    let icon = fields
        .get("icon")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let recurrence = Recurrence::of_fields(&fields);
    let properties = card_properties_from_json(row.json(10, "card_properties")?)?;
    let named = row.opt_text(11)?;
    let deadline_tz_mode = card_deadline_mode(fields.card_values(), &properties, named.as_deref());
    Ok(Some(TodayCardItem {
        card_id: row.id(0)?,
        card_number: card_numbers::number_from_row(row, 1)?,
        title: row.text(2)?,
        icon,
        board_id: row.id(4)?,
        board_title: row.text(5)?,
        board_icon: row.text(6)?,
        due_date,
        due_at_millis,
        deadline_tz_mode,
        overdue_days,
        recurrence,
        updated_at: row.time(9)?,
        workspace: workspace.clone(),
    }))
}
