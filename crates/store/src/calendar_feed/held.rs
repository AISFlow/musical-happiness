//! Which cards a window of days holds, said in the statement that reads them: what it
//! leaves out takes no place under its limit.

use super::CalendarFeedWindow;
use crate::db::{Sql, Time};

/// Which cards a window holds.
#[derive(Debug, Clone, Copy)]
pub(super) enum CardsHeld {
    /// Those whose indexed day is one of its days.
    DueIn,
    /// Those with a day in it, on the reader's days: its milliseconds are those from the
    /// first of its days to the last where they are.
    UnderWayIn,
}

impl CardsHeld {
    /// Appends, of the card `b` on the board `c`, that `window` holds it.
    pub(super) fn push_filter(self, sql: &mut Sql, window: &CalendarFeedWindow<'_>) {
        match self {
            Self::DueIn => {
                sql.push_bind(" AND b.due_date >= ", window.min_date)
                    .push_bind(" AND b.due_date <= ", window.max_date);
            }
            Self::UnderWayIn => {
                push_ends_from_the_first(sql, window);
                push_begins_by_the_last(sql, window);
            }
        }
    }
}

/// Appends that the card is due on the first day of the window or later: by its day, or
/// by its moment where it has one. A booked slot's card, due as the slot starts, lasts
/// until the slot ends.
fn push_ends_from_the_first(sql: &mut Sql, window: &CalendarFeedWindow<'_>) {
    let first = Time(window.min_millis);
    sql.push_bind(
        " AND CASE WHEN b.due_at IS NULL THEN b.due_date >= ",
        window.min_date,
    )
    .push_bind(" ELSE b.due_at >= ", first)
    .push(
        " OR EXISTS (SELECT 1 FROM booking_slots AS bs WHERE bs.org_id = b.org_id \
          AND bs.card_id = b.id AND bs.slot_start = b.due_at AND bs.status = 'booked' \
          AND bs.slot_end >= ",
    )
    .bind(first)
    .push(") END");
}

/// Appends that the card is due by the last day of the window, or that its due range began
/// by then: the `from` of its value of the property its board takes for the due date
/// ([`fvoci_model::due_date_property_of`]), a day or a time. No column holds it.
///
/// A day without a `to` is no range: due where it ends in UTC or `AoE`, it is shown on the
/// day that moment is on, which may be the day after the window.
fn push_begins_by_the_last(sql: &mut Sql, window: &CalendarFeedWindow<'_>) {
    sql.push_bind(
        " AND (CASE WHEN b.due_at IS NULL THEN b.due_date <= ",
        window.max_date,
    )
    .push_bind(" ELSE b.due_at <= ", Time(window.max_millis))
    .push(" END OR (SELECT CASE jsonb_typeof(due.value -> 'from') WHEN 'string' THEN ")
    .push("due.value ->> 'to' IS NOT NULL AND ")
    .push_bind("due.value ->> 'from' <= ", window.max_date)
    .push(" WHEN 'number' THEN (due.value -> 'from')::numeric <= ")
    .bind(window.max_millis)
    .push(" ELSE false END FROM (SELECT b.fields -> '")
    .push(fvoci_model::CARD_VALUES_FIELD)
    .push(
        "' -> (SELECT p.value ->> 'id' \
         FROM jsonb_array_elements(c.card_properties) WITH ORDINALITY AS p(value, place) \
         WHERE p.value ->> 'type' = 'date' \
         ORDER BY p.value ->> 'id' = c.due_date_property_id DESC NULLS LAST, p.place \
         LIMIT 1) AS value) AS due))",
    );
}
