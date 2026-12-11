//! In-transaction item delete and version-guarded upsert helpers for atomic library sync.

use fvoci_model::dav::library_item::{
    LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::dav::library_sync::{SyncLibraryItemInput, ZoteroVersion};
use fvoci_model::paper::{RekeyedItem, UnsettledItem};

use super::{DavAttachmentMap, PlannedItem, SortedBatch};
use crate::db::{Id, LockRank, OptId, Param, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::library_items::item_lock_key;
use crate::paper::citekeys::{self, Settled};
use crate::paper::upsert_item_search_in_tx;

/// What an update of an item does with its link to its WebDAV file.
enum FileLink<'a> {
    /// Leaves the link as it is: the same attachment, with no live file found for it now.
    /// A file in the Trash stays linked for its restore (reads show it as none), and the
    /// column is not written, as `library_items_check_dav_node` refuses a trashed node.
    Keep,
    /// Links this live file, or none.
    Set(Option<&'a str>),
}

/// Existing sync version and attachment key from `library_item_sync`.
struct StoredSyncRow {
    item_version: ZoteroVersion,
    attachment_key: Option<ZoteroItemKey>,
}

/// Applies item deletes and version-guarded item upserts in strictly ascending `item_key`
/// order under [`LockRank::LibraryItem`] (held as [`item_lock_key`] names them, as every
/// write of items does), each item written with its row of the library's search, then
/// settles the keys of the items written ([`settle_keys_in_tx`]); gives back the counts
/// and what came of the keys.
pub(super) async fn apply_items_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    library_id: ZoteroLibraryId,
    plan: &SortedBatch<'_>,
    dav_map: &DavAttachmentMap,
    now: i64,
) -> Result<(usize, usize, usize, SettledKeys), StoreError> {
    let mut deleted_items = 0_usize;
    let mut upserted_items = 0_usize;
    let mut linked_dav_nodes = 0_usize;
    let mut written = Vec::new();
    let lib_str = library_id.to_string();

    for key in &plan.all_item_keys {
        if plan.del_items.contains(key) {
            let lock_key = item_lock_key(owner_id, library_id, key.as_str());
            let mut lock_sql = scope.sql("SELECT 1 FROM library_items WHERE owner_id = ");
            lock_sql
                .bind(Id(owner_id))
                .push_bind(" AND library_id = ", lib_str.as_str())
                .push_bind(" AND item_key = ", key.as_str())
                .push_lock(scope.row_lock(LockRank::LibraryItem, &lock_key, RowLock::Update));
            let _ = scope.fetch_optional(lock_sql).await?;

            let mut del_sql = scope.sql("DELETE FROM library_items WHERE owner_id = ");
            del_sql
                .bind(Id(owner_id))
                .push_bind(" AND library_id = ", lib_str.as_str())
                .push_bind(" AND item_key = ", key.as_str());
            let count = scope.execute(del_sql).await?;
            deleted_items = deleted_items.saturating_add(usize::try_from(count).unwrap_or(0));
        }

        if let Some(planned) = plan.items.get(key) {
            let item = planned.input;
            let (visibility, linked) =
                upsert_one_item_in_tx(scope, owner_id, library_id, item, dav_map, now).await?;
            if let Some(visibility) = visibility {
                upserted_items += 1;
                written.push((planned, visibility));
            }
            if linked {
                linked_dav_nodes += 1;
            }
        }
    }
    let keys = settle_keys_in_tx(scope, owner_id, library_id, &written).await?;
    Ok((deleted_items, upserted_items, linked_dav_nodes, keys))
}

/// The keys of the items a batch wrote, as its answer tells them: those given another key
/// than they brought, and those given none they wanted.
#[derive(Default)]
pub(super) struct SettledKeys {
    pub(super) rekeyed: Vec<RekeyedItem>,
    pub(super) unsettled: Vec<UnsettledItem>,
}

/// Settles the keys of the items the batch wrote ([`citekeys::settle_or_keep_in_tx`]),
/// which put down no key, and writes each one's row of the search with the key it has
/// then: once every row of the batch is held, under the turns of keys, as sharing and
/// the `.bib` import take them after their rows. A key the plugin brought
/// that another item has, or that is no key, gives the item the next free one, and the
/// answer says so; an item that brings none keeps the one it has, or is given one of its
/// metadata. No key fails the batch: an item every candidate of whose key is taken keeps
/// what it had, and the answer names it (`unsettled`).
async fn settle_keys_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    library_id: ZoteroLibraryId,
    written: &[(&PlannedItem<'_>, LibraryVisibility)],
) -> Result<SettledKeys, StoreError> {
    let mut keys = SettledKeys::default();
    if written.is_empty() {
        return Ok(keys);
    }
    let shared = written
        .iter()
        .filter_map(|(_, seen)| citekeys::shared_in(seen));
    citekeys::take_turns(scope, owner_id, shared).await?;
    for (planned, visibility) in written {
        let item = planned.input;
        let upsert = UpsertLibraryItem {
            owner_id: owner_id.to_owned(),
            library_id,
            item_key: item.item_key.clone(),
            visibility: visibility.clone(),
            title: item.title.clone(),
            authors: item.authors.clone(),
            year: item.year,
            doi: item.doi.clone(),
            venue: item.venue.clone(),
            citekey: item.citekey.clone(),
            dav_node_id: None,
        };
        let settled = citekeys::settle_or_keep_in_tx(scope, &upsert).await?;
        let has = match &settled {
            Settled::Key(key) => Some(key.as_str()),
            Settled::Taken { kept, .. } => kept.as_deref(),
        };
        let again = crate::paper::analyzed_again(&upsert, has);
        upsert_item_search_in_tx(
            scope,
            owner_id,
            (library_id, &item.item_key),
            again.as_ref().unwrap_or(&planned.analyzed),
        )
        .await?;
        let key = match settled {
            Settled::Key(key) => key,
            Settled::Taken { wanted, kept } => {
                keys.unsettled.push(UnsettledItem {
                    library_id: library_id.to_string(),
                    item_key: item.item_key.as_str().to_owned(),
                    wanted,
                    kept,
                });
                continue;
            }
        };
        // A key the batch changes is one no bibliography's source gave.
        let mut sql =
            scope.sql("UPDATE library_items SET citekey_origin = 'generated', citekey = ");
        sql.bind(key.as_str())
            .push_bind(" WHERE owner_id = ", Id(owner_id))
            .push_bind(" AND library_id = ", library_id.to_string())
            .push_bind(" AND item_key = ", item.item_key.as_str())
            .push_bind(" AND citekey IS DISTINCT FROM ", key.as_str());
        scope.execute(sql).await?;
        let brought = item.citekey.as_deref().map(str::trim);
        if let Some(brought) = brought.filter(|brought| !brought.is_empty() && *brought != key) {
            keys.rekeyed.push(RekeyedItem {
                library_id: library_id.to_string(),
                item_key: item.item_key.as_str().to_owned(),
                from: brought.to_owned(),
                to: key,
            });
        }
    }
    Ok(keys)
}

/// Writes one item of the batch, its key left to [`settle_keys_in_tx`]: `None` for an
/// item older than the version stored, else who sees it; and whether it was linked to a
/// file.
async fn upsert_one_item_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    library_id: ZoteroLibraryId,
    item: &SyncLibraryItemInput,
    dav_map: &DavAttachmentMap,
    now: i64,
) -> Result<(Option<LibraryVisibility>, bool), StoreError> {
    let lib_str = &library_id.to_string();
    for _ in 0..3 {
        let personal_node = item
            .attachment_key
            .as_ref()
            .and_then(|att| dav_map.get(&(LibraryVisibility::Owner, att.as_str().to_owned())))
            .map(String::as_str);
        if try_insert_new_item_in_tx(scope, owner_id, lib_str, item, personal_node, now).await? {
            upsert_item_sync_row_in_tx(scope, owner_id, lib_str, item, now).await?;
            return Ok((Some(LibraryVisibility::Owner), personal_node.is_some()));
        }
        let Some(visibility) =
            lock_item_row_in_tx(scope, owner_id, library_id, &item.item_key).await?
        else {
            continue;
        };
        let stored_sync =
            read_item_sync_row_in_tx(scope, owner_id, lib_str, &item.item_key).await?;
        if stored_sync
            .as_ref()
            .is_some_and(|sync| item.item_version < sync.item_version)
        {
            return Ok((None, false));
        }
        let resolved = item
            .attachment_key
            .as_ref()
            .and_then(|att| dav_map.get(&(visibility.clone(), att.as_str().to_owned())))
            .map(String::as_str);
        let existing_att = stored_sync.and_then(|sync| sync.attachment_key);
        let link = match resolved {
            Some(node) => FileLink::Set(Some(node)),
            None if item.attachment_key.is_some() && item.attachment_key == existing_att => {
                FileLink::Keep
            }
            None => FileLink::Set(None),
        };
        update_item_fields_in_tx(scope, owner_id, lib_str, item, &link, now).await?;
        upsert_item_sync_row_in_tx(scope, owner_id, lib_str, item, now).await?;
        return Ok((Some(visibility), resolved.is_some()));
    }
    Err(StoreError::NoRows)
}

/// Inserts the item as its owner's unless it is there already, with no key yet.
///
/// The batch writes `library_items` itself rather than through `Store::upsert_library_item`:
/// it holds the rows of a whole batch in one lock order, a new item has no workspace to
/// check, `LibrarySyncBatch::check_bounds` holds the lengths, and the trigger
/// `library_items_check_dav_node` holds that a linked file is a live resource of the
/// item's space.
async fn try_insert_new_item_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    lib_str: &str,
    item: &SyncLibraryItemInput,
    dav_node_id: Option<&str>,
    now: i64,
) -> Result<bool, StoreError> {
    let authors_param = Param::opt_jsonb(item.authors.as_ref())?;
    let mut sql = scope.sql(
        "INSERT INTO library_items \
         (owner_id, library_id, item_key, visibility, workspace_id, title, authors, \
          year, doi, venue, dav_node_id, created_at, updated_at) VALUES (",
    );
    sql.bind(Id(owner_id))
        .push_bind(", ", lib_str)
        .push_bind(", ", item.item_key.as_str())
        .push(", 'owner', NULL")
        .push_bind(", ", Param::OptText(item.title.clone()))
        .push_bind(", ", authors_param)
        .push_bind(", ", Param::OptInt(item.year.map(i64::from)))
        .push_bind(", ", Param::OptText(item.doi.clone()))
        .push_bind(", ", Param::OptText(item.venue.clone()))
        .push_bind(", ", OptId(dav_node_id.unwrap_or_default()))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(
            ") ON CONFLICT (org_id, owner_id, library_id, item_key) DO NOTHING RETURNING item_key",
        );
    let inserted: Option<String> = scope.first(sql).await?;
    Ok(inserted.is_some())
}

/// Locks an item's row and reads who sees it, if it is there.
async fn lock_item_row_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    library_id: ZoteroLibraryId,
    item_key: &ZoteroItemKey,
) -> Result<Option<LibraryVisibility>, StoreError> {
    let lock_key = item_lock_key(owner_id, library_id, item_key.as_str());
    let mut sql = scope.sql("SELECT visibility, workspace_id FROM library_items WHERE owner_id = ");
    sql.bind(Id(owner_id))
        .push_bind(" AND library_id = ", library_id.to_string())
        .push_bind(" AND item_key = ", item_key.as_str())
        .push_lock(scope.row_lock(LockRank::LibraryItem, &lock_key, RowLock::Update));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let vis_str = row.text(0)?;
    let visibility = match (vis_str.as_str(), row.opt_id(1)?) {
        ("owner", None) => LibraryVisibility::Owner,
        ("workspace", Some(ws)) => LibraryVisibility::Workspace(ws),
        _ => {
            return Err(StoreError::Corrupt {
                column: "visibility",
                reason: format!("invalid visibility {vis_str:?}"),
            });
        }
    };
    Ok(Some(visibility))
}

async fn read_item_sync_row_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    lib_str: &str,
    item_key: &ZoteroItemKey,
) -> Result<Option<StoredSyncRow>, StoreError> {
    let mut sql =
        scope.sql("SELECT item_version, attachment_key FROM library_item_sync WHERE owner_id = ");
    sql.bind(Id(owner_id))
        .push_bind(" AND library_id = ", lib_str)
        .push_bind(" AND item_key = ", item_key.as_str());
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let item_version = ZoteroVersion::try_from(row.int(0)?).map_err(|_| StoreError::Corrupt {
        column: "item_version",
        reason: "negative item_version".to_owned(),
    })?;
    let attachment_key = row
        .opt_text(1)?
        .map(|raw| ZoteroItemKey::parse(&raw))
        .transpose()
        .map_err(|e| StoreError::Corrupt {
            column: "attachment_key",
            reason: e.to_string(),
        })?;
    Ok(Some(StoredSyncRow {
        item_version,
        attachment_key,
    }))
}

async fn update_item_fields_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    lib_str: &str,
    item: &SyncLibraryItemInput,
    link: &FileLink<'_>,
    now: i64,
) -> Result<(), StoreError> {
    let authors_param = Param::opt_jsonb(item.authors.as_ref())?;
    let mut sql = scope.sql("UPDATE library_items SET title = ");
    sql.bind(Param::OptText(item.title.clone()))
        .push_bind(", authors = ", authors_param)
        .push_bind(", year = ", Param::OptInt(item.year.map(i64::from)))
        .push_bind(", doi = ", Param::OptText(item.doi.clone()))
        .push_bind(", venue = ", Param::OptText(item.venue.clone()));
    if let FileLink::Set(node) = link {
        sql.push_bind(", dav_node_id = ", OptId(node.unwrap_or_default()));
    }
    sql.push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE owner_id = ", Id(owner_id))
        .push_bind(" AND library_id = ", lib_str)
        .push_bind(" AND item_key = ", item.item_key.as_str());
    scope.execute(sql).await?;
    Ok(())
}

async fn upsert_item_sync_row_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    lib_str: &str,
    item: &SyncLibraryItemInput,
    now: i64,
) -> Result<(), StoreError> {
    let collections = Param::jsonb(&item.collections)?;
    let tags = Param::jsonb(&item.tags)?;
    let mut sql = scope.sql(
        "INSERT INTO library_item_sync \
         (owner_id, library_id, item_key, item_version, attachment_key, collections, tags, \
          updated_at) VALUES (",
    );
    sql.bind(Id(owner_id))
        .push_bind(", ", lib_str)
        .push_bind(", ", item.item_key.as_str())
        .push_bind(", ", item.item_version.as_i64())
        .push_bind(
            ", ",
            Param::OptText(item.attachment_key.as_ref().map(|k| k.as_str().to_owned())),
        )
        .push_bind(", ", collections)
        .push_bind(", ", tags)
        .push_bind(", ", Time(now))
        .push(
            ") ON CONFLICT (org_id, owner_id, library_id, item_key) DO UPDATE SET \
             item_version = EXCLUDED.item_version, \
             attachment_key = EXCLUDED.attachment_key, \
             collections = EXCLUDED.collections, \
             tags = EXCLUDED.tags, \
             updated_at = EXCLUDED.updated_at \
             WHERE library_item_sync.item_version <= EXCLUDED.item_version",
        );
    scope.execute(sql).await?;
    Ok(())
}
