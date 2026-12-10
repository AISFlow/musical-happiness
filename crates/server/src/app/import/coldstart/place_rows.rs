//! A saved list's CSV of Google Takeout (`즐겨찾기.csv`, `Want to go.csv`:
//! `Title,Note,URL,Tags,Comment`), whose places are read from their links, offline
//! ([`parse_location_text`]). A column is found by its header, in English or in Korean.
//!
//! A row is read a field at a time ([`Rows`]): only the columns found are read, each to
//! the bytes an entry keeps of it. A link longer than an entry keeps is none, and is not
//! read for a spot, as `parseCatalogLocation` refuses it. A row that is not UTF-8 is
//! skipped and counted, and the rest are read. Its tags are cut to the ten an entry
//! keeps as they are read.

use fvoci_model::catalog::{
    ENTRY_MAPS_URL_MAX_CHARS, ENTRY_MAX_TAGS, ENTRY_NOTES_MAX_CHARS, IMPORT_MAX_PLACES,
};
use fvoci_model::parse_location_text;

use super::csv_rows::Rows;
use super::gmaps::{NotPlaces, Place, Places, keep};
use super::{ColdStartWarningCode, push_tags};

/// The names of a saved list's columns, in lower case, in English and in Korean.
const TITLE: &[&str] = &["title", "제목", "name"];
const NOTE: &[&str] = &["note", "메모", "notes"];
const ADDRESS: &[&str] = &["url", "link", "주소 url"];
const TAGS: &[&str] = &["tags", "태그"];
const COMMENT: &[&str] = &["comment", "댓글", "comments"];

/// The most bytes of a link that are read (characters of at most four bytes): one longer
/// is no link an entry keeps.
const LINK_BYTES: usize = 4 * ENTRY_MAPS_URL_MAX_CHARS;
/// The most bytes of any other field that are read: the longest text an entry keeps.
const TEXT_BYTES: usize = 4 * ENTRY_NOTES_MAX_CHARS;

/// The places of the saved list `bytes`.
///
/// # Errors
///
/// Returns [`NotPlaces::NoTitleColumn`] for a file whose first row names no column of
/// titles.
pub(super) fn read(bytes: &[u8]) -> Result<Places, NotPlaces> {
    let (mut rows, names) = Rows::new(bytes);
    let find = |aliases: &[&str]| {
        names
            .iter()
            .position(|name| aliases.contains(&name.as_str()))
    };
    let title = find(TITLE).ok_or(NotPlaces::NoTitleColumn)?;
    let columns = [find(NOTE), find(ADDRESS), find(TAGS), find(COMMENT)];
    for (column, most) in [Some(title)]
        .into_iter()
        .chain(columns)
        .zip([TEXT_BYTES, TEXT_BYTES, LINK_BYTES, TEXT_BYTES, TEXT_BYTES])
    {
        rows.keep(column, most);
    }
    let mut read = Places::default();
    while rows.advance() {
        if rows.is_blank() {
            continue;
        }
        if read.places.len() >= IMPORT_MAX_PLACES {
            read.report.skipped = read.report.skipped.saturating_add(1);
            read.report.notice(ColdStartWarningCode::LeftOut);
            continue;
        }
        let field = |index: Option<usize>| index.map_or(Some(""), |index| rows.field(index).text());
        let [note, url, tags, comment] = columns.map(field);
        let (Some(title), Some(note), Some(url), Some(tags), Some(comment)) =
            (field(Some(title)), note, url, tags, comment)
        else {
            read.report.skip(ColdStartWarningCode::Unreadable, "");
            continue;
        };
        let link_cut = columns[1].is_some_and(|column| rows.field(column).is_cut());
        let url = if link_cut || url.chars().count() > ENTRY_MAPS_URL_MAX_CHARS {
            ""
        } else {
            url
        };
        let mut kept_tags = Vec::new();
        push_tags(&mut kept_tags, tags.split(','), ENTRY_MAX_TAGS);
        let place = Place {
            at: parse_location_text(url).map(|found| (found.lat, found.lng)),
            tags: kept_tags,
            title: title.to_owned(),
            note: note.to_owned(),
            url: url.to_owned(),
            comment: comment.to_owned(),
            ..Place::default()
        };
        keep(&place, &mut read);
    }
    Ok(read)
}
