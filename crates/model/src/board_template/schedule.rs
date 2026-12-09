//! Recurrence schedules and rendering helpers for board card templates.

use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZoneDatabase;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use unicode_segmentation::UnicodeSegmentation as _;

use crate::refusal::{RefusalReason, Refusals};

/// Maximum length of an IANA time zone identifier.
const MAX_TZ_LEN: usize = 64;
/// The bundled tzdb sentinel meaning no real zone was set.
const UNSET_ZONE: &str = "Factory";

/// Cadence of a recurring board card template.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum TemplateRecurrenceKind {
    /// Every day at the configured local time.
    Daily,
    /// Once a week on ISO weekday `1` (Monday) through `7` (Sunday).
    Weekly,
    /// Once a month on day `1` through `31` (clamped to the last day of shorter months).
    Monthly,
}

impl TemplateRecurrenceKind {
    /// Returns the canonical wire and database string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }
}

impl fmt::Display for TemplateRecurrenceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a string names no [`TemplateRecurrenceKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("recurrence kind must be \"daily\", \"weekly\" or \"monthly\"")]
pub struct ParseTemplateRecurrenceKindError;

impl FromStr for TemplateRecurrenceKind {
    type Err = ParseTemplateRecurrenceKindError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "daily" => Ok(Self::Daily),
            "weekly" => Ok(Self::Weekly),
            "monthly" => Ok(Self::Monthly),
            _ => Err(ParseTemplateRecurrenceKindError),
        }
    }
}

/// Schedule controlling automatic recurring card creation from a template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemplateRecurrence {
    /// Cadence: `daily`, `weekly`, or `monthly`.
    pub kind: TemplateRecurrenceKind,
    /// Day selector: absent for `daily`, ISO weekday `1..=7` (Mon..Sun) for `weekly`,
    /// or day of month `1..=31` for `monthly`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1, maximum = 31, nullable = false)]
    pub day: Option<i16>,
    /// Local wall-clock time in 24-hour `HH:MM` format (`00:00`..`23:59`).
    pub time: String,
    /// Validated IANA time zone name (for example `Asia/Seoul`, `UTC`, `America/New_York`).
    pub tz: String,
}

impl TemplateRecurrence {
    /// Validates all schedule fields, recording refusals under `prefix`.
    pub fn check_into(&self, prefix: &str, refused: &mut Refusals) {
        match (self.kind, self.day) {
            (TemplateRecurrenceKind::Daily, None) => {}
            (TemplateRecurrenceKind::Daily, Some(_)) => {
                refused.refuse_within(
                    prefix,
                    "day",
                    RefusalReason::Invalid,
                    "daily recurrence must not set day",
                );
            }
            (TemplateRecurrenceKind::Weekly, Some(day)) if (1..=7).contains(&day) => {}
            (TemplateRecurrenceKind::Weekly, _) => {
                refused.refuse_within(
                    prefix,
                    "day",
                    RefusalReason::Invalid,
                    "weekly recurrence requires day between 1 (Monday) and 7 (Sunday)",
                );
            }
            (TemplateRecurrenceKind::Monthly, Some(day)) if (1..=31).contains(&day) => {}
            (TemplateRecurrenceKind::Monthly, _) => {
                refused.refuse_within(
                    prefix,
                    "day",
                    RefusalReason::Invalid,
                    "monthly recurrence requires day between 1 and 31",
                );
            }
        }
        if parse_hhmm(&self.time).is_none() {
            refused.refuse_within(
                prefix,
                "time",
                RefusalReason::Invalid,
                "recurrence time must be HH:MM (00:00 to 23:59)",
            );
        }
        if resolve_iana_tz(&self.tz).is_none() {
            refused.refuse_within(
                prefix,
                "tz",
                RefusalReason::Invalid,
                "recurrence tz must be a valid IANA time zone",
            );
        }
    }

    /// Computes the earliest scheduled timestamp (in Unix milliseconds) strictly greater
    /// than `after_millis`, using `jiff` for DST-safe local time conversion.
    #[must_use]
    pub fn next_run_after(&self, after_millis: i64) -> Option<i64> {
        let tz = resolve_iana_tz(&self.tz)?;
        let (hour, minute) = parse_hhmm(&self.time)?;
        let after_ts = Timestamp::from_millisecond(after_millis).ok()?;
        let today = tz.to_datetime(after_ts).date();
        let to_millis = |date: Date| -> Option<i64> {
            let dt = date.at(hour, minute, 0, 0);
            tz.to_ambiguous_timestamp(dt)
                .compatible()
                .ok()
                .map(Timestamp::as_millisecond)
        };

        match self.kind {
            TemplateRecurrenceKind::Daily => {
                let candidate = to_millis(today)?;
                if candidate > after_millis {
                    Some(candidate)
                } else {
                    to_millis(today.tomorrow().ok()?)
                }
            }
            TemplateRecurrenceKind::Weekly => {
                let day = i8::try_from(self.day?).ok()?;
                let target = Weekday::from_monday_one_offset(day).ok()?;
                let offset = i64::from(
                    (target.to_monday_zero_offset() - today.weekday().to_monday_zero_offset())
                        .rem_euclid(7),
                );
                let first = today.checked_add(jiff::ToSpan::days(offset)).ok()?;
                let candidate = to_millis(first)?;
                if candidate > after_millis {
                    Some(candidate)
                } else {
                    let next_week = first.checked_add(jiff::ToSpan::days(7)).ok()?;
                    to_millis(next_week)
                }
            }
            TemplateRecurrenceKind::Monthly => {
                let target_day = i8::try_from(self.day?).ok()?;
                if !(1..=31).contains(&target_day) {
                    return None;
                }
                let mut year = today.year();
                let mut month = today.month();
                for _ in 0..3 {
                    let first_of_month = Date::new(year, month, 1).ok()?;
                    let clamped_day = target_day.min(first_of_month.days_in_month());
                    let date = Date::new(year, month, clamped_day).ok()?;
                    let candidate = to_millis(date)?;
                    if candidate > after_millis {
                        return Some(candidate);
                    }
                    if month == 12 {
                        year = year.checked_add(1)?;
                        month = 1;
                    } else {
                        month += 1;
                    }
                }
                None
            }
        }
    }
}

/// Parses a strict `HH:MM` 24-hour time string: four ASCII digits, as the database's
/// check of `recurrence_time` takes them (a sign, which `i8` parsing takes, is refused).
#[must_use]
pub fn parse_hhmm(raw: &str) -> Option<(i8, i8)> {
    let bytes = raw.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return None;
    }
    if !bytes[..2].iter().chain(&bytes[3..]).all(u8::is_ascii_digit) {
        return None;
    }
    let hour = raw[..2].parse::<i8>().ok()?;
    let minute = raw[3..].parse::<i8>().ok()?;
    if (0..=23).contains(&hour) && (0..=59).contains(&minute) {
        Some((hour, minute))
    } else {
        None
    }
}

/// Resolves an exact, case-sensitive IANA time zone from the bundled database.
#[must_use]
pub fn resolve_iana_tz(name: &str) -> Option<jiff::tz::TimeZone> {
    if name.is_empty() || name.len() > MAX_TZ_LEN || name == UNSET_ZONE || name == "auto" {
        return None;
    }
    let tz = TimeZoneDatabase::bundled().get(name).ok()?;
    (tz.iana_name() == Some(name)).then_some(tz)
}

/// Renders `pattern` substituting `{{date}}` (`YYYY-MM-DD`) and `{{week}}` (`YYYY-Www`)
/// in `tz_name` (defaulting to UTC). Falls back to `fallback_name` when `pattern` is blank.
#[must_use]
pub fn render_title_pattern(
    pattern: &str,
    fallback_name: &str,
    at_millis: i64,
    tz_name: Option<&str>,
) -> String {
    let trimmed = pattern.trim();
    let source = if trimmed.is_empty() {
        fallback_name.trim()
    } else {
        trimmed
    };
    let tz = tz_name
        .and_then(resolve_iana_tz)
        .unwrap_or(jiff::tz::TimeZone::UTC);
    let ts = Timestamp::from_millisecond(at_millis).unwrap_or(Timestamp::UNIX_EPOCH);
    let date = tz.to_datetime(ts).date();
    let iso = date.iso_week_date();
    let date_text = format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day());
    let week_text = format!("{:04}-W{:02}", iso.year(), iso.week());
    source
        .replace("{{date}}", &date_text)
        .replace("{{week}}", &week_text)
}

/// Converts a template's icon string into a valid card icon (at most one grapheme).
#[must_use]
pub fn card_icon_for_template(icon: &str) -> String {
    if !icon.contains('\0') && icon.graphemes(true).count() <= 1 {
        icon.to_owned()
    } else {
        String::new()
    }
}
