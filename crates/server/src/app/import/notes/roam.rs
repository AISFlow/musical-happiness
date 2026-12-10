//! Roam Research's JSON export: a list of pages, each a tree of blocks (`string`, `uid`,
//! `heading`, `children`) with the times they were made and changed, read into the
//! outlines the outliners' pages are made of ([`super::roam_json`]). The JSON is bounded
//! in size and nesting before it is read, and what it holds as it is read, off the
//! runtime.

use std::path::Path;
use std::time::Instant;

use jiff::civil::Date;

use super::super::bundle::{check_json_safety, read_bounded_file};
use super::super::summary::{BundleLimits, ImportFormat};
use super::outline::Dialect;
use super::outliners::add_pages;
use super::roam_json::{Unread, read_pages};
use super::{Exported, off_runtime};
use crate::error::AppError;

/// The largest Roam JSON read.
pub(super) const MOST_ROAM_JSON_BYTES: u64 = 64 * 1024 * 1024;
/// How deep the JSON of Roam may nest: two levels for each level of blocks.
const MOST_ROAM_JSON_DEPTH: usize = 120;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Reads a Roam JSON export uploaded as it is, off the runtime and within the import's
/// deadline.
pub(super) async fn read_roam_file(
    path: &Path,
    limits: &BundleLimits,
    deadline: Instant,
) -> Result<Exported, AppError> {
    let bytes = read_bounded_file(path, MOST_ROAM_JSON_BYTES).await?;
    let depth = limits.max_json_nesting_depth.max(MOST_ROAM_JSON_DEPTH);
    let most_pages = usize::try_from(limits.max_entries).unwrap_or(usize::MAX);
    let mut exported = off_runtime(limits, deadline, move || {
        let mut exported = Exported::new(ImportFormat::Roam);
        match add_roam_json(&mut exported, &bytes, depth, most_pages) {
            Ok(()) => Ok(exported),
            Err(Unread::Refused(error)) => Err(error),
            Err(Unread::NotRoam(reason)) => Err(AppError::bad_request(format_args!(
                "the file is not a Roam JSON export: {reason}"
            ))),
        }
    })
    .await?;
    if exported.notes.is_empty() {
        return Err(AppError::bad_request("the Roam export holds no pages"));
    }
    exported.title = None;
    Ok(exported)
}

/// Adds the pages of the Roam JSON `bytes`, nesting at most `depth` deep, to `exported`,
/// with no more than `most_pages` pages among the notes it has. Nothing is added from a
/// JSON that is not read whole.
///
/// # Errors
///
/// [`Unread::NotRoam`] where the JSON is unsafe or not of Roam's shape;
/// [`Unread::Refused`] where it holds more than the import may.
pub(super) fn add_roam_json(
    exported: &mut Exported,
    bytes: &[u8],
    depth: usize,
    most_pages: usize,
) -> Result<(), Unread> {
    check_json_safety(bytes, depth).map_err(|error| Unread::NotRoam(error.to_string()))?;
    let mut held = exported.held;
    let most_pages = most_pages.saturating_sub(exported.notes.len());
    let pages = read_pages(bytes, &mut held, most_pages)?;
    exported.held = held;
    add_pages(exported, pages, Dialect::Roam).map_err(Unread::Refused)
}

/// The day a Roam daily page is titled (`January 31st, 2024`).
pub(super) fn daily_date(title: &str) -> Option<Date> {
    let (month_name, rest) = title.trim().split_once(' ')?;
    let month = MONTHS.iter().position(|name| *name == month_name)? + 1;
    let (day, year) = rest.split_once(", ")?;
    let day = day
        .trim_end_matches("st")
        .trim_end_matches("nd")
        .trim_end_matches("rd")
        .trim_end_matches("th");
    let year: i16 = year.trim().parse().ok()?;
    Date::new(year, i8::try_from(month).ok()?, day.parse().ok()?).ok()
}

/// The day a Roam daily page's uid names (`01-31-2024`).
pub(super) fn uid_date(uid: &str) -> Option<Date> {
    let mut parts = uid.split('-');
    let month: i8 = parts.next()?.parse().ok()?;
    let day: i8 = parts.next()?.parse().ok()?;
    let year: i16 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || uid.len() != 10 {
        return None;
    }
    Date::new(year, month, day).ok()
}

/// The names a journal's day is linked by: Roam's (`January 31st, 2024`), Logseq's
/// default (`Jan 31st, 2024`) and its file's (`2024_01_31`).
pub(super) fn day_names(day: Date) -> [String; 3] {
    let month = MONTHS[usize::try_from(day.month() - 1).unwrap_or(0)];
    let ordinal = ordinal(day.day());
    let year = day.year();
    [
        format!("{month} {ordinal}, {year}"),
        format!("{} {ordinal}, {year}", &month[..3]),
        format!("{year:04}_{:02}_{:02}", day.month(), day.day()),
    ]
}

fn ordinal(day: i8) -> String {
    let suffix = match (day % 10, day % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{day}{suffix}")
}
