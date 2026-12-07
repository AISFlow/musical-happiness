//! Shared bibliographic library base store (`library_items`), owned by Wave 25A and built
//! on by Waves 25B (paper RAG) and 25C (Zotero metadata sync).

use fvoci_model::library_item::{
    LibraryAuthor, LibraryItem, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey,
};

use crate::Store;
use crate::db::{FromRow, Id, OptId, Param, Row, Time};
use crate::error::StoreError;

const LIBRARY_ITEM_COLUMNS: &str = "org_id, owner_id, item_key, visibility, workspace_id, \
    title, authors, year::bigint, doi, venue, citekey, dav_node_id, created_at, updated_at";

impl FromRow for LibraryItem {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let key_str = row.text(2)?;
        let item_key = ZoteroItemKey::parse(&key_str).map_err(|e| StoreError::Corrupt {
            column: "item_key",
            reason: e.to_string(),
        })?;
        let vis_str = row.text(3)?;
        let workspace_id = row.opt_id(4)?;
        let visibility = match (vis_str.as_str(), workspace_id) {
            ("owner", None) => LibraryVisibility::Owner,
            ("workspace", Some(ws)) => LibraryVisibility::Workspace(ws),
            _ => {
                return Err(StoreError::Corrupt {
                    column: "visibility",
                    reason: format!("invalid visibility {vis_str:?}"),
                });
            }
        };
        let authors_json = row.json(6, "authors")?;
        let authors: Option<Vec<LibraryAuthor>> = if authors_json.is_null() {
            None
        } else {
            Some(
                serde_json::from_value(authors_json).map_err(|e| StoreError::Corrupt {
                    column: "authors",
                    reason: e.to_string(),
                })?,
            )
        };
        let year = row
            .opt_int(7)?
            .map(|y| {
                i32::try_from(y).map_err(|_| StoreError::Corrupt {
                    column: "year",
                    reason: format!("year out of i32 range: {y}"),
                })
            })
            .transpose()?;
        Ok(Self {
            org_id: row.id(0)?,
            owner_id: row.id(1)?,
            item_key,
            visibility,
            title: row.opt_text(5)?,
            authors,
            year,
            doi: row.opt_text(8)?,
            venue: row.opt_text(9)?,
            citekey: row.opt_text(10)?,
            dav_node_id: row.opt_id(11)?,
            created_at: row.time(12)?,
            updated_at: row.time(13)?,
        })
    }
}

impl Store {
    /// Upserts a bibliographic [`LibraryItem`] keyed by `(org_id, owner_id, item_key)`.
    /// Refuses linking a quarantined macOS Finder metadata node (`._*` / `.DS_Store`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] if `dav_node_id` refers to quarantined Finder
    /// metadata chatter, [`StoreError::NotFound`] if a referenced workspace or node is missing,
    /// or [`StoreError::Database`].
    pub async fn upsert_library_item(
        &self,
        item: &UpsertLibraryItem,
    ) -> Result<LibraryItem, StoreError> {
        self.transaction(async |scope| {
            if let Some(ref node_id) = item.dav_node_id {
                let mut chk = scope.sql("SELECT is_metadata_hidden FROM dav_nodes WHERE id = ");
                chk.bind(Id(node_id));
                let hidden: Option<bool> = scope.first(chk).await?;
                match hidden {
                    Some(true) => {
                        return Err(StoreError::InvalidInput(
                            "quarantined Finder metadata node cannot back a library item",
                        ));
                    }
                    Some(false) => {}
                    None => return Err(StoreError::not_found("dav_node")),
                }
            }
            let (vis_str, ws_id) = match &item.visibility {
                LibraryVisibility::Owner => ("owner", ""),
                LibraryVisibility::Workspace(ws) => ("workspace", ws.as_str()),
            };
            let authors_param = Param::opt_jsonb(item.authors.as_ref())?;
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO library_items \
                 (owner_id, item_key, visibility, workspace_id, title, authors, year, doi, \
                  venue, citekey, dav_node_id, created_at, updated_at) VALUES (",
            );
            sql.bind(Id(&item.owner_id))
                .push_bind(", ", item.item_key.as_str())
                .push_bind(", ", vis_str)
                .push_bind(", ", OptId(ws_id))
                .push_bind(", ", Param::OptText(item.title.clone()))
                .push_bind(", ", authors_param)
                .push_bind(", ", Param::OptInt(item.year.map(i64::from)))
                .push_bind(", ", Param::OptText(item.doi.clone()))
                .push_bind(", ", Param::OptText(item.venue.clone()))
                .push_bind(", ", Param::OptText(item.citekey.clone()))
                .push_bind(", ", OptId(item.dav_node_id.as_deref().unwrap_or_default()))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(
                    ") ON CONFLICT (org_id, owner_id, item_key) DO UPDATE SET \
                     visibility = EXCLUDED.visibility, \
                     workspace_id = EXCLUDED.workspace_id, \
                     title = EXCLUDED.title, \
                     authors = EXCLUDED.authors, \
                     year = EXCLUDED.year, \
                     doi = EXCLUDED.doi, \
                     venue = EXCLUDED.venue, \
                     citekey = EXCLUDED.citekey, \
                     dav_node_id = EXCLUDED.dav_node_id, \
                     updated_at = EXCLUDED.updated_at \
                     RETURNING ",
                )
                .push(LIBRARY_ITEM_COLUMNS);
            let row = scope
                .fetch_optional(sql)
                .await
                .map_err(|e| e.missing_reference("library_item_target"))?
                .ok_or(StoreError::NoRows)?;
            LibraryItem::from_row(&row)
        })
        .await
    }

    /// Reads one [`LibraryItem`] by `(owner_id, item_key)` inside the scoped organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn get_library_item(
        &self,
        owner_id: &str,
        item_key: &ZoteroItemKey,
    ) -> Result<Option<LibraryItem>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                LIBRARY_ITEM_COLUMNS,
                " FROM library_items WHERE owner_id = ",
            ]);
            sql.bind(Id(owner_id))
                .push_bind(" AND item_key = ", item_key.as_str());
            scope.first(sql).await
        })
        .await
    }

    /// Lists all [`LibraryItem`] rows owned by `owner_id` inside the scoped organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_library_items_by_owner(
        &self,
        owner_id: &str,
    ) -> Result<Vec<LibraryItem>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                LIBRARY_ITEM_COLUMNS,
                " FROM library_items WHERE owner_id = ",
            ]);
            sql.bind(Id(owner_id))
                .push(" ORDER BY updated_at DESC, item_key ASC");
            scope.all(sql).await
        })
        .await
    }

    /// Lists all [`LibraryItem`] rows explicitly shared with `workspace_id` (`visibility = 'workspace'`).
    /// Owner-private items (`visibility = 'owner'`) are never returned.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_library_items_in_workspace(
        &self,
        workspace_id: &str,
    ) -> Result<Vec<LibraryItem>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                LIBRARY_ITEM_COLUMNS,
                " FROM library_items WHERE visibility = 'workspace' AND workspace_id = ",
            ]);
            sql.bind(Id(workspace_id))
                .push(" ORDER BY updated_at DESC, item_key ASC");
            scope.all(sql).await
        })
        .await
    }
}
