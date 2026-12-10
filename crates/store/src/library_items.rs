//! A member's bibliographic items (`library_items`), keyed by their Zotero library and
//! item key, each the owner's own or shared with a workspace they are a member of, with
//! the WebDAV file of the item's space that backs it.

use std::collections::{BTreeMap, HashMap};

use fvoci_model::WorkspaceRole;
use fvoci_model::dav::library_item::{
    LibraryAuthor, LibraryItem, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey,
    ZoteroLibraryId,
};
use fvoci_model::paper::ParsedBibEntry;

use crate::Store;
use crate::dav::tree;
use crate::db::{FromRow, Id, LockRank, OptId, Param, Row, RowLock, Scope, Time};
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

pub(crate) async fn upsert_library_item_row_in_tx(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
    analyzed: &crate::paper::AnalyzedMetadata,
) -> Result<LibraryItem, StoreError> {
    let (vis_str, ws_id) = match &item.visibility {
        LibraryVisibility::Owner => ("owner", ""),
        LibraryVisibility::Workspace(ws) => ("workspace", ws.as_str()),
    };
    let authors_param = Param::opt_jsonb(item.authors.as_ref())?;
    let citekey = crate::paper::citekeys::settle_in_tx(scope, item).await?;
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
        .push_bind(", ", citekey)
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
    let stored = LibraryItem::from_row(&row)?;
    crate::paper::upsert_item_search_in_tx(scope, &stored, analyzed).await?;
    Ok(stored)
}

/// The key an item's row is held under ([`LockRank::LibraryItem`]): its owner, library and
/// key joined by a character below any of theirs, so that the keys sort as the
/// `(library_id, item_key)` pairs do (`users/1` before `users/12`).
pub(crate) fn item_lock_key(owner_id: &str, library_id: ZoteroLibraryId, item_key: &str) -> String {
    format!("{owner_id}\u{1}{library_id}\u{1}{item_key}")
}

/// The owner's items an entry of `entries` matches by key, DOI or citekey, unheld.
pub(crate) async fn bib_matches_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    entries: &[&ParsedBibEntry],
) -> Result<Vec<LibraryItem>, StoreError> {
    let mut dois: Vec<String> = Vec::new();
    let mut citekeys: Vec<&str> = Vec::new();
    let mut keys: Vec<&str> = Vec::new();
    for entry in entries {
        if let Some(ref d) = entry.doi {
            dois.push(d.to_ascii_lowercase());
        }
        if let Some(ref c) = entry.citekey {
            citekeys.push(c.as_str());
        }
        keys.push(entry.item_key.as_str());
    }
    let mut sel = scope.sql([
        "SELECT ",
        LIBRARY_ITEM_COLUMNS,
        " FROM library_items WHERE owner_id = ",
    ]);
    sel.bind(Id(owner_id)).push(" AND (item_key IN (");
    sel.bind_list(keys.iter().copied()).push(")");
    if !dois.is_empty() {
        sel.push(" OR lower(doi) IN (")
            .bind_list(dois.iter().map(String::as_str))
            .push(")");
    }
    if !citekeys.is_empty() {
        sel.push(" OR citekey IN (")
            .bind_list(citekeys.iter().copied())
            .push(")");
    }
    sel.push(") ORDER BY library_id ASC, item_key ASC");
    scope.all(sel).await
}

/// [`bib_matches_in_tx`], held in the order of their keys.
pub(crate) async fn lock_existing_bib_matches_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    entries: &[&ParsedBibEntry],
) -> Result<Vec<LibraryItem>, StoreError> {
    let peek = bib_matches_in_tx(scope, owner_id, entries).await?;
    if peek.is_empty() {
        return Ok(Vec::new());
    }
    let mut lock_keys: Vec<String> = peek
        .iter()
        .map(|it| item_lock_key(owner_id, it.library_id, it.item_key.as_str()))
        .collect();
    lock_keys.sort();
    let mut lock_sql = scope.sql([
        "SELECT ",
        LIBRARY_ITEM_COLUMNS,
        " FROM library_items WHERE owner_id = ",
    ]);
    lock_sql
        .bind(Id(owner_id))
        .push(" AND (library_id, item_key) IN (");
    for (idx, it) in peek.iter().enumerate() {
        lock_sql
            .push_bind(
                if idx == 0 { "(" } else { ", (" },
                it.library_id.to_string(),
            )
            .push_bind(", ", it.item_key.as_str())
            .push(")");
    }
    lock_sql
        .push(") ORDER BY library_id ASC, item_key ASC")
        .push_lock(scope.rows_lock(
            LockRank::LibraryItem,
            lock_keys.iter().map(String::as_str),
            RowLock::Update,
        ));
    scope.all(lock_sql).await
}

fn merge_bib_entry(
    owner_id: &str,
    default_vis: &LibraryVisibility,
    entry: &ParsedBibEntry,
    prev: Option<&LibraryItem>,
) -> UpsertLibraryItem {
    match prev {
        Some(p) => UpsertLibraryItem {
            owner_id: owner_id.to_owned(),
            library_id: p.library_id,
            item_key: p.item_key.clone(),
            visibility: p.visibility.clone(),
            title: entry.title.clone().or_else(|| p.title.clone()),
            authors: entry.authors.clone().or_else(|| p.authors.clone()),
            year: entry.year.or(p.year),
            doi: entry.doi.clone().or_else(|| p.doi.clone()),
            venue: entry.venue.clone().or_else(|| p.venue.clone()),
            citekey: entry.citekey.clone().or_else(|| p.citekey.clone()),
            dav_node_id: p.dav_node_id.clone(),
        },
        None => UpsertLibraryItem {
            owner_id: owner_id.to_owned(),
            library_id: ZoteroLibraryId::User(1),
            item_key: entry.item_key.clone(),
            visibility: default_vis.clone(),
            title: entry.title.clone(),
            authors: entry.authors.clone(),
            year: entry.year,
            doi: entry.doi.clone(),
            venue: entry.venue.clone(),
            citekey: entry.citekey.clone(),
            dav_node_id: None,
        },
    }
}

pub(crate) fn plan_bib_upserts(
    owner_id: &str,
    default_vis: &LibraryVisibility,
    valid: &[&ParsedBibEntry],
    mut pool: Vec<LibraryItem>,
) -> Result<(u32, u32, Vec<UpsertLibraryItem>), StoreError> {
    let (mut by_doi, mut by_ck, mut by_key) = (HashMap::new(), HashMap::new(), HashMap::new());
    for (i, it) in pool.iter().enumerate() {
        if let Some(ref d) = it.doi {
            by_doi.entry(d.to_ascii_lowercase()).or_insert(i);
        }
        if let Some(ref c) = it.citekey {
            by_ck.entry(c.clone()).or_insert(i);
        }
        by_key.entry(it.item_key.as_str().to_owned()).or_insert(i);
    }
    let mut planned: BTreeMap<(String, String), UpsertLibraryItem> = BTreeMap::new();
    let (mut imported, mut updated) = (0_u32, 0_u32);
    for entry in valid {
        let hit = entry
            .doi
            .as_deref()
            .and_then(|d| by_doi.get(&d.to_ascii_lowercase()).copied())
            .or_else(|| {
                entry.citekey.as_deref().and_then(|c| {
                    by_ck
                        .get(c)
                        .copied()
                        .filter(|&i| entry.doi.is_none() || pool[i].doi.is_none())
                })
            })
            .or_else(|| by_key.get(entry.item_key.as_str()).copied());
        let merged = merge_bib_entry(owner_id, default_vis, entry, hit.map(|i| &pool[i]));
        merged
            .check_lengths()
            .map_err(|_| StoreError::InvalidInput("a field of the library item is too long"))?;
        if hit.is_some() {
            updated += 1;
        } else {
            imported += 1;
        }
        let idx = if let Some(i) = hit {
            let p = &mut pool[i];
            (p.title, p.authors, p.year) =
                (merged.title.clone(), merged.authors.clone(), merged.year);
            (p.doi, p.venue, p.citekey) = (
                merged.doi.clone(),
                merged.venue.clone(),
                merged.citekey.clone(),
            );
            i
        } else {
            let i = pool.len();
            pool.push(LibraryItem {
                org_id: String::new(),
                owner_id: merged.owner_id.clone(),
                library_id: merged.library_id,
                item_key: merged.item_key.clone(),
                visibility: merged.visibility.clone(),
                title: merged.title.clone(),
                authors: merged.authors.clone(),
                year: merged.year,
                doi: merged.doi.clone(),
                venue: merged.venue.clone(),
                citekey: merged.citekey.clone(),
                dav_node_id: merged.dav_node_id.clone(),
                created_at: 0,
                updated_at: 0,
            });
            i
        };
        if let Some(ref d) = merged.doi {
            by_doi.insert(d.to_ascii_lowercase(), idx);
        }
        if let Some(ref c) = merged.citekey {
            by_ck.insert(c.clone(), idx);
        }
        by_key.insert(merged.item_key.as_str().to_owned(), idx);
        planned.insert(
            (
                merged.library_id.to_string(),
                merged.item_key.as_str().to_owned(),
            ),
            merged,
        );
    }
    Ok((imported, updated, planned.into_values().collect()))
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
        let analyzed = crate::paper::analyze_item_metadata(item);
        self.transaction(async |scope| {
            check_item_in_tx(scope, item).await?;
            upsert_library_item_row_in_tx(scope, item, &analyzed).await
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
