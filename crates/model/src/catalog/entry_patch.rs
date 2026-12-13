//! The body that changes an entry, checked once into what the store writes.

use serde::Deserialize;

use super::entry_body::{
    CatalogLocation, check_day, check_rating, location_of_text, read_location,
};
use super::text::{
    Blank, clean_country_code, clean_line, clean_maps_url, clean_tags, clean_text, clean_url_label,
    is_https_link,
};
use super::{
    ENTRY_ADDRESS_MAX_CHARS, ENTRY_NOTES_MAX_CHARS, ENTRY_ONE_LINER_MAX_CHARS,
    ENTRY_PLACE_NAME_MAX_CHARS, ENTRY_REGION_MAX_CHARS, ENTRY_SUBTITLE_MAX_CHARS,
    ENTRY_TAG_MAX_CHARS, ENTRY_TITLE_MAX_CHARS,
};
use crate::refusal::{RefusalReason, Refusals};
use crate::serde_util::BoundedString;

type EntryTagSchema = BoundedString<ENTRY_TAG_MAX_CHARS>;

/// What a change does to an entry's place name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PlaceNameChange {
    /// Keep the stored `place_name` as it is.
    #[default]
    Keep,
    /// Replace `place_name` unconditionally.
    Set(String),
    /// Fill `place_name` from a parsed URL label only when the stored `place_name` is empty.
    FillIfEmpty(String),
}

/// What a change does to an entry's place on the map.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LocationChange {
    /// The place stays as it is.
    #[default]
    Keep,
    /// The entry has no place on the map any more.
    Clear,
    /// The entry's place is this one now.
    Set(CatalogLocation),
}

/// The body that changes an entry: what it leaves out stays as it is.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchCatalogEntry {
    /// Its new title.
    #[schema(min_length = 1, max_length = 200)]
    pub title: Option<String>,
    /// Its new subtitle.
    #[schema(max_length = 200)]
    pub subtitle: Option<String>,
    /// Its new rating in half stars; `null` takes the rating away.
    #[serde(deserialize_with = "crate::serde_util::nullable_patch")]
    #[schema(value_type = Option<u8>, minimum = 1, maximum = 10)]
    pub rating_half: Option<Option<u8>>,
    /// Its new one-line review.
    #[schema(max_length = 300)]
    pub one_liner: Option<String>,
    /// Its new notes.
    #[schema(max_length = 10_000)]
    pub notes: Option<String>,
    /// The day it was experienced now, or empty.
    pub experienced_on: Option<String>,
    /// Its new tags.
    #[schema(value_type = Option<Vec<EntryTagSchema>>, max_items = 10, inline)]
    pub tags: Option<Vec<String>>,
    /// Its place's new name.
    #[schema(max_length = 200)]
    pub place_name: Option<String>,
    /// Its place's new region.
    #[schema(max_length = 100)]
    pub region: Option<String>,
    /// Its place's new address.
    #[schema(max_length = 500)]
    pub formatted_address: Option<String>,
    /// Its new map link; its coordinates are read from it, offline, when the body says
    /// nothing else of the place.
    #[schema(max_length = 2048)]
    pub maps_url: Option<String>,
    /// A map link or coordinates read offline for its new place; empty takes the place
    /// off the map. Not with `lat` and `lng`.
    #[schema(max_length = 2048)]
    pub location_text: Option<String>,
    /// Its place's new latitude, with `lng`; `null` with `null` takes it off the map.
    #[serde(deserialize_with = "crate::serde_util::nullable_patch")]
    #[schema(value_type = Option<f64>, minimum = -90.0, maximum = 90.0)]
    pub lat: Option<Option<f64>>,
    /// Its place's new longitude, with `lat`.
    #[serde(deserialize_with = "crate::serde_util::nullable_patch")]
    #[schema(value_type = Option<f64>, minimum = -180.0, maximum = 180.0)]
    pub lng: Option<Option<f64>>,
    /// Its place's new country; empty takes it away.
    #[schema(max_length = 2)]
    pub country_code: Option<String>,
}

/// A change of an entry as the store writes it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CatalogEntryChange {
    /// Its new title.
    pub title: Option<String>,
    /// Its new subtitle.
    pub subtitle: Option<String>,
    /// Its new rating; `Some(None)` takes it away.
    pub rating_half: Option<Option<u8>>,
    /// Its new one-line review.
    pub one_liner: Option<String>,
    /// Its new notes.
    pub notes: Option<String>,
    /// Its new day, or empty.
    pub experienced_on: Option<String>,
    /// Its new tags.
    pub tags: Option<Vec<String>>,
    /// What becomes of its place's name.
    pub place_name: PlaceNameChange,
    /// Its place's new region.
    pub region: Option<String>,
    /// Its place's new address.
    pub formatted_address: Option<String>,
    /// Its new map link.
    pub maps_url: Option<String>,
    /// What becomes of its place on the map.
    pub location: LocationChange,
    /// Its place's new country; `Some(None)` takes it away.
    pub country_code: Option<Option<String>>,
}

impl PatchCatalogEntry {
    /// The change the body asks for.
    ///
    /// # Errors
    ///
    /// Returns every member that is out of its bounds, `locationText` that names no place
    /// or comes with `lat` and `lng`, and `lat` without `lng`.
    pub fn check(&self) -> Result<CatalogEntryChange, Refusals> {
        let mut refused = Refusals::new();
        let r = &mut refused;
        let line = |raw: &Option<String>, member: &str, max: usize, r: &mut Refusals| {
            raw.as_deref()
                .map(|raw| clean_line(raw, member, max, Blank::Allowed, r))
        };
        let explicit_place_name =
            line(&self.place_name, "placeName", ENTRY_PLACE_NAME_MAX_CHARS, r);
        let mut change = CatalogEntryChange {
            title: self
                .title
                .as_deref()
                .map(|raw| clean_line(raw, "title", ENTRY_TITLE_MAX_CHARS, Blank::Refused, r)),
            subtitle: line(&self.subtitle, "subtitle", ENTRY_SUBTITLE_MAX_CHARS, r),
            rating_half: self.rating_half.map(|rating| check_rating(rating, r)),
            one_liner: line(&self.one_liner, "oneLiner", ENTRY_ONE_LINER_MAX_CHARS, r),
            notes: self
                .notes
                .as_deref()
                .map(|raw| clean_text(raw, "notes", ENTRY_NOTES_MAX_CHARS, Blank::Allowed, r)),
            experienced_on: self.experienced_on.as_deref().map(|raw| check_day(raw, r)),
            tags: self.tags.as_deref().map(|raw| clean_tags(raw, r)),
            place_name: PlaceNameChange::Keep,
            region: line(&self.region, "region", ENTRY_REGION_MAX_CHARS, r),
            formatted_address: line(
                &self.formatted_address,
                "formattedAddress",
                ENTRY_ADDRESS_MAX_CHARS,
                r,
            ),
            maps_url: self.maps_url.as_deref().map(|raw| clean_maps_url(raw, r)),
            location: LocationChange::Keep,
            country_code: self
                .country_code
                .as_deref()
                .map(|raw| clean_country_code(raw, r)),
        };
        let (location, label, parsed_maps_url) =
            self.location_change(change.maps_url.as_deref(), r);
        change.location = location;
        refused.into_result()?;
        let url_label = label.as_deref().and_then(clean_url_label);
        change.place_name = match (explicit_place_name, url_label) {
            (Some(name), Some(label)) if name.is_empty() => PlaceNameChange::Set(label),
            (Some(name), _) => PlaceNameChange::Set(name),
            (None, Some(label)) => PlaceNameChange::FillIfEmpty(label),
            (None, None) => PlaceNameChange::Keep,
        };
        if change.maps_url.is_none() {
            if let Some(url) = parsed_maps_url {
                change.maps_url = Some(url);
            } else if change.location == LocationChange::Clear
                || (matches!(change.location, LocationChange::Set(_))
                    && (self.location_text.is_some() || self.lat.is_some()))
            {
                change.maps_url = Some(String::new());
            }
        }
        Ok(change)
    }

    /// What the body does to the place on the map, along with any parsed label and
    /// `https` link extracted from `locationText`.
    fn location_change(
        &self,
        maps_url: Option<&str>,
        refused: &mut Refusals,
    ) -> (LocationChange, Option<String>, Option<String>) {
        let coordinates = self.lat.is_some() || self.lng.is_some();
        match (self.location_text.as_deref().map(str::trim), coordinates) {
            (Some(_), true) => {
                refused.refuse(
                    "locationText",
                    RefusalReason::Invalid,
                    "give locationText or lat and lng, not both",
                );
                (LocationChange::Keep, None, None)
            }
            (Some(""), false) => (LocationChange::Clear, None, None),
            (Some(text), false) => match location_of_text(text, refused) {
                Some((at, label)) => (
                    LocationChange::Set(at),
                    label,
                    is_https_link(text).then(|| text.to_owned()),
                ),
                None => (LocationChange::Keep, None, None),
            },
            (None, true) => match (self.lat, self.lng) {
                (Some(Some(lat)), Some(Some(lng))) => (
                    CatalogLocation::checked(lat, lng, refused)
                        .map_or(LocationChange::Keep, LocationChange::Set),
                    None,
                    None,
                ),
                (Some(None), Some(None)) => (LocationChange::Clear, None, None),
                _ => {
                    refused.refuse("lat", RefusalReason::Required, "lat and lng come together");
                    (LocationChange::Keep, None, None)
                }
            },
            (None, false) => match maps_url.and_then(read_location) {
                Some((at, label)) => (LocationChange::Set(at), label, None),
                None => (LocationChange::Keep, None, None),
            },
        }
    }
}
