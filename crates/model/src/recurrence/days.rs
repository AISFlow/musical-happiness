//! The days of a recurrence: what they are counted by, its rule as an `RRULE`, and the day that
//! comes next.

use std::fmt::Write as _;

use jiff::civil::Date;
use jiff::{Span, Timestamp, Unit};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Recurrence, date_text, time_value, zone_of};
use crate::PropertyValue;
use crate::settings::TimeZone;

/// The unit a card repeats by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RecurrenceUnit {
    /// Days.
    Day,
    /// Weeks of seven days.
    Week,
    /// Calendar months: the 31st of a month of 30 days is its 30th.
    Month,
    /// Calendar years: the 29th of February of a year that has none is the 28th.
    Year,
}

/// What the next due date of a card that repeats is counted from.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum RecurrenceAnchor {
    /// The due date: the next is the first date after today a whole number of periods
    /// after it, so that a card completed late keeps its days.
    #[default]
    Due,
    /// The day it was completed, in the completer's time zone: the next is one period
    /// after it.
    Done,
}

/// A day of the week in Monday-to-Sunday order for weekly recurrences (`byWeekday`).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum RecurrenceWeekday {
    /// Monday.
    Mon,
    /// Tuesday.
    Tue,
    /// Wednesday.
    Wed,
    /// Thursday.
    Thu,
    /// Friday.
    Fri,
    /// Saturday.
    Sat,
    /// Sunday.
    Sun,
}

impl RecurrenceWeekday {
    /// Days after Monday (`0` for Monday through `6` for Sunday).
    #[must_use]
    pub const fn offset_from_monday(self) -> i64 {
        match self {
            Self::Mon => 0,
            Self::Tue => 1,
            Self::Wed => 2,
            Self::Thu => 3,
            Self::Fri => 4,
            Self::Sat => 5,
            Self::Sun => 6,
        }
    }

    /// Lowercase wire representation (`"mon"`..`"sun"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mon => "mon",
            Self::Tue => "tue",
            Self::Wed => "wed",
            Self::Thu => "thu",
            Self::Fri => "fri",
            Self::Sat => "sat",
            Self::Sun => "sun",
        }
    }

    /// Two-letter RFC 5545 `BYDAY` token (`"MO"`..`"SU"`).
    #[must_use]
    pub const fn as_ics_day(self) -> &'static str {
        match self {
            Self::Mon => "MO",
            Self::Tue => "TU",
            Self::Wed => "WE",
            Self::Thu => "TH",
            Self::Fri => "FR",
            Self::Sat => "SA",
            Self::Sun => "SU",
        }
    }
}

impl Recurrence {
    /// Builds an RFC 5545 `RRULE` property value for `.ics` export of a card due on the
    /// date `start` (`DTSTART;VALUE=DATE`): [`Recurrence::to_rrule_of_range`] of a range
    /// of one day.
    #[must_use]
    pub fn to_rrule(&self, start: Date) -> Option<String> {
        self.to_rrule_of_range(start, start)
    }

    /// Builds an RFC 5545 `RRULE` property value for `.ics` export of a card due on the
    /// dates `first` to `last` (`DTSTART;VALUE=DATE` is `last`, its deadline), when the
    /// recurrence is anchored to its due date (`RecurrenceAnchor::Due`).
    ///
    /// A chain counted from the 29th, 30th or 31st of a month clamps to the last day of
    /// a shorter month ([`Recurrence::next_due`]), where RFC 5545 skips the month: the
    /// rule takes the last of the days from the 28th to the chain's day that the month
    /// has (`BYMONTHDAY=28,29,30,31;BYSETPOS=-1` for the 31st), and a yearly chain from
    /// the 29th of February the 28th of a year without one.
    ///
    /// The chain of a range counts its steps from `first` and moves `last` by as many
    /// days, so its deadlines follow a rule counted from `last` only where that keeps
    /// the span between the two (every step of a daily rule and of a weekly one on no
    /// weekday or a span of whole weeks; a monthly or yearly one on the chain's day whose
    /// range ends by the 28th); `UNTIL` bounds the
    /// deadlines, as many days after [`Recurrence::until`] as the range is long.
    ///
    /// A weekly rule on weekdays every two weeks or more names its weeks from Monday
    /// (`WKST=MO`), as the chain counts them, whatever a client's own default.
    ///
    /// Returns `None` for completion-anchored rules, whose schedule cannot be expressed
    /// statically, for a start that is not the day the chain clamps to, for a weekly
    /// rule on weekdays whose `DTSTART` is none of them or falls in a week the chain
    /// skips (RFC 5545 leaves such a start to each client, and strict ones drop it) and
    /// for a range whose deadlines no rule counted from `last` gives, where the
    /// subscriber's dates would differ from the server's. A card due at a time has no
    /// rule: its chain keeps its wall-clock time and weekdays in the time zone of
    /// whoever completes it, which a `DTSTART` in UTC does not carry across offsets and
    /// their changes, and which nothing exported can name beforehand.
    #[must_use]
    pub fn to_rrule_of_range(&self, first: Date, last: Date) -> Option<String> {
        if self.anchor != RecurrenceAnchor::Due {
            return None;
        }
        let span = i64::from(first.until((Unit::Day, last)).ok()?.get_days());
        let clamped_days = match span {
            0 => self.clamped_days(last)?,
            1.. if self.keeps_its_span(first, span) => "",
            _ => return None,
        };
        let on_weekdays = self.unit == RecurrenceUnit::Week && !self.by_weekday.is_empty();
        if on_weekdays && !self.starts_on_its_weekdays(first, last)? {
            return None;
        }
        let freq = match self.unit {
            RecurrenceUnit::Day => "DAILY",
            RecurrenceUnit::Week => "WEEKLY",
            RecurrenceUnit::Month => "MONTHLY",
            RecurrenceUnit::Year => "YEARLY",
        };
        let mut rrule = format!("FREQ={freq}");
        if self.every > 1 {
            let _ = write!(rrule, ";INTERVAL={}", self.every);
        }
        if on_weekdays {
            rrule.push_str(";BYDAY=");
            for (index, day) in self.by_weekday.iter().enumerate() {
                if index > 0 {
                    rrule.push(',');
                }
                rrule.push_str(day.as_ics_day());
            }
            if self.every > 1 {
                rrule.push_str(";WKST=MO");
            }
        }
        rrule.push_str(clamped_days);
        if let Some(until) = self.until {
            let until = until.checked_add(Span::new().try_days(span).ok()?).ok()?;
            let _ = write!(
                rrule,
                ";UNTIL={:04}{:02}{:02}",
                until.year(),
                until.month(),
                until.day()
            );
        }
        Some(rrule)
    }

    /// Whether a weekly chain on weekdays of a range from `first` to `last` (whole weeks
    /// apart, or one day) starts its rule where RFC 5545 counts it from: `last`, its
    /// `DTSTART`, on one of the weekdays, and `first` in a week the chain is on, counted
    /// every [`Recurrence::every`] weeks from the week of the chain's first date. `None`
    /// past the dates a week may start on.
    fn starts_on_its_weekdays(&self, first: Date, last: Date) -> Option<bool> {
        let weekday = i64::from(last.weekday().to_monday_zero_offset());
        if !self
            .by_weekday
            .iter()
            .any(|day| day.offset_from_monday() == weekday)
        {
            return Some(false);
        }
        let weeks = week_monday(self.origin(first))?
            .until((Unit::Day, week_monday(first)?))
            .ok()?
            .get_days()
            / 7;
        Some(i64::from(weeks) % i64::from(self.every) == 0)
    }

    /// Whether the deadlines of a chain of ranges from `first`, `span` days long (one at
    /// least), fall where a rule counted from the range's last day puts them: a day or a
    /// week moves both ends alike, and so do weekdays a whole number of weeks apart; a
    /// month or a year only while the range never reaches past the 28th, the last day
    /// every month has, since the chain moves its first day by months and its last by
    /// as many days.
    fn keeps_its_span(&self, first: Date, span: i64) -> bool {
        let origin = self.origin(first);
        match self.unit {
            RecurrenceUnit::Day => true,
            RecurrenceUnit::Week => self.by_weekday.is_empty() || span % 7 == 0,
            RecurrenceUnit::Month => {
                first.day() == origin.day() && i64::from(origin.day()) + span <= 28
            }
            RecurrenceUnit::Year => {
                (first.month(), first.day()) == (origin.month(), origin.day())
                    && i64::from(origin.day()) + span <= 28
            }
        }
    }

    /// The members of an `RRULE` (after `FREQ`, `INTERVAL` and `BYDAY`) that keep the
    /// days of a chain that clamps to the ends of shorter months: `""` for a chain that
    /// never clamps, `None` where `start` cannot be shown to be the chain's own day.
    fn clamped_days(&self, start: Date) -> Option<&'static str> {
        let origin = self.origin(start);
        match self.unit {
            RecurrenceUnit::Day | RecurrenceUnit::Week => Some(""),
            RecurrenceUnit::Month => {
                let day = origin.day();
                if day < 29 && start.day() < 29 {
                    return Some("");
                }
                if start.day() != day.min(start.days_in_month()) {
                    return None;
                }
                Some(match day {
                    29 => ";BYMONTHDAY=28,29;BYSETPOS=-1",
                    30 => ";BYMONTHDAY=28,29,30;BYSETPOS=-1",
                    _ => ";BYMONTHDAY=28,29,30,31;BYSETPOS=-1",
                })
            }
            RecurrenceUnit::Year => {
                let leap_day = (origin.month(), origin.day()) == (2, 29);
                if !leap_day && (start.month(), start.day()) != (2, 29) {
                    return Some("");
                }
                if !leap_day || start.month() != 2 || start.day() != 29.min(start.days_in_month()) {
                    return None;
                }
                Some(";BYMONTH=2;BYMONTHDAY=28,29;BYSETPOS=-1")
            }
        }
    }

    /// The date the steps of a card due `old` are counted from: its chain's first,
    /// unless that is after `old`, which counts for none.
    pub(super) fn origin(&self, old: Date) -> Date {
        self.from.filter(|from| *from <= old).unwrap_or(old)
    }

    /// `count` steps of the recurrence.
    fn periods(&self, count: i64) -> Option<Span> {
        let units = i64::from(self.every).checked_mul(count)?;
        let span = Span::new();
        match self.unit {
            RecurrenceUnit::Day => span.try_days(units),
            RecurrenceUnit::Week => span.try_weeks(units),
            RecurrenceUnit::Month => span.try_months(units),
            RecurrenceUnit::Year => span.try_years(units),
        }
        .ok()
    }

    /// The first date strictly after `today` matching `self.by_weekday` on an active
    /// week every `self.every` weeks from `anchor`'s ISO week.
    fn first_after_by_weekday(&self, anchor: Date, after: Date) -> Option<Date> {
        let origin_monday = week_monday(anchor)?;
        let after_monday = week_monday(after)?;
        let days_diff = i64::from(
            origin_monday
                .until((Unit::Day, after_monday))
                .ok()?
                .get_days(),
        );
        let weeks_diff = days_diff.div_euclid(7);
        let every = i64::from(self.every);
        let rem = weeks_diff.rem_euclid(every);
        if rem == 0 {
            for &day in &self.by_weekday {
                let candidate = after_monday
                    .checked_add(Span::new().try_days(day.offset_from_monday()).ok()?)
                    .ok()?;
                if candidate > after {
                    return Some(candidate);
                }
            }
        }
        let steps_ahead = if rem == 0 { every } else { every - rem };
        let next_monday = after_monday
            .checked_add(Span::new().try_weeks(steps_ahead).ok()?)
            .ok()?;
        let first_day = *self.by_weekday.first()?;
        next_monday
            .checked_add(Span::new().try_days(first_day.offset_from_monday()).ok()?)
            .ok()
    }

    /// The first date after `today` a whole number of steps (one at least) after
    /// `anchor`, each counted from `anchor` itself: the 31st of January three months on
    /// is the 30th of April, and four the 31st of May.
    pub(super) fn first_after(&self, anchor: Date, today: Date) -> Option<Date> {
        if self.unit == RecurrenceUnit::Week && !self.by_weekday.is_empty() {
            return self.first_after_by_weekday(anchor, today);
        }
        let unit = match self.unit {
            RecurrenceUnit::Day | RecurrenceUnit::Week => Unit::Day,
            RecurrenceUnit::Month => Unit::Month,
            RecurrenceUnit::Year => Unit::Year,
        };
        let between = anchor.until((unit, today)).ok()?;
        let whole = match self.unit {
            RecurrenceUnit::Day => i64::from(between.get_days()),
            RecurrenceUnit::Week => i64::from(between.get_days()) / 7,
            RecurrenceUnit::Month => i64::from(between.get_months()),
            RecurrenceUnit::Year => i64::from(between.get_years()),
        };
        // One step short of the steps that fit, so that none after today is passed.
        let mut count = (whole / i64::from(self.every)).saturating_sub(1).max(1);
        for _ in 0..4 {
            let date = anchor.checked_add(self.periods(count)?).ok()?;
            if date > today {
                return Some(date);
            }
            count = count.checked_add(1)?;
        }
        None
    }

    /// Next occurrence date after completion on `today` for `RecurrenceAnchor::Done`.
    fn next_from_done(&self, today: Date) -> Option<Date> {
        if self.unit == RecurrenceUnit::Week && !self.by_weekday.is_empty() {
            if self.every == 1 {
                return self.first_after_by_weekday(today, today);
            }
            let target_monday = week_monday(today)?
                .checked_add(Span::new().try_weeks(i64::from(self.every)).ok()?)
                .ok()?;
            let first_day = *self.by_weekday.first()?;
            return target_monday
                .checked_add(Span::new().try_days(first_day.offset_from_monday()).ok()?)
                .ok();
        }
        today.checked_add(self.periods(1)?).ok()
    }

    /// Rejects `candidate` if it falls past `self.until`.
    fn within_until(&self, candidate: Date) -> Option<Date> {
        if self.until.is_some_and(|until| candidate > until) {
            return None;
        }
        Some(candidate)
    }

    /// The due value of the next card: of the kind the completed card's is (a date, a
    /// range of dates, a time), moved on as [`RecurrenceAnchor`] says; a range keeps its
    /// length, a time its time of day in `time_zone`. Today and the day of a time are
    /// those of `time_zone`, UTC where the settings leave the zone to the device.
    /// Counted from the due date, it is after the completed card's too, a whole number
    /// of steps after the first date of the chain ([`Recurrence::from`]). A card
    /// without a due date has its next one step after today. Returns `None` past
    /// [`Recurrence::until`] or past the years a date may have.
    #[must_use]
    pub fn next_due(
        &self,
        due: Option<&PropertyValue>,
        now_millis: i64,
        time_zone: &TimeZone,
    ) -> Option<PropertyValue> {
        let zone = zone_of(time_zone);
        let today = zone
            .to_datetime(Timestamp::from_millisecond(now_millis).ok()?)
            .date();
        let next_date = |old: Date| {
            let candidate = match self.anchor {
                RecurrenceAnchor::Due => self.first_after(self.origin(old), today.max(old)),
                RecurrenceAnchor::Done => self.next_from_done(today),
            }?;
            self.within_until(candidate)
        };
        let due = due.and_then(|v| v.0.as_object());
        let from = due.and_then(|value| value.get("from"));
        if let Some(day) = from.and_then(Value::as_str) {
            let old: Date = day.parse().ok()?;
            let new = next_date(old)?;
            let mut next = json!({"from": date_text(new)?});
            if let Some(to) = due
                .and_then(|value| value.get("to"))
                .and_then(Value::as_str)
            {
                let moved = to
                    .parse::<Date>()
                    .ok()?
                    .checked_add(old.until(new).ok()?)
                    .ok()?;
                next["to"] = Value::from(date_text(moved)?);
            }
            return Some(PropertyValue(next));
        }
        if let Some(millis) = from.and_then(Value::as_i64) {
            let old = zone.to_datetime(Timestamp::from_millisecond(millis).ok()?);
            let new = next_date(old.date())?.to_datetime(old.time());
            let landing = zone.to_timestamp(new).ok()?.as_millisecond();
            let moved_by = landing.checked_sub(millis)?;
            let mut next = json!({"from": time_value(landing)?});
            if let Some(to) = due
                .and_then(|value| value.get("to"))
                .and_then(Value::as_i64)
            {
                next["to"] = Value::from(time_value(to.checked_add(moved_by)?)?);
            }
            return Some(PropertyValue(next));
        }
        // Without a due date, counted from the day it is done as with one, and counted
        // from the due date from today's week.
        let first = match self.anchor {
            RecurrenceAnchor::Done => self.next_from_done(today)?,
            RecurrenceAnchor::Due
                if self.unit == RecurrenceUnit::Week && !self.by_weekday.is_empty() =>
            {
                self.first_after_by_weekday(today, today)?
            }
            RecurrenceAnchor::Due => today.checked_add(self.periods(1)?).ok()?,
        };
        let first = self.within_until(first)?;
        Some(PropertyValue(json!({"from": date_text(first)?})))
    }
}

/// Monday of the ISO week containing `date`.
pub(super) fn week_monday(date: Date) -> Option<Date> {
    let offset = i64::from(date.weekday().to_monday_zero_offset());
    date.checked_sub(Span::new().days(offset)).ok()
}
