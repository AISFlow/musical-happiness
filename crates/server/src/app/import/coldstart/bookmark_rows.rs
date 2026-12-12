//! Bookmarks in the CSV exports of Pocket (`title,url,time_added,tags,status`), Raindrop
//! (`id,title,note,excerpt,url,folder,tags,created,cover,highlights,favorite`) and
//! Instapaper (`URL,Title,Selection,Folder,Timestamp`). A column is found by its header,
//! by any of the names those exports have given it, so an export that adds or moves one
//! is read all the same; a file without a column of addresses is no bookmarks export.
//!
//! A row is read a field at a time ([`Rows`]): only the columns found are read, each to
//! the bytes a bookmark keeps of it (an address past [`URL_MAX_CHARS`] is too long). A
//! row that is not UTF-8 is skipped and counted, and the rest are read. Rows past
//! [`IMPORT_MAX_BOOKMARKS`], or past what the bookmarks read may hold
//! ([`MOST_HELD_BYTES`]), are counted, not read. A row's folders are cut to their tags as
//! they are read, the first [`MOST_FOLDER_DEPTH`] of them, and its highlights are held as
//! the one text they are, read a passage at a time when it is kept.

use std::rc::Rc;

use fvoci_model::reader::{CONTENT_MAX_CHARS, IMPORT_MAX_BOOKMARKS, MAX_TAGS, URL_MAX_CHARS};

use super::super::held::Held;
use super::bookmarks::{Bookmarks, NotBookmarks};
use super::csv_rows::Rows;
use super::drafts::{Draft, FolderPath, MOST_HELD_BYTES, MOST_TEXT_CHARS, keep};
use super::{
    ColdStartWarningCode, Decoded, MOST_FOLDER_DEPTH, Report, readable, saved_at, tag_of,
    tag_source,
};
use crate::egress::Addresses;

/// The most bytes of an address that are read (characters of at most four bytes): one
/// longer is too long.
const ADDRESS_BYTES: usize = 4 * URL_MAX_CHARS;
/// The most bytes of a row's highlights that are read: all the text an item keeps.
const HIGHLIGHTS_BYTES: usize = 4 * CONTENT_MAX_CHARS;
/// The most bytes of any other field that are read: a text as a browser's export is read.
const TEXT_BYTES: usize = 4 * MOST_TEXT_CHARS;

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
    fn of(names: &[String]) -> Result<Self, NotBookmarks> {
        let find = |aliases: &[&str]| {
            names
                .iter()
                .position(|name| aliases.contains(&name.as_str()))
        };
        Ok(Self {
            address: find(ADDRESS).ok_or(NotBookmarks::NoAddressColumn)?,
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

    /// Asks `rows` for each column found, to the bytes a bookmark keeps of it.
    fn read_in(&self, rows: &mut Rows<'_>) {
        rows.keep(Some(self.address), ADDRESS_BYTES);
        rows.keep(self.highlights, HIGHLIGHTS_BYTES);
        let texts = [
            self.title,
            self.note,
            self.excerpt,
            self.folder,
            self.tags,
            self.saved,
            self.status,
            self.favorite,
        ];
        for column in texts {
            rows.keep(column, TEXT_BYTES);
        }
    }
}

/// The bookmarks of the CSV export `bytes`, their addresses as `addresses` lets the
/// reader fetch.
///
/// # Errors
///
/// Returns why the file is no CSV of bookmarks: it has no column of addresses.
pub(crate) fn read(bytes: &[u8], addresses: Addresses) -> Result<Bookmarks, NotBookmarks> {
    read_holding(bytes, addresses, MOST_HELD_BYTES)
}

/// [`read`], its bookmarks holding at most `most` bytes: a row whose draft would hold
/// more is left out, and the rows after it too.
///
/// # Errors
///
/// As [`read`].
pub(crate) fn read_holding(
    bytes: &[u8],
    addresses: Addresses,
    most: usize,
) -> Result<Bookmarks, NotBookmarks> {
    let (mut rows, names) = Rows::new(bytes);
    let columns = Columns::of(&names)?;
    columns.read_in(&mut rows);
    let mut report = Report::default();
    let mut drafts = Vec::new();
    let mut held = Held::new(most);
    while rows.advance() {
        if rows.is_blank() {
            continue;
        }
        if drafts.len() >= IMPORT_MAX_BOOKMARKS || held.is_spent() {
            report.skipped = report.skipped.saturating_add(1);
            report.notice(ColdStartWarningCode::LeftOut);
            continue;
        }
        let address = rows.field(columns.address);
        let shown = || String::from_utf8_lossy(address.bytes());
        if address.is_cut() {
            report.skip(ColdStartWarningCode::TooLong, &shown());
        } else if let Some(draft) = draft(&rows, &columns, &mut report) {
            if held.take(draft.bytes() + draft.folders.bytes()).is_ok() {
                drafts.push(draft);
            } else {
                report.skipped = report.skipped.saturating_add(1);
                report.notice(ColdStartWarningCode::LeftOut);
            }
        } else {
            report.skip(ColdStartWarningCode::Unreadable, &shown());
        }
    }
    let bookmarks = keep(drafts, (addresses, Decoded::Exact), &mut report);
    Ok(Bookmarks { bookmarks, report })
}

/// The bookmark a row says; `None` for a row with a field that is not UTF-8.
fn draft(rows: &Rows<'_>, columns: &Columns, report: &mut Report) -> Option<Draft> {
    let field = |index: Option<usize>| -> Option<&str> {
        index.map_or(Some(""), |index| rows.field(index).text().map(str::trim))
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
    let href = field(Some(columns.address))?;
    let title = field(columns.title)?;
    let saved = field(columns.saved)?;
    let highlights = field(columns.highlights)?;
    Some(Draft {
        href: href.to_owned(),
        title: title.to_owned(),
        saved_at: saved_from(saved),
        tags: tags_text
            .split(separator)
            .map(|tag| tag_source(tag).to_owned())
            .take(MAX_TAGS * 2)
            .collect(),
        folders: Rc::new(folder_path(folder, report)),
        note: note.to_owned(),
        highlights: highlights.to_owned(),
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

/// The folders a column names (`Work/Rust`) as their tags, innermost first: the first
/// [`MOST_FOLDER_DEPTH`], as a browser's export is read, those past them noticed. The
/// lists Instapaper and Raindrop have for every user are no folder.
fn folder_path(column: &str, report: &mut Report) -> FolderPath {
    let mut path = FolderPath::default();
    let names = column.split('/').map(str::trim).filter(|name| {
        !name.is_empty()
            && !LIST_FOLDERS
                .iter()
                .any(|list| name.eq_ignore_ascii_case(list))
    });
    for (depth, name) in names.enumerate() {
        if depth == MOST_FOLDER_DEPTH {
            report.notice(ColdStartWarningCode::TooDeep);
            break;
        }
        path.unreadable |= !readable(name, Decoded::Exact);
        path.tags.extend(tag_of(name));
    }
    path.tags.reverse();
    path
}
