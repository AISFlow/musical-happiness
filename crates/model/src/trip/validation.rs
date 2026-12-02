//! Shared validation helpers and size limits for Trip request bodies.

use crate::date_value::is_calendar_date;
use crate::refusal::{RefusalReason, Refusals};

/// Maximum characters for titles, names, and providers.
pub const TRIP_MAX_TITLE_CHARS: usize = 200;
/// Maximum characters for short labels (roles, regions, codes, confirmation numbers).
pub const TRIP_MAX_SHORT_CHARS: usize = 120;
/// Maximum characters for URLs.
pub const TRIP_MAX_URL_CHARS: usize = 2048;
/// Maximum characters for long notes (tips, meals, policies, weather).
pub const TRIP_MAX_NOTE_CHARS: usize = 4000;
/// Maximum characters for an encoded Google route polyline.
pub const TRIP_MAX_POLYLINE_CHARS: usize = 65_536;
/// Maximum characters for an ISO currency code.
pub const TRIP_MAX_CURRENCY_CHARS: usize = 8;
/// Maximum number of trip principles.
pub const TRIP_MAX_PRINCIPLES: usize = 30;
/// Maximum number of attached file IDs per stop, booking, or expense.
pub const TRIP_MAX_FILE_IDS: usize = 20;
/// Maximum number of explicit split rows per expense.
pub const TRIP_MAX_SPLITS_PER_EXPENSE: usize = 100;

/// Returns whether `text` is a valid 24-hour `HH:MM` clock string (`00:00`..=`23:59`).
#[must_use]
pub(crate) fn is_clock_hhmm(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return false;
    }
    let Ok(hour) = text[0..2].parse::<u8>() else {
        return false;
    };
    let Ok(min) = text[3..5].parse::<u8>() else {
        return false;
    };
    hour < 24 && min < 60
}

/// Checks text length and absence of NUL bytes.
pub(super) fn check_text(
    refused: &mut Refusals,
    field: &'static str,
    value: &str,
    max_chars: usize,
) {
    if value.contains('\0') {
        refused.refuse(
            field,
            RefusalReason::InvalidCharacters,
            format!("{field} cannot contain NUL characters"),
        );
    } else if value.chars().count() > max_chars {
        refused.refuse(
            field,
            RefusalReason::TooLong,
            format!("{field} must be at most {max_chars} characters"),
        );
    }
}

pub(super) fn check_required_text(
    refused: &mut Refusals,
    field: &'static str,
    value: &str,
    max_chars: usize,
) {
    if value.trim().is_empty() {
        refused.refuse(
            field,
            RefusalReason::Required,
            format!("{field} is required"),
        );
        return;
    }
    check_text(refused, field, value, max_chars);
}

pub(super) fn check_opt_date(refused: &mut Refusals, field: &'static str, value: Option<&str>) {
    if let Some(date) = value
        && !is_calendar_date(date)
    {
        refused.refuse(
            field,
            RefusalReason::InvalidFormat,
            format!("{field} must be YYYY-MM-DD"),
        );
    }
}

pub(super) fn check_opt_clock(refused: &mut Refusals, field: &'static str, value: Option<&str>) {
    if let Some(clock) = value
        && !is_clock_hhmm(clock)
    {
        refused.refuse(
            field,
            RefusalReason::InvalidFormat,
            format!("{field} must be HH:MM (00:00..23:59)"),
        );
    }
}

pub(super) fn check_currency(refused: &mut Refusals, field: &'static str, value: &str) {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > TRIP_MAX_CURRENCY_CHARS
        || !trimmed.chars().all(|c| c.is_ascii_alphabetic())
    {
        refused.refuse(
            field,
            RefusalReason::InvalidFormat,
            format!("{field} must be an ASCII currency code such as KRW or USD"),
        );
    }
}

pub(super) fn check_file_ids(refused: &mut Refusals, file_ids: &[String]) {
    if file_ids.len() > TRIP_MAX_FILE_IDS {
        refused.refuse(
            "fileIds",
            RefusalReason::TooLong,
            format!("at most {TRIP_MAX_FILE_IDS} files may be linked"),
        );
        return;
    }
    for id in file_ids {
        if id.trim().is_empty() || id.contains('\0') || id.len() > TRIP_MAX_SHORT_CHARS {
            refused.refuse(
                "fileIds",
                RefusalReason::InvalidFormat,
                "each fileId must be a valid non-empty file identifier",
            );
            break;
        }
    }
}

pub(super) const fn default_weight() -> i32 {
    1
}
