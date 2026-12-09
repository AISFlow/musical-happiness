//! Bookmarks in the CSV exports of Pocket (`title,url,time_added,tags,status`), Raindrop
//! (`id,title,note,excerpt,url,folder,tags,created,cover,highlights,favorite`) and
//! Instapaper (`URL,Title,Selection,Folder,Timestamp`). A column is found by its header,
//! by any of the names those exports have given it, so an export that adds or moves one
//! is read all the same; a file without a column of addresses is no bookmarks export.
//!
//! Each row is read as bytes: a row that is not UTF-8 is skipped and counted, and the
//! rest are read. Rows past [`IMPORT_MAX_BOOKMARKS`] are counted, not read.

use std::fmt;

use csv::{ByteRecord, ReaderBuilder};
use fvoci_model::reader::{IMPORT_MAX_BOOKMARKS, MAX_TAGS};

use super::bookmarks::{Bookmarks, Draft, keep};
use super::{ColdStartWarningCode, Report, saved_at};
use crate::egress::Addresses;

/// The names each column has in some export, in lower case.
const ADDRESS: &[&str] = &["url", "link", "href", "address"];
const TITLE: &[&str] = &["title", "name"];
const NOTE: &[&str] = &["note", "notes", "description", "comment"];
const EXCERPT: &[&str] = &["excerpt"];
const FOLDER: &[&str] = &["folder", "collection"];
const TAGS: &[&str] = &["tags", "tag"];
const SAVED: &[&str] = &[
    "created",
    "time_added",
    "timestamp",
    "created_at",
    "date_added",
    "added",
];
const STATUS: &[&str] = &["status", "state"];
const FAVORITE: &[&str] = &["favorite", "starred", "is_favorite", "favourite"];
const HIGHLIGHTS: &[&str] = &["highlights", "selection", "highlight"];

/// The folders Instapaper and Raindrop have for every user: they say where a bookmark
/// is in its list, not what it is about.
const LIST_FOLDERS: &[&str] = &["unread", "unsorted", "archive", "starred", "liked"];

/// Why a file is not read as a CSV of bookmarks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotRows {
    /// Its first row names no column of addresses.
    NoAddressColumn,
}

impl fmt::Display for NotRows {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("its first row names no column of addresses (url)")
    }
}

/// Where each column the import reads is, by its index in a row.
#[derive(Debug, Default)]
struct Columns {
    address: usize,
    title: Option<usize>,
    note: Option<usize>,
    excerpt: Option<usize>,
    folder: Option<usize>,
    tags: Option<usize>,
    saved: Option<usize>,
    status: Option<usize>,
    favorite: Option<usize>,
    highlights: Option<usize>,
}

impl Columns {
    fn of(headers: &ByteRecord) -> Result<Self, NotRows> {
        let names: Vec<String> = headers
            .iter()
            .map(|name| {
                let name = String::from_utf8_lossy(name);
                name.trim_start_matches('\u{feff}').trim().to_lowercase()
            })
            .collect();
        let find = |aliases: &[&str]| {
            names
                .iter()
                .position(|name| aliases.contains(&name.as_str()))
        };
        Ok(Self {
            address: find(ADDRESS).ok_or(NotRows::NoAddressColumn)?,
            title: find(TITLE),
            note: find(NOTE),
            excerpt: find(EXCERPT),
            folder: find(FOLDER),
            tags: find(TAGS),
            saved: find(SAVED),
            status: find(STATUS),
            favorite: find(FAVORITE),
            highlights: find(HIGHLIGHTS),
        })
    }
}

/// The bookmarks of the CSV export `bytes`, their addresses as `addresses` lets the
/// reader fetch.
///
/// # Errors
///
/// Returns why the file is no CSV of bookmarks: it has no column of addresses.
pub(crate) fn read(bytes: &[u8], addresses: Addresses) -> Result<Bookmarks, NotRows> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut reader = ReaderBuilder::new().flexible(true).from_reader(bytes);
    let headers = reader
        .byte_headers()
        .map_err(|_| NotRows::NoAddressColumn)?;
    let columns = Columns::of(headers)?;
    let mut report = Report::default();
    let mut drafts = Vec::new();
    let mut record = ByteRecord::new();
    loop {
        match reader.read_byte_record(&mut record) {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) => {
                // A row the CSV reader cannot take (a quote never closed) ends the file.
                report.notice(ColdStartWarningCode::Unfinished);
                break;
            }
        }
        if record
            .iter()
            .all(|field| field.iter().all(u8::is_ascii_whitespace))
        {
            continue;
        }
        if drafts.len() >= IMPORT_MAX_BOOKMARKS {
            report.skipped = report.skipped.saturating_add(1);
            report.notice(ColdStartWarningCode::LeftOut);
            continue;
        }
        match draft(&record, &columns) {
            Some(draft) => drafts.push(draft),
            None => {
                let shown = record.get(columns.address).unwrap_or_default();
                report.skip(
                    ColdStartWarningCode::Unreadable,
                    &String::from_utf8_lossy(shown),
                );
            }
        }
    }
    let bookmarks = keep(drafts, (addresses, false), &mut report);
    Ok(Bookmarks { bookmarks, report })
}

/// The bookmark a row says; `None` for a row with a field that is not UTF-8.
fn draft(record: &ByteRecord, columns: &Columns) -> Option<Draft> {
    let field = |index: Option<usize>| -> Option<&str> {
        match index.and_then(|index| record.get(index)) {
            Some(bytes) => std::str::from_utf8(bytes).ok().map(str::trim),
            None => Some(""),
        }
    };
    let folder = field(columns.folder)?;
    let status = field(columns.status)?.to_ascii_lowercase();
    let favorite = field(columns.favorite)?.to_ascii_lowercase();
    let in_list = |name: &str| folder.eq_ignore_ascii_case(name);
    let tags_text = field(columns.tags)?;
    let separator = if tags_text.contains('|') { '|' } else { ',' };
    let note = field(columns.note)?;
    let note = if note.is_empty() {
        field(columns.excerpt)?
    } else {
        note
    };
    Some(Draft {
        href: field(Some(columns.address))?.to_owned(),
        title: field(columns.title)?.to_owned(),
        saved_at: saved_from(field(columns.saved)?),
        tags: tags_text
            .split(separator)
            .map(str::to_owned)
            .take(MAX_TAGS * 2)
            .collect(),
        folders: folder
            .split('/')
            .map(str::trim)
            .filter(|name| {
                !name.is_empty()
                    && !LIST_FOLDERS
                        .iter()
                        .any(|list| name.eq_ignore_ascii_case(list))
            })
            .map(str::to_owned)
            .collect(),
        note: note.to_owned(),
        highlights: passages(field(columns.highlights)?),
        starred: matches!(favorite.as_str(), "true" | "1" | "yes") || in_list("starred"),
        archived: matches!(status.as_str(), "archive" | "archived" | "read") || in_list("archive"),
        unreadable: false,
    })
}

/// The time a row says a bookmark was saved: a number of seconds (or milliseconds) since
/// 1970, or an RFC 3339 time.
fn saved_from(text: &str) -> Option<i64> {
    saved_at(text).or_else(|| {
        let at = text.parse::<jiff::Timestamp>().ok()?.as_millisecond();
        (at > 0).then_some(at)
    })
}

/// The passages of a column of highlights, one a paragraph: they are apart by an empty line.
fn passages(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .split("\n\n")
        .map(str::trim)
        .filter(|passage| !passage.is_empty())
        .map(str::to_owned)
        .collect()
}
