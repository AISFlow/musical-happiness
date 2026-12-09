//! Roam Research's JSON export: a list of pages, each a tree of blocks (`string`, `uid`,
//! `heading`, `children`) with the times they were made and changed, read into the
//! outlines the outliners' pages are made of. The JSON is bounded in size and nesting
//! before it is parsed, off the runtime.

use std::path::Path;
use std::time::Instant;

use jiff::civil::Date;
use serde::Deserialize;

use super::super::bundle::{check_json_safety, read_bounded_file};
use super::super::summary::{BundleLimits, ImportFormat};
use super::outline::{Outline, OutlineBlock};
use super::outliners::{OutlinePage, add_pages};
use super::{Exported, off_runtime};
use crate::error::AppError;

/// The largest Roam JSON read.
pub(super) const MOST_ROAM_JSON_BYTES: u64 = 64 * 1024 * 1024;
/// How deep the JSON of Roam may nest: two levels for each level of blocks.
const MOST_ROAM_JSON_DEPTH: usize = 120;
/// The most blocks of an export.
const MOST_BLOCKS: usize = 2_000_000;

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

#[derive(Debug, Deserialize)]
struct RoamPage {
    #[serde(default)]
    title: String,
    #[serde(default)]
    uid: Option<String>,
    #[serde(default)]
    children: Vec<RoamBlock>,
    #[serde(default, rename = "create-time")]
    create_time: Option<i64>,
    #[serde(default, rename = "edit-time")]
    edit_time: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct RoamBlock {
    #[serde(default)]
    string: String,
    #[serde(default)]
    uid: Option<String>,
    #[serde(default)]
    heading: Option<u8>,
    #[serde(default)]
    children: Vec<RoamBlock>,
}

/// Reads a Roam JSON export uploaded as it is, off the runtime and within the import's
/// deadline.
pub(super) async fn read_roam_file(
    path: &Path,
    limits: &BundleLimits,
    deadline: Instant,
) -> Result<Exported, AppError> {
    let bytes = read_bounded_file(path, MOST_ROAM_JSON_BYTES).await?;
    let depth = limits.max_json_nesting_depth.max(MOST_ROAM_JSON_DEPTH);
    let mut exported = off_runtime(limits, deadline, move || {
        let mut exported = Exported::new(ImportFormat::Roam);
        add_roam_json(&mut exported, &bytes, depth)?;
        Ok(exported)
    })
    .await?;
    if exported.notes.is_empty() {
        return Err(AppError::bad_request("the Roam export holds no pages"));
    }
    exported.title = None;
    Ok(exported)
}

/// Adds the pages of the Roam JSON `bytes` to `exported`.
pub(super) fn add_roam_json(
    exported: &mut Exported,
    bytes: &[u8],
    depth: usize,
) -> Result<(), AppError> {
    check_json_safety(bytes, depth)?;
    let pages: Vec<RoamPage> = serde_json::from_slice(bytes).map_err(|error| {
        AppError::bad_request(format_args!("the file is not a Roam JSON export: {error}"))
    })?;
    let mut blocks_seen = 0_usize;
    let mut outlined = Vec::with_capacity(pages.len());
    for page in pages {
        let mut outline = Outline::default();
        let mut stack: Vec<(&RoamBlock, usize)> =
            page.children.iter().rev().map(|block| (block, 0)).collect();
        while let Some((block, depth)) = stack.pop() {
            blocks_seen += 1;
            if blocks_seen > MOST_BLOCKS {
                return Err(AppError::too_large(
                    format_args!("the Roam export holds more than {MOST_BLOCKS} blocks"),
                    u64::try_from(MOST_BLOCKS).unwrap_or(u64::MAX),
                ));
            }
            outline.blocks.push(OutlineBlock {
                depth,
                text: block.string.replace('\0', ""),
                uid: block.uid.clone(),
                heading: block.heading.filter(|level| *level > 0),
            });
            stack.extend(block.children.iter().rev().map(|child| (child, depth + 1)));
        }
        let day = daily_date(&page.title).or_else(|| page.uid.as_deref().and_then(uid_date));
        outlined.push(OutlinePage {
            title: page.title.replace('\0', ""),
            outline,
            day,
            created: page.create_time.filter(|ms| *ms > 0),
            updated: page.edit_time.filter(|ms| *ms > 0),
            ..OutlinePage::default()
        });
    }
    add_pages(exported, outlined, super::outline::Dialect::Roam);
    Ok(())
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
fn uid_date(uid: &str) -> Option<Date> {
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
