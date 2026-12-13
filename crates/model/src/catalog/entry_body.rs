//! The body that records an entry, checked once into what the store writes, its place
//! read offline from a pasted map link or coordinates.

use serde::Deserialize;

use super::text::{
    Blank, clean_country_code, clean_line, clean_maps_url, clean_tags, clean_text, clean_url_label,
    is_https_link,
};
use super::{
    ENTRY_ADDRESS_MAX_CHARS, ENTRY_MAPS_URL_MAX_CHARS, ENTRY_NOTES_MAX_CHARS,
    ENTRY_ONE_LINER_MAX_CHARS, ENTRY_PLACE_NAME_MAX_CHARS, ENTRY_REGION_MAX_CHARS,
    ENTRY_SUBTITLE_MAX_CHARS, ENTRY_TAG_MAX_CHARS, ENTRY_TITLE_MAX_CHARS,
};
use crate::refusal::{RefusalReason, Refusals};
use crate::serde_util::BoundedString;
use crate::{is_calendar_date, parse_location_text};

type EntryTagSchema = BoundedString<ENTRY_TAG_MAX_CHARS>;

/// A place on the map, in WGS84 degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CatalogLocation {
    /// Latitude (`-90..=90`).
    pub lat: f64,
    /// Longitude (`-180..=180`).
    pub lng: f64,
}

impl CatalogLocation {
    /// The place at `(lat, lng)`, or a refusal naming `lat` or `lng`.
    pub(super) fn checked(lat: f64, lng: f64, refused: &mut Refusals) -> Option<Self> {
        let mut fine = true;
        if !lat.is_finite() || !(-90.0..=90.0).contains(&lat) {
            refused.refuse("lat", RefusalReason::Invalid, "must be between -90 and 90");
            fine = false;
        }
        if !lng.is_finite() || !(-180.0..=180.0).contains(&lng) {
            refused.refuse(
                "lng",
                RefusalReason::Invalid,
                "must be between -180 and 180",
            );
            fine = false;
        }
        fine.then_some(Self { lat, lng })
    }
}

/// What a pasted text says of a place: its coordinates and, from a map link, a label.
/// Read here, offline: nothing is asked of any map service, and a short link that only
/// a redirect would resolve names no place.
pub(super) fn read_location(text: &str) -> Option<(CatalogLocation, Option<String>)> {
    let parsed = parse_location_text(text)?;
    let location = CatalogLocation {
        lat: parsed.lat,
        lng: parsed.lng,
    };
    Some((location, parsed.label))
}

/// The coordinates `locationText` names, or a refusal naming it.
pub(super) fn location_of_text(
    text: &str,
    refused: &mut Refusals,
) -> Option<(CatalogLocation, Option<String>)> {
    if text.chars().count() > ENTRY_MAPS_URL_MAX_CHARS {
        refused.refuse(
            "locationText",
            RefusalReason::TooLong,
            format!("must be at most {ENTRY_MAPS_URL_MAX_CHARS} characters"),
        );
        return None;
    }
    let found = read_location(text);
    if found.is_none() {
        refused.refuse(
            "locationText",
            RefusalReason::InvalidFormat,
            "names no place: paste a Google or Apple Maps link, or coordinates",
        );
    }
    found
}

/// A rating in half stars, or a refusal naming `ratingHalf`.
pub(super) fn check_rating(rating: Option<u8>, refused: &mut Refusals) -> Option<u8> {
    let rating = rating?;
    if (1..=10).contains(&rating) {
        Some(rating)
    } else {
        refused.refuse(
            "ratingHalf",
            RefusalReason::Invalid,
            "must be between 1 and 10 half stars",
        );
        None
    }
}

/// A day (`YYYY-MM-DD`) or empty, or a refusal naming `experiencedOn`.
pub(super) fn check_day(raw: &str, refused: &mut Refusals) -> String {
    let day = raw.trim().to_owned();
    if !day.is_empty() && !is_calendar_date(&day) {
        refused.refuse(
            "experiencedOn",
            RefusalReason::InvalidFormat,
            "must be a day, YYYY-MM-DD",
        );
    }
    day
}

/// The body that records an entry in a catalog.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateCatalogEntry {
    /// Its title (1..=200 characters).
    #[schema(min_length = 1, max_length = 200)]
    pub title: String,
    /// A neighborhood, a chef, an author, a director or a winery.
    #[serde(default)]
    #[schema(max_length = 200)]
    pub subtitle: String,
    /// Its rating in half stars, `1` (0.5) to `10` (5.0).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 10)]
    pub rating_half: Option<u8>,
    /// The one-line review (at most 300 characters).
    #[serde(default)]
    #[schema(max_length = 300)]
    pub one_liner: String,
    /// Longer notes (at most 10,000 characters).
    #[serde(default)]
    #[schema(max_length = 10_000)]
    pub notes: String,
    /// The day it was experienced (`YYYY-MM-DD`), or empty.
    #[serde(default)]
    pub experienced_on: String,
    /// Its tags (at most 10, each at most 40 characters without spaces).
    #[serde(default)]
    #[schema(value_type = Vec<EntryTagSchema>, max_items = 10, inline)]
    pub tags: Vec<String>,
    /// The name of its place; taken from a map link's label when left empty.
    #[serde(default)]
    #[schema(max_length = 200)]
    pub place_name: String,
    /// The city or neighborhood of its place.
    #[serde(default)]
    #[schema(max_length = 100)]
    pub region: String,
    /// The address of its place.
    #[serde(default)]
    #[schema(max_length = 500)]
    pub formatted_address: String,
    /// A link to its place on a map (`https`); its coordinates are read from it, offline,
    /// when the body gives none.
    #[serde(default)]
    #[schema(max_length = 2048)]
    pub maps_url: String,
    /// A Google or Apple Maps link or coordinates (decimal or DMS) pasted as they are:
    /// read offline for the place. Not with `lat` and `lng`.
    #[serde(default)]
    #[schema(max_length = 2048)]
    pub location_text: String,
    /// Latitude of its place; with `lng`.
    #[serde(default)]
    #[schema(minimum = -90.0, maximum = 90.0)]
    pub lat: Option<f64>,
    /// Longitude of its place; with `lat`.
    #[serde(default)]
    #[schema(minimum = -180.0, maximum = 180.0)]
    pub lng: Option<f64>,
    /// The ISO 3166-1 alpha-2 country of its place.
    #[serde(default)]
    #[schema(max_length = 2)]
    pub country_code: String,
}

/// An entry as the store records it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CatalogEntryDraft {
    /// Its title.
    pub title: String,
    /// Its subtitle.
    pub subtitle: String,
    /// Its rating in half stars.
    pub rating_half: Option<u8>,
    /// Its one-line review.
    pub one_liner: String,
    /// Its notes.
    pub notes: String,
    /// The day it was experienced, or empty.
    pub experienced_on: String,
    /// Its tags.
    pub tags: Vec<String>,
    /// Its place's name.
    pub place_name: String,
    /// Its place's region.
    pub region: String,
    /// Its place's address.
    pub formatted_address: String,
    /// Its map link.
    pub maps_url: String,
    /// Its place on the map.
    pub location: Option<CatalogLocation>,
    /// Its place's country.
    pub country_code: Option<String>,
}

impl CreateCatalogEntry {
    /// The entry the body asks for, its place read offline from `locationText` or
    /// `mapsUrl` where the body gives no coordinates.
    ///
    /// # Errors
    ///
    /// Returns every member that is out of its bounds, and `locationText` that names no
    /// place, or that comes with `lat` and `lng`.
    pub fn check(&self) -> Result<CatalogEntryDraft, Refusals> {
        let mut refused = Refusals::new();
        let mut draft = self.texts(&mut refused);
        let text = self.location_text.trim();
        let found = match (self.lat, self.lng, text.is_empty()) {
            (Some(lat), Some(lng), true) => {
                CatalogLocation::checked(lat, lng, &mut refused).map(|at| (at, None))
            }
            (None, None, false) => location_of_text(text, &mut refused),
            (None, None, true) => read_location(&draft.maps_url),
            (Some(_), Some(_), false) => {
                refused.refuse(
                    "locationText",
                    RefusalReason::Invalid,
                    "give locationText or lat and lng, not both",
                );
                None
            }
            _ => {
                refused.refuse("lat", RefusalReason::Required, "lat and lng come together");
                None
            }
        };
        refused.into_result()?;
        if let Some((location, label)) = found {
            draft.location = Some(location);
            if draft.place_name.is_empty()
                && let Some(label) = label.as_deref().and_then(clean_url_label)
            {
                draft.place_name = label;
            }
            if draft.maps_url.is_empty() && is_https_link(text) {
                text.clone_into(&mut draft.maps_url);
            }
        }
        Ok(draft)
    }

    /// Every member but the place on the map, checked.
    fn texts(&self, refused: &mut Refusals) -> CatalogEntryDraft {
        let line = |raw: &str, member: &str, max: usize, refused: &mut Refusals| {
            clean_line(raw, member, max, Blank::Allowed, refused)
        };
        CatalogEntryDraft {
            title: clean_line(
                &self.title,
                "title",
                ENTRY_TITLE_MAX_CHARS,
                Blank::Refused,
                refused,
            ),
            subtitle: line(
                &self.subtitle,
                "subtitle",
                ENTRY_SUBTITLE_MAX_CHARS,
                refused,
            ),
            rating_half: check_rating(self.rating_half, refused),
            one_liner: line(
                &self.one_liner,
                "oneLiner",
                ENTRY_ONE_LINER_MAX_CHARS,
                refused,
            ),
            notes: clean_text(
                &self.notes,
                "notes",
                ENTRY_NOTES_MAX_CHARS,
                Blank::Allowed,
                refused,
            ),
            experienced_on: check_day(&self.experienced_on, refused),
            tags: clean_tags(&self.tags, refused),
            place_name: line(
                &self.place_name,
                "placeName",
                ENTRY_PLACE_NAME_MAX_CHARS,
                refused,
            ),
            region: line(&self.region, "region", ENTRY_REGION_MAX_CHARS, refused),
            formatted_address: line(
                &self.formatted_address,
                "formattedAddress",
                ENTRY_ADDRESS_MAX_CHARS,
                refused,
            ),
            maps_url: clean_maps_url(&self.maps_url, refused),
            location: None,
            country_code: clean_country_code(&self.country_code, refused),
        }
    }
}
