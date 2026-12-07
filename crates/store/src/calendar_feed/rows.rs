//! The items of a calendar feed as their rows hold them.

use fvoci_model::scheduling::deadline::DeadlineTzMode;

use super::{CalendarFeedExam, CalendarFeedMeeting, CalendarFeedReview};
use crate::db::Row;
use crate::error::StoreError;

pub(super) fn meeting_from_row(row: &Row) -> Result<CalendarFeedMeeting, StoreError> {
    Ok(CalendarFeedMeeting {
        meeting_id: row.id(0)?,
        course_id: row.id(1)?,
        course_title: row.text(2)?,
        title: row.text(3)?,
        starts_at: row.time(4)?,
        location: row.text(5)?,
        notes: row.text(6)?,
        updated_at: row.time(7)?,
    })
}

pub(super) fn exam_from_row(row: &Row) -> Result<CalendarFeedExam, StoreError> {
    Ok(CalendarFeedExam {
        exam_id: row.id(0)?,
        course_id: row.id(1)?,
        course_title: row.text(2)?,
        title: row.text(3)?,
        exam_date: row.text(4)?,
        description: row.text(5)?,
        updated_at: row.time(6)?,
        deadline_tz_mode: match row.text(7)?.as_str() {
            "utc" => DeadlineTzMode::Utc,
            "aoe" => DeadlineTzMode::Aoe,
            _ => DeadlineTzMode::Local,
        },
    })
}

pub(super) fn review_from_row(row: &Row) -> Result<CalendarFeedReview, StoreError> {
    let raw_interval = row.int(6)?;
    let interval_days = u32::try_from(raw_interval).unwrap_or(1).max(1);
    Ok(CalendarFeedReview {
        review_id: row.id(0)?,
        unit_id: row.id(1)?,
        course_id: row.id(2)?,
        course_title: row.text(3)?,
        unit_title: row.text(4)?,
        scheduled_date: row.text(5)?,
        interval_days,
        updated_at: row.time(7)?,
    })
}
