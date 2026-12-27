//! A library read to be written to a file.
//!
//! An item may hold more than a megabyte of authors, and a file a thousand items. So what
//! an entry's key is decided by is read of all of them first, one row at a time and none of
//! its text kept ([`Store::library_to_export`]); then the metadata of some of them after
//! others, as many as weigh what the caller has room for ([`Store::items_to_export`]).

use fvoci_model::dav::library_item::{
    LibraryAuthor, LibraryItem, LibraryVisibility, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::paper::PaperScope;
use fvoci_model::paper::citekey::Citekey;

use super::{NEWEST_FIRST, push_scope_where};
use crate::Store;
use crate::db::{FromRow as _, Ids, Param, Row};
use crate::error::StoreError;
use crate::library_items::LIBRARY_ITEM_COLUMNS;

/// The most items one export reads.
pub const MAX_EXPORT_ITEMS: i64 = 1_000;

/// Where the key of an item comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportKey {
    /// The item has it.
    Own(Citekey),
    /// The item has none: its metadata makes this one.
    Made(Citekey),
}

/// An item to export: what finds it, who of two that want one key has it, and the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemToExport {
    /// Its owner.
    pub owner_id: String,
    /// The Zotero library its item key is of.
    pub library_id: ZoteroLibraryId,
    /// Its item key.
    pub item_key: ZoteroItemKey,
    /// Whether it is shared in the workspace.
    pub is_shared: bool,
    /// When it was made (ms since the Unix epoch).
    pub created_at: i64,
    /// The key it has, or its metadata makes.
    pub key: ExportKey,
}

impl From<&LibraryItem> for ItemToExport {
    fn from(item: &LibraryItem) -> Self {
        let own = item.citekey.as_deref().and_then(|key| key.parse().ok());
        Self {
            owner_id: item.owner_id.clone(),
            library_id: item.library_id,
            item_key: item.item_key.clone(),
            is_shared: item.visibility != LibraryVisibility::Owner,
            created_at: item.created_at,
            key: own.map_or_else(
                || {
                    let authors = item.authors.as_deref();
                    ExportKey::Made(Citekey::generate(authors, item.year, item.title.as_deref()))
                },
                ExportKey::Own,
            ),
        }
    }
}

impl ItemToExport {
    /// Reads the columns [`Store::library_to_export`] selects.
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let corrupt = |column, reason: String| StoreError::Corrupt { column, reason };
        let key = if let Some(own) = row.opt_text(5)? {
            ExportKey::Own(
                own.parse()
                    .map_err(|error| corrupt("citekey", format!("{error}: {own:?}")))?,
            )
        } else {
            let first: Option<LibraryAuthor> = row.opt_json_as(6, "authors")?;
            let title = row.opt_text(8)?;
            ExportKey::Made(Citekey::generate(
                Some(first.as_slice()),
                row.opt_int32(7)?,
                title.as_deref(),
            ))
        };
        let library_id = row.text(1)?;
        let item_key = row.text(2)?;
        Ok(Self {
            owner_id: row.id(0)?,
            library_id: library_id
                .parse()
                .map_err(|error| corrupt("library_id", format!("{error}: {library_id:?}")))?,
            item_key: item_key
                .parse()
                .map_err(|error| corrupt("item_key", format!("{error}: {item_key:?}")))?,
            is_shared: row.bool(3)?,
            created_at: row.time(4)?,
            key,
        })
    }
}

/// The items of a library an export writes, the last changed first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryToExport {
    /// At most [`MAX_EXPORT_ITEMS`] of them.
    pub items: Vec<ItemToExport>,
    /// How many there are, those past them included.
    pub total: usize,
}

/// An item read to be written ([`Store::items_to_export`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedItem {
    /// Which of the items asked for it is.
    pub at: usize,
    /// How many bytes its metadata weighs.
    pub bytes: usize,
    /// The item.
    pub item: LibraryItem,
}

impl Store {
    /// The items of `scope_filter` visible to `caller_id` within `workspace_id` that an
    /// export writes, without their metadata, and how many there are in all.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn library_to_export(
        &self,
        caller_id: &str,
        workspace_id: &str,
        scope_filter: PaperScope,
    ) -> Result<LibraryToExport, StoreError> {
        self.with_conn(async |scope| {
            let org = scope.org()?;
            // The metadata that makes a key is read of the items chosen, not of all there
            // are to choose from, and only where there is no key.
            let mut sql = scope.sql(
                "SELECT li.owner_id, li.library_id, li.item_key, li.visibility = 'workspace', \
                 li.created_at, li.citekey, CASE WHEN li.citekey IS NULL THEN li.authors -> 0 END, \
                 li.year, CASE WHEN li.citekey IS NULL THEN li.title END, \
                 (SELECT count(*) FROM library_items AS li WHERE li.org_id = ",
            );
            sql.bind(org.clone()).push(" AND ");
            push_scope_where(&mut sql, caller_id, workspace_id, scope_filter);
            sql.push_bind(
                ")::bigint FROM (SELECT li.* FROM library_items AS li WHERE li.org_id = ",
                org,
            )
            .push(" AND ");
            push_scope_where(&mut sql, caller_id, workspace_id, scope_filter);
            sql.push_bind(NEWEST_FIRST, MAX_EXPORT_ITEMS).push(
                ") AS li ORDER BY li.updated_at DESC, li.library_id, li.item_key, li.owner_id",
            );
            let mut library = LibraryToExport::default();
            scope
                .fetch_each(sql, |row| {
                    library.items.push(ItemToExport::from_row(&row)?);
                    library.total = usize::try_from(row.int(9)?).unwrap_or(usize::MAX);
                    Ok(())
                })
                .await?;
            Ok(library)
        })
        .await
    }

    /// The first of `items` with their metadata, in their order: as many as weigh `budget`
    /// bytes together, and the first whatever it weighs. Of an item that is gone, or that
    /// `caller_id` sees no longer, there is nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn items_to_export(
        &self,
        caller_id: &str,
        workspace_id: &str,
        scope_filter: PaperScope,
        items: &[ItemToExport],
        budget: i64,
    ) -> Result<Vec<ExportedItem>, StoreError> {
        let owners: Vec<&str> = items.iter().map(|item| item.owner_id.as_str()).collect();
        let libraries = items.iter().map(|item| item.library_id.to_string());
        let keys = items.iter().map(|item| item.item_key.as_str().to_owned());
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", LIBRARY_ITEM_COLUMNS]);
            sql.push(
                ", at, bytes FROM (SELECT li.*, asked.at, weighed.bytes, \
                 sum(weighed.bytes) OVER (ORDER BY asked.at) AS running FROM unnest(",
            )
            .bind(Ids(&owners))
            .push_bind("::uuid[], ", Param::OptTexts(Some(libraries.collect())))
            .push_bind("::text[], ", Param::OptTexts(Some(keys.collect())))
            .push(
                "::text[]) WITH ORDINALITY AS asked (owner_id, library_id, item_key, at) \
                 JOIN library_items AS li ON li.owner_id = asked.owner_id \
                 AND li.library_id = asked.library_id AND li.item_key = asked.item_key \
                 CROSS JOIN LATERAL (SELECT (COALESCE(octet_length(li.authors::text), 0) \
                 + COALESCE(octet_length(li.title), 0) + COALESCE(octet_length(li.venue), 0) \
                 + COALESCE(octet_length(li.doi), 0))::bigint AS bytes) AS weighed \
                 WHERE li.org_id = ",
            )
            .bind(scope.org()?)
            .push(" AND ");
            push_scope_where(&mut sql, caller_id, workspace_id, scope_filter);
            sql.push_bind(") AS read WHERE running <= ", budget)
                .push(" OR running = bytes ORDER BY at");
            let mut read = Vec::new();
            for row in scope.fetch_all(sql).await? {
                let place = usize::try_from(row.int(15)?).unwrap_or(usize::MAX);
                read.push(ExportedItem {
                    at: place.saturating_sub(1),
                    bytes: usize::try_from(row.int(16)?).unwrap_or(usize::MAX),
                    item: LibraryItem::from_row(&row)?,
                });
            }
            Ok(read)
        })
        .await
    }

    /// The keys, folded, of the items of `scope_filter` visible to `caller_id` within
    /// `workspace_id` that are one of `stems`, or one of them with a suffix of letters or
    /// digits after a `-`; each with whether its item is shared in the workspace.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn citekeys_from(
        &self,
        caller_id: &str,
        workspace_id: &str,
        scope_filter: PaperScope,
        stems: &[String],
    ) -> Result<Vec<(String, bool)>, StoreError> {
        self.with_conn(async |scope| {
            let stems = || Param::OptTexts(Some(stems.to_vec()));
            let mut sql = scope.sql(
                "SELECT lower(li.citekey), li.visibility = 'workspace' FROM library_items AS li \
                 WHERE li.citekey IS NOT NULL AND li.org_id = ",
            );
            sql.bind(scope.org()?).push(" AND ");
            push_scope_where(&mut sql, caller_id, workspace_id, scope_filter);
            sql.push_bind(" AND (lower(li.citekey) = ANY(", stems())
                .push_bind(
                    "::text[]) OR regexp_replace(lower(li.citekey), '-[a-z0-9]+$', '') = ANY(",
                    stems(),
                )
                .push("::text[]))");
            scope.all(sql).await
        })
        .await
    }
}
