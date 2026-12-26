//! Deadlines of whole days that end in a time zone of their own: the reader's (`local`,
//! as every day of the calendar ends), UTC, or Anywhere on Earth (`aoe`, UTC−12, the
//! last place a day ends, as conferences and journals set them).
//!
//! A day `2026-03-05` due `AoE` ends at `2026-03-05T23:59:59-12:00`: `2026-03-06T11:59:59Z`,
//! `2026-03-06 20:59:59` in Seoul. Neither offset has daylight saving time, so the moment
//! is the same every day of the year. A card's row keeps that moment (`due_at`) and its
//! day in UTC (`due_date`), as it keeps a deadline with a time, so that every reader of
//! the deadlines (today, reminders, rules of `dueReached`, calendar feeds) treats it as
//! one.

use jiff::civil::{Date, Time};
use jiff::tz::Offset;
use serde::{Deserialize, Serialize};

use crate::board_ops::{CardDuePoint, extract_card_due_point};
use crate::date_value::utc_date;
use crate::{CardPropertyDefinition, JsonMapRef, due_date_property_of};

/// The offset of Anywhere on Earth, UTC−12, in hours.
pub const AOE_OFFSET_HOURS: i8 = -12;

/// The time zone the whole days of a `date` property end in as deadlines.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum DeadlineTzMode {
    /// The reader's: a day ends at their midnight, wherever they are.
    #[default]
    Local,
    /// UTC: a day ends at 23:59:59 UTC.
    Utc,
    /// Anywhere on Earth: a day ends at 23:59:59 UTC−12.
    Aoe,
}

impl DeadlineTzMode {
    /// Whether it is the reader's, as a property that says nothing has it.
    #[must_use]
    pub const fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }

    /// The wire form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Utc => "utc",
            Self::Aoe => "aoe",
        }
    }

    /// The fixed offset its days end in; `None` for the reader's.
    #[must_use]
    pub fn offset(self) -> Option<Offset> {
        match self {
            Self::Local => None,
            Self::Utc => Some(Offset::UTC),
            Self::Aoe => Some(Offset::constant(AOE_OFFSET_HOURS)),
        }
    }

    /// The moment the day `day` ends as a deadline (its 23:59:59 at the offset), in
    /// milliseconds since the Unix epoch; `None` for the reader's time zone, which the
    /// server does not hold the deadline in.
    #[must_use]
    pub fn day_end_millis(self, day: Date) -> Option<i64> {
        let offset = self.offset()?;
        let end = day.to_datetime(Time::constant(23, 59, 59, 0));
        Some(offset.to_timestamp(end).ok()?.as_millisecond())
    }
}

/// The mode of the due property of a board whose properties are `definitions` and
/// whose named due property is `named` ([`due_date_property_of`]): the reader's where it
/// has none.
#[must_use]
pub fn due_mode_of(definitions: &[CardPropertyDefinition], named: Option<&str>) -> DeadlineTzMode {
    let due = due_date_property_of(definitions, named);
    definitions
        .iter()
        .find(|definition| Some(definition.id.as_str()) == due)
        .map_or_else(DeadlineTzMode::default, |definition| {
            definition.deadline_tz_mode
        })
}

/// The time zone a card whose `values` are those given is shown due in, on a board whose
/// properties are `definitions` ([`due_mode_of`]): its due property's where it is due on
/// a whole day, the reader's where it is due at a time, or not at all.
#[must_use]
pub fn card_deadline_mode(
    values: Option<JsonMapRef<'_>>,
    definitions: &[CardPropertyDefinition],
    named: Option<&str>,
) -> DeadlineTzMode {
    let due = due_date_property_of(definitions, named);
    match values.and_then(|values| extract_card_due_point(values, due)) {
        Some(point) if point.due_millis.is_none() => due_mode_of(definitions, named),
        _ => DeadlineTzMode::Local,
    }
}

/// The start and end instants of a timed due span (`{"from": start_ms, "to": end_ms}`),
/// in milliseconds since the Unix epoch, which is due at its end; `None` for a single
/// timestamp, a calendar date, or a date range.
#[must_use]
pub fn card_due_span_millis<'v>(
    values: impl Into<JsonMapRef<'v>>,
    due_property_id: Option<&str>,
) -> Option<(i64, i64)> {
    let obj = values.into().0.get(due_property_id?)?.as_object()?;
    crate::date_value::check_date_value(obj).ok()?;
    Some((obj.get("from")?.as_i64()?, obj.get("to")?.as_i64()?))
}

/// The deadline of a card's `values` by its board's due property, whose days end as
/// `mode` says: what [`extract_card_due_point`] gives, with a whole day due in UTC or
/// `AoE` turned into the moment it ends, and the day into that moment's day in UTC. A
/// rule of `dueReached` keys it by [`deadline_key`], the same in every mode.
#[must_use]
pub fn deadline_point<'v>(
    values: impl Into<JsonMapRef<'v>>,
    due_property_id: Option<&str>,
    mode: DeadlineTzMode,
) -> Option<CardDuePoint> {
    let mut point = extract_card_due_point(values, due_property_id)?;
    if point.due_millis.is_some() {
        return Some(point);
    }
    let day: Date = point.due_date.parse().ok()?;
    if let Some(millis) = mode.day_end_millis(day) {
        point.due_date = utc_date(millis)?;
        point.due_millis = Some(millis);
    }
    Some(point)
}

/// What tells a card's deadline apart from another of the same card, for a rule of
/// `dueReached` that takes each once (`board_automation_due_fired.due_key`), of its row's
/// `day` (`due_date`) and moment (`due_at`, in milliseconds): the day as it is written for
/// a whole day, whether it ends in the reader's zone (no moment) or in UTC or `AoE` (the
/// moment is its 23:59:59 there), so that a change of the property's mode does not fire a
/// rule again; the moment for a deadline with a time. A time set to the very second a
/// day ends in UTC or `AoE` is taken for that day. The store's sweep says the same in
/// SQL.
#[must_use]
pub fn deadline_key(day: &str, at: Option<i64>) -> String {
    let Some(at) = at else {
        return day.to_owned();
    };
    whole_day_of(at).map_or_else(|| at.to_string(), |whole| whole.to_string())
}

/// The day whose end, as a deadline in UTC or `AoE`, is the moment `at`.
fn whole_day_of(at: i64) -> Option<Date> {
    let moment = jiff::Timestamp::from_millisecond(at).ok()?;
    [DeadlineTzMode::Utc, DeadlineTzMode::Aoe]
        .into_iter()
        .find_map(|mode| {
            let there = mode.offset()?.to_datetime(moment);
            (there.time() == Time::constant(23, 59, 59, 0)).then(|| there.date())
        })
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use jiff::tz::TimeZone;
    use serde_json::json;

    use super::{DeadlineTzMode, card_deadline_mode, deadline_key, deadline_point};
    use crate::{CardPropertyDefinition, JsonMapRef, PropertyType};

    fn millis_of(text: &str) -> i64 {
        text.parse::<jiff::Timestamp>()
            .expect("a timestamp of the test")
            .as_millisecond()
    }

    #[test]
    fn an_aoe_day_ends_at_noon_utc_of_the_next_day_and_at_nine_in_the_evening_in_seoul() {
        let end = DeadlineTzMode::Aoe
            .day_end_millis(date(2026, 3, 5))
            .expect("AoE holds its deadline");
        assert_eq!(end, millis_of("2026-03-06T11:59:59Z"));
        let seoul = TimeZone::get("Asia/Seoul").expect("the bundled zone");
        let shown = seoul
            .to_datetime(jiff::Timestamp::from_millisecond(end).expect("a moment"))
            .to_string();
        assert_eq!(shown, "2026-03-06T20:59:59");
    }

    #[test]
    fn aoe_has_no_daylight_saving_time_the_whole_year() {
        let mut day = date(2026, 1, 1);
        while day.year() == 2026 {
            let end = DeadlineTzMode::Aoe.day_end_millis(day).expect("AoE");
            let next = day.tomorrow().expect("a day of 2026 has a next");
            let noon = jiff::tz::Offset::UTC
                .to_timestamp(next.to_datetime(jiff::civil::time(11, 59, 59, 0)))
                .expect("a day of 2026 is a moment")
                .as_millisecond();
            assert_eq!(end, noon, "{day}");
            day = next;
        }
    }

    #[test]
    fn a_utc_day_ends_at_its_last_second_in_utc_and_a_local_day_has_no_moment() {
        assert_eq!(
            DeadlineTzMode::Utc.day_end_millis(date(2026, 12, 31)),
            Some(millis_of("2026-12-31T23:59:59Z"))
        );
        assert_eq!(
            DeadlineTzMode::Local.day_end_millis(date(2026, 12, 31)),
            None
        );
    }

    #[test]
    fn a_card_due_aoe_is_due_at_the_moment_its_day_ends_and_keeps_the_day_as_its_key() {
        let values = json!({"due": {"from": "2026-03-05"}});
        let values = values.as_object().expect("an object");
        let point = deadline_point(values, Some("due"), DeadlineTzMode::Aoe).expect("due");
        assert_eq!(point.due_millis, Some(millis_of("2026-03-06T11:59:59Z")));
        assert_eq!(point.due_date, "2026-03-06");
        assert_eq!(point.due_key, "d:2026-03-05");
        let local = deadline_point(values, Some("due"), DeadlineTzMode::Local).expect("due");
        assert_eq!(
            (local.due_date.as_str(), local.due_millis),
            ("2026-03-05", None)
        );
    }

    #[test]
    fn a_whole_day_keeps_its_key_in_every_mode_and_a_time_is_keyed_by_its_moment() {
        let values = json!({"due": {"from": "2026-03-05"}});
        let values = values.as_object().expect("an object");
        for mode in [
            DeadlineTzMode::Local,
            DeadlineTzMode::Utc,
            DeadlineTzMode::Aoe,
        ] {
            let point = deadline_point(values, Some("due"), mode).expect("due");
            assert_eq!(
                deadline_key(&point.due_date, point.due_millis),
                "2026-03-05",
                "{mode:?}"
            );
        }
        let noon = millis_of("2026-03-05T12:00:00Z");
        assert_eq!(deadline_key("2026-03-05", Some(noon)), noon.to_string());
        let last_millisecond = millis_of("2026-03-05T23:59:59.999Z");
        assert_eq!(
            deadline_key("2026-03-05", Some(last_millisecond)),
            last_millisecond.to_string()
        );
    }

    #[test]
    fn a_deadline_with_a_time_is_that_moment_whatever_the_mode() {
        let values = json!({"due": {"from": 1_772_703_000_000_i64}});
        let values = values.as_object().expect("an object");
        let point = deadline_point(values, Some("due"), DeadlineTzMode::Aoe).expect("due");
        assert_eq!(point.due_millis, Some(1_772_703_000_000));
    }

    #[test]
    fn a_timed_span_over_days_is_due_at_its_end_and_keeps_its_start() {
        // Monday 09:00 to Friday 17:00 (UTC): due on Friday, as the board's Overdue
        // filter and Insights read a range, not on Monday.
        let start = 1_772_442_000_000_i64;
        let end = start + 4 * 86_400_000 + 8 * 3_600_000;
        let values = json!({"due": {"from": start, "to": end}});
        let values = values.as_object().expect("an object");
        let point = deadline_point(values, Some("due"), DeadlineTzMode::Aoe).expect("due");
        assert_eq!(point.due_millis, Some(end));
        assert_eq!(point.due_date, "2026-03-06");
        assert_eq!(
            super::card_due_span_millis(values, Some("due")),
            Some((start, end))
        );
        let single = json!({"due": {"from": start}});
        assert_eq!(
            super::card_due_span_millis(single.as_object().expect("an object"), Some("due")),
            None
        );
    }

    #[test]
    fn a_card_is_shown_due_in_its_propertys_zone_only_on_a_whole_day() {
        let mut due = CardPropertyDefinition::new("due", "Due", PropertyType::Date);
        due.deadline_tz_mode = DeadlineTzMode::Aoe;
        let definitions = [due];
        let mode = |values: serde_json::Value| {
            card_deadline_mode(
                values.as_object().map(JsonMapRef),
                &definitions,
                Some("due"),
            )
        };
        assert_eq!(
            mode(json!({"due": {"from": "2026-03-05"}})),
            DeadlineTzMode::Aoe
        );
        assert_eq!(
            mode(json!({"due": {"from": 1_772_703_000_000_i64}})),
            DeadlineTzMode::Local,
            "a time is that moment, in no zone of the property's"
        );
        assert_eq!(mode(json!({})), DeadlineTzMode::Local, "due on nothing");
    }
}
