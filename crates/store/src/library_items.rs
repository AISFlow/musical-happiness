//! A member's bibliographic items (`library_items`), keyed by their Zotero library and
//! item key, each the owner's own or shared with a workspace they are a member of, with
//! the WebDAV file of the item's space that backs it.

use fvoci_model::WorkspaceRole;
use fvoci_model::dav::library_item::{
    LibraryAuthor, LibraryItem, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey,
    ZoteroLibraryId,
};

use crate::Store;
use crate::dav::tree;
use crate::db::{FromRow, Id, OptId, Param, Row, Scope, Time};
use crate::error::StoreError;

const LIBRARY_ITEM_COLUMNS: &str = "org_id, owner_id, library_id, item_key, visibility, \
    workspace_id, title, authors, year::bigint, doi, venue, citekey, dav_node_id, created_at, \
    updated_at";

const LIBRARY_ITEM_LIVE_COLUMNS: &str = "li.org_id, li.owner_id, li.library_id, li.item_key, \
    li.visibility, li.workspace_id, li.title, li.authors, li.year::bigint, li.doi, li.venue, \
    li.citekey, dn.id, li.created_at, li.updated_at";

const LIBRARY_ITEM_LIVE_FROM: &str = " FROM library_items AS li \
    LEFT JOIN dav_nodes AS dn ON dn.org_id = li.org_id AND dn.id = li.dav_node_id \
    AND dn.deleted_at IS NULL ";

impl FromRow for LibraryItem {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let corrupt = |column: &'static str, reason: String| StoreError::Corrupt { column, reason };
        let library_id: ZoteroLibraryId = row.text(2)?.parse().map_err(
            |e: fvoci_model::dav::library_item::ParseZoteroLibraryIdError| {
                corrupt("library_id", e.to_string())
            },
        )?;
        let item_key =
            ZoteroItemKey::parse(&row.text(3)?).map_err(|e| corrupt("item_key", e.to_string()))?;
        let vis_str = row.text(4)?;
        let visibility = match (vis_str.as_str(), row.opt_id(5)?) {
            ("owner", None) => LibraryVisibility::Owner,
            ("workspace", Some(ws)) => LibraryVisibility::Workspace(ws),
            _ => {
                return Err(corrupt(
                    "visibility",
                    format!("invalid visibility {vis_str:?}"),
                ));
            }
        };
        let authors_json = row.json(7, "authors")?;
        let authors: Option<Vec<LibraryAuthor>> = if authors_json.is_null() {
            None
        } else {
            Some(
                serde_json::from_value(authors_json)
                    .map_err(|e| corrupt("authors", e.to_string()))?,
            )
        };
        let year = row
            .opt_int(8)?
            .map(|y| {
                i32::try_from(y).map_err(|_| corrupt("year", format!("year out of range: {y}")))
            })
            .transpose()?;
        Ok(Self {
            org_id: row.id(0)?,
            owner_id: row.id(1)?,
            library_id,
            item_key,
            visibility,
            title: row.opt_text(6)?,
            authors,
            year,
            doi: row.opt_text(9)?,
            venue: row.opt_text(10)?,
            citekey: row.opt_text(11)?,
            dav_node_id: row.opt_id(12)?,
            created_at: row.time(13)?,
            updated_at: row.time(14)?,
        })
    }
}

/// Refuses what the item may not say: a field past its limit, a workspace its owner is
/// no member of (a guest shares nothing), and a file that is not a resource of the
/// item's space, or is Finder metadata. The node's tree is held first, so no `MOVE`
/// takes the file out of the space before the item is written.
async fn check_item_in_tx(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
) -> Result<(), StoreError> {
    item.check_lengths()
        .map_err(|_| StoreError::InvalidInput("a field of the library item is too long"))?;
    if let LibraryVisibility::Workspace(ws) = &item.visibility {
        let mut sql = scope.sql(
            "SELECT 1 FROM workspace_members AS wm JOIN workspaces AS w ON w.id = wm.workspace_id \
             WHERE w.deleted_at IS NULL AND wm.workspace_id = ",
        );
        sql.bind(Id(ws))
            .push_bind(" AND wm.user_id = ", Id(&item.owner_id))
            .push_bind(" AND wm.role <> ", WorkspaceRole::Guest.as_str());
        if !scope.exists(sql).await? {
            return Err(StoreError::not_found("workspace"));
        }
    }
    let Some(node_id) = item.dav_node_id.as_deref() else {
        return Ok(());
    };
    tree::lock_trees_in_tx(scope, &[node_id]).await?;
    let mut sql = scope.sql(
        "SELECT 1 FROM dav_nodes WHERE deleted_at IS NULL AND kind = 'resource' \
         AND NOT is_metadata_hidden AND id = ",
    );
    sql.bind(Id(node_id));
    match &item.visibility {
        LibraryVisibility::Owner => sql.push_bind(
            " AND root_kind = 'personal' AND owner_id = ",
            Id(&item.owner_id),
        ),
        LibraryVisibility::Workspace(ws) => {
            sql.push_bind(" AND root_kind = 'workspace' AND workspace_id = ", Id(ws))
        }
    };
    if scope.exists(sql).await? {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(
            "the file of a library item is a resource of the item's space",
        ))
    }
}

impl Store {
    /// Upserts a bibliographic [`LibraryItem`] keyed by `(org_id, owner_id, library_id,
    /// item_key)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a field past its limit or a file that is
    /// not a resource of the item's space (or is Finder metadata), [`StoreError::NotFound`]
    /// for a workspace the owner is no member of or a node that is not there, or
    /// [`StoreError::Database`].
    pub async fn upsert_library_item(
        &self,
        item: &UpsertLibraryItem,
    ) -> Result<LibraryItem, StoreError> {
        self.transaction(async |scope| {
            check_item_in_tx(scope, item).await?;
            let (vis_str, ws_id) = match &item.visibility {
                LibraryVisibility::Owner => ("owner", ""),
                LibraryVisibility::Workspace(ws) => ("workspace", ws.as_str()),
            };
            let authors_param = Param::opt_jsonb(item.authors.as_ref())?;
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO library_items \
                 (owner_id, library_id, item_key, visibility, workspace_id, title, authors, \
                  year, doi, venue, citekey, dav_node_id, created_at, updated_at) VALUES (",
            );
            sql.bind(Id(&item.owner_id))
                .push_bind(", ", item.library_id.to_string())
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
                    ") ON CONFLICT (org_id, owner_id, library_id, item_key) DO UPDATE SET \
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

    /// Reads one [`LibraryItem`] by `(owner_id, library_id, item_key)` inside the scoped
    /// organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn get_library_item(
        &self,
        owner_id: &str,
        library_id: ZoteroLibraryId,
        item_key: &ZoteroItemKey,
    ) -> Result<Option<LibraryItem>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                LIBRARY_ITEM_LIVE_COLUMNS,
                LIBRARY_ITEM_LIVE_FROM,
                "WHERE li.owner_id = ",
            ]);
            sql.bind(Id(owner_id))
                .push_bind(" AND li.library_id = ", library_id.to_string())
                .push_bind(" AND li.item_key = ", item_key.as_str());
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
                LIBRARY_ITEM_LIVE_COLUMNS,
                LIBRARY_ITEM_LIVE_FROM,
                "WHERE li.owner_id = ",
            ]);
            sql.bind(Id(owner_id))
                .push(" ORDER BY li.updated_at DESC, li.library_id, li.item_key");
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
                LIBRARY_ITEM_LIVE_COLUMNS,
                LIBRARY_ITEM_LIVE_FROM,
                "WHERE li.visibility = 'workspace' AND li.workspace_id = ",
            ]);
            sql.bind(Id(workspace_id))
                .push(" ORDER BY li.updated_at DESC, li.library_id, li.item_key");
            scope.all(sql).await
        })
        .await
    }
}
