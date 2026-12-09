//! The items of a calendar feed as their rows hold them.

use fvoci_model::scheduling::deadline::{DeadlineTzMode, card_deadline_mode, card_due_span_millis};
use fvoci_model::{BlockFields, Recurrence, due_date_property_of, extract_card_due_first_date};

use super::{CalendarFeedCard, CalendarFeedExam, CalendarFeedMeeting, CalendarFeedReview};
use crate::card_numbers;
use crate::containers::card_properties_from_json;
use crate::db::Row;
use crate::error::StoreError;

pub(super) fn card_from_row(row: &Row) -> Result<Option<CalendarFeedCard>, StoreError> {
    let fields = row.json_map(3, "fields")?;
    if fields.says_template() {
        return Ok(None);
    }
    let card_properties = card_properties_from_json(row.json(9, "card_properties")?)?;
    let named_due = row.opt_text(10)?;
    let due_prop = due_date_property_of(&card_properties, named_due.as_deref());
    let values = fields.card_values();
    let due_first_date = values.and_then(|v| extract_card_due_first_date(v, due_prop));
    let due_at_millis = row.opt_time(7)?;
    // A booked slot's card is due at the slot's start; its end is the booking's.
    let booked_until = due_at_millis.zip(row.opt_time(11)?);
    let due_span_millis = values
        .and_then(|v| card_due_span_millis(v, due_prop))
        .or(booked_until);
    Ok(Some(CalendarFeedCard {
        card_id: row.id(0)?,
        card_number: card_numbers::number_from_row(row, 1)?,
        title: row.text(2)?,
        board_id: row.id(4)?,
        board_title: row.text(5)?,
        due_date: row.text(6)?,
        due_at_millis,
        due_span_millis,
        due_first_date,
        recurrence: Recurrence::of_fields(&fields),
        deadline_tz_mode: card_deadline_mode(values, &card_properties, named_due.as_deref()),
        updated_at: row.time(8)?,
    }))
}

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
