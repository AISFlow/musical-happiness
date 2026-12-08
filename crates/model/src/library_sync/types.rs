//! Strong primitive types for Zotero versions, tags, collections, and PDF annotation positions.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::dav::library_item::ZoteroItemKey;

/// Maximum bibliographic items accepted in a single incremental sync batch.
pub const LIBRARY_SYNC_MAX_ITEMS: usize = 100;

/// Maximum PDF annotations accepted in a single incremental sync batch.
pub const LIBRARY_SYNC_MAX_ANNOTATIONS: usize = 500;

/// Maximum deleted item keys accepted in a single incremental sync batch.
pub const LIBRARY_SYNC_MAX_DELETED_ITEMS: usize = 100;

/// Maximum deleted annotation keys accepted in a single incremental sync batch.
pub const LIBRARY_SYNC_MAX_DELETED_ANNOTATIONS: usize = 500;

/// Maximum collections stored per bibliographic item.
pub const LIBRARY_SYNC_MAX_COLLECTIONS: usize = 100;

/// Maximum tags stored per bibliographic item.
pub const LIBRARY_SYNC_MAX_TAGS: usize = 200;

/// Maximum characters of a collection display name.
pub const LIBRARY_COLLECTION_NAME_MAX_CHARS: usize = 256;

/// Maximum characters of a tag name.
pub const LIBRARY_TAG_MAX_CHARS: usize = 128;

/// Maximum characters of an annotation's highlighted text or comment.
pub const LIBRARY_ANNOTATION_TEXT_MAX_CHARS: usize = 20_000;

/// Maximum characters of an annotation's `page_label` or `sort_index`.
pub const LIBRARY_ANNOTATION_LABEL_MAX_CHARS: usize = 64;

/// Highest PDF 0-based page index accepted in an [`AnnotationPosition`].
pub const LIBRARY_ANNOTATION_MAX_PAGE_INDEX: u32 = 100_000;

/// Maximum highlight rectangles stored inside one [`AnnotationPosition`].
pub const LIBRARY_ANNOTATION_MAX_RECTS: usize = 512;

/// Maximum ink paths stored inside one [`AnnotationPosition`].
pub const LIBRARY_ANNOTATION_MAX_PATHS: usize = 256;

/// Maximum points inside a single ink path.
pub const LIBRARY_ANNOTATION_MAX_PATH_POINTS: usize = 2_048;

/// Monotonic non-negative Zotero object or library version (`0..=i64::MAX`).
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(try_from = "u64", into = "u64")]
#[schema(value_type = u64, minimum = 0)]
pub struct ZoteroVersion(u64);

/// Error returned when a Zotero version falls outside `0..=i64::MAX`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid Zotero version: must be between 0 and {}", i64::MAX)]
pub struct InvalidZoteroVersion;

impl ZoteroVersion {
    /// Creates a validated [`ZoteroVersion`].
    ///
    /// # Errors
    ///
    /// Returns [`InvalidZoteroVersion`] if `raw > i64::MAX as u64`.
    pub fn try_new(raw: u64) -> Result<Self, InvalidZoteroVersion> {
        if i64::try_from(raw).is_ok() {
            Ok(Self(raw))
        } else {
            Err(InvalidZoteroVersion)
        }
    }

    /// The version as `u64`.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }

    /// The version as a non-negative PostgreSQL `bigint`.
    #[must_use]
    pub fn as_i64(self) -> i64 {
        i64::try_from(self.0).unwrap_or(i64::MAX)
    }
}

impl TryFrom<u64> for ZoteroVersion {
    type Error = InvalidZoteroVersion;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl TryFrom<i64> for ZoteroVersion {
    type Error = InvalidZoteroVersion;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        u64::try_from(value)
            .map(Self)
            .map_err(|_| InvalidZoteroVersion)
    }
}

impl From<ZoteroVersion> for u64 {
    fn from(v: ZoteroVersion) -> Self {
        v.0
    }
}

/// Kind of PDF annotation stored in `library_annotations`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationType {
    /// Text highlight with PDF bounding rectangles.
    Highlight,
    /// Point note pinned to a PDF page.
    Note,
    /// Image region selection.
    Image,
    /// Freehand ink drawing with stroke paths.
    Ink,
    /// Text underline with PDF bounding rectangles.
    Underline,
}

/// Error returned when parsing an unknown [`AnnotationType`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown annotation type {0:?}")]
pub struct ParseAnnotationTypeError(String);

impl AnnotationType {
    /// Database and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Highlight => "highlight",
            Self::Note => "note",
            Self::Image => "image",
            Self::Ink => "ink",
            Self::Underline => "underline",
        }
    }
}

impl fmt::Display for AnnotationType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AnnotationType {
    type Err = ParseAnnotationTypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "highlight" => Ok(Self::Highlight),
            "note" => Ok(Self::Note),
            "image" => Ok(Self::Image),
            "ink" => Ok(Self::Ink),
            "underline" => Ok(Self::Underline),
            other => Err(ParseAnnotationTypeError(other.to_owned())),
        }
    }
}

/// Validated lowercase 6-digit hex annotation color (`#rrggbb`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(try_from = "String", into = "String")]
#[schema(value_type = String, pattern = "^#[0-9a-fA-F]{6}$")]
pub struct AnnotationColor(String);

/// Error returned when parsing an [`AnnotationColor`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid annotation color {0:?}: expected #RRGGBB")]
pub struct ParseAnnotationColorError(String);

impl AnnotationColor {
    /// Parses a `#RRGGBB` hex color and normalizes ASCII letters to lowercase.
    ///
    /// # Errors
    ///
    /// Returns [`ParseAnnotationColorError`] if `raw` does not match `^#[0-9a-fA-F]{6}$`.
    pub fn parse(raw: &str) -> Result<Self, ParseAnnotationColorError> {
        let bytes = raw.as_bytes();
        if bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit) {
            Ok(Self(raw.to_ascii_lowercase()))
        } else {
            Err(ParseAnnotationColorError(raw.to_owned()))
        }
    }

    /// The normalized hex color string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for AnnotationColor {
    type Error = ParseAnnotationColorError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<AnnotationColor> for String {
    fn from(color: AnnotationColor) -> Self {
        color.0
    }
}

/// Four finite PDF page coordinates `[x1, y1, x2, y2]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(try_from = "[f64; 4]", into = "[f64; 4]")]
#[schema(value_type = [f64; 4])]
pub struct AnnotationRect([f64; 4]);

/// Error returned when a PDF coordinate is non-finite (`NaN` or infinite).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("annotation coordinates must be finite numbers")]
pub struct NonFiniteCoordinate;

impl AnnotationRect {
    /// Constructs a validated PDF bounding rectangle.
    ///
    /// # Errors
    ///
    /// Returns [`NonFiniteCoordinate`] if any coordinate is `NaN` or infinite.
    pub fn try_new(coords: [f64; 4]) -> Result<Self, NonFiniteCoordinate> {
        if coords.into_iter().all(f64::is_finite) {
            Ok(Self(coords))
        } else {
            Err(NonFiniteCoordinate)
        }
    }

    /// Underlying `[x1, y1, x2, y2]` coordinates.
    #[must_use]
    pub const fn coords(self) -> [f64; 4] {
        self.0
    }
}

impl TryFrom<[f64; 4]> for AnnotationRect {
    type Error = NonFiniteCoordinate;

    fn try_from(value: [f64; 4]) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl From<AnnotationRect> for [f64; 4] {
    fn from(rect: AnnotationRect) -> Self {
        rect.0
    }
}

/// Two finite PDF page coordinates `[x, y]` inside an ink stroke path.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(try_from = "[f64; 2]", into = "[f64; 2]")]
#[schema(value_type = [f64; 2])]
pub struct AnnotationPoint([f64; 2]);

impl AnnotationPoint {
    /// Constructs a validated 2D ink stroke point.
    ///
    /// # Errors
    ///
    /// Returns [`NonFiniteCoordinate`] if either coordinate is `NaN` or infinite.
    pub fn try_new(coords: [f64; 2]) -> Result<Self, NonFiniteCoordinate> {
        if coords.into_iter().all(f64::is_finite) {
            Ok(Self(coords))
        } else {
            Err(NonFiniteCoordinate)
        }
    }
}

impl TryFrom<[f64; 2]> for AnnotationPoint {
    type Error = NonFiniteCoordinate;

    fn try_from(value: [f64; 2]) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl From<AnnotationPoint> for [f64; 2] {
    fn from(point: AnnotationPoint) -> Self {
        point.0
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawAnnotationPosition {
    page_index: u32,
    #[serde(default)]
    rects: Vec<AnnotationRect>,
    #[serde(default)]
    paths: Option<Vec<Vec<AnnotationPoint>>>,
    #[serde(default)]
    rotation: Option<u16>,
}

/// Error returned when parsing an [`AnnotationPosition`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AnnotationPositionError {
    /// `pageIndex` exceeds [`LIBRARY_ANNOTATION_MAX_PAGE_INDEX`].
    #[error("pageIndex exceeds maximum {LIBRARY_ANNOTATION_MAX_PAGE_INDEX}")]
    PageIndexTooLarge,
    /// `rects` exceeds [`LIBRARY_ANNOTATION_MAX_RECTS`].
    #[error("rects exceeds maximum {LIBRARY_ANNOTATION_MAX_RECTS}")]
    TooManyRects,
    /// `paths` exceeds [`LIBRARY_ANNOTATION_MAX_PATHS`].
    #[error("paths exceeds maximum {LIBRARY_ANNOTATION_MAX_PATHS}")]
    TooManyPaths,
    /// An ink path exceeds [`LIBRARY_ANNOTATION_MAX_PATH_POINTS`].
    #[error("an ink path exceeds maximum {LIBRARY_ANNOTATION_MAX_PATH_POINTS} points")]
    PathTooLong,
    /// `rotation` is not one of `0`, `90`, `180`, `270`.
    #[error("rotation must be 0, 90, 180, or 270")]
    InvalidRotation,
}

/// Validated PDF annotation anchor position (Zotero `annotationPosition` schema).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", try_from = "RawAnnotationPosition")]
pub struct AnnotationPosition {
    /// 0-based PDF page index.
    pub page_index: u32,
    /// Bounding rectangles on the page (`[x1, y1, x2, y2]`).
    #[serde(default)]
    pub rects: Vec<AnnotationRect>,
    /// Optional ink stroke paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<Vec<AnnotationPoint>>>,
    /// Optional page rotation in degrees (`0`, `90`, `180`, `270`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<u16>,
}

impl TryFrom<RawAnnotationPosition> for AnnotationPosition {
    type Error = AnnotationPositionError;

    fn try_from(raw: RawAnnotationPosition) -> Result<Self, Self::Error> {
        if raw.page_index > LIBRARY_ANNOTATION_MAX_PAGE_INDEX {
            return Err(AnnotationPositionError::PageIndexTooLarge);
        }
        if raw.rects.len() > LIBRARY_ANNOTATION_MAX_RECTS {
            return Err(AnnotationPositionError::TooManyRects);
        }
        if let Some(paths) = &raw.paths {
            if paths.len() > LIBRARY_ANNOTATION_MAX_PATHS {
                return Err(AnnotationPositionError::TooManyPaths);
            }
            if paths
                .iter()
                .any(|stroke| stroke.len() > LIBRARY_ANNOTATION_MAX_PATH_POINTS)
            {
                return Err(AnnotationPositionError::PathTooLong);
            }
        }
        if let Some(rot) = raw.rotation
            && !matches!(rot, 0 | 90 | 180 | 270)
        {
            return Err(AnnotationPositionError::InvalidRotation);
        }
        Ok(Self {
            page_index: raw.page_index,
            rects: raw.rects,
            paths: raw.paths,
            rotation: raw.rotation,
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawLibraryCollection {
    key: ZoteroItemKey,
    name: String,
}

/// Error returned when a [`LibraryCollection`] name or [`LibraryTag`] is empty, too long,
/// or holds control characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid library label: must be non-empty, bounded, and free of control characters")]
pub struct InvalidLibraryLabel;

/// A Zotero collection membership entry attached to a synced bibliographic item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", try_from = "RawLibraryCollection")]
pub struct LibraryCollection {
    /// 8-character Zotero collection key.
    pub key: ZoteroItemKey,
    /// Human-readable collection name.
    pub name: String,
}

impl TryFrom<RawLibraryCollection> for LibraryCollection {
    type Error = InvalidLibraryLabel;

    fn try_from(raw: RawLibraryCollection) -> Result<Self, Self::Error> {
        let name = checked_label(&raw.name, LIBRARY_COLLECTION_NAME_MAX_CHARS)?;
        Ok(Self { key: raw.key, name })
    }
}

/// A validated tag attached to a synced bibliographic item.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(try_from = "String", into = "String")]
#[schema(value_type = String, min_length = 1, max_length = 128)]
pub struct LibraryTag(String);

impl LibraryTag {
    /// Parses a trimmed, non-empty, control-free tag string.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidLibraryLabel`] if empty, longer than [`LIBRARY_TAG_MAX_CHARS`], or
    /// containing control characters.
    pub fn parse(raw: &str) -> Result<Self, InvalidLibraryLabel> {
        checked_label(raw, LIBRARY_TAG_MAX_CHARS).map(Self)
    }

    /// Tag text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for LibraryTag {
    type Error = InvalidLibraryLabel;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<LibraryTag> for String {
    fn from(tag: LibraryTag) -> Self {
        tag.0
    }
}

fn checked_label(raw: &str, max_chars: usize) -> Result<String, InvalidLibraryLabel> {
    let trimmed = raw.trim();
    let len = trimmed.chars().count();
    if len == 0 || len > max_chars || trimmed.chars().any(char::is_control) {
        return Err(InvalidLibraryLabel);
    }
    Ok(trimmed.to_owned())
}
