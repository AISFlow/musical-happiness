//! Saved places brought into a catalog at once: the catalog named or found by its title
//! (or made), and its entries recorded by the hundred, each place once.
//!
//! The import holds what recording one entry holds ([`hold_writer`], then the catalog
//! as `NoKeyUpdate`), so no entry is recorded beside it: the places it finds in the
//! catalog, and the room it counts, stay so until it commits.

use std::collections::HashSet;

use fvoci_model::catalog::{
    CATALOG_MAX_ENTRIES, CatalogEntryDraft, PlaceKey, PlacesKept, PlacesTarget,
};
use fvoci_model::{is_id, new_id};

use super::{hold_catalog, hold_writer, insert_catalog, read_catalog};
use crate::Store;
use crate::db::{Id, Param, RowLock, Scope, Time, to_json_text};
use crate::error::StoreError;

/// How many entries one statement of an import records; past it, another statement.
const ENTRIES_A_STATEMENT: usize = 200;

impl Store {
    /// Records `places` in the catalog `target` names on behalf of `user_id`, a writer of
    /// the workspace: a place the catalog has already (the same title at the same spot,
    /// [`PlaceKey`]) is counted as existing, and what passes [`CATALOG_MAX_ENTRIES`] as
    /// over the limit. A catalog named by its title is the workspace's first of that
    /// title, or a new one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for a workspace or a catalog that is not there
    /// for the user as a writer, and [`StoreError::Refused`] for a new catalog in a
    /// workspace that has as many as it may.
    pub async fn import_catalog_places(
        &self,
        (workspace_id, user_id): (&str, &str),
        target: &PlacesTarget,
        places: &[CatalogEntryDraft],
        now: i64,
    ) -> Result<PlacesKept, StoreError> {
        self.transaction(async |scope| {
            let (catalog_id, created) =
                hold_target(scope, (workspace_id, user_id), target, now).await?;
            let mut sql = scope
                .sql("SELECT title, lat, lng, maps_url FROM catalog_entries WHERE catalog_id = ");
            sql.bind(Id(&catalog_id))
                .push_bind(" AND org_id = ", scope.org()?);
            let rows = scope.fetch_all(sql).await?;
            let held = u64::try_from(rows.len()).unwrap_or(u64::MAX);
            let mut known: HashSet<PlaceKey> = HashSet::with_capacity(rows.len());
            for row in &rows {
                let at = row.opt_float(1)?.zip(row.opt_float(2)?);
                known.insert(PlaceKey::new(&row.text(0)?, at, &row.text(3)?));
            }
            let mut room = CATALOG_MAX_ENTRIES.saturating_sub(held);
            let (mut existing, mut over_limit) = (0_u32, 0_u32);
            let mut fresh: Vec<&CatalogEntryDraft> = Vec::new();
            // A place is known once it is kept: one past the room, named again, is past
            // it again, never there already.
            for place in places {
                let key = PlaceKey::of_draft(place);
                if known.contains(&key) {
                    existing += 1;
                } else if room == 0 {
                    over_limit += 1;
                } else {
                    known.insert(key);
                    room -= 1;
                    fresh.push(place);
                }
            }
            let on_the_map = fresh
                .iter()
                .filter(|place| place.location.is_some())
                .count();
            let mut added = 0_u32;
            for rows in fresh.chunks(ENTRIES_A_STATEMENT) {
                let at = (workspace_id, catalog_id.as_str(), user_id);
                added += insert_entries(scope, at, rows, now).await?;
            }
            let catalog = read_catalog(scope, workspace_id, &catalog_id).await?;
            Ok(PlacesKept {
                catalog,
                created,
                added,
                placed: u32::try_from(on_the_map).unwrap_or(u32::MAX),
                existing,
                over_limit,
            })
        })
        .await
    }
}

/// Holds the writer and the catalog `target` names, making it where a title names none
/// of the workspace's. Returns the catalog and whether it was made.
async fn hold_target(
    scope: &mut Scope<'_>,
    (workspace_id, user_id): (&str, &str),
    target: &PlacesTarget,
    now: i64,
) -> Result<(String, bool), StoreError> {
    match target {
        PlacesTarget::Catalog(catalog_id) => {
            hold_writer(scope, workspace_id, user_id, RowLock::KeyShare).await?;
            hold_catalog(scope, workspace_id, catalog_id, RowLock::NoKeyUpdate).await?;
            Ok((catalog_id.clone(), false))
        }
        PlacesTarget::Named(new) => {
            // Held as making a catalog holds it: two imports of one title make one catalog.
            hold_writer(scope, workspace_id, user_id, RowLock::NoKeyUpdate).await?;
            let mut sql = scope.sql("SELECT id FROM catalogs WHERE workspace_id = ");
            sql.bind(Id(workspace_id))
                .push_bind(" AND org_id = ", scope.org()?)
                .push_bind(" AND title = ", new.title.as_str())
                .push(" ORDER BY sort_order, created_at, id LIMIT 1");
            if let Some(catalog_id) = scope.first::<String>(sql).await? {
                hold_catalog(scope, workspace_id, &catalog_id, RowLock::NoKeyUpdate).await?;
                return Ok((catalog_id, false));
            }
            let catalog_id = insert_catalog(scope, (workspace_id, user_id), new, now).await?;
            Ok((catalog_id, true))
        }
    }
}

/// Records `rows` in the catalog in one statement. Returns how many went in.
async fn insert_entries(
    scope: &mut Scope<'_>,
    (workspace_id, catalog_id, user_id): (&str, &str, &str),
    rows: &[&CatalogEntryDraft],
    now: i64,
) -> Result<u32, StoreError> {
    debug_assert!(is_id(catalog_id), "the catalog was held: {catalog_id}");
    let mut sql = scope.sql(
        "INSERT INTO catalog_entries (id, workspace_id, catalog_id, created_by, title, \
         subtitle, rating_half, one_liner, notes, experienced_on, tags_json, place_name, \
         region, formatted_address, maps_url, lat, lng, country_code, created_at, \
         updated_at) VALUES ",
    );
    for (index, draft) in rows.iter().enumerate() {
        sql.push(if index == 0 { "(" } else { ", (" })
            .bind(Id(&new_id()))
            .push_bind(", ", Id(workspace_id))
            .push_bind(", ", Id(catalog_id))
            .push_bind(", ", Id(user_id))
            .push_bind(", ", draft.title.as_str())
            .push_bind(", ", draft.subtitle.as_str())
            .push_bind(", ", Param::OptInt(draft.rating_half.map(i64::from)))
            .push_bind(", ", draft.one_liner.as_str())
            .push_bind(", ", draft.notes.as_str())
            .push_bind(", ", draft.experienced_on.as_str())
            .push_bind(", ", Param::Jsonb(to_json_text(&draft.tags)?))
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
    }
    let added = scope.execute(sql).await?;
    Ok(u32::try_from(added).unwrap_or(u32::MAX))
}
