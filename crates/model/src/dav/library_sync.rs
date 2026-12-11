//! Strong domain and wire types for Zotero incremental metadata and PDF annotation sync.

mod annotation;
mod cursor;
mod types;

use serde::{Deserialize, Serialize};

use crate::dav::library_item::{
    LIBRARY_KEY_MAX_CHARS, LIBRARY_MAX_AUTHORS, LIBRARY_TITLE_MAX_CHARS, LIBRARY_VENUE_MAX_CHARS,
    LibraryAuthor, ZoteroItemKey, ZoteroLibraryId,
};
use crate::paper::{RekeyedItem, UnsettledItem};
use crate::{RefusalReason, Refusals};

/// Most characters of one part of an author's name (`family`, `given` or `literal`) a
/// batch carries: what the plugin clamps to, so that one name cannot fill a request.
pub const LIBRARY_AUTHOR_NAME_MAX_CHARS: usize = 1000;

pub use self::annotation::{
    AnnotationColor, AnnotationPoint, AnnotationPosition, AnnotationPositionError, AnnotationRect,
    AnnotationType, LIBRARY_ANNOTATION_LABEL_MAX_CHARS, LIBRARY_ANNOTATION_MAX_PAGE_INDEX,
    LIBRARY_ANNOTATION_MAX_PATH_POINTS, LIBRARY_ANNOTATION_MAX_PATHS, LIBRARY_ANNOTATION_MAX_RECTS,
    LIBRARY_ANNOTATION_TEXT_MAX_CHARS, NonFiniteCoordinate, ParseAnnotationColorError,
    ParseAnnotationTypeError,
};
pub use self::cursor::{
    LIBRARY_SYNC_LIST_DEFAULT_LIMIT, LIBRARY_SYNC_LIST_MAX_LIMIT, OwnerAnnotationCursor,
    SyncedLibraryItemCursor, WorkspaceAnnotationCursor,
};
pub use self::types::{
    InvalidLibraryLabel, InvalidZoteroVersion, LIBRARY_COLLECTION_NAME_MAX_CHARS,
    LIBRARY_SYNC_MAX_ANNOTATIONS, LIBRARY_SYNC_MAX_COLLECTIONS,
    LIBRARY_SYNC_MAX_DELETED_ANNOTATIONS, LIBRARY_SYNC_MAX_DELETED_ITEMS, LIBRARY_SYNC_MAX_ITEMS,
    LIBRARY_SYNC_MAX_TAGS, LIBRARY_SYNC_MAX_WORKSPACES, LIBRARY_TAG_MAX_CHARS, LibraryCollection,
    LibraryTag, ParseSyncedLibraryVisibilityError, SyncedLibraryVisibility, ZoteroVersion,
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
    /// Optional client cursor version to advance monotonically; omitted on intermediate batches.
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
    /// Validates batch counts, field lengths, ranges, and NUL-byte exclusion.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] listing every exceeded bound, NUL byte, or out-of-range value.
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

fn check_text_field(
    path: &str,
    field: &str,
    val: Option<&str>,
    limit: usize,
    refusals: &mut Refusals,
) {
    let Some(text) = val else {
        return;
    };
    if text.contains('\0') {
        refusals.refuse(
            path,
            RefusalReason::InvalidCharacters,
            format!("{field} must not contain NUL bytes"),
        );
    }
    if text.chars().count() > limit {
        refusals.refuse(
            path,
            RefusalReason::TooLong,
            format!("{field} must be at most {limit} characters"),
        );
    }
}

fn check_items(items: &[SyncLibraryItemInput], refusals: &mut Refusals) {
    for (idx, item) in items.iter().enumerate() {
        for (field, val, limit) in [
            ("title", item.title.as_deref(), LIBRARY_TITLE_MAX_CHARS),
            ("doi", item.doi.as_deref(), LIBRARY_KEY_MAX_CHARS),
            ("venue", item.venue.as_deref(), LIBRARY_VENUE_MAX_CHARS),
            ("citekey", item.citekey.as_deref(), LIBRARY_KEY_MAX_CHARS),
        ] {
            check_text_field(&format!("items/{idx}/{field}"), field, val, limit, refusals);
        }
        if let Some(authors) = &item.authors {
            if authors.len() > LIBRARY_MAX_AUTHORS {
                refusals.refuse(
                    &format!("items/{idx}/authors"),
                    RefusalReason::TooLong,
                    format!("at most {LIBRARY_MAX_AUTHORS} authors per item"),
                );
            }
            for (a_idx, author) in authors.iter().enumerate() {
                for (sub, val) in [
                    ("family", author.family.as_deref()),
                    ("given", author.given.as_deref()),
                    ("literal", author.literal.as_deref()),
                ] {
                    let path = format!("items/{idx}/authors/{a_idx}/{sub}");
                    check_text_field(&path, sub, val, LIBRARY_AUTHOR_NAME_MAX_CHARS, refusals);
                }
            }
        }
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
            check_text_field(
                &format!("annotations/{idx}/{field}"),
                field,
                val,
                limit,
                refusals,
            );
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
    /// The one workspace a workspace-pinned token is restricted to; absent for an unpinned
    /// token, whose WebDAV root is `/dav/personal` and which alone may run owner-wide sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_workspace_id: Option<String>,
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
    /// The items whose citation key is not the one the batch brought: another item had
    /// it, or it was no key, and the item has the next free one.
    pub rekeyed: Vec<RekeyedItem>,
    /// The items no key could be settled for, every one like the key each wanted being
    /// taken: each keeps the key it had, or has none. The batch is applied all the same.
    pub unsettled: Vec<UnsettledItem>,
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
    pub visibility: SyncedLibraryVisibility,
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

/// A page of synced bibliographic items ordered by `updatedAt` descending, then `itemKey`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncedLibraryItemsPage {
    /// Items on this page.
    pub items: Vec<SyncedLibraryItem>,
    /// Cursor to pass as `after` for the next page; `null` on the last page.
    pub next_cursor: Option<String>,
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

/// A page of PDF annotations ordered by `itemKey`, `sortIndex` (nulls last), then `annotationKey`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryAnnotationsPage {
    /// Annotations on this page.
    pub annotations: Vec<LibraryAnnotation>,
    /// Cursor to pass as `after` for the next page; `null` on the last page.
    pub next_cursor: Option<String>,
}

#[cfg(test)]
mod tests;
