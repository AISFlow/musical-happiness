//! Lab Citation Backlinks: the citations of a library item or a file that the caller may
//! read, and how many each item has.

use std::collections::HashMap;

use fvoci_model::dav::library_item::{ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::paper::PaperBacklinkView;

use crate::Store;
use crate::db::Id;
use crate::error::StoreError;
use crate::paper::items::decode_backlink_row;

/// The citations on the blocks of live boards and wikis: no diary is read, and no
/// container of a workspace that is gone.
const CITING: &str = " FROM paper_citations AS pc \
     JOIN containers AS c ON c.org_id = pc.org_id AND c.id = pc.container_id \
     JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id \
     JOIN blocks AS b ON b.org_id = pc.org_id AND b.id = pc.block_id \
     WHERE w.deleted_at IS NULL AND c.kind IN ('board', 'wiki') AND ";

impl Store {
    /// Lists Lab Citation Backlinks restricted to live non-diary containers in `readable_container_ids`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn list_paper_backlinks(
        &self,
        item_ref: Option<(&str, ZoteroLibraryId, &ZoteroItemKey)>,
        dav_node_id: Option<&str>,
        readable_container_ids: &[String],
    ) -> Result<Vec<PaperBacklinkView>, StoreError> {
        if readable_container_ids.is_empty() || (item_ref.is_none() && dav_node_id.is_none()) {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT pc.id, c.workspace_id, c.id, c.title, b.id, b.title, \
                 pc.target_kind, pc.page_number::bigint, pc.quote, pc.created_at",
                CITING,
                "pc.container_id IN (",
            ]);
            sql.bind_list(readable_container_ids.iter().map(|id| Id(id)))
                .push_bind(") AND pc.org_id = ", scope.org()?)
                .push(" AND (");
            if let Some((owner_id, lib_id, item_key)) = item_ref {
                sql.push_bind("(pc.item_owner_id = ", Id(owner_id))
                    .push_bind(" AND pc.item_library_id = ", lib_id.to_string())
                    .push_bind(" AND pc.item_key = ", item_key.as_str())
                    .push(")");
                if let Some(nid) = dav_node_id {
                    sql.push_bind(" OR pc.dav_node_id = ", Id(nid));
                }
            } else if let Some(nid) = dav_node_id {
                sql.push_bind("pc.dav_node_id = ", Id(nid));
            }
            sql.push(") ORDER BY pc.created_at DESC, pc.id DESC LIMIT 200");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(decode_backlink_row)
                .collect()
        })
        .await
    }

    /// Counts readable backlinks grouped by `(item_owner_id, item_library_id, item_key)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn count_paper_backlinks_by_item(
        &self,
        readable_container_ids: &[String],
    ) -> Result<HashMap<(String, String, String), u32>, StoreError> {
        if readable_container_ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT pc.item_owner_id, pc.item_library_id, pc.item_key, count(*)::bigint",
                CITING,
                "pc.item_key IS NOT NULL AND pc.container_id IN (",
            ]);
            sql.bind_list(readable_container_ids.iter().map(|id| Id(id)))
                .push_bind(") AND pc.org_id = ", scope.org()?)
                .push(" GROUP BY pc.item_owner_id, pc.item_library_id, pc.item_key");
            scope
                .fetch_all(sql)
                .await?
                .into_iter()
                .map(|row| {
                    let cnt = u32::try_from(row.int(3)?.max(0)).unwrap_or(u32::MAX);
                    Ok(((row.id(0)?, row.text(1)?, row.text(2)?), cnt))
                })
                .collect()
        })
        .await
    }
}
