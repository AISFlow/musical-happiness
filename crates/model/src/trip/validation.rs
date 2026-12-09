//! Shared validation helpers and size limits of a trip's requests.

use crate::date_value::is_calendar_date;
use crate::refusal::{RefusalReason, Refusals};

/// Maximum characters for titles, names, and providers.
pub const TRIP_MAX_TITLE_CHARS: usize = 200;
/// Maximum characters for short labels (roles, regions, codes, confirmation numbers).
pub const TRIP_MAX_SHORT_CHARS: usize = 120;
/// Maximum characters for long notes (tips, meals, policies, weather).
pub const TRIP_MAX_NOTE_CHARS: usize = 4000;
/// Maximum characters for an ISO currency code.
pub const TRIP_MAX_CURRENCY_CHARS: usize = 8;
/// Maximum number of receipts attached to one expense.
pub const TRIP_MAX_FILE_IDS: usize = 20;
/// Maximum number of explicit split rows per expense.
pub const TRIP_MAX_SPLITS_PER_EXPENSE: usize = 100;
/// Largest amount in minor units an expense, a share or a booking's cost may hold
/// (10^15): far above any trip's spending, and low enough that the settlement sums every
/// expense of a trip without leaving `i64` (5,000 × 10^15 < `i64::MAX`). The settlement
/// holds an expense converted at its rate to the same limit, and reports one above it as
/// unmapped.
pub const TRIP_MAX_AMOUNT_MINOR: i64 = 1_000_000_000_000_000;
/// Largest `sortOrder` (by magnitude) a row may be given: appending adds 10 to the
/// largest of a list, which then stays far inside `i32`.
pub const TRIP_MAX_SORT_ORDER: i32 = 1_000_000_000;

/// A list of a trip's rows, each with the most rows a trip may hold of it: every read of a
/// trip (`getTrip`, its exports, its settlement, its public snapshot) returns whole lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TripList {
    /// Travelers (200).
    Travelers,
    /// Expenses (5,000).
    Expenses,
    /// Notes: the overview, the days and the Plan B (200).
    Notes,
}

impl TripList {
    /// The most rows of this list one trip holds.
    #[must_use]
    pub const fn max_rows(self) -> usize {
        match self {
            Self::Travelers | Self::Notes => 200,
            Self::Expenses => 5_000,
        }
    }

    /// The list's name as a refusal and a warning name it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Travelers => "travelers",
            Self::Expenses => "expenses",
            Self::Notes => "notes",
        }
    }

    /// The refusal of a row that would take the list past [`Self::max_rows`].
    #[must_use]
    pub fn full(self) -> Refusals {
        let mut refused = Refusals::new();
        refused.refuse(
            self.as_str(),
            RefusalReason::TooLong,
            format!("a trip holds at most {} {}", self.max_rows(), self.as_str()),
        );
        refused
    }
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

/// Whether `url` is a link a browser opens as a page: `http://` or `https://`, letters
/// in any case.
#[must_use]
pub fn is_web_url(url: &str) -> bool {
    let bytes = url.as_bytes();
    [b"http://".as_slice(), b"https://".as_slice()]
        .iter()
        .any(|scheme| {
            bytes
                .get(..scheme.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
        })
}

/// Checks an optional `sortOrder` against [`TRIP_MAX_SORT_ORDER`].
pub(super) fn check_sort_order(refused: &mut Refusals, value: Option<i32>) {
    if let Some(order) = value
        && !(-TRIP_MAX_SORT_ORDER..=TRIP_MAX_SORT_ORDER).contains(&order)
    {
        refused.refuse(
            "sortOrder",
            RefusalReason::Invalid,
            format!("sortOrder must be between -{TRIP_MAX_SORT_ORDER} and {TRIP_MAX_SORT_ORDER}"),
        );
    }
}

/// Checks an amount in minor units: `0..=TRIP_MAX_AMOUNT_MINOR`.
pub(super) fn check_amount(refused: &mut Refusals, field: &'static str, value: i64) {
    if !(0..=TRIP_MAX_AMOUNT_MINOR).contains(&value) {
        refused.refuse(
            field,
            RefusalReason::Invalid,
            format!("{field} must be between 0 and {TRIP_MAX_AMOUNT_MINOR}"),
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
