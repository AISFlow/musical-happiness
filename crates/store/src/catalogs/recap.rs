//! The recap of a catalog, or of every catalog of a workspace: counted in the database,
//! in one snapshot, for a year or for all time.

use fvoci_model::catalog::{CatalogEntry, CatalogEntryFilter, CatalogRecap, CatalogTally};
use fvoci_model::is_id;

use super::entries::push_filters;
use super::rows::{ENTRY_COLUMNS, count};
use crate::Store;
use crate::db::{Id, Scope, Sql};
use crate::error::StoreError;

/// How many entries the recap names as the best rated.
const TOP_ENTRIES: i64 = 5;
/// How many countries and regions the recap names.
const TOP_PLACES: i64 = 10;

/// The entries `e` a recap counts: of the workspace, then of the filter's catalog and
/// year.
fn counted(
    scope: &Scope<'_>,
    sql: &mut Sql,
    workspace_id: &str,
    filter: &CatalogEntryFilter,
) -> Result<(), StoreError> {
    sql.push_bind(
        " FROM catalog_entries AS e WHERE e.workspace_id = ",
        Id(workspace_id),
    )
    .push_bind(" AND e.org_id = ", scope.org()?);
    push_filters(sql, filter);
    Ok(())
}

/// The counts of a recap, its histogram and its months.
async fn read_counts(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    filter: &CatalogEntryFilter,
    recap: &mut CatalogRecap,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "SELECT count(*), count(e.lat), count(e.rating_half), count(e.cover_blob_id), \
         CAST(avg(e.rating_half) AS double precision), \
         COALESCE(min(NULLIF(e.experienced_on, '')), ''), COALESCE(max(e.experienced_on), '')",
    );
    counted(scope, &mut sql, workspace_id, filter)?;
    let row = scope.fetch_optional(sql).await?.ok_or(StoreError::NoRows)?;
    recap.total_count = count(row.int(0)?, "recap.total")?;
    recap.placed_count = count(row.int(1)?, "recap.placed")?;
    recap.rated_count = count(row.int(2)?, "recap.rated")?;
    recap.photo_count = count(row.int(3)?, "recap.photos")?;
    recap.average_rating_half = row.opt_float(4)?;
    recap.first_day = row.text(5)?;
    recap.last_day = row.text(6)?;
    let mut sql = scope.sql("SELECT CAST(e.rating_half AS BIGINT), count(*)");
    counted(scope, &mut sql, workspace_id, filter)?;
    sql.push(" AND e.rating_half IS NOT NULL GROUP BY e.rating_half");
    let ratings: Vec<(i64, i64)> = scope.all(sql).await?;
    for (rating, entries) in ratings {
        if let Some(slot) = usize::try_from(rating - 1)
            .ok()
            .and_then(|index| recap.rating_histogram.get_mut(index))
        {
            *slot = count(entries, "recap.histogram")?;
        }
    }
    let mut sql = scope.sql("SELECT CAST(substr(e.experienced_on, 6, 2) AS BIGINT), count(*)");
    counted(scope, &mut sql, workspace_id, filter)?;
    sql.push(" AND e.experienced_on <> '' GROUP BY 1");
    let months: Vec<(i64, i64)> = scope.all(sql).await?;
    for (month, entries) in months {
        if let Some(slot) = usize::try_from(month - 1)
            .ok()
            .and_then(|index| recap.monthly_counts.get_mut(index))
        {
            *slot = count(entries, "recap.months")?;
        }
    }
    Ok(())
}

/// The names the entries counted have most in `column`, each with its count.
async fn read_tallies(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    filter: &CatalogEntryFilter,
    column: &'static str,
) -> Result<Vec<CatalogTally>, StoreError> {
    let mut sql = scope.sql(["SELECT ", column, ", count(*)"]);
    counted(scope, &mut sql, workspace_id, filter)?;
    sql.push([
        " AND COALESCE(",
        column,
        ", '') <> '' GROUP BY 1 ORDER BY 2 DESC, 1",
    ])
    .push_bind(" LIMIT ", TOP_PLACES);
    let rows: Vec<(String, i64)> = scope.all(sql).await?;
    rows.into_iter()
        .map(|(name, entries)| {
            Ok(CatalogTally {
                name,
                count: count(entries, "recap.tally")?,
            })
        })
        .collect()
}

impl Store {
    /// The recap of the entries of a workspace, of one catalog (the filter's) or of all,
    /// for the filter's year or for all time: how many there are, on the map, rated and
    /// with a photo; the mean rating and how many have each; the five best; the
    /// countries and regions most are in; and how many fall in each month.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for a catalog that is not the workspace's.
    pub async fn catalog_recap(
        &self,
        workspace_id: &str,
        catalog_id: Option<&str>,
        year: Option<i32>,
    ) -> Result<CatalogRecap, StoreError> {
        if !is_id(workspace_id) || !catalog_id.is_none_or(is_id) {
            return Err(StoreError::not_found("catalog"));
        }
        let filter = CatalogEntryFilter {
            catalog_id: catalog_id.map(str::to_owned),
            year,
            ..CatalogEntryFilter::default()
        };
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            if let Some(catalog_id) = catalog_id {
                let mut sql = scope.sql("SELECT 1 FROM catalogs WHERE id = ");
                sql.bind(Id(catalog_id))
                    .push_bind(" AND workspace_id = ", Id(workspace_id))
                    .push_bind(" AND org_id = ", scope.org()?);
                if !scope.exists(sql).await? {
                    return Err(StoreError::not_found("catalog"));
                }
            }
            let mut recap = CatalogRecap {
                year,
                total_count: 0,
                placed_count: 0,
                rated_count: 0,
                photo_count: 0,
                average_rating_half: None,
                rating_histogram: vec![0; 10],
                top_entries: Vec::new(),
                top_countries: Vec::new(),
                top_regions: Vec::new(),
                monthly_counts: vec![0; 12],
                first_day: String::new(),
                last_day: String::new(),
            };
            read_counts(scope, workspace_id, &filter, &mut recap).await?;
            let mut sql = scope.sql(["SELECT ", ENTRY_COLUMNS]);
            counted(scope, &mut sql, workspace_id, &filter)?;
            sql.push(
                " AND e.rating_half IS NOT NULL ORDER BY e.rating_half DESC, \
                 e.experienced_on DESC, e.created_at DESC, e.id DESC",
            )
            .push_bind(" LIMIT ", TOP_ENTRIES);
            let top: Vec<CatalogEntry> = scope.all(sql).await?;
            recap.top_entries = top;
            recap.top_countries =
                read_tallies(scope, workspace_id, &filter, "e.country_code").await?;
            recap.top_regions = read_tallies(scope, workspace_id, &filter, "e.region").await?;
            Ok(recap)
        })
        .await
    }
}
