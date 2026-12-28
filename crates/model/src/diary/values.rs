//! The values of an entry of a diary: its day, a day of any year, and its mood.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

use super::{DAYS_PER_LIST, ENTRY_DAYS_AHEAD};

/// A day of the calendar, as a diary's entry is of one: no time and no time zone, since
/// the day is the one its writer's device said it was. Written `2026-11-21`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DiaryDate(jiff::civil::Date);

/// Error returned when a text is no day of the calendar as [`DiaryDate`] writes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a day is written as `2026-11-21`, and is a day of the calendar")]
pub struct ParseDiaryDateError;

impl DiaryDate {
    /// The day of `year`, `month` and `day`, if the calendar has it: the year from 1 to
    /// 9999, and 29 February in a leap year only.
    #[must_use]
    pub fn new(year: i16, month: i8, day: i8) -> Option<Self> {
        if !(1..=9999).contains(&year) {
            return None;
        }
        jiff::civil::Date::new(year, month, day).ok().map(Self)
    }

    /// The day it is at `millis` (since the Unix epoch) in UTC; `None` for a time
    /// outside the years a day may be of, which no clock gives.
    #[must_use]
    pub fn of_utc_millis(millis: i64) -> Option<Self> {
        let time = jiff::Timestamp::from_millisecond(millis).ok()?;
        let date = jiff::tz::TimeZone::UTC.to_datetime(time).date();
        Self::new(date.year(), date.month(), date.day())
    }

    /// The day `days` after this one (before it, for a negative number); `None` past
    /// the years a day may be of.
    #[must_use]
    pub fn plus_days(self, days: i32) -> Option<Self> {
        let span = jiff::Span::new().try_days(days).ok()?;
        let date = self.0.checked_add(span).ok()?;
        Self::new(date.year(), date.month(), date.day())
    }

    /// Its month and its day without its year, `11-21`: what the entries of one page of
    /// a diary share, each of another year. 29 February is a day of its own, which only
    /// leap years have.
    #[must_use]
    pub fn month_day(self) -> MonthDay {
        MonthDay {
            month: self.0.month(),
            day: self.0.day(),
        }
    }

    /// Its year.
    #[must_use]
    pub fn year(self) -> i16 {
        self.0.year()
    }

    /// Underlying civil date for crate-internal calendar calculations.
    #[must_use]
    pub(crate) const fn civil_date(self) -> jiff::civil::Date {
        self.0
    }

    /// Unix epoch date (`1970-01-01`), used as an infallible fallback outside years 1..=9999.
    pub(crate) const UNIX_EPOCH: Self = Self(jiff::civil::date(1970, 1, 1));
}

impl fmt::Display for DiaryDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let date = self.0;
        write!(
            f,
            "{:04}-{:02}-{:02}",
            date.year(),
            date.month(),
            date.day()
        )
    }
}

impl FromStr for DiaryDate {
    type Err = ParseDiaryDateError;

    /// Reads a day exactly as [`DiaryDate`] displays it: four digits, two and two, with
    /// `-` between. Nothing else a date is written as elsewhere is taken, so that a day
    /// is stored in one form and days compare as their texts do.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (year, month_day) = text.split_at_checked(4).ok_or(ParseDiaryDateError)?;
        let month_day: MonthDay = month_day
            .strip_prefix('-')
            .ok_or(ParseDiaryDateError)?
            .parse()
            .map_err(|_| ParseDiaryDateError)?;
        let year = digits(year).ok_or(ParseDiaryDateError)?;
        let year = i16::try_from(year).map_err(|_| ParseDiaryDateError)?;
        Self::new(year, month_day.month, month_day.day).ok_or(ParseDiaryDateError)
    }
}

impl Serialize for DiaryDate {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for DiaryDate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// The number that `text` is if it is digits and nothing else.
fn digits(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// A month and a day of it without a year, as the page of a diary is of one: `11-21`.
/// 29 February is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MonthDay {
    month: i8,
    day: i8,
}

/// Error returned when a text is no month and day as [`MonthDay`] writes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a month and its day are written as `11-21`, and are a day some year has")]
pub struct ParseMonthDayError;

impl fmt::Display for MonthDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}-{:02}", self.month, self.day)
    }
}

impl FromStr for MonthDay {
    type Err = ParseMonthDayError;

    /// Reads a month and a day exactly as [`MonthDay`] displays them, and takes those a
    /// leap year has: `02-29` is one, `02-30` none.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (month, day) = text.split_once('-').ok_or(ParseMonthDayError)?;
        if month.len() != 2 || day.len() != 2 {
            return Err(ParseMonthDayError);
        }
        let part = |text: &str| digits(text).and_then(|number| i8::try_from(number).ok());
        let (month, day) = part(month).zip(part(day)).ok_or(ParseMonthDayError)?;
        // A leap year has every month and day there is.
        jiff::civil::Date::new(2000, month, day)
            .map(|_| Self { month, day })
            .map_err(|_| ParseMonthDayError)
    }
}

/// How the day of an entry was, as its writer marks it: one of five, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Mood {
    /// The best of days.
    Great,
    /// A good day.
    Good,
    /// Neither good nor bad.
    Okay,
    /// A bad day.
    Bad,
    /// The worst of days.
    Awful,
}

impl Mood {
    /// Every mood there is, from the best to the worst.
    pub const ALL: [Self; 5] = [Self::Great, Self::Good, Self::Okay, Self::Bad, Self::Awful];

    /// Returns the wire and database form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Great => "great",
            Self::Good => "good",
            Self::Okay => "okay",
            Self::Bad => "bad",
            Self::Awful => "awful",
        }
    }
}

impl fmt::Display for Mood {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a text names no mood.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the text names no mood")]
pub struct ParseMoodError;

impl FromStr for Mood {
    type Err = ParseMoodError;

    /// Reads the wire and database form ([`Mood::as_str`]), exactly.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|mood| mood.as_str() == text)
            .ok_or(ParseMoodError)
    }
}

impl DiaryDate {
    /// Whether the days from this one to `to` are no more than are listed at once
    /// ([`DAYS_PER_LIST`]). A range that ends before it begins is of no days.
    #[must_use]
    pub fn lists_to(self, to: Self) -> bool {
        self.plus_days(i32::from(DAYS_PER_LIST) - 1)
            .is_none_or(|last| to <= last)
    }

    /// Whether an entry of this day may be made when the server's own day is `today`:
    /// any day up to [`ENTRY_DAYS_AHEAD`] days past it.
    #[must_use]
    pub fn is_within_reach_of(self, today: Self) -> bool {
        today
            .plus_days(ENTRY_DAYS_AHEAD)
            .is_none_or(|latest| self <= latest)
    }
}
