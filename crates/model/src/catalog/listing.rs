//! What a list of entries asks for (filters and the keyset cursor), the page it
//! answers with, and the recap of a catalog or of every catalog of a workspace.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::CatalogEntry;
use crate::{is_calendar_date, is_id};

/// The most entries one page has.
pub const MAX_ENTRY_PAGE: u32 = 500;
/// How many entries a page has when the request names no limit.
pub const DEFAULT_ENTRY_PAGE: u32 = 60;

/// What a list of entries asks for. Every filter narrows the list; none is a filter.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CatalogEntryFilter {
    /// The one catalog listed; `None` for every catalog of the workspace.
    pub catalog_id: Option<String>,
    /// The lowest rating, in half stars (`1..=10`); unrated entries are left out.
    pub min_rating_half: Option<u8>,
    /// A tag every entry has.
    pub tag: Option<String>,
    /// The year every entry was experienced in.
    pub year: Option<i32>,
    /// `Some(true)` for entries on the map alone, `Some(false)` for those off it.
    pub has_location: Option<bool>,
    /// Words each in the title, subtitle, one-line review, place name or region.
    pub words: Vec<String>,
    /// Where the previous page ended.
    pub after: Option<CatalogEntryCursor>,
    /// How many entries the page has at most (`1..=500`).
    pub limit: u32,
}

/// Where a page of entries ended: the last entry's day, time of recording and
/// identifier, the order of every list of entries (newest day first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntryCursor {
    /// The day of the last entry, or empty.
    pub experienced_on: String,
    /// When the last entry was recorded, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// The identifier of the last entry.
    pub id: String,
}

impl CatalogEntryCursor {
    /// The cursor after `entry`.
    #[must_use]
    pub fn after(entry: &CatalogEntry) -> Self {
        Self {
            experienced_on: entry.experienced_on.clone(),
            created_at: entry.created_at,
            id: entry.id.clone(),
        }
    }
}

impl fmt::Display for CatalogEntryCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let day = if self.experienced_on.is_empty() {
            "-"
        } else {
            &self.experienced_on
        };
        write!(f, "{day}~{}~{}", self.created_at, self.id)
    }
}

/// A cursor that is none [`CatalogEntryCursor`] wrote.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cursor is not one a page of entries gave")]
pub struct BadCursor;

impl FromStr for CatalogEntryCursor {
    type Err = BadCursor;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split('~');
        let (Some(day), Some(created), Some(id), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(BadCursor);
        };
        let experienced_on = if day == "-" { "" } else { day };
        if !(experienced_on.is_empty() || is_calendar_date(experienced_on)) || !is_id(id) {
            return Err(BadCursor);
        }
        Ok(Self {
            experienced_on: experienced_on.to_owned(),
            created_at: created.parse().map_err(|_| BadCursor)?,
            id: id.to_owned(),
        })
    }
}

/// A lowest rating in stars, `0.5` to `5` in steps of a half (`"4"`, `"4.5"`), as half
/// stars; `None` for anything else.
#[must_use]
pub fn parse_min_rating(text: &str) -> Option<u8> {
    let (whole, half) = match text.split_once('.') {
        None => (text, 0),
        Some((whole, "0")) => (whole, 0),
        Some((whole, "5")) => (whole, 1),
        Some(_) => return None,
    };
    if whole.len() != 1 {
        return None;
    }
    let stars: u8 = whole.parse().ok()?;
    let halves = stars.checked_mul(2)?.checked_add(half)?;
    (1..=10).contains(&halves).then_some(halves)
}

/// A year of four digits, `1900..=2999`; `None` for anything else.
#[must_use]
pub fn parse_year(text: &str) -> Option<i32> {
    if text.len() != 4 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse()
        .ok()
        .filter(|year| (1900..=2999).contains(year))
}

/// A page of entries, newest day first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntryPage {
    /// The entries of the page.
    pub entries: Vec<CatalogEntry>,
    /// What the next page asks for as `cursor`; `None` on the last page.
    pub next_cursor: Option<String>,
}

/// A name and how many entries have it, for the recap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CatalogTally {
    /// The country code or the region.
    pub name: String,
    /// How many entries have it.
    pub count: u64,
}

/// What a catalog, or every catalog of a workspace, holds for a year or for all time,
/// counted by the server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CatalogRecap {
    /// The year counted; `None` for all time.
    pub year: Option<i32>,
    /// How many entries there are.
    pub total_count: u64,
    /// How many of them have a place on the map.
    pub placed_count: u64,
    /// How many of them are rated.
    pub rated_count: u64,
    /// How many of them have a cover photo.
    pub photo_count: u64,
    /// The mean rating in half stars (`1.0..=10.0`); `None` with nothing rated.
    pub average_rating_half: Option<f64>,
    /// How many entries have each rating: index 0 is half a star, index 9 five stars.
    pub rating_histogram: Vec<u64>,
    /// The five best rated entries, the newest first among equals.
    pub top_entries: Vec<CatalogEntry>,
    /// The countries most entries are in, at most ten.
    pub top_countries: Vec<CatalogTally>,
    /// The regions most entries are in, at most ten.
    pub top_regions: Vec<CatalogTally>,
    /// How many entries were experienced in each month, January first: of the year, or,
    /// for all time, of every year together.
    pub monthly_counts: Vec<u64>,
    /// The first day an entry was experienced, or empty.
    pub first_day: String,
    /// The last day an entry was experienced, or empty.
    pub last_day: String,
}
