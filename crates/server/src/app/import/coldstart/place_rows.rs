//! A saved list's CSV of Google Takeout (`즐겨찾기.csv`, `Want to go.csv`:
//! `Title,Note,URL,Tags,Comment`), whose places are read from their links, offline
//! ([`parse_location_text`]). A column is found by its header, in English or in Korean.
//!
//! Each row is read as bytes: a row that is not UTF-8 is skipped and counted, and the
//! rest are read. Its tags are cut to the ten an entry keeps as they are read.

use csv::{ByteRecord, ReaderBuilder};
use fvoci_model::catalog::{ENTRY_MAX_TAGS, IMPORT_MAX_PLACES};
use fvoci_model::parse_location_text;

use super::gmaps::{NotPlaces, Place, Places, keep};
use super::{ColdStartWarningCode, push_tags};

/// The names of a saved list's columns, in lower case, in English and in Korean.
const TITLE: &[&str] = &["title", "제목", "name"];
const NOTE: &[&str] = &["note", "메모", "notes"];
const ADDRESS: &[&str] = &["url", "link", "주소 url"];
const TAGS: &[&str] = &["tags", "태그"];
const COMMENT: &[&str] = &["comment", "댓글", "comments"];

/// The places of the saved list `bytes`.
///
/// # Errors
///
/// Returns [`NotPlaces::NoTitleColumn`] for a file whose first row names no column of
/// titles.
pub(super) fn read(bytes: &[u8]) -> Result<Places, NotPlaces> {
    let mut reader = ReaderBuilder::new().flexible(true).from_reader(bytes);
    let headers = reader
        .byte_headers()
        .map_err(|_| NotPlaces::NoTitleColumn)?;
    let names: Vec<String> = headers
        .iter()
        .map(|name| String::from_utf8_lossy(name).trim().to_lowercase())
        .collect();
    let find = |aliases: &[&str]| {
        names
            .iter()
            .position(|name| aliases.contains(&name.as_str()))
    };
    let title = find(TITLE).ok_or(NotPlaces::NoTitleColumn)?;
    let columns = [find(NOTE), find(ADDRESS), find(TAGS), find(COMMENT)];
    let mut read = Places::default();
    let mut record = ByteRecord::new();
    loop {
        match reader.read_byte_record(&mut record) {
            Ok(true) => {}
            Ok(false) => break,
            // The csv crate reads a quote never closed to the end of the file; what it
            // refuses (a row it cannot take) ends the file.
            Err(_) => {
                read.report.notice(ColdStartWarningCode::Unfinished);
                break;
            }
        }
        if record
            .iter()
            .all(|field| field.iter().all(u8::is_ascii_whitespace))
        {
            continue;
        }
        if read.places.len() >= IMPORT_MAX_PLACES {
            read.report.skipped = read.report.skipped.saturating_add(1);
            read.report.notice(ColdStartWarningCode::LeftOut);
            continue;
        }
        let field = |index: Option<usize>| match index.and_then(|index| record.get(index)) {
            Some(bytes) => std::str::from_utf8(bytes).ok(),
            None => Some(""),
        };
        let [note, url, tags, comment] = columns.map(field);
        let (Some(title), Some(note), Some(url), Some(tags), Some(comment)) =
            (field(Some(title)), note, url, tags, comment)
        else {
            read.report.skip(ColdStartWarningCode::Unreadable, "");
            continue;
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
