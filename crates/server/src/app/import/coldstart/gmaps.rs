//! Saved places of Google Maps as Google Takeout exports them: `Saved Places.json`, a
//! `GeoJSON` `FeatureCollection` of points (`[lng, lat]`) whose properties name the place
//! (as Takeout writes them now, `location.name`, `location.address`, `google_maps_url`,
//! and as it wrote them before, `Title`, `Location.Address`, `Google Maps URL`); and a
//! saved list's CSV (`즐겨찾기.csv`, `Want to go.csv`: `Title,Note,URL,Tags,Comment`),
//! whose places are read from their links, offline ([`parse_location_text`]).
//!
//! Each place becomes the entry a person would record by hand
//! ([`CreateCatalogEntry::check`]), its texts first cut to what an entry holds. A file
//! nested deeper than [`MOST_NESTING`] is refused before it is parsed; each feature is
//! parsed on its own, so one that is not a place is skipped and counted, and the rest
//! are read.

use std::fmt;

use csv::{ByteRecord, ReaderBuilder};
use fvoci_model::catalog::{
    CATALOG_TITLE_MAX_CHARS, CatalogEntryDraft, CreateCatalogEntry, ENTRY_ADDRESS_MAX_CHARS,
    ENTRY_MAPS_URL_MAX_CHARS, ENTRY_MAX_TAGS, ENTRY_NOTES_MAX_CHARS, ENTRY_ONE_LINER_MAX_CHARS,
    ENTRY_PLACE_NAME_MAX_CHARS, ENTRY_TITLE_MAX_CHARS, IMPORT_MAX_PLACES,
};
use fvoci_model::parse_location_text;
use fvoci_model::reader::plain_line;
use serde::Deserialize;
use serde_json::value::RawValue;

use super::{ColdStartWarningCode, Decoded, Report, push_tags, readable};

/// The deepest a file of places nests its arrays and objects: a point of Takeout's is
/// five deep.
pub(crate) const MOST_NESTING: usize = 32;
/// What a catalog of saved places is called when its file's name says nothing.
const UNNAMED: &str = "Google Maps";

/// The names of a saved list's columns, in lower case, in English and in Korean.
const TITLE: &[&str] = &["title", "제목", "name"];
const NOTE: &[&str] = &["note", "메모", "notes"];
const ADDRESS: &[&str] = &["url", "link", "주소 url"];
const TAGS: &[&str] = &["tags", "태그"];
const COMMENT: &[&str] = &["comment", "댓글", "comments"];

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
struct Place {
    title: String,
    name: String,
    address: String,
    country: String,
    url: String,
    note: String,
    comment: String,
    tags: Vec<String>,
    at: Option<(f64, f64)>,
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
        read_geojson(bytes)
    } else {
        read_list(bytes)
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

#[derive(Deserialize)]
struct Collection<'a> {
    #[serde(borrow)]
    features: Vec<&'a RawValue>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Feature<'a> {
    #[serde(borrow)]
    geometry: Option<Geometry<'a>>,
    properties: Option<Properties>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Geometry<'a> {
    #[serde(borrow)]
    coordinates: Option<&'a RawValue>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Properties {
    #[serde(rename = "Title")]
    title: Option<String>,
    #[serde(rename = "Google Maps URL")]
    old_url: Option<String>,
    google_maps_url: Option<String>,
    #[serde(rename = "Location")]
    old_location: Option<OldLocation>,
    location: Option<Location>,
    #[serde(rename = "Comment", alias = "comment")]
    comment: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Location {
    name: Option<String>,
    address: Option<String>,
    country_code: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OldLocation {
    #[serde(rename = "Business Name")]
    name: Option<String>,
    #[serde(rename = "Address")]
    address: Option<String>,
    #[serde(rename = "Country Code")]
    country_code: Option<String>,
    #[serde(rename = "Geo Coordinates")]
    coordinates: Option<OldCoordinates>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OldCoordinates {
    #[serde(rename = "Latitude")]
    lat: Option<Degrees>,
    #[serde(rename = "Longitude")]
    lng: Option<Degrees>,
}

/// Degrees written as a number, or as text.
#[derive(Deserialize)]
#[serde(untagged)]
enum Degrees {
    Number(f64),
    Text(String),
}

impl Degrees {
    fn value(&self) -> Option<f64> {
        match self {
            Self::Number(number) => Some(*number),
            Self::Text(text) => text.trim().parse().ok(),
        }
    }
}

fn read_geojson(bytes: &[u8]) -> Result<Places, NotPlaces> {
    if !nests_within(bytes, MOST_NESTING) {
        return Err(NotPlaces::TooDeep);
    }
    let collection: Collection<'_> =
        serde_json::from_slice(bytes).map_err(|_| NotPlaces::NotCollection)?;
    let mut read = Places::default();
    for raw in collection.features {
        if read.places.len() >= IMPORT_MAX_PLACES {
            read.report.skipped = read.report.skipped.saturating_add(1);
            read.report.notice(ColdStartWarningCode::LeftOut);
            continue;
        }
        match serde_json::from_str::<Feature<'_>>(raw.get()) {
            Ok(feature) => keep(&place_of(feature), &mut read),
            Err(_) => read.report.skip(ColdStartWarningCode::RefusedEntry, ""),
        }
    }
    Ok(read)
}

/// The place a feature says.
fn place_of(feature: Feature<'_>) -> Place {
    let properties = feature.properties.unwrap_or_default();
    let new = properties.location.unwrap_or_default();
    let old = properties.old_location.unwrap_or_default();
    let point = feature
        .geometry
        .and_then(|geometry| geometry.coordinates)
        .and_then(|raw| serde_json::from_str::<Vec<f64>>(raw.get()).ok())
        .and_then(|lng_lat| match lng_lat.as_slice() {
            [lng, lat, ..] => Some((*lat, *lng)),
            _ => None,
        });
    let old_point = old
        .coordinates
        .and_then(|at| Some((at.lat?.value()?, at.lng?.value()?)));
    Place {
        title: properties.title.unwrap_or_default(),
        name: new.name.or(old.name).unwrap_or_default(),
        address: new.address.or(old.address).unwrap_or_default(),
        country: new.country_code.or(old.country_code).unwrap_or_default(),
        url: properties
            .google_maps_url
            .or(properties.old_url)
            .unwrap_or_default(),
        comment: properties.comment.unwrap_or_default(),
        at: point
            .filter(|at| on_the_map(*at))
            .or(old_point.filter(|at| on_the_map(*at))),
        ..Place::default()
    }
}

/// Whether `(lat, lng)` is a spot on the map: within bounds, and not `(0, 0)`, which
/// Takeout writes for a place it knows no spot of.
fn on_the_map((lat, lng): (f64, f64)) -> bool {
    lat.is_finite()
        && lng.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lng)
        && (lat, lng) != (0.0, 0.0)
}

fn read_list(bytes: &[u8]) -> Result<Places, NotPlaces> {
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
            Some(bytes) => std::str::from_utf8(bytes).map(str::to_owned).ok(),
            None => Some(String::new()),
        };
        let [note, url, tags, comment] = columns.map(field);
        let (Some(title), Some(note), Some(url), Some(tags), Some(comment)) =
            (field(Some(title)), note, url, tags, comment)
        else {
            read.report.skip(ColdStartWarningCode::Unreadable, "");
            continue;
        };
        let place = Place {
            at: parse_location_text(&url).map(|found| (found.lat, found.lng)),
            tags: tags.split(',').map(str::to_owned).collect(),
            title,
            note,
            url,
            comment,
            ..Place::default()
        };
        keep(&place, &mut read);
    }
    Ok(read)
}

/// Keeps the entry `place` is, or says why it is skipped.
fn keep(place: &Place, read: &mut Places) {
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
    let mut tags = Vec::new();
    push_tags(
        &mut tags,
        place.tags.iter().map(String::as_str),
        ENTRY_MAX_TAGS,
    );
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
        tags,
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
