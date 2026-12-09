//! Storage operations for owner-private PDF annotations (`library_annotations`),
//! inheriting visibility strictly from their parent `library_items` row.

use std::collections::{BTreeMap, BTreeSet};

use fvoci_model::dav::library_item::{ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::dav::library_sync::{
    AnnotationColor, AnnotationPosition, AnnotationType, LibraryAnnotation, LibraryAnnotationsPage,
    OwnerAnnotationCursor, SyncAnnotationInput, WorkspaceAnnotationCursor, ZoteroVersion,
};

use crate::Store;
use crate::db::{FromRow, Id, LockRank, Param, Row, RowLock, Scope, Sql, Time};
use crate::error::StoreError;

const ANNOTATION_COLUMNS: &str = "a.owner_id, a.library_id, a.item_key, a.annotation_key, \
    a.attachment_key, a.annotation_type, a.text, a.comment, a.color, a.page_label, \
    a.sort_index, a.position, a.item_version, a.created_at, a.updated_at";

/// Annotations inserted per multi-row `INSERT` statement (15 params * 50 = 750 params).
const ANNOTATION_UPSERT_CHUNK: usize = 50;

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
            |e: fvoci_model::dav::library_sync::ParseAnnotationTypeError| {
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

/// Batch-upserts deduplicated, `annotation_key`-sorted annotations inside an active transaction.
pub(super) async fn upsert_sorted_annotations_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    lib_str: &str,
    annotations: &[&SyncAnnotationInput],
    now: i64,
) -> Result<usize, StoreError> {
    let mut written = 0_usize;
    for chunk in annotations.chunks(ANNOTATION_UPSERT_CHUNK) {
        let mut sql = scope.sql(
            "INSERT INTO library_annotations \
             (owner_id, library_id, item_key, annotation_key, attachment_key, \
              annotation_type, text, comment, color, page_label, sort_index, position, \
              item_version, created_at, updated_at) VALUES ",
        );
        for (idx, ann) in chunk.iter().enumerate() {
            if idx > 0 {
                sql.push(", ");
            }
            let pos_param = Param::jsonb(&ann.position)?;
            sql.push("(")
                .bind(Id(owner_id))
                .push_bind(", ", lib_str)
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
                .push(")");
        }
        sql.push(
            " ON CONFLICT (org_id, owner_id, library_id, annotation_key) DO UPDATE SET \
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
}

fn push_owner_cursor_clause(sql: &mut Sql, cur: &OwnerAnnotationCursor) {
    match cur.sort_index.as_deref() {
        Some(sort_idx) => {
            sql.push_bind(" AND (a.item_key > ", cur.item_key.as_str())
                .push_bind(" OR (a.item_key = ", cur.item_key.as_str())
                .push_bind(" AND (a.sort_index IS NULL OR a.sort_index > ", sort_idx)
                .push_bind(" OR (a.sort_index = ", sort_idx)
                .push_bind(" AND a.annotation_key > ", cur.annotation_key.as_str())
                .push("))))");
        }
        None => {
            sql.push_bind(" AND (a.item_key > ", cur.item_key.as_str())
                .push_bind(" OR (a.item_key = ", cur.item_key.as_str())
                .push_bind(
                    " AND a.sort_index IS NULL AND a.annotation_key > ",
                    cur.annotation_key.as_str(),
                )
                .push("))");
        }
    }
}

fn push_workspace_cursor_clause(sql: &mut Sql, cur: &WorkspaceAnnotationCursor) {
    let lib_str = cur.library_id.to_string();
    match cur.sort_index.as_deref() {
        Some(sort_idx) => {
            sql.push_bind(" AND (a.item_key > ", cur.item_key.as_str())
                .push_bind(" OR (a.item_key = ", cur.item_key.as_str())
                .push_bind(" AND (a.sort_index IS NULL OR a.sort_index > ", sort_idx)
                .push_bind(" OR (a.sort_index = ", sort_idx)
                .push_bind(
                    " AND (a.annotation_key, a.library_id, a.owner_id) > (",
                    cur.annotation_key.as_str(),
                )
                .push_bind(", ", lib_str)
                .push_bind(", ", Id(&cur.owner_id))
                .push(")))))");
        }
        None => {
            sql.push_bind(" AND (a.item_key > ", cur.item_key.as_str())
                .push_bind(" OR (a.item_key = ", cur.item_key.as_str())
                .push_bind(
                    " AND a.sort_index IS NULL AND (a.annotation_key, a.library_id, a.owner_id) > (",
                    cur.annotation_key.as_str(),
                )
                .push_bind(", ", lib_str)
                .push_bind(", ", Id(&cur.owner_id))
                .push(")))");
        }
    }
}

impl Store {
    /// Atomically upserts PDF annotations into `library_annotations` for `(owner_id,
    /// library_id)` in deterministic `annotation_key` order. Stale versions never overwrite
    /// newer state.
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
        let mut deduped: BTreeMap<&ZoteroItemKey, &SyncAnnotationInput> = BTreeMap::new();
        for ann in annotations {
            match deduped.get(&ann.annotation_key) {
                Some(prev) if ann.item_version < prev.item_version => {}
                _ => {
                    deduped.insert(&ann.annotation_key, ann);
                }
            }
        }
        let sorted: Vec<&SyncAnnotationInput> = deduped.into_values().collect();
        let lib_str = library_id.to_string();
        self.transaction(async |scope| {
            let now = scope.now_millis();
            let keys: Vec<&str> = sorted.iter().map(|a| a.annotation_key.as_str()).collect();
            let mut lock_sql =
                scope.sql("SELECT annotation_key FROM library_annotations WHERE owner_id = ");
            lock_sql
                .bind(Id(owner_id))
                .push_bind(" AND library_id = ", lib_str.as_str())
                .push(" AND annotation_key IN (");
            for (idx, key) in keys.iter().enumerate() {
                if idx > 0 {
                    lock_sql.push(", ");
                }
                lock_sql.bind(*key);
            }
            lock_sql
                .push(") ORDER BY annotation_key")
                .push_lock(scope.rows_lock(
                    LockRank::LibraryAnnotation,
                    keys.iter().copied(),
                    RowLock::Update,
                ));
            let _ = scope.fetch_all(lock_sql).await?;
            upsert_sorted_annotations_in_tx(scope, owner_id, &lib_str, &sorted, now).await
        })
        .await
    }

    /// Deletes annotations owned by `owner_id` in `library_id` by their Zotero keys in
    /// deterministic sorted order.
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
        let sorted: Vec<&str> = keys
            .iter()
            .map(ZoteroItemKey::as_str)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let lib_str = library_id.to_string();
        self.transaction(async |scope| {
            let mut lock_sql =
                scope.sql("SELECT annotation_key FROM library_annotations WHERE owner_id = ");
            lock_sql
                .bind(Id(owner_id))
                .push_bind(" AND library_id = ", lib_str.as_str())
                .push(" AND annotation_key IN (");
            for (idx, key) in sorted.iter().enumerate() {
                if idx > 0 {
                    lock_sql.push(", ");
                }
                lock_sql.bind(*key);
            }
            lock_sql
                .push(") ORDER BY annotation_key")
                .push_lock(scope.rows_lock(
                    LockRank::LibraryAnnotation,
                    sorted.iter().copied(),
                    RowLock::Update,
                ));
            let _ = scope.fetch_all(lock_sql).await?;

            let mut del_sql = scope.sql("DELETE FROM library_annotations WHERE owner_id = ");
            del_sql
                .bind(Id(owner_id))
                .push_bind(" AND library_id = ", lib_str.as_str())
                .push(" AND annotation_key IN (");
            for (idx, key) in sorted.iter().enumerate() {
                if idx > 0 {
                    del_sql.push(", ");
                }
                del_sql.bind(*key);
            }
            del_sql.push(")");
            Ok(usize::try_from(scope.execute(del_sql).await?).unwrap_or(0))
        })
        .await
    }

    /// Lists a bounded page of annotations owned by `owner_id` in `library_id`, optionally
    /// filtered to one parent `item_key`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_owner_library_annotations(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
        item_key: Option<&ZoteroItemKey>,
        limit: u32,
        after: Option<&OwnerAnnotationCursor>,
    ) -> Result<LibraryAnnotationsPage, StoreError> {
        let cap = limit.max(1);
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
            if let Some(cur) = after {
                push_owner_cursor_clause(&mut sql, cur);
            }
            sql.push_bind(
                " ORDER BY a.item_key ASC, a.sort_index ASC NULLS LAST, a.annotation_key ASC LIMIT ",
                i64::from(cap) + 1,
            );
            let mut annotations: Vec<LibraryAnnotation> = scope.all(sql).await?;
            let max_len = usize::try_from(cap).unwrap_or(usize::MAX);
            let more = annotations.len() > max_len;
            annotations.truncate(max_len);
            let next_cursor = more.then(|| annotations.last()).flatten().map(|last| {
                OwnerAnnotationCursor {
                    item_key: last.item_key.clone(),
                    sort_index: last.sort_index.clone(),
                    annotation_key: last.annotation_key.clone(),
                }
                .to_text()
            });
            Ok(LibraryAnnotationsPage {
                annotations,
                next_cursor,
            })
        })
        .await
    }

    /// Lists a bounded page of annotations visible to `viewer_id` inside `workspace_id`.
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
        limit: u32,
        after: Option<&WorkspaceAnnotationCursor>,
    ) -> Result<LibraryAnnotationsPage, StoreError> {
        let cap = limit.max(1);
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
            if let Some(cur) = after {
                push_workspace_cursor_clause(&mut sql, cur);
            }
            sql.push_bind(
                " ORDER BY a.item_key ASC, a.sort_index ASC NULLS LAST, a.annotation_key ASC, \
                 a.library_id ASC, a.owner_id ASC LIMIT ",
                i64::from(cap) + 1,
            );
            let mut annotations: Vec<LibraryAnnotation> = scope.all(sql).await?;
            let max_len = usize::try_from(cap).unwrap_or(usize::MAX);
            let more = annotations.len() > max_len;
            annotations.truncate(max_len);
            let next_cursor = more.then(|| annotations.last()).flatten().map(|last| {
                WorkspaceAnnotationCursor {
                    item_key: last.item_key.clone(),
                    sort_index: last.sort_index.clone(),
                    annotation_key: last.annotation_key.clone(),
                    library_id: last.library_id,
                    owner_id: last.owner_id.clone(),
                }
                .to_text()
            });
            Ok(LibraryAnnotationsPage {
                annotations,
                next_cursor,
            })
        })
        .await
    }
}
