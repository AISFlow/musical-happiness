//! Storage operations for owner-private PDF annotations (`library_annotations`),
//! inheriting visibility strictly from their parent `library_items` row.

use std::collections::BTreeSet;

use fvoci_model::dav::library_item::{ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::library_sync::{
    AnnotationColor, AnnotationPosition, AnnotationType, LibraryAnnotation, SyncAnnotationInput,
    ZoteroVersion,
};

use crate::Store;
use crate::db::{FromRow, Id, Param, Row, Time};
use crate::error::StoreError;

const ANNOTATION_COLUMNS: &str = "a.owner_id, a.library_id, a.item_key, a.annotation_key, \
    a.attachment_key, a.annotation_type, a.text, a.comment, a.color, a.page_label, \
    a.sort_index, a.position, a.item_version, a.created_at, a.updated_at";

impl FromRow for LibraryAnnotation {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let corrupt = |column: &'static str, reason: String| StoreError::Corrupt { column, reason };
        let library_id: ZoteroLibraryId = row.text(1)?.parse().map_err(
            |e: fvoci_model::dav::library_item::ParseZoteroLibraryIdError| {
                corrupt("library_id", e.to_string())
            },
        )?;
        let item_key =
            ZoteroItemKey::parse(&row.text(2)?).map_err(|e| corrupt("item_key", e.to_string()))?;
        let annotation_key = ZoteroItemKey::parse(&row.text(3)?)
            .map_err(|e| corrupt("annotation_key", e.to_string()))?;
        let attachment_key = row
            .opt_text(4)?
            .map(|raw| ZoteroItemKey::parse(&raw))
            .transpose()
            .map_err(|e| corrupt("attachment_key", e.to_string()))?;
        let annotation_type: AnnotationType = row.text(5)?.parse().map_err(
            |e: fvoci_model::library_sync::ParseAnnotationTypeError| {
                corrupt("annotation_type", e.to_string())
            },
        )?;
        let color = row
            .opt_text(8)?
            .map(|raw| AnnotationColor::parse(&raw))
            .transpose()
            .map_err(|e| corrupt("color", e.to_string()))?;
        let position: AnnotationPosition = serde_json::from_value(row.json(11, "position")?)
            .map_err(|e| corrupt("position", e.to_string()))?;
        let item_version = ZoteroVersion::try_from(row.int(12)?)
            .map_err(|e| corrupt("item_version", e.to_string()))?;
        Ok(Self {
            owner_id: row.id(0)?,
            library_id,
            item_key,
            annotation_key,
            attachment_key,
            annotation_type,
            text: row.opt_text(6)?,
            comment: row.opt_text(7)?,
            color,
            page_label: row.opt_text(9)?,
            sort_index: row.opt_text(10)?,
            position,
            item_version,
            created_at: row.time(13)?,
            updated_at: row.time(14)?,
        })
    }
}

impl Store {
    /// Checks which parent `item_keys` already exist in `library_items` for `(owner_id,
    /// library_id)` inside the scoped organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn existing_library_item_keys(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
        keys: &[ZoteroItemKey],
    ) -> Result<BTreeSet<ZoteroItemKey>, StoreError> {
        if keys.is_empty() {
            return Ok(BTreeSet::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT item_key FROM library_items WHERE owner_id = ");
            sql.bind(Id(owner_id))
                .push_bind(" AND library_id = ", library_id.to_string())
                .push(" AND item_key IN (");
            for (idx, key) in keys.iter().enumerate() {
                if idx > 0 {
                    sql.push(", ");
                }
                sql.bind(key.as_str());
            }
            sql.push(")");
            let found: Vec<String> = scope.all(sql).await?;
            let mut set = BTreeSet::new();
            for text in found {
                let parsed = ZoteroItemKey::parse(&text).map_err(|e| StoreError::Corrupt {
                    column: "item_key",
                    reason: e.to_string(),
                })?;
                set.insert(parsed);
            }
            Ok(set)
        })
        .await
    }

    /// Atomically upserts PDF annotations into `library_annotations` for `(owner_id,
    /// library_id)`. Re-sends with the same version are idempotent; stale versions
    /// (`incoming < stored`) never overwrite newer state.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if a referenced parent item does not exist, or
    /// [`StoreError::Database`].
    pub async fn upsert_library_annotations(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
        annotations: &[SyncAnnotationInput],
    ) -> Result<usize, StoreError> {
        if annotations.is_empty() {
            return Ok(0);
        }
        self.transaction(async |scope| {
            let now = scope.now_millis();
            let mut written = 0_usize;
            for ann in annotations {
                let pos_param = Param::jsonb(&ann.position)?;
                let mut sql = scope.sql(
                    "INSERT INTO library_annotations \
                     (owner_id, library_id, item_key, annotation_key, attachment_key, \
                      annotation_type, text, comment, color, page_label, sort_index, position, \
                      item_version, created_at, updated_at) VALUES (",
                );
                sql.bind(Id(owner_id))
                    .push_bind(", ", library_id.to_string())
                    .push_bind(", ", ann.item_key.as_str())
                    .push_bind(", ", ann.annotation_key.as_str())
                    .push_bind(
                        ", ",
                        Param::OptText(ann.attachment_key.as_ref().map(|k| k.as_str().to_owned())),
                    )
                    .push_bind(", ", ann.annotation_type.as_str())
                    .push_bind(", ", Param::OptText(ann.text.clone()))
                    .push_bind(", ", Param::OptText(ann.comment.clone()))
                    .push_bind(
                        ", ",
                        Param::OptText(ann.color.as_ref().map(|c| c.as_str().to_owned())),
                    )
                    .push_bind(", ", Param::OptText(ann.page_label.clone()))
                    .push_bind(", ", Param::OptText(ann.sort_index.clone()))
                    .push_bind(", ", pos_param)
                    .push_bind(", ", ann.item_version.as_i64())
                    .push_bind(", ", Time(now))
                    .push_bind(", ", Time(now))
                    .push(
                        ") ON CONFLICT (org_id, owner_id, library_id, annotation_key) DO UPDATE SET \
                         item_key = EXCLUDED.item_key, \
                         attachment_key = EXCLUDED.attachment_key, \
                         annotation_type = EXCLUDED.annotation_type, \
                         text = EXCLUDED.text, \
                         comment = EXCLUDED.comment, \
                         color = EXCLUDED.color, \
                         page_label = EXCLUDED.page_label, \
                         sort_index = EXCLUDED.sort_index, \
                         position = EXCLUDED.position, \
                         item_version = EXCLUDED.item_version, \
                         updated_at = EXCLUDED.updated_at \
                         WHERE library_annotations.item_version <= EXCLUDED.item_version",
                    );
                let count = scope
                    .execute(sql)
                    .await
                    .map_err(|e| e.missing_reference("library_item"))?;
                written = written.saturating_add(usize::try_from(count).unwrap_or(0));
            }
            Ok(written)
        })
        .await
    }

    /// Deletes annotations owned by `owner_id` in `library_id` by their Zotero keys.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn delete_library_annotations(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
        keys: &[ZoteroItemKey],
    ) -> Result<usize, StoreError> {
        if keys.is_empty() {
            return Ok(0);
        }
        self.transaction(async |scope| {
            let mut deleted = 0_usize;
            for key in keys {
                let mut sql = scope.sql("DELETE FROM library_annotations WHERE owner_id = ");
                sql.bind(Id(owner_id))
                    .push_bind(" AND library_id = ", library_id.to_string())
                    .push_bind(" AND annotation_key = ", key.as_str());
                let count = scope.execute(sql).await?;
                deleted = deleted.saturating_add(usize::try_from(count).unwrap_or(0));
            }
            Ok(deleted)
        })
        .await
    }

    /// Lists annotations owned by `owner_id` in `library_id`, optionally filtered to one
    /// parent `item_key`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_owner_library_annotations(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
        item_key: Option<&ZoteroItemKey>,
    ) -> Result<Vec<LibraryAnnotation>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                ANNOTATION_COLUMNS,
                " FROM library_annotations AS a WHERE a.owner_id = ",
            ]);
            sql.bind(Id(owner_id))
                .push_bind(" AND a.library_id = ", library_id.to_string());
            if let Some(key) = item_key {
                sql.push_bind(" AND a.item_key = ", key.as_str());
            }
            sql.push(" ORDER BY a.item_key, a.sort_index NULLS LAST, a.annotation_key");
            scope.all(sql).await
        })
        .await
    }

    /// Lists annotations visible to `viewer_id` inside `workspace_id`.
    ///
    /// Annotations are owner-private by default and follow their parent `library_items` row's
    /// visibility: another member sees them strictly when `li.visibility = 'workspace'` and
    /// `li.workspace_id = workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_workspace_library_annotations(
        &self,
        viewer_id: &str,
        workspace_id: &str,
        library_id: Option<ZoteroLibraryId>,
        item_key: Option<&ZoteroItemKey>,
    ) -> Result<Vec<LibraryAnnotation>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                ANNOTATION_COLUMNS,
                " FROM library_annotations AS a \
                 JOIN library_items AS li \
                   ON li.org_id = a.org_id AND li.owner_id = a.owner_id \
                  AND li.library_id = a.library_id AND li.item_key = a.item_key \
                 WHERE ((li.visibility = 'workspace' AND li.workspace_id = ",
            ]);
            sql.bind(Id(workspace_id))
                .push_bind(") OR (li.owner_id = ", Id(viewer_id))
                .push(" AND li.visibility = 'owner'))");
            if let Some(lib) = library_id {
                sql.push_bind(" AND a.library_id = ", lib.to_string());
            }
            if let Some(key) = item_key {
                sql.push_bind(" AND a.item_key = ", key.as_str());
            }
            sql.push(" ORDER BY a.item_key, a.sort_index NULLS LAST, a.annotation_key");
            scope.all(sql).await
        })
        .await
    }
}
