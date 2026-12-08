//! Strong domain and wire types for Zotero incremental metadata and PDF annotation sync.

mod types;

use serde::{Deserialize, Serialize};

use crate::dav::library_item::{LibraryAuthor, ZoteroItemKey, ZoteroLibraryId};
use crate::{RefusalReason, Refusals};

pub use self::types::{
    AnnotationColor, AnnotationPoint, AnnotationPosition, AnnotationPositionError, AnnotationRect,
    AnnotationType, InvalidLibraryLabel, InvalidZoteroVersion, LIBRARY_ANNOTATION_LABEL_MAX_CHARS,
    LIBRARY_ANNOTATION_MAX_PAGE_INDEX, LIBRARY_ANNOTATION_MAX_PATH_POINTS,
    LIBRARY_ANNOTATION_MAX_PATHS, LIBRARY_ANNOTATION_MAX_RECTS, LIBRARY_ANNOTATION_TEXT_MAX_CHARS,
    LIBRARY_COLLECTION_NAME_MAX_CHARS, LIBRARY_SYNC_MAX_ANNOTATIONS, LIBRARY_SYNC_MAX_COLLECTIONS,
    LIBRARY_SYNC_MAX_DELETED_ANNOTATIONS, LIBRARY_SYNC_MAX_DELETED_ITEMS, LIBRARY_SYNC_MAX_ITEMS,
    LIBRARY_SYNC_MAX_TAGS, LIBRARY_TAG_MAX_CHARS, LibraryCollection, LibraryTag,
    NonFiniteCoordinate, ParseAnnotationColorError, ParseAnnotationTypeError, ZoteroVersion,
};

/// One bibliographic item carried inside a [`LibrarySyncBatch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncLibraryItemInput {
    /// Parent Zotero item key (`^[A-Z0-9]{8}$`).
    pub item_key: ZoteroItemKey,
    /// Zotero local/synced item version.
    pub item_version: ZoteroVersion,
    /// Optional primary PDF attachment's Zotero key (names `<KEY>.zip` in WebDAV).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_key: Option<ZoteroItemKey>,
    /// Publication title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Typed author list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authors: Option<Vec<LibraryAuthor>>,
    /// Publication year (`0..=9999`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    /// Digital Object Identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
    /// Journal, conference, or publisher venue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    /// Citation key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citekey: Option<String>,
    /// Collections containing this item.
    #[serde(default)]
    pub collections: Vec<LibraryCollection>,
    /// Tags on this item.
    #[serde(default)]
    pub tags: Vec<LibraryTag>,
}

/// One PDF highlight or annotation carried inside a [`LibrarySyncBatch`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncAnnotationInput {
    /// Annotation's own Zotero item key.
    pub annotation_key: ZoteroItemKey,
    /// Parent bibliographic item's Zotero key.
    pub item_key: ZoteroItemKey,
    /// Optional PDF attachment's Zotero key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_key: Option<ZoteroItemKey>,
    /// Kind of PDF annotation.
    pub annotation_type: AnnotationType,
    /// Highlighted quote text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Member comment attached to the annotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// Hex color (`#rrggbb`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<AnnotationColor>,
    /// Human-visible PDF page label (e.g. `"12"`, `"iv"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_label: Option<String>,
    /// Zotero reading-order sort index (e.g. `"00001|000123|00456"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_index: Option<String>,
    /// Typed PDF anchor position.
    pub position: AnnotationPosition,
    /// Zotero item version of the annotation.
    pub item_version: ZoteroVersion,
}

/// Request body of `POST /api/v1/library/sync` (bounded to 100 items and 500 annotations).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibrarySyncBatch {
    /// Zotero library identifier (`users/<id>` or `groups/<id>`).
    pub library_id: ZoteroLibraryId,
    /// Optional client cursor version to advance monotonically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_version: Option<ZoteroVersion>,
    /// Up to 100 bibliographic items to upsert.
    #[serde(default)]
    pub items: Vec<SyncLibraryItemInput>,
    /// Up to 500 PDF annotations to upsert.
    #[serde(default)]
    pub annotations: Vec<SyncAnnotationInput>,
    /// Up to 100 bibliographic item keys deleted in Zotero.
    #[serde(default)]
    pub deleted_item_keys: Vec<ZoteroItemKey>,
    /// Up to 500 annotation keys deleted in Zotero.
    #[serde(default)]
    pub deleted_annotation_keys: Vec<ZoteroItemKey>,
}

impl LibrarySyncBatch {
    /// Validates batch counts and per-item/per-annotation bounds.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] listing every exceeded bound or out-of-range value.
    pub fn check_bounds(&self) -> Result<(), Refusals> {
        let mut refusals = Refusals::new();
        if self.items.len() > LIBRARY_SYNC_MAX_ITEMS {
            refusals.refuse(
                "items",
                RefusalReason::TooLong,
                format!("at most {LIBRARY_SYNC_MAX_ITEMS} items per sync batch"),
            );
        }
        if self.annotations.len() > LIBRARY_SYNC_MAX_ANNOTATIONS {
            refusals.refuse(
                "annotations",
                RefusalReason::TooLong,
                format!("at most {LIBRARY_SYNC_MAX_ANNOTATIONS} annotations per sync batch"),
            );
        }
        if self.deleted_item_keys.len() > LIBRARY_SYNC_MAX_DELETED_ITEMS {
            refusals.refuse(
                "deletedItemKeys",
                RefusalReason::TooLong,
                format!("at most {LIBRARY_SYNC_MAX_DELETED_ITEMS} deleted items per sync batch"),
            );
        }
        if self.deleted_annotation_keys.len() > LIBRARY_SYNC_MAX_DELETED_ANNOTATIONS {
            refusals.refuse(
                "deletedAnnotationKeys",
                RefusalReason::TooLong,
                format!(
                    "at most {LIBRARY_SYNC_MAX_DELETED_ANNOTATIONS} deleted annotations per sync batch"
                ),
            );
        }
        check_items(&self.items, &mut refusals);
        check_annotations(&self.annotations, &mut refusals);
        if refusals.is_empty() {
            Ok(())
        } else {
            Err(refusals)
        }
    }
}

fn check_items(items: &[SyncLibraryItemInput], refusals: &mut Refusals) {
    for (idx, item) in items.iter().enumerate() {
        if let Some(year) = item.year
            && !(0..=9999).contains(&year)
        {
            refusals.refuse(
                &format!("items/{idx}/year"),
                RefusalReason::Invalid,
                "year must be between 0 and 9999",
            );
        }
        if item.collections.len() > LIBRARY_SYNC_MAX_COLLECTIONS {
            refusals.refuse(
                &format!("items/{idx}/collections"),
                RefusalReason::TooLong,
                format!("at most {LIBRARY_SYNC_MAX_COLLECTIONS} collections per item"),
            );
        }
        if item.tags.len() > LIBRARY_SYNC_MAX_TAGS {
            refusals.refuse(
                &format!("items/{idx}/tags"),
                RefusalReason::TooLong,
                format!("at most {LIBRARY_SYNC_MAX_TAGS} tags per item"),
            );
        }
    }
}

fn check_annotations(annotations: &[SyncAnnotationInput], refusals: &mut Refusals) {
    for (idx, ann) in annotations.iter().enumerate() {
        for (field, val, limit) in [
            (
                "text",
                ann.text.as_deref(),
                LIBRARY_ANNOTATION_TEXT_MAX_CHARS,
            ),
            (
                "comment",
                ann.comment.as_deref(),
                LIBRARY_ANNOTATION_TEXT_MAX_CHARS,
            ),
            (
                "pageLabel",
                ann.page_label.as_deref(),
                LIBRARY_ANNOTATION_LABEL_MAX_CHARS,
            ),
            (
                "sortIndex",
                ann.sort_index.as_deref(),
                LIBRARY_ANNOTATION_LABEL_MAX_CHARS,
            ),
        ] {
            if val.is_some_and(|s| s.chars().count() > limit) {
                refusals.refuse(
                    &format!("annotations/{idx}/{field}"),
                    RefusalReason::TooLong,
                    format!("{field} must be at most {limit} characters"),
                );
            }
        }
    }
}

/// Workspace reachable by the authenticated library-sync device token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySyncWorkspace {
    /// Workspace UUID.
    pub id: String,
    /// Display title (empty for personal space).
    pub title: String,
}

/// Response of `GET /api/v1/library/sync/workspaces`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySyncWorkspacesResponse {
    /// Non-guest workspaces in the token's organization reachable by this device token.
    pub workspaces: Vec<LibrarySyncWorkspace>,
}

/// Minimal card-picker item returned by `GET /api/v1/w/{workspaceId}/library/sync/cards`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySyncCardHit {
    /// Card UUID.
    pub id: String,
    /// Card title.
    pub title: String,
    /// Owning board UUID.
    pub board_id: String,
    /// Owning board display title.
    pub board_title: String,
}

/// Response of `GET /api/v1/w/{workspaceId}/library/sync/cards`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySyncCardsResponse {
    /// Matching readable, non-archived, non-trashed cards (at most 25).
    pub cards: Vec<LibrarySyncCardHit>,
}

/// Response of `GET /api/v1/library/sync/cursor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySyncCursor {
    /// Zotero library identifier.
    pub library_id: ZoteroLibraryId,
    /// Highest synced Zotero version recorded for this library.
    pub cursor_version: ZoteroVersion,
    /// Timestamp of the last cursor update (ms since Unix epoch), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
}

/// Response of `POST /api/v1/library/sync`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySyncResult {
    /// Zotero library identifier.
    pub library_id: ZoteroLibraryId,
    /// Monotonic cursor version after applying this batch.
    pub cursor_version: ZoteroVersion,
    /// Number of items inserted or updated.
    pub upserted_items: usize,
    /// Number of annotations inserted or updated.
    pub upserted_annotations: usize,
    /// Number of items deleted.
    pub deleted_items: usize,
    /// Number of annotations deleted.
    pub deleted_annotations: usize,
    /// Number of upserted items resolved to an existing WebDAV `<KEY>.zip` node.
    pub linked_dav_nodes: usize,
}

/// Stored bibliographic item paired with its Zotero sync state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncedLibraryItem {
    /// Zotero library identifier.
    pub library_id: ZoteroLibraryId,
    /// Parent Zotero item key.
    pub item_key: ZoteroItemKey,
    /// Synced Zotero item version.
    pub item_version: ZoteroVersion,
    /// Primary PDF attachment key (`<KEY>.zip`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_key: Option<ZoteroItemKey>,
    /// Linked `dav_nodes.id`, if the attachment resource exists in the item's space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dav_node_id: Option<String>,
    /// Visibility (`"owner"` or `"workspace"`).
    pub visibility: String,
    /// Shared workspace UUID when `visibility == "workspace"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Publication title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Typed author list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authors: Option<Vec<LibraryAuthor>>,
    /// Publication year.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    /// DOI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
    /// Venue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    /// Citekey.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citekey: Option<String>,
    /// Zotero collections containing this item.
    pub collections: Vec<LibraryCollection>,
    /// Zotero tags on this item.
    pub tags: Vec<LibraryTag>,
    /// Last update time (ms since Unix epoch).
    pub updated_at: i64,
}

/// Stored PDF highlight or annotation returned by library annotation routes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryAnnotation {
    /// Owning user UUID.
    pub owner_id: String,
    /// Zotero library identifier.
    pub library_id: ZoteroLibraryId,
    /// Parent bibliographic item key.
    pub item_key: ZoteroItemKey,
    /// Annotation's own Zotero item key.
    pub annotation_key: ZoteroItemKey,
    /// Optional PDF attachment key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_key: Option<ZoteroItemKey>,
    /// Kind of annotation.
    pub annotation_type: AnnotationType,
    /// Highlighted quote text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Comment text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// Normalized `#rrggbb` color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<AnnotationColor>,
    /// Human-visible page label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_label: Option<String>,
    /// Zotero reading-order sort index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_index: Option<String>,
    /// Typed PDF anchor position.
    pub position: AnnotationPosition,
    /// Synced Zotero item version.
    pub item_version: ZoteroVersion,
    /// Creation timestamp (ms since Unix epoch).
    pub created_at: i64,
    /// Last update timestamp (ms since Unix epoch).
    pub updated_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotation_position_rejects_non_finite_and_invalid_rotation() {
        assert!(AnnotationRect::try_new([1.0, 2.0, f64::NAN, 4.0]).is_err());
        assert!(AnnotationRect::try_new([1.0, f64::INFINITY, 3.0, 4.0]).is_err());
        let bad_rot: Result<AnnotationPosition, _> =
            serde_json::from_str(r#"{"pageIndex":0,"rects":[[0,0,10,10]],"rotation":45}"#);
        assert!(bad_rot.is_err());
        let good: AnnotationPosition =
            serde_json::from_str(r#"{"pageIndex":2,"rects":[[1.5,2.5,3.5,4.5]],"rotation":90}"#)
                .expect("valid position");
        assert_eq!(good.page_index, 2);
        assert_eq!(good.rotation, Some(90));
        assert_eq!(good.rects.len(), 1);
    }

    #[test]
    fn annotation_color_normalizes_and_rejects_invalid_hex() {
        assert_eq!(
            AnnotationColor::parse("#FFD400").expect("hex").as_str(),
            "#ffd400"
        );
        for bad in ["", "#fff", "ffd400", "#gggggg", "#1234567"] {
            assert!(AnnotationColor::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn zotero_version_bounds_fit_postgres_bigint() {
        assert_eq!(ZoteroVersion::try_new(0).expect("0").as_i64(), 0);
        assert!(ZoteroVersion::try_new(u64::MAX).is_err());
        assert!(ZoteroVersion::try_from(-1_i64).is_err());
    }
}
