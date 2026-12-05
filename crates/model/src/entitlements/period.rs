//! The calendar month the monthly usage of an organization is counted in.

use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::Offset;

/// The first and the last year a period may be of: a month whose next month the clock
/// still holds.
const YEARS: std::ops::RangeInclusive<i16> = 1..=9998;

/// A calendar month in UTC, written `YYYY-MM`: what one row of the monthly usage
/// counts. A new month starts a new row by itself, so nothing resets the counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeriodYm {
    year: i16,
    month: i8,
}

/// Text that is no `YYYY-MM` of a year from 1 to 9998, or an instant out of them.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no month YYYY-MM from 0001-01 to 9998-12")]
pub struct ParsePeriodError(String);

impl PeriodYm {
    /// The month in UTC of the instant `millis`, in milliseconds since the Unix epoch.
    ///
    /// # Errors
    ///
    /// Returns [`ParsePeriodError`] for an instant before the year 1 or after 9998.
    pub fn of_millis(millis: i64) -> Result<Self, ParsePeriodError> {
        let out = || ParsePeriodError(format!("{millis} ms"));
        let instant = Timestamp::from_millisecond(millis).map_err(|_| out())?;
        let date = Offset::UTC.to_datetime(instant).date();
        Self::new(date.year(), date.month()).ok_or_else(out)
    }

    fn new(year: i16, month: i8) -> Option<Self> {
        (YEARS.contains(&year) && (1..=12).contains(&month)).then_some(Self { year, month })
    }

    /// When the month starts, in milliseconds since the Unix epoch.
    #[must_use]
    pub fn starts_at_millis(self) -> i64 {
        first_instant(self.year, self.month).as_millisecond()
    }

    /// When the next month starts, and with it a count of its own: the reset of this
    /// one.
    #[must_use]
    pub fn resets_at(self) -> Timestamp {
        if self.month == 12 {
            first_instant(self.year + 1, 1)
        } else {
            first_instant(self.year, self.month + 1)
        }
    }

    /// [`PeriodYm::resets_at`], in milliseconds since the Unix epoch.
    #[must_use]
    pub fn resets_at_millis(self) -> i64 {
        self.resets_at().as_millisecond()
    }
}

/// The first instant of the month `month` of `year` in UTC.
fn first_instant(year: i16, month: i8) -> Timestamp {
    let start = Date::new(year, month, 1)
        .expect("a period's month, or the one after it, is a date the clock holds")
        .to_datetime(jiff::civil::Time::midnight());
    Offset::UTC
        .to_timestamp(start)
        .expect("the first of a month of the years 1 to 9999 is an instant in UTC")
}

impl serde::Serialize for PeriodYm {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for PeriodYm {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for PeriodYm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

impl FromStr for PeriodYm {
    type Err = ParsePeriodError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let refused = || ParsePeriodError(text.to_owned());
        let (year, month) = text.split_once('-').ok_or_else(refused)?;
        let digits = |part: &str, count: usize| {
            part.len() == count && part.bytes().all(|byte| byte.is_ascii_digit())
        };
        if !digits(year, 4) || !digits(month, 2) {
            return Err(refused());
        }
        let year: i16 = year.parse().map_err(|_| refused())?;
        let month: i8 = month.parse().map_err(|_| refused())?;
        Self::new(year, month).ok_or_else(refused)
    }
}
