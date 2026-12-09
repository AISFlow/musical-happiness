//! The columns a catalog and an entry are read by, and their decoding.

use fvoci_model::catalog::{Catalog, CatalogCategory, CatalogCover, CatalogEntry, CoverImageType};

use crate::db::{FromRow, Row};
use crate::error::StoreError;

/// The columns of a catalog `c` and the counts `k` of its entries.
pub(super) const CATALOG_COLUMNS: &str = "c.id, c.workspace_id, c.created_by, c.title, c.icon, \
    c.category, c.description, c.sort_order, k.entries, k.placed, c.created_at, c.updated_at";

/// The count of a catalog's entries, and of those on the map, joined as `k` to a
/// catalog `c`.
pub(super) const CATALOG_COUNTS: &str = " LEFT JOIN LATERAL (SELECT count(*) AS entries, \
    count(*) FILTER (WHERE e.lat IS NOT NULL) AS placed FROM catalog_entries AS e \
    WHERE e.catalog_id = c.id AND e.org_id = c.org_id) AS k ON true";

/// The columns of an entry `e`.
pub(super) const ENTRY_COLUMNS: &str = "e.id, e.workspace_id, e.catalog_id, e.created_by, \
    e.title, e.subtitle, CAST(e.rating_half AS BIGINT), e.one_liner, e.notes, \
    e.experienced_on, e.tags_json, e.cover_blob_id, e.cover_content_type, e.place_name, \
    e.region, e.formatted_address, e.maps_url, e.lat, e.lng, e.country_code, e.created_at, \
    e.updated_at";

/// A count read from the database, which is never negative.
pub(super) fn count(value: i64, column: &'static str) -> Result<u64, StoreError> {
    u64::try_from(value).map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("negative count {value}"),
    })
}

impl FromRow for Catalog {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let category =
            row.text(5)?
                .parse::<CatalogCategory>()
                .map_err(|error| StoreError::Corrupt {
                    column: "catalogs.category",
                    reason: error.to_string(),
                })?;
        Ok(Self {
            id: row.id(0)?,
            workspace_id: row.id(1)?,
            created_by: row.id(2)?,
            title: row.text(3)?,
            icon: row.text(4)?,
            category,
            description: row.text(6)?,
            sort_order: row.int(7)?,
            entry_count: count(row.int(8)?, "catalogs.entries")?,
            placed_count: count(row.int(9)?, "catalogs.placed")?,
            created_at: row.time(10)?,
            updated_at: row.time(11)?,
        })
    }
}

impl FromRow for CatalogEntry {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let rating_half = row
            .opt_int(6)?
            .map(|rating| {
                u8::try_from(rating).map_err(|_| StoreError::Corrupt {
                    column: "catalog_entries.rating_half",
                    reason: format!("{rating} is no rating"),
                })
            })
            .transpose()?;
        let tags: Vec<String> = serde_json::from_value(row.json(10, "catalog_entries.tags_json")?)
            .map_err(|error| StoreError::Corrupt {
                column: "catalog_entries.tags_json",
                reason: error.to_string(),
            })?;
        Ok(Self {
            id: row.id(0)?,
            workspace_id: row.id(1)?,
            catalog_id: row.id(2)?,
            created_by: row.id(3)?,
            title: row.text(4)?,
            subtitle: row.text(5)?,
            rating_half,
            one_liner: row.text(7)?,
            notes: row.text(8)?,
            experienced_on: row.text(9)?,
            tags,
            cover: cover_of(row)?,
            place_name: row.text(13)?,
            region: row.text(14)?,
            formatted_address: row.text(15)?,
            maps_url: row.text(16)?,
            lat: row.opt_float(17)?,
            lng: row.opt_float(18)?,
            country_code: row.opt_text(19)?,
            created_at: row.time(20)?,
            updated_at: row.time(21)?,
        })
    }
}

/// The cover of the entry `row` reads, by its blob and format.
fn cover_of(row: &Row) -> Result<Option<CatalogCover>, StoreError> {
    let (Some(version), Some(mime)) = (row.opt_id(11)?, row.opt_text(12)?) else {
        return Ok(None);
    };
    let content_type =
        CoverImageType::from_content_type(&mime).ok_or_else(|| StoreError::Corrupt {
            column: "catalog_entries.cover_content_type",
            reason: format!("{mime} is no cover format"),
        })?;
    Ok(Some(CatalogCover {
        content_type,
        version,
    }))
}
