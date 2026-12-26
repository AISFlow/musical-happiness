//! The entries of a workspace's catalogs: read a page at a time, newest day first, by a
//! keyset cursor; recorded, changed and deleted by a writer of the workspace.

use fvoci_model::catalog::{
    CATALOG_MAX_ENTRIES, CatalogCategory, CatalogEntry, CatalogEntryChange, CatalogEntryCursor,
    CatalogEntryDraft, CatalogEntryFilter, CatalogEntryPage, LocationChange, PlaceNameChange,
};
use fvoci_model::{RefusalReason, Refusals, is_id, new_id};

use super::covers::delete_returning_covers;
use super::rows::{ENTRY_COLUMNS, count};
use super::{hold_catalog, hold_writer};
use crate::Store;
use crate::db::{Id, LockRank, Param, RowLock, Scope, Sql, Time, to_json_text};
use crate::error::StoreError;
use crate::search_text::push_holds;

/// The columns a word of a search is looked for in, each of an entry `e`.
const SEARCHED: [&str; 5] = [
    "e.title",
    "e.subtitle",
    "e.one_liner",
    "e.place_name",
    "e.region",
];

/// What a write holds of an entry: who recorded it, and its cover by blob and bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HeldEntry {
    /// Who recorded it.
    pub(super) created_by: String,
    /// Its cover, if it has one.
    pub(super) cover: Option<(String, i64)>,
}

/// Holds the entry of the catalog as `lock`.
pub(super) async fn hold_entry(
    scope: &mut Scope<'_>,
    catalog_id: &str,
    entry_id: &str,
    lock: RowLock,
) -> Result<HeldEntry, StoreError> {
    if !is_id(entry_id) {
        return Err(StoreError::not_found("catalog entry"));
    }
    let clause = scope.row_lock(LockRank::CatalogEntry, entry_id, lock.of("e"));
    let mut sql = scope.sql(
        "SELECT e.created_by, e.cover_blob_id, b.size FROM catalog_entries AS e \
         LEFT JOIN blobs AS b ON b.org_id = e.org_id AND b.blob_id = e.cover_blob_id \
         WHERE e.id = ",
    );
    sql.bind(Id(entry_id))
        .push_bind(" AND e.catalog_id = ", Id(catalog_id))
        .push_bind(" AND e.org_id = ", scope.org()?)
        .push_lock(clause);
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("catalog entry"))?;
    let cover = match row.opt_id(1)? {
        Some(blob_id) => Some((blob_id, row.int(2)?)),
        None => None,
    };
    Ok(HeldEntry {
        created_by: row.id(0)?,
        cover,
    })
}

/// Refuses a catalog, which the transaction holds, that is not of `category`, if one is
/// named.
async fn require_category(
    scope: &mut Scope<'_>,
    catalog_id: &str,
    category: Option<CatalogCategory>,
) -> Result<(), StoreError> {
    let Some(category) = category else {
        return Ok(());
    };
    let mut sql = scope.sql("SELECT 1 FROM catalogs WHERE id = ");
    sql.bind(Id(catalog_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push_bind(" AND category = ", category.as_str());
    if scope.exists(sql).await? {
        return Ok(());
    }
    let mut refused = Refusals::new();
    refused.refuse(
        "category",
        RefusalReason::Invalid,
        "the collection is of another category: an entry is of its collection's",
    );
    Err(StoreError::Refused(refused))
}

/// Reads one entry of the catalog of the workspace.
async fn read_entry(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    catalog_id: &str,
    entry_id: &str,
) -> Result<CatalogEntry, StoreError> {
    let mut sql = scope.sql(["SELECT ", ENTRY_COLUMNS, " FROM catalog_entries AS e"]);
    sql.push_bind(" WHERE e.id = ", Id(entry_id))
        .push_bind(" AND e.catalog_id = ", Id(catalog_id))
        .push_bind(" AND e.workspace_id = ", Id(workspace_id))
        .push_bind(" AND e.org_id = ", scope.org()?);
    scope.one(sql, "catalog entry").await
}

/// Adds to `sql`, a statement on entries `e` already narrowed by one condition, every
/// filter of `filter` but its cursor and limit.
pub(super) fn push_filters(sql: &mut Sql, filter: &CatalogEntryFilter) {
    if let Some(catalog_id) = &filter.catalog_id {
        sql.push_bind(" AND e.catalog_id = ", Id(catalog_id));
    }
    if let Some(rating) = filter.min_rating_half {
        sql.push_bind(" AND e.rating_half >= ", i64::from(rating));
    }
    if let Some(tag) = &filter.tag {
        sql.push_bind(" AND e.tags_json @> jsonb_build_array(CAST(", tag.as_str())
            .push(" AS text))");
    }
    if let Some(year) = filter.year {
        sql.push_bind(" AND left(e.experienced_on, 4) = ", year.to_string());
    }
    match filter.has_location {
        Some(true) => sql.push(" AND e.lat IS NOT NULL"),
        Some(false) => sql.push(" AND e.lat IS NULL"),
        None => sql,
    };
    for word in &filter.words {
        sql.push(" AND (");
        for (index, column) in SEARCHED.into_iter().enumerate() {
            if index > 0 {
                sql.push(" OR ");
            }
            push_holds(sql, column, word);
        }
        sql.push(")");
    }
}

/// Writes the members of `change` into `sql`, an `UPDATE` of an entry that has set its
/// first column already.
fn push_change(sql: &mut Sql, change: &CatalogEntryChange) -> Result<(), StoreError> {
    let texts = [
        ("title", &change.title),
        ("subtitle", &change.subtitle),
        ("one_liner", &change.one_liner),
        ("notes", &change.notes),
        ("experienced_on", &change.experienced_on),
        ("region", &change.region),
        ("formatted_address", &change.formatted_address),
        ("maps_url", &change.maps_url),
    ];
    for (column, value) in texts {
        if let Some(value) = value {
            sql.push([", ", column, " = "]).bind(value.as_str());
        }
    }
    match &change.place_name {
        PlaceNameChange::Keep => {}
        PlaceNameChange::Set(name) => {
            sql.push_bind(", place_name = ", name.as_str());
        }
        PlaceNameChange::FillIfEmpty(label) => {
            sql.push_bind(
                ", place_name = CASE WHEN place_name = '' THEN ",
                label.as_str(),
            )
            .push(" ELSE place_name END");
        }
    }
    if let Some(rating) = change.rating_half {
        sql.push_bind(", rating_half = ", Param::OptInt(rating.map(i64::from)));
    }
    if let Some(tags) = &change.tags {
        sql.push_bind(", tags_json = ", Param::Jsonb(to_json_text(tags)?));
    }
    match change.location {
        LocationChange::Keep => {}
        LocationChange::Clear => {
            sql.push(", lat = NULL, lng = NULL");
        }
        LocationChange::Set(at) => {
            sql.push_bind(", lat = ", at.lat)
                .push_bind(", lng = ", at.lng);
        }
    }
    if let Some(country) = &change.country_code {
        sql.push_bind(", country_code = ", Param::OptText(country.clone()));
    }
    Ok(())
}

impl Store {
    /// A page of the entries of a workspace, of one catalog or of all, newest day first,
    /// after the cursor of the filter; the next page's cursor where there is one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn catalog_entries(
        &self,
        workspace_id: &str,
        filter: &CatalogEntryFilter,
    ) -> Result<CatalogEntryPage, StoreError> {
        self.catalog_entries_of(workspace_id, None, filter).await
    }

    /// As [`Store::catalog_entries`], of the catalogs of `category` alone if it names one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn catalog_entries_of(
        &self,
        workspace_id: &str,
        category: Option<CatalogCategory>,
        filter: &CatalogEntryFilter,
    ) -> Result<CatalogEntryPage, StoreError> {
        let catalog_ok = filter.catalog_id.as_deref().is_none_or(is_id);
        if !is_id(workspace_id) || !catalog_ok {
            return Ok(CatalogEntryPage {
                entries: Vec::new(),
                next_cursor: None,
            });
        }
        let limit = filter.limit.clamp(1, fvoci_model::catalog::MAX_ENTRY_PAGE);
        let mut entries: Vec<CatalogEntry> = self
            .with_conn(async |scope| {
                let mut sql = scope.sql(["SELECT ", ENTRY_COLUMNS, " FROM catalog_entries AS e"]);
                sql.push_bind(" WHERE e.workspace_id = ", Id(workspace_id))
                    .push_bind(" AND e.org_id = ", scope.org()?);
                push_filters(&mut sql, filter);
                if let Some(category) = category {
                    sql.push(" AND e.catalog_id IN (SELECT c.id FROM catalogs AS c")
                        .push_bind(" WHERE c.org_id = ", scope.org()?)
                        .push_bind(" AND c.workspace_id = ", Id(workspace_id))
                        .push_bind(" AND c.category = ", category.as_str())
                        .push(")");
                }
                if let Some(after) = &filter.after {
                    sql.push_bind(
                        " AND (e.experienced_on, e.created_at, e.id) < (",
                        after.experienced_on.as_str(),
                    )
                    .push_bind(", ", Time(after.created_at))
                    .push_bind(", ", Id(&after.id))
                    .push(")");
                }
                sql.push(" ORDER BY e.experienced_on DESC, e.created_at DESC, e.id DESC")
                    .push_bind(" LIMIT ", i64::from(limit) + 1);
                scope.all(sql).await
            })
            .await?;
        let more = entries.len() > usize::try_from(limit).unwrap_or(usize::MAX);
        entries.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        let next_cursor = more
            .then(|| {
                entries
                    .last()
                    .map(|last| CatalogEntryCursor::after(last).to_string())
            })
            .flatten();
        Ok(CatalogEntryPage {
            entries,
            next_cursor,
        })
    }

    /// Reads one entry of a catalog of a workspace.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for an entry that is not the catalog's.
    pub async fn catalog_entry(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        entry_id: &str,
    ) -> Result<CatalogEntry, StoreError> {
        if !is_id(workspace_id) || !is_id(catalog_id) || !is_id(entry_id) {
            return Err(StoreError::not_found("catalog entry"));
        }
        self.with_conn(async |scope| read_entry(scope, workspace_id, catalog_id, entry_id).await)
            .await
    }

    /// Records an entry in a catalog on behalf of `user_id`, a writer of the workspace.
    /// The catalog's row is held against another entry being recorded meanwhile, so that
    /// it never has more than [`CATALOG_MAX_ENTRIES`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for a catalog that is not there for the user as a
    /// writer, and [`StoreError::Refused`] for a catalog that has as many as it may.
    pub async fn create_catalog_entry(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        user_id: &str,
        draft: &CatalogEntryDraft,
        now: i64,
    ) -> Result<CatalogEntry, StoreError> {
        self.create_catalog_entry_in((workspace_id, catalog_id, None), user_id, draft, now)
            .await
    }

    /// As [`Store::create_catalog_entry`], in a catalog that is of the category named, if
    /// one is: asked of the row that is held, which nobody changes meanwhile.
    ///
    /// # Errors
    ///
    /// As [`Store::create_catalog_entry`]; [`StoreError::Refused`] also for a catalog of
    /// another category.
    pub async fn create_catalog_entry_in(
        &self,
        (workspace_id, catalog_id, category): (&str, &str, Option<CatalogCategory>),
        user_id: &str,
        draft: &CatalogEntryDraft,
        now: i64,
    ) -> Result<CatalogEntry, StoreError> {
        let tags = to_json_text(&draft.tags)?;
        self.transaction(async |scope| {
            hold_writer(scope, workspace_id, user_id, RowLock::KeyShare).await?;
            hold_catalog(scope, workspace_id, catalog_id, RowLock::NoKeyUpdate).await?;
            require_category(scope, catalog_id, category).await?;
            let mut sql = scope.sql("SELECT count(*) FROM catalog_entries WHERE catalog_id = ");
            sql.bind(Id(catalog_id))
                .push_bind(" AND org_id = ", scope.org()?);
            let entries: i64 = scope.one(sql, "catalog").await?;
            if count(entries, "catalog_entries.count")? >= CATALOG_MAX_ENTRIES {
                let mut refused = Refusals::new();
                refused.refuse(
                    "title",
                    RefusalReason::TooLong,
                    format!("a catalog has at most {CATALOG_MAX_ENTRIES} entries"),
                );
                return Err(StoreError::Refused(refused));
            }
            let id = new_id();
            let mut sql = scope.sql(
                "INSERT INTO catalog_entries (id, workspace_id, catalog_id, created_by, title, \
                 subtitle, rating_half, one_liner, notes, experienced_on, tags_json, place_name, \
                 region, formatted_address, maps_url, lat, lng, country_code, created_at, \
                 updated_at) VALUES (",
            );
            sql.bind(Id(&id))
                .push_bind(", ", Id(workspace_id))
                .push_bind(", ", Id(catalog_id))
                .push_bind(", ", Id(user_id))
                .push_bind(", ", draft.title.as_str())
                .push_bind(", ", draft.subtitle.as_str())
                .push_bind(", ", Param::OptInt(draft.rating_half.map(i64::from)))
                .push_bind(", ", draft.one_liner.as_str())
                .push_bind(", ", draft.notes.as_str())
                .push_bind(", ", draft.experienced_on.as_str())
                .push_bind(", ", Param::Jsonb(tags.clone()))
                .push_bind(", ", draft.place_name.as_str())
                .push_bind(", ", draft.region.as_str())
                .push_bind(", ", draft.formatted_address.as_str())
                .push_bind(", ", draft.maps_url.as_str())
                .push_bind(", ", Param::OptFloat(draft.location.map(|at| at.lat)))
                .push_bind(", ", Param::OptFloat(draft.location.map(|at| at.lng)))
                .push_bind(", ", Param::OptText(draft.country_code.clone()))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
            scope.execute(sql).await?;
            read_entry(scope, workspace_id, catalog_id, &id).await
        })
        .await
    }

    /// Changes an entry on behalf of `user_id`, a writer of the workspace.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for an entry that is not there for the user as a
    /// writer.
    pub async fn update_catalog_entry(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        entry_id: &str,
        user_id: &str,
        change: &CatalogEntryChange,
        now: i64,
    ) -> Result<CatalogEntry, StoreError> {
        let place = (workspace_id, catalog_id, None);
        self.update_catalog_entry_in(place, entry_id, user_id, change, now)
            .await
    }

    /// As [`Store::update_catalog_entry`], in a catalog that is of the category named, if
    /// one is: asked of the row that is held, which nobody changes meanwhile.
    ///
    /// # Errors
    ///
    /// As [`Store::update_catalog_entry`]; [`StoreError::Refused`] also for a catalog of
    /// another category.
    pub async fn update_catalog_entry_in(
        &self,
        (workspace_id, catalog_id, category): (&str, &str, Option<CatalogCategory>),
        entry_id: &str,
        user_id: &str,
        change: &CatalogEntryChange,
        now: i64,
    ) -> Result<CatalogEntry, StoreError> {
        self.transaction(async |scope| {
            hold_writer(scope, workspace_id, user_id, RowLock::KeyShare).await?;
            // A key share alone would let the category be changed before this commits.
            let lock = if category.is_some() {
                RowLock::Share
            } else {
                RowLock::KeyShare
            };
            hold_catalog(scope, workspace_id, catalog_id, lock).await?;
            require_category(scope, catalog_id, category).await?;
            hold_entry(scope, catalog_id, entry_id, RowLock::NoKeyUpdate).await?;
            let mut sql = scope.sql("UPDATE catalog_entries SET updated_at = ");
            sql.bind(Time(now));
            push_change(&mut sql, change)?;
            sql.push_bind(" WHERE id = ", Id(entry_id))
                .push_bind(" AND org_id = ", scope.org()?);
            scope.execute(sql).await?;
            read_entry(scope, workspace_id, catalog_id, entry_id).await
        })
        .await
    }

    /// Deletes an entry on behalf of `user_id`, who recorded it or administers the
    /// workspace, and gives its cover back.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for an entry that is not there for the user, or
    /// that they may not delete.
    pub async fn delete_catalog_entry(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        entry_id: &str,
        user_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            let writer = hold_writer(scope, workspace_id, user_id, RowLock::KeyShare).await?;
            hold_catalog(scope, workspace_id, catalog_id, RowLock::KeyShare).await?;
            let held = hold_entry(scope, catalog_id, entry_id, RowLock::Update).await?;
            writer.may_delete(user_id, &held.created_by, "catalog entry")?;
            let mut sql = scope.sql("DELETE FROM catalog_entries AS e WHERE e.id = ");
            sql.bind(Id(entry_id))
                .push_bind(" AND e.org_id = ", scope.org()?);
            delete_returning_covers(scope, sql).await?;
            Ok(())
        })
        .await
    }
}
