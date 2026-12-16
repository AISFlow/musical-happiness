//! Saved places of Google Maps as Google Takeout exports them: `Saved Places.json`, a
//! `GeoJSON` `FeatureCollection` of points (`[lng, lat]`) whose properties name the place
//! (as Takeout writes them now, `location.name`, `location.address`, `google_maps_url`,
//! and as it wrote them before, `Title`, `Location.Address`, `Google Maps URL`); and a
//! saved list's CSV ([`super::place_rows`]).
//!
//! Each place becomes the entry a person would record by hand
//! ([`CreateCatalogEntry::check`]), its texts first cut to what an entry holds. A file
//! nested deeper than [`MOST_NESTING`] is refused before it is parsed; each feature is
//! parsed on its own, so one that is not a place is skipped and counted, and the rest
//! are read. Decoding is typed throughout, and what a place takes is all that is held:
//! the first [`IMPORT_MAX_PLACES`] features (the rest are counted, not held), the first
//! two numbers of a position, and degrees that are a number or a text.

use std::fmt;
use std::marker::PhantomData;

use fvoci_model::catalog::{
    CATALOG_TITLE_MAX_CHARS, CatalogEntryDraft, CreateCatalogEntry, ENTRY_ADDRESS_MAX_CHARS,
    ENTRY_MAPS_URL_MAX_CHARS, ENTRY_NOTES_MAX_CHARS, ENTRY_ONE_LINER_MAX_CHARS,
    ENTRY_PLACE_NAME_MAX_CHARS, ENTRY_TITLE_MAX_CHARS, IMPORT_MAX_PLACES,
};
use fvoci_model::reader::plain_line;
use serde::Deserialize;
use serde::de::{self, Deserializer, IgnoredAny, SeqAccess, Visitor};
use serde_json::value::RawValue;

use super::{ColdStartWarningCode, Decoded, Report, readable};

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
        read_geojson(bytes)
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

#[derive(Deserialize)]
struct Collection<'a> {
    /// Read to refuse any other object: a `Feature`, or one of no `type`.
    #[serde(rename = "type")]
    _type: CollectionType,
    #[serde(borrow)]
    features: Features<'a>,
}

/// The one `type` of a collection of features.
#[derive(Deserialize)]
enum CollectionType {
    #[serde(rename = "FeatureCollection")]
    Features,
}

/// A borrowed unparsed JSON slice held while streaming `GeoJSON` features.
#[derive(Deserialize)]
#[serde(transparent)]
struct RawJsonSlice<'a>(#[serde(borrow)] &'a RawValue);

/// The features of a collection: the first [`IMPORT_MAX_PLACES`], each as written, and
/// how many more there are, passed over.
struct Features<'a> {
    kept: Vec<RawJsonSlice<'a>>,
    past: u32,
}

impl<'de: 'a, 'a> Deserialize<'de> for Features<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Each<'a>(PhantomData<&'a ()>);
        impl<'de: 'a, 'a> Visitor<'de> for Each<'a> {
            type Value = Features<'a>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of features")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut kept = Vec::new();
                while kept.len() < IMPORT_MAX_PLACES {
                    match seq.next_element::<RawJsonSlice<'a>>()? {
                        Some(raw) => kept.push(raw),
                        None => return Ok(Features { kept, past: 0 }),
                    }
                }
                let mut past = 0_u32;
                while seq.next_element::<IgnoredAny>()?.is_some() {
                    past = past.saturating_add(1);
                }
                Ok(Features { kept, past })
            }
        }
        deserializer.deserialize_seq(Each(PhantomData))
    }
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
    coordinates: Option<RawJsonSlice<'a>>,
}

/// A position as `GeoJSON` writes it, `[lng, lat, …]`: its first two numbers, the rest
/// passed over.
struct Position {
    lng: f64,
    lat: f64,
}

impl<'de> Deserialize<'de> for Position {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Numbers;
        impl<'de> Visitor<'de> for Numbers {
            type Value = Position;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("[longitude, latitude]")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Position, A::Error> {
                let lng = seq.next_element()?;
                let lat = seq.next_element()?;
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                match (lng, lat) {
                    (Some(lng), Some(lat)) => Ok(Position { lng, lat }),
                    _ => Err(de::Error::invalid_length(lng.map_or(0, |_| 1), &self)),
                }
            }
        }
        deserializer.deserialize_seq(Numbers)
    }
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

/// Degrees written as a number, or as text: `None` for a text that is no number.
/// Anything else is refused as it is met, never held to be tried again.
struct Degrees(Option<f64>);

impl Degrees {
    fn value(&self) -> Option<f64> {
        self.0
    }
}

impl<'de> Deserialize<'de> for Degrees {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NumberOrText;
        impl Visitor<'_> for NumberOrText {
            type Value = Degrees;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("degrees, as a number or as text")
            }

            fn visit_f64<E: de::Error>(self, number: f64) -> Result<Degrees, E> {
                Ok(Degrees(Some(number)))
            }

            // Whole degrees are within ±180: a number past `i32` is no spot.
            fn visit_i64<E: de::Error>(self, number: i64) -> Result<Degrees, E> {
                Ok(Degrees(i32::try_from(number).ok().map(f64::from)))
            }

            fn visit_u64<E: de::Error>(self, number: u64) -> Result<Degrees, E> {
                Ok(Degrees(u32::try_from(number).ok().map(f64::from)))
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<Degrees, E> {
                Ok(Degrees(text.trim().parse().ok()))
            }
        }
        deserializer.deserialize_any(NumberOrText)
    }
}

fn read_geojson(bytes: &[u8]) -> Result<Places, NotPlaces> {
    if !nests_within(bytes, MOST_NESTING) {
        return Err(NotPlaces::TooDeep);
    }
    let collection: Collection<'_> =
        serde_json::from_slice(bytes).map_err(|_| NotPlaces::NotCollection)?;
    let mut read = Places::default();
    let Features { kept, past } = collection.features;
    if past > 0 {
        read.report.skipped = read.report.skipped.saturating_add(past);
        read.report.notice(ColdStartWarningCode::LeftOut);
    }
    for raw in kept {
        match serde_json::from_str::<Feature<'_>>(raw.0.get()) {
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
        .and_then(|raw| serde_json::from_str::<Position>(raw.0.get()).ok())
        .map(|Position { lng, lat }| (lat, lng));
    let old_point = old
        .coordinates
        .and_then(|at| Some((at.lat?.value()?, at.lng?.value()?)));
    let at = point
        .filter(|at| on_the_map(*at))
        .or(old_point.filter(|at| on_the_map(*at)));
    // (0, 0) is how Takeout says it knows no spot; any other spot off the map is an error.
    let off_the_map = at.is_none()
        && [point, old_point]
            .into_iter()
            .flatten()
            .any(|spot| spot != (0.0, 0.0));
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
        at,
        off_the_map,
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
