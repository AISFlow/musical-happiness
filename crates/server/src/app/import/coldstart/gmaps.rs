//! Saved places of Google Maps as Google Takeout exports them: `Saved Places.json`, a
//! `GeoJSON` `FeatureCollection` of points (`[lng, lat]`) whose properties name the place
//! (as Takeout writes them now, `location.name`, `location.address`, `google_maps_url`,
//! and as it wrote them before, `Title`, `Location.Address`, `Google Maps URL`); and a
//! saved list's CSV ([`super::place_rows`]).
//!
//! Each place becomes the entry a person would record by hand
//! ([`CreateCatalogEntry::check`]), its texts first cut to what an entry holds. A file
//! nested deeper than [`MOST_NESTING`] is refused before it is parsed.

use std::fmt;

use fvoci_model::catalog::{
    CATALOG_TITLE_MAX_CHARS, CatalogEntryDraft, CreateCatalogEntry, ENTRY_ADDRESS_MAX_CHARS,
    ENTRY_MAPS_URL_MAX_CHARS, ENTRY_NOTES_MAX_CHARS, ENTRY_ONE_LINER_MAX_CHARS,
    ENTRY_PLACE_NAME_MAX_CHARS, ENTRY_TITLE_MAX_CHARS,
};
use fvoci_model::reader::plain_line;

use super::{ColdStartWarningCode, Decoded, Report, readable};

mod geojson;

/// The deepest a file of places nests its arrays and objects: a point of Takeout's is
/// five deep.
pub(crate) const MOST_NESTING: usize = 32;
/// What a catalog of saved places is called when its file's name says nothing.
const UNNAMED: &str = "Google Maps";

/// The places of a file, and what was skipped or noticed reading it.
#[derive(Debug, Default)]
pub(crate) struct Places {
    pub(crate) places: Vec<CatalogEntryDraft>,
    pub(crate) report: Report,
}

/// Why a file is not read as saved places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotPlaces {
    /// It nests deeper than [`MOST_NESTING`].
    TooDeep,
    /// It is JSON, but no `FeatureCollection`.
    NotCollection,
    /// It is a CSV whose first row names no column of titles.
    NoTitleColumn,
}

impl fmt::Display for NotPlaces {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooDeep => "it nests deeper than 32",
            Self::NotCollection => "it is no GeoJSON FeatureCollection",
            Self::NoTitleColumn => "its first row names no column of titles",
        })
    }
}

/// A place as a file says it, before it is checked.
#[derive(Debug, Default)]
pub(super) struct Place {
    pub(super) title: String,
    pub(super) name: String,
    pub(super) address: String,
    pub(super) country: String,
    pub(super) url: String,
    pub(super) note: String,
    pub(super) comment: String,
    /// Its tags, each as an entry keeps it, at most ten.
    pub(super) tags: Vec<String>,
    pub(super) at: Option<(f64, f64)>,
    /// Whether the file gives it a spot that is not on the map (past ±90° or ±180°).
    pub(super) off_the_map: bool,
}

/// The title of a catalog of the places of the file `file_name`: its name without its
/// extension.
pub(crate) fn catalog_title(file_name: &str) -> String {
    let stem = file_name
        .rsplit_once('.')
        .filter(|(_, extension)| {
            ["json", "geojson", "csv"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
        .map_or(file_name, |(stem, _)| stem);
    let title = plain_line(stem, CATALOG_TITLE_MAX_CHARS);
    if title.is_empty() {
        UNNAMED.to_owned()
    } else {
        title
    }
}

/// The places of the Takeout file `bytes`: `GeoJSON`, or a saved list's CSV.
///
/// # Errors
///
/// Returns why the file is no file of saved places.
pub(crate) fn read(bytes: &[u8]) -> Result<Places, NotPlaces> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let first = bytes.iter().find(|byte| !byte.is_ascii_whitespace());
    if matches!(first, Some(b'{' | b'[')) {
        geojson::read(bytes)
    } else {
        super::place_rows::read(bytes)
    }
}

/// Whether `bytes`, read as JSON, nests no deeper than `most`: the brackets outside its
/// strings, counted once each.
pub(crate) fn nests_within(bytes: &[u8], most: usize) -> bool {
    let (mut depth, mut in_string, mut escaped) = (0_usize, false, false);
    for &byte in bytes {
        if in_string {
            match (escaped, byte) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > most {
                    return false;
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    true
}

/// Keeps the entry `place` is, or says why it is skipped.
pub(super) fn keep(place: &Place, read: &mut Places) {
    let texts = [
        &place.title,
        &place.name,
        &place.address,
        &place.url,
        &place.note,
        &place.comment,
    ];
    if !texts.iter().all(|text| readable(text, Decoded::Exact)) {
        read.report
            .skip(ColdStartWarningCode::Unreadable, &place.title);
        return;
    }
    if place.off_the_map {
        let named = [&place.title, &place.name]
            .into_iter()
            .find(|text| !text.is_empty());
        read.report.skip(
            ColdStartWarningCode::RefusedEntry,
            named.map_or("", String::as_str),
        );
        return;
    }
    let title = [&place.title, &place.name, &place.address]
        .into_iter()
        .map(|text| plain_line(text, ENTRY_TITLE_MAX_CHARS))
        .find(|title| !title.is_empty())
        .or_else(|| place.at.map(|(lat, lng)| format!("{lat:.5}, {lng:.5}")))
        .unwrap_or_default();
    if title.is_empty() {
        read.report
            .skip(ColdStartWarningCode::RefusedEntry, &place.url);
        return;
    }
    let one_liner = plain_line(&place.comment, ENTRY_ONE_LINER_MAX_CHARS);
    let mut notes = place.note.trim().to_owned();
    if place.comment.trim() != one_liner {
        let joined = [notes.as_str(), place.comment.trim()].join("\n\n");
        joined.trim().clone_into(&mut notes);
    }
    let country = place.country.trim().to_ascii_uppercase();
    let body = CreateCatalogEntry {
        title: title.clone(),
        one_liner,
        notes: note_text(&notes, ENTRY_NOTES_MAX_CHARS),
        tags: place.tags.clone(),
        place_name: plain_line(&place.name, ENTRY_PLACE_NAME_MAX_CHARS),
        formatted_address: plain_line(&place.address, ENTRY_ADDRESS_MAX_CHARS),
        maps_url: maps_link(&place.url),
        lat: place.at.map(|(lat, _)| lat),
        lng: place.at.map(|(_, lng)| lng),
        country_code: if country.len() == 2 && country.bytes().all(|b| b.is_ascii_uppercase()) {
            country
        } else {
            String::new()
        },
        ..CreateCatalogEntry::default()
    };
    match body.check() {
        Ok(draft) => read.places.push(draft),
        Err(_) => read.report.skip(ColdStartWarningCode::RefusedEntry, &title),
    }
}

/// A link to a place as an entry keeps one: `https` (Takeout writes `http://maps.google`),
/// of printable characters, at most 2,048 of them; empty for anything else.
fn maps_link(raw: &str) -> String {
    let raw = raw.trim();
    let link = match raw.get(..7) {
        Some(scheme) if scheme.eq_ignore_ascii_case("http://") => format!("https://{}", &raw[7..]),
        _ => raw.to_owned(),
    };
    let fits = link
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
        && link.len() > 8
        && link.chars().count() <= ENTRY_MAPS_URL_MAX_CHARS
        && !link.chars().any(|ch| ch.is_control() || ch.is_whitespace());
    if fits { link } else { String::new() }
}

/// Notes as an entry keeps them: no control character but line breaks and tabs, at most
/// `most` characters.
fn note_text(raw: &str, most: usize) -> String {
    raw.chars()
        .map(|ch| {
            if ch.is_control() && !matches!(ch, '\n' | '\t') {
                ' '
            } else {
                ch
            }
        })
        .take(most)
        .collect::<String>()
        .trim()
        .to_owned()
}
