//! Incremental Zotero sync storage: cursors (`library_sync_cursors`), companion item sync
//! metadata (`library_item_sync`), and PDF annotations (`library_annotations`).
//!
//! Bibliographic columns of `library_items` are owned by 25A and written solely through
//! [`Store::upsert_library_item`].

mod annotations;

use fvoci_model::WorkspaceRole;
use fvoci_model::dav::library_item::{
    LibraryAuthor, LibraryVisibility, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::library_sync::{
    LibraryCollection, LibrarySyncWorkspace, LibraryTag, SyncedLibraryItem, ZoteroVersion,
};

use crate::Store;
use crate::db::{FromRow, Id, Param, Row, Time};
use crate::error::StoreError;

/// Inputs to upsert companion Zotero sync state in `library_item_sync`.
#[derive(Debug, Clone)]
pub struct UpsertLibraryItemSync<'a> {
    /// Owning user UUID.
    pub owner_id: &'a str,
    /// Zotero library identifier.
    pub library_id: ZoteroLibraryId,
    /// Parent Zotero item key.
    pub item_key: &'a ZoteroItemKey,
    /// Monotonic Zotero item version.
    pub item_version: ZoteroVersion,
    /// Optional primary PDF attachment Zotero key (`<KEY>.zip`).
    pub attachment_key: Option<&'a ZoteroItemKey>,
    /// Collections containing this item.
    pub collections: &'a [LibraryCollection],
    /// Tags on this item.
    pub tags: &'a [LibraryTag],
}

/// Stored cursor record from `library_sync_cursors`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredLibraryCursor {
    /// Highest synced Zotero version.
    pub cursor_version: ZoteroVersion,
    /// Last update timestamp (ms since Unix epoch).
    pub updated_at: i64,
}

impl FromRow for StoredLibraryCursor {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let version = ZoteroVersion::try_from(row.int(0)?).map_err(|_| StoreError::Corrupt {
            column: "cursor_version",
            reason: "negative cursor_version".to_owned(),
        })?;
        Ok(Self {
            cursor_version: version,
            updated_at: row.time(1)?,
        })
    }
}

impl FromRow for LibrarySyncWorkspace {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            id: row.id(0)?,
            title: row.text(1)?,
        })
    }
}

impl FromRow for SyncedLibraryItem {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let corrupt = |column: &'static str, reason: String| StoreError::Corrupt { column, reason };
        let library_id: ZoteroLibraryId = row.text(0)?.parse().map_err(
            |e: fvoci_model::dav::library_item::ParseZoteroLibraryIdError| {
                corrupt("library_id", e.to_string())
            },
        )?;
        let item_key =
            ZoteroItemKey::parse(&row.text(1)?).map_err(|e| corrupt("item_key", e.to_string()))?;
        let item_version = ZoteroVersion::try_from(row.int(2)?)
            .map_err(|e| corrupt("item_version", e.to_string()))?;
        let attachment_key = row
            .opt_text(3)?
            .map(|raw| ZoteroItemKey::parse(&raw))
            .transpose()
            .map_err(|e| corrupt("attachment_key", e.to_string()))?;
        let authors_json = row.json(8, "authors")?;
        let authors: Option<Vec<LibraryAuthor>> = if authors_json.is_null() {
            None
        } else {
            Some(
                serde_json::from_value(authors_json)
                    .map_err(|e| corrupt("authors", e.to_string()))?,
            )
        };
        let year = row
            .opt_int(9)?
            .map(|y| i32::try_from(y).map_err(|_| corrupt("year", format!("out of range: {y}"))))
            .transpose()?;
        let collections: Vec<LibraryCollection> =
            serde_json::from_value(row.json(13, "collections")?)
                .map_err(|e| corrupt("collections", e.to_string()))?;
        let tags: Vec<LibraryTag> = serde_json::from_value(row.json(14, "tags")?)
            .map_err(|e| corrupt("tags", e.to_string()))?;
        Ok(Self {
            library_id,
            item_key,
            item_version,
            attachment_key,
            dav_node_id: row.opt_id(4)?,
            visibility: row.text(5)?,
            workspace_id: row.opt_id(6)?,
            title: row.opt_text(7)?,
            authors,
            year,
            doi: row.opt_text(10)?,
            venue: row.opt_text(11)?,
            citekey: row.opt_text(12)?,
            collections,
            tags,
            updated_at: row.time(15)?,
        })
    }
}

impl Store {
    /// Reads the stored incremental sync cursor for `(owner_id, library_id)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn get_library_sync_cursor(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
    ) -> Result<Option<StoredLibraryCursor>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT cursor_version, updated_at FROM library_sync_cursors WHERE owner_id = ",
            );
            sql.bind(Id(owner_id))
                .push_bind(" AND library_id = ", library_id.to_string());
            scope.first(sql).await
        })
        .await
    }

    /// Monotonically advances the sync cursor for `(owner_id, library_id)` and returns the
    /// resulting cursor version.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn advance_library_sync_cursor(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
        cursor: ZoteroVersion,
    ) -> Result<ZoteroVersion, StoreError> {
        self.with_write_conn(async |scope| {
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO library_sync_cursors \
                 (owner_id, library_id, cursor_version, updated_at) VALUES (",
            );
            sql.bind(Id(owner_id))
                .push_bind(", ", library_id.to_string())
                .push_bind(", ", cursor.as_i64())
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
        })
        .await
    }

    /// Reads the recorded Zotero `item_version` of one item in `library_item_sync`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn get_library_item_sync_version(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
        item_key: &ZoteroItemKey,
    ) -> Result<Option<ZoteroVersion>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT item_version FROM library_item_sync WHERE owner_id = ");
            sql.bind(Id(owner_id))
                .push_bind(" AND library_id = ", library_id.to_string())
                .push_bind(" AND item_key = ", item_key.as_str());
            let raw: Option<i64> = scope.first(sql).await?;
            raw.map(|v| {
                ZoteroVersion::try_from(v).map_err(|_| StoreError::Corrupt {
                    column: "item_version",
                    reason: "negative item_version".to_owned(),
                })
            })
            .transpose()
        })
        .await
    }

    /// Upserts companion Zotero sync metadata (`library_item_sync`) for an item already
    /// written to `library_items`. Stale versions (`incoming < stored`) are ignored so
    /// out-of-order retries never regress newer metadata.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::NotFound`] if the parent item row
    /// does not exist.
    pub async fn upsert_library_item_sync(
        &self,
        input: &UpsertLibraryItemSync<'_>,
    ) -> Result<(), StoreError> {
        self.with_write_conn(async |scope| {
            let now = scope.now_millis();
            let collections = Param::jsonb(&input.collections)?;
            let tags = Param::jsonb(&input.tags)?;
            let mut sql = scope.sql(
                "INSERT INTO library_item_sync \
                 (owner_id, library_id, item_key, item_version, attachment_key, collections, \
                  tags, updated_at) VALUES (",
            );
            sql.bind(Id(input.owner_id))
                .push_bind(", ", input.library_id.to_string())
                .push_bind(", ", input.item_key.as_str())
                .push_bind(", ", input.item_version.as_i64())
                .push_bind(
                    ", ",
                    Param::OptText(input.attachment_key.map(|k| k.as_str().to_owned())),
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
            scope
                .execute(sql)
                .await
                .map_err(|e| e.missing_reference("library_item"))?;
            Ok(())
        })
        .await
    }

    /// Deletes trashed Zotero items owned by `owner_id` in `library_id` (cascading to
    /// `library_item_sync` and `library_annotations`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn delete_library_items(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
        item_keys: &[ZoteroItemKey],
    ) -> Result<usize, StoreError> {
        if item_keys.is_empty() {
            return Ok(0);
        }
        self.transaction(async |scope| {
            let mut deleted = 0_usize;
            for key in item_keys {
                let mut sql = scope.sql("DELETE FROM library_items WHERE owner_id = ");
                sql.bind(Id(owner_id))
                    .push_bind(" AND library_id = ", library_id.to_string())
                    .push_bind(" AND item_key = ", key.as_str());
                let count = scope.execute(sql).await?;
                deleted = deleted.saturating_add(usize::try_from(count).unwrap_or(0));
            }
            Ok(deleted)
        })
        .await
    }

    /// Resolves an existing visible WebDAV resource `<attachment_key>.zip` inside `zotero/`
    /// of the item's visibility space (`personal` for `Owner`, `workspace` for `Workspace`).
    /// Never creates a DAV root or returns Finder metadata nodes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn resolve_zotero_attachment_dav_node(
        &self,
        owner_id: &str,
        visibility: &LibraryVisibility,
        attachment_key: &ZoteroItemKey,
    ) -> Result<Option<String>, StoreError> {
        let filename = format!("{}.zip", attachment_key.as_str());
        self.with_conn(async |scope| {
            let mut root_sql = scope
                .sql("SELECT id FROM dav_nodes WHERE parent_id IS NULL AND kind = 'collection'");
            match visibility {
                LibraryVisibility::Owner => {
                    root_sql.push_bind(" AND root_kind = 'personal' AND owner_id = ", Id(owner_id));
                }
                LibraryVisibility::Workspace(ws) => {
                    root_sql.push_bind(" AND root_kind = 'workspace' AND workspace_id = ", Id(ws));
                }
            }
            let Some(root_id): Option<String> = scope.first(root_sql).await? else {
                return Ok(None);
            };
            let mut dir_sql = scope.sql("SELECT id FROM dav_nodes WHERE parent_id = ");
            dir_sql
                .bind(Id(&root_id))
                .push(" AND kind = 'collection' AND name = 'zotero'");
            let Some(zotero_dir_id): Option<String> = scope.first(dir_sql).await? else {
                return Ok(None);
            };
            let mut file_sql = scope.sql("SELECT id FROM dav_nodes WHERE parent_id = ");
            file_sql
                .bind(Id(&zotero_dir_id))
                .push(" AND kind = 'resource' AND NOT is_metadata_hidden")
                .push_bind(" AND name = ", filename);
            scope.first(file_sql).await
        })
        .await
    }

    /// Lists synced bibliographic items owned by `owner_id` in `library_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_synced_library_items(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
    ) -> Result<Vec<SyncedLibraryItem>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT li.library_id, li.item_key, COALESCE(ls.item_version, 0), \
                 ls.attachment_key, li.dav_node_id, li.visibility, li.workspace_id, li.title, \
                 li.authors, li.year::bigint, li.doi, li.venue, li.citekey, \
                 COALESCE(ls.collections, '[]'::jsonb), COALESCE(ls.tags, '[]'::jsonb), \
                 li.updated_at \
                 FROM library_items AS li \
                 LEFT JOIN library_item_sync AS ls \
                   ON ls.org_id = li.org_id AND ls.owner_id = li.owner_id \
                  AND ls.library_id = li.library_id AND ls.item_key = li.item_key \
                 WHERE li.owner_id = ",
            );
            sql.bind(Id(owner_id))
                .push_bind(" AND li.library_id = ", library_id.to_string())
                .push(" ORDER BY li.updated_at DESC, li.item_key");
            scope.all(sql).await
        })
        .await
    }

    /// Lists non-guest, non-deleted workspaces of `user_id` inside the scoped organization,
    /// restricted to `pinned_workspace_id` when the device token is workspace-pinned.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_library_sync_workspaces(
        &self,
        user_id: &str,
        pinned_workspace_id: Option<&str>,
    ) -> Result<Vec<LibrarySyncWorkspace>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT w.id, w.name \
                 FROM workspaces AS w \
                 JOIN organizations AS o ON o.id = w.org_id \
                 JOIN workspace_members AS wm \
                   ON wm.org_id = w.org_id AND wm.workspace_id = w.id \
                 WHERE w.deleted_at IS NULL AND o.deleted_at IS NULL AND wm.user_id = ",
            );
            sql.bind(Id(user_id))
                .push_bind(" AND wm.role <> ", WorkspaceRole::Guest.as_str());
            if let Some(ws_id) = pinned_workspace_id {
                sql.push_bind(" AND w.id = ", Id(ws_id));
            }
            sql.push(" ORDER BY w.created_at, w.id");
            scope.all(sql).await
        })
        .await
    }
}
