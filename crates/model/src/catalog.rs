//! Taste and place catalogs of a workspace: collections of restaurants, cafes, books,
//! films and exhibitions, each entry with a half-star rating, a one-line review, an
//! optional place found offline in a pasted map link, and an optional cover photo.

mod entry_body;
mod entry_patch;
mod imports;
mod listing;
mod requests;
mod text;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use self::entry_body::{CatalogEntryDraft, CatalogLocation, CreateCatalogEntry};
pub use self::entry_patch::{
    CatalogEntryChange, LocationChange, PatchCatalogEntry, PlaceNameChange,
};
pub use self::imports::{IMPORT_MAX_PLACES, PlaceKey, PlacesKept, PlacesTarget};
pub use self::listing::{
    BadCursor, CatalogEntryCursor, CatalogEntryFilter, CatalogEntryPage, CatalogRecap,
    CatalogTally, DEFAULT_ENTRY_PAGE, MAX_ENTRY_PAGE, parse_min_rating, parse_year,
};
pub use self::requests::{
    CatalogChange, CreateCatalog, NewCatalog, ParseCatalogLocation, PatchCatalog,
};
pub use self::text::{clean_url_label, filter_tag, search_words};

/// How many catalogs one workspace holds at most.
pub const CATALOG_MAX_PER_WORKSPACE: u64 = 50;
/// How many entries one catalog holds at most.
pub const CATALOG_MAX_ENTRIES: u64 = 10_000;
/// The largest cover photo, in bytes (10 MiB).
pub const CATALOG_COVER_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// How many leading bytes [`CoverImageType::sniff`] needs to tell every format apart.
pub const COVER_SNIFF_BYTES: usize = 16;
/// The longest title of a catalog, in characters.
pub const CATALOG_TITLE_MAX_CHARS: usize = 100;
/// The longest icon of a catalog (an emoji or two), in characters.
pub const CATALOG_ICON_MAX_CHARS: usize = 16;
/// The longest description of a catalog, in characters.
pub const CATALOG_DESCRIPTION_MAX_CHARS: usize = 1000;
/// The longest title of an entry, in characters.
pub const ENTRY_TITLE_MAX_CHARS: usize = 200;
/// The longest subtitle of an entry (neighborhood, chef, author, director, winery).
pub const ENTRY_SUBTITLE_MAX_CHARS: usize = 200;
/// The longest one-line review, in characters.
pub const ENTRY_ONE_LINER_MAX_CHARS: usize = 300;
/// The longest notes of an entry, in characters.
pub const ENTRY_NOTES_MAX_CHARS: usize = 10_000;
/// How many tags one entry has at most.
pub const ENTRY_MAX_TAGS: usize = 10;
/// The longest tag, in characters.
pub const ENTRY_TAG_MAX_CHARS: usize = 40;
/// The longest place name, in characters.
pub const ENTRY_PLACE_NAME_MAX_CHARS: usize = 200;
/// The longest region (a city or a neighborhood), in characters.
pub const ENTRY_REGION_MAX_CHARS: usize = 100;
/// The longest formatted address, in characters.
pub const ENTRY_ADDRESS_MAX_CHARS: usize = 500;
/// The longest map link, in characters.
pub const ENTRY_MAPS_URL_MAX_CHARS: usize = 2048;

/// What a catalog collects: it picks the words and the icons a client shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CatalogCategory {
    /// Restaurants and dishes.
    Dining,
    /// Cafes, coffee, tea, wine and other drinks.
    CafeDrink,
    /// Books.
    Book,
    /// Films and series.
    Film,
    /// Exhibitions, museums and shows.
    Exhibition,
    /// Anything else.
    Other,
}

impl CatalogCategory {
    /// Every category, in the order a client offers them.
    pub const ALL: [Self; 6] = [
        Self::Dining,
        Self::CafeDrink,
        Self::Book,
        Self::Film,
        Self::Exhibition,
        Self::Other,
    ];

    /// The value stored in `catalogs.category` and sent on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dining => "dining",
            Self::CafeDrink => "cafe_drink",
            Self::Book => "book",
            Self::Film => "film",
            Self::Exhibition => "exhibition",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for CatalogCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A category that is none of [`CatalogCategory::ALL`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown catalog category {0:?}")]
pub struct UnknownCatalogCategory(pub String);

impl FromStr for CatalogCategory {
    type Err = UnknownCatalogCategory;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|category| category.as_str() == text)
            .ok_or_else(|| UnknownCatalogCategory(text.to_owned()))
    }
}

/// The formats a cover photo may have: raster images a browser shows, never SVG, whose
/// scripts would run where the photo is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
pub enum CoverImageType {
    /// `image/jpeg`.
    #[serde(rename = "image/jpeg")]
    Jpeg,
    /// `image/png`.
    #[serde(rename = "image/png")]
    Png,
    /// `image/webp`.
    #[serde(rename = "image/webp")]
    Webp,
    /// `image/gif`.
    #[serde(rename = "image/gif")]
    Gif,
    /// `image/avif`.
    #[serde(rename = "image/avif")]
    Avif,
}

impl CoverImageType {
    /// Every format, as [`Self::mime`] names them.
    pub const ALL: [Self; 5] = [Self::Jpeg, Self::Png, Self::Webp, Self::Gif, Self::Avif];

    /// The media type stored in `catalog_entries.cover_content_type` and served.
    #[must_use]
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
            Self::Avif => "image/avif",
        }
    }

    /// The format a `Content-Type` names, its parameters and case aside.
    #[must_use]
    pub fn from_content_type(value: &str) -> Option<Self> {
        let essence = value.split(';').next().unwrap_or_default().trim();
        Self::ALL
            .into_iter()
            .find(|kind| kind.mime().eq_ignore_ascii_case(essence))
    }

    /// The format the leading bytes of a file have, by their magic numbers; `None` for
    /// anything else, SVG and HTML included.
    #[must_use]
    pub fn sniff(head: &[u8]) -> Option<Self> {
        if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
            Some(Self::Gif)
        } else if head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WEBP" {
            Some(Self::Webp)
        } else if head.len() >= 12
            && &head[4..8] == b"ftyp"
            && matches!(&head[8..12], b"avif" | b"avis")
        {
            Some(Self::Avif)
        } else {
            None
        }
    }
}

/// A catalog of a workspace, as a member reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    /// Its identifier.
    pub id: String,
    /// The workspace it is in.
    pub workspace_id: String,
    /// Who made it.
    pub created_by: String,
    /// Its title (1..=100 characters).
    pub title: String,
    /// An emoji or two shown beside the title; empty for the category's own.
    pub icon: String,
    /// What it collects.
    pub category: CatalogCategory,
    /// What it is about (at most 1,000 characters).
    pub description: String,
    /// Where it stands in the workspace's list of catalogs, the smallest first.
    pub sort_order: i64,
    /// How many entries it has.
    pub entry_count: u64,
    /// How many of them have a place on the map.
    pub placed_count: u64,
    /// When it was made, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it last changed, in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

/// The cover photo of an entry, served by `getCatalogEntryCover`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CatalogCover {
    /// Its format.
    pub content_type: CoverImageType,
    /// What changes whenever another photo takes its place: a client adds it to the
    /// photo's address so that a cache never shows the old one.
    pub version: String,
}

/// One entry of a catalog: a place, a dish, a book, a film or a show, as it was liked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    /// Its identifier.
    pub id: String,
    /// The workspace of its catalog.
    pub workspace_id: String,
    /// The catalog it is in.
    pub catalog_id: String,
    /// Who recorded it.
    pub created_by: String,
    /// Its title (1..=200 characters).
    pub title: String,
    /// Who or where it is of: a neighborhood, a chef, an author, a director, a winery.
    pub subtitle: String,
    /// Its rating in half stars, `1` (0.5) to `10` (5.0); `None` if not rated.
    pub rating_half: Option<u8>,
    /// The one-line review (at most 300 characters).
    pub one_liner: String,
    /// Longer notes (at most 10,000 characters).
    pub notes: String,
    /// The day it was experienced (`YYYY-MM-DD`); empty if not known.
    pub experienced_on: String,
    /// Its tags (at most 10).
    pub tags: Vec<String>,
    /// Its cover photo, if it has one.
    pub cover: Option<CatalogCover>,
    /// The name of its place.
    pub place_name: String,
    /// The city or neighborhood of its place, which the recap counts.
    pub region: String,
    /// The address of its place.
    pub formatted_address: String,
    /// A link to its place on a map (`https` only); empty if none.
    pub maps_url: String,
    /// Latitude of its place in WGS84 degrees; with `lng`, or neither.
    pub lat: Option<f64>,
    /// Longitude of its place in WGS84 degrees; with `lat`, or neither.
    pub lng: Option<f64>,
    /// The ISO 3166-1 alpha-2 country of its place, upper case.
    pub country_code: Option<String>,
    /// When it was recorded, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it last changed, in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

/// The entry a cover photo being uploaded is for, and who uploads it: what the store holds
/// in the one transaction that commits the photo and puts it on the entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogCoverTarget {
    /// The workspace of the catalog.
    pub workspace_id: String,
    /// The catalog of the entry.
    pub catalog_id: String,
    /// The entry.
    pub entry_id: String,
    /// Who uploads the photo: a member of the workspace who is no guest.
    pub user_id: String,
    /// The photo's format, as its leading bytes showed.
    pub content_type: CoverImageType,
}

#[cfg(test)]
mod tests;
