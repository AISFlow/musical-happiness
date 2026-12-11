//! Single-transaction incremental Zotero sync batch execution: deterministic sorted-key
//! locking (`DavTree` -> `LibraryItem` -> `LibraryAnnotation`), atomic version-guarded item
//! and annotation upserts, in-transaction parent validation, and explicit-only cursor updates.

mod items;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use fvoci_model::dav::library_item::{LibraryVisibility, ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::dav::library_sync::{
    LibrarySyncBatch, LibrarySyncResult, SyncAnnotationInput, SyncLibraryItemInput, ZoteroVersion,
};
use fvoci_model::{RefusalReason, Refusals, WorkspaceRole};

use self::items::apply_items_in_tx;
use super::annotations::upsert_sorted_annotations_in_tx;
use crate::Store;
use crate::dav::tree;
use crate::db::{Id, Ids, LockRank, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::paper::{AnalyzedMetadata, analyze_metadata_fields};

/// Resolved `<KEY>.zip` WebDAV node map keyed by `(item visibility, attachment key)`.
pub(super) type DavAttachmentMap = HashMap<(LibraryVisibility, String), String>;

/// An item of the batch to write, and its metadata analyzed for the library's search
/// before the transaction, as the single upsert analyzes it.
pub(super) struct PlannedItem<'a> {
    pub(super) input: &'a SyncLibraryItemInput,
    pub(super) analyzed: AnalyzedMetadata,
}

/// Deduped, sorted batch plan ready for deadlock-free execution.
pub(super) struct SortedBatch<'a> {
    pub(super) del_items: BTreeSet<&'a ZoteroItemKey>,
    pub(super) del_anns: Vec<&'a ZoteroItemKey>,
    pub(super) items: BTreeMap<&'a ZoteroItemKey, PlannedItem<'a>>,
    pub(super) anns: Vec<&'a SyncAnnotationInput>,
    pub(super) all_item_keys: Vec<&'a ZoteroItemKey>,
}

impl<'a> SortedBatch<'a> {
    fn from_batch(batch: &'a LibrarySyncBatch) -> Self {
        let del_items: BTreeSet<&'a ZoteroItemKey> = batch.deleted_item_keys.iter().collect();
        let del_anns: Vec<&'a ZoteroItemKey> = batch
            .deleted_annotation_keys
            .iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut items: BTreeMap<&'a ZoteroItemKey, &'a SyncLibraryItemInput> = BTreeMap::new();
        for item in &batch.items {
            match items.get(&item.item_key) {
                Some(prev) if item.item_version < prev.item_version => {}
                _ => {
                    items.insert(&item.item_key, item);
                }
            }
        }
        let mut ann_map: BTreeMap<&'a ZoteroItemKey, &'a SyncAnnotationInput> = BTreeMap::new();
        for ann in &batch.annotations {
            match ann_map.get(&ann.annotation_key) {
                Some(prev) if ann.item_version < prev.item_version => {}
                _ => {
                    ann_map.insert(&ann.annotation_key, ann);
                }
            }
        }
        let items: BTreeMap<&'a ZoteroItemKey, PlannedItem<'a>> = items
            .into_iter()
            .map(|(key, input)| {
                let analyzed = analyze_metadata_fields(
                    input.title.as_deref(),
                    input.authors.as_deref(),
                    input.venue.as_deref(),
                    input.doi.as_deref(),
                    input.citekey.as_deref(),
                    input.year,
                );
                (key, PlannedItem { input, analyzed })
            })
            .collect();
        let anns: Vec<&'a SyncAnnotationInput> = ann_map.into_values().collect();
        let all_item_keys: Vec<&'a ZoteroItemKey> = del_items
            .iter()
            .copied()
            .chain(items.keys().copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        Self {
            del_items,
            del_anns,
            items,
            anns,
            all_item_keys,
        }
    }
}

impl Store {
    /// Atomically applies one bounded incremental Zotero sync batch inside a single
    /// transaction behind `org_wall`. Each item written has its row of the library's
    /// search written with it, its metadata analyzed before the transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Refused`] if any annotation references an unknown or deleted
    /// parent item, or [`StoreError::Database`] / [`StoreError::Corrupt`] on store failure.
    pub async fn apply_library_sync_batch(
        &self,
        owner_id: &str,
        batch: &LibrarySyncBatch,
    ) -> Result<LibrarySyncResult, StoreError> {
        let plan = SortedBatch::from_batch(batch);
        self.transaction(async |scope| {
            let now = scope.now_millis();
            let dav_map = lock_and_resolve_dav_attachments_in_tx(scope, owner_id, &plan).await?;
            let (deleted_items, upserted_items, linked_dav_nodes, keys) =
                apply_items_in_tx(scope, owner_id, batch.library_id, &plan, &dav_map, now).await?;
            let (deleted_annotations, upserted_annotations) = apply_annotations_in_tx(
                scope,
                owner_id,
                batch.library_id,
                &batch.annotations,
                &plan,
                now,
            )
            .await?;
            let cursor_version =
                apply_cursor_in_tx(scope, owner_id, batch.library_id, batch.cursor_version, now)
                    .await?;
            Ok(LibrarySyncResult {
                library_id: batch.library_id,
                cursor_version,
                upserted_items,
                upserted_annotations,
                deleted_items,
                deleted_annotations,
                linked_dav_nodes,
                rekeyed: keys.rekeyed,
                unsettled: keys.unsettled,
            })
        })
        .await
    }
}

/// Locks every existing live DAV root accessible to `owner_id` in this org under
/// [`LockRank::DavTree`] and bulk-resolves `<attachment_key>.zip` files in `zotero/`.
///
/// Only live nodes count: a WebDAV `DELETE` leaves its file in the Trash, where a copy
/// Zotero uploaded again may sit beside it under the same name, and an item linked to the
/// trashed copy would read no file while the live one is there.
async fn lock_and_resolve_dav_attachments_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    plan: &SortedBatch<'_>,
) -> Result<DavAttachmentMap, StoreError> {
    let filenames: Vec<String> = plan
        .items
        .values()
        .filter_map(|item| item.input.attachment_key.as_ref())
        .map(|k| format!("{}.zip", k.as_str()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if filenames.is_empty() {
        return Ok(DavAttachmentMap::new());
    }
    let mut root_sql = scope.sql(
        "SELECT r.id FROM dav_nodes AS r \
         WHERE r.parent_id IS NULL AND r.kind = 'collection' AND ( \
           (r.root_kind = 'personal' AND r.owner_id = ",
    );
    root_sql
        .bind(Id(owner_id))
        .push(
            ") OR (r.root_kind = 'workspace' AND EXISTS ( \
               SELECT 1 FROM workspace_members AS wm \
               JOIN workspaces AS w ON w.id = wm.workspace_id \
               WHERE w.deleted_at IS NULL AND wm.workspace_id = r.workspace_id \
                 AND wm.user_id = ",
        )
        .bind(Id(owner_id))
        .push_bind(" AND wm.role <> ", WorkspaceRole::Guest.as_str())
        .push("))) ORDER BY r.id");
    let root_ids: Vec<String> = scope.all(root_sql).await?;
    if root_ids.is_empty() {
        return Ok(DavAttachmentMap::new());
    }
    let root_refs: Vec<&str> = root_ids.iter().map(String::as_str).collect();
    tree::lock_trees_in_tx(scope, &root_refs).await?;

    let mut sql = scope.sql(
        "SELECT r.root_kind, r.workspace_id, f.name, f.id \
         FROM dav_nodes AS r \
         JOIN dav_nodes AS z ON z.parent_id = r.id AND z.deleted_at IS NULL \
           AND z.kind = 'collection' AND z.name = 'zotero' \
         JOIN dav_nodes AS f ON f.parent_id = z.id AND f.deleted_at IS NULL \
           AND f.kind = 'resource' AND NOT f.is_metadata_hidden \
         WHERE r.id = ANY(",
    );
    sql.bind(Ids(&root_ids)).push(") AND f.name IN (");
    for (idx, name) in filenames.iter().enumerate() {
        if idx > 0 {
            sql.push(", ");
        }
        sql.bind(name.as_str());
    }
    sql.push(")");

    let mut map = DavAttachmentMap::new();
    for row in scope.fetch_all(sql).await? {
        let vis = match (row.text(0)?.as_str(), row.opt_id(1)?) {
            ("personal", None) => LibraryVisibility::Owner,
            ("workspace", Some(ws)) => LibraryVisibility::Workspace(ws),
            _ => continue,
        };
        let filename = row.text(2)?;
        if let Some(att_key) = filename.strip_suffix(".zip") {
            map.insert((vis, att_key.to_owned()), row.id(3)?);
        }
    }
    Ok(map)
}

async fn apply_annotations_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    library_id: ZoteroLibraryId,
    raw_anns: &[SyncAnnotationInput],
    plan: &SortedBatch<'_>,
    now: i64,
) -> Result<(usize, usize), StoreError> {
    let lib_str = library_id.to_string();
    let all_ann_keys: Vec<&str> = plan
        .del_anns
        .iter()
        .map(|k| k.as_str())
        .chain(plan.anns.iter().map(|a| a.annotation_key.as_str()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !all_ann_keys.is_empty() {
        let mut lock_sql =
            scope.sql("SELECT annotation_key FROM library_annotations WHERE owner_id = ");
        lock_sql
            .bind(Id(owner_id))
            .push_bind(" AND library_id = ", lib_str.as_str())
            .push(" AND annotation_key IN (");
        for (idx, key) in all_ann_keys.iter().enumerate() {
            if idx > 0 {
                lock_sql.push(", ");
            }
            lock_sql.bind(*key);
        }
        lock_sql
            .push(") ORDER BY annotation_key")
            .push_lock(scope.rows_lock(
                LockRank::LibraryAnnotation,
                all_ann_keys.iter().copied(),
                RowLock::Update,
            ));
        let _ = scope.fetch_all(lock_sql).await?;
    }

    let deleted_annotations = if plan.del_anns.is_empty() {
        0
    } else {
        let mut del_sql = scope.sql("DELETE FROM library_annotations WHERE owner_id = ");
        del_sql
            .bind(Id(owner_id))
            .push_bind(" AND library_id = ", lib_str.as_str())
            .push(" AND annotation_key IN (");
        for (idx, key) in plan.del_anns.iter().enumerate() {
            if idx > 0 {
                del_sql.push(", ");
            }
            del_sql.bind(key.as_str());
        }
        del_sql.push(")");
        usize::try_from(scope.execute(del_sql).await?).unwrap_or(0)
    };

    if raw_anns.is_empty() {
        return Ok((deleted_annotations, 0));
    }
    check_annotation_parents_in_tx(scope, owner_id, &lib_str, raw_anns).await?;
    let upserted_annotations =
        upsert_sorted_annotations_in_tx(scope, owner_id, &lib_str, &plan.anns, now).await?;
    Ok((deleted_annotations, upserted_annotations))
}

async fn check_annotation_parents_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    lib_str: &str,
    raw_anns: &[SyncAnnotationInput],
) -> Result<(), StoreError> {
    let needed: Vec<&str> = raw_anns
        .iter()
        .map(|a| a.item_key.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut sql = scope.sql("SELECT item_key FROM library_items WHERE owner_id = ");
    sql.bind(Id(owner_id))
        .push_bind(" AND library_id = ", lib_str)
        .push(" AND item_key IN (");
    for (idx, key) in needed.iter().enumerate() {
        if idx > 0 {
            sql.push(", ");
        }
        sql.bind(*key);
    }
    sql.push(")");
    let present: BTreeSet<String> = scope.all(sql).await?;

    let mut refusals = Refusals::new();
    for (idx, ann) in raw_anns.iter().enumerate() {
        if !present.contains(ann.item_key.as_str()) {
            refusals.refuse(
                &format!("annotations/{idx}/itemKey"),
                RefusalReason::Invalid,
                "annotation references an unknown library item",
            );
        }
    }
    if refusals.is_empty() {
        Ok(())
    } else {
        Err(StoreError::Refused(refusals))
    }
}

async fn apply_cursor_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    library_id: ZoteroLibraryId,
    explicit_cursor: Option<ZoteroVersion>,
    now: i64,
) -> Result<ZoteroVersion, StoreError> {
    let lib_str = library_id.to_string();
    let Some(target) = explicit_cursor else {
        let mut sql =
            scope.sql("SELECT cursor_version FROM library_sync_cursors WHERE owner_id = ");
        sql.bind(Id(owner_id))
            .push_bind(" AND library_id = ", lib_str.as_str());
        let raw: Option<i64> = scope.first(sql).await?;
        return match raw {
            Some(v) => ZoteroVersion::try_from(v).map_err(|_| StoreError::Corrupt {
                column: "cursor_version",
                reason: "negative cursor_version".to_owned(),
            }),
            None => Ok(ZoteroVersion::default()),
        };
    };
    let mut sql = scope.sql(
        "INSERT INTO library_sync_cursors \
         (owner_id, library_id, cursor_version, updated_at) VALUES (",
    );
    sql.bind(Id(owner_id))
        .push_bind(", ", lib_str.as_str())
        .push_bind(", ", target.as_i64())
        .push_bind(", ", Time(now))
        .push(
            ") ON CONFLICT (org_id, owner_id, library_id) DO UPDATE SET \
             cursor_version = GREATEST(library_sync_cursors.cursor_version, \
                                       EXCLUDED.cursor_version), \
             updated_at = EXCLUDED.updated_at \
             RETURNING cursor_version",
        );
    let raw: i64 = scope.first(sql).await?.ok_or(StoreError::NoRows)?;
    ZoteroVersion::try_from(raw).map_err(|_| StoreError::Corrupt {
        column: "cursor_version",
        reason: "negative cursor_version".to_owned(),
    })
}
