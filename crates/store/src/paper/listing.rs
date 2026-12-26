//! The items of a library a member sees, of one scope: a page of them with the count of
//! them all, for the list, and as many as one file holds, for an export.

use fvoci_model::paper::PaperScope;

use super::items::{VISIBLE_SELECT, VisibleLibraryItemRow, push_item_visible_sql};
use crate::Store;
use crate::db::{Id, Sql};
use crate::error::StoreError;

/// The most items one export reads.
pub const MAX_EXPORT_ITEMS: i64 = 1_000;

/// The order of both, up to the number of items read: the last changed first, and no two
/// items tie, so that no item is on two pages and a library is exported in one order.
const NEWEST_FIRST: &str =
    " ORDER BY li.updated_at DESC, li.library_id, li.item_key, li.owner_id LIMIT ";

fn push_scope_where(sql: &mut Sql, caller_id: &str, workspace_id: &str, scope_filter: PaperScope) {
    match scope_filter {
        PaperScope::All => push_item_visible_sql(sql, caller_id, workspace_id),
        PaperScope::Mine => {
            sql.push_bind("(li.owner_id = ", Id(caller_id))
                .push_bind(
                    " AND (li.visibility = 'owner' OR li.workspace_id = ",
                    Id(workspace_id),
                )
                .push("))");
        }
        PaperScope::Shared => {
            sql.push_bind(
                "(li.visibility = 'workspace' AND li.workspace_id = ",
                Id(workspace_id),
            )
            .push(")");
        }
    }
}

impl Store {
    /// Lists library items visible to `caller_id` within `workspace_id`, filtered by `scope_filter`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn list_visible_library_items(
        &self,
        caller_id: &str,
        workspace_id: &str,
        scope_filter: PaperScope,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<VisibleLibraryItemRow>, i64), StoreError> {
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut count_sql =
                scope.sql("SELECT count(*)::bigint FROM library_items AS li WHERE li.org_id = ");
            count_sql.bind(org.clone()).push(" AND ");
            push_scope_where(&mut count_sql, caller_id, workspace_id, scope_filter);
            let total: i64 = scope.first(count_sql).await?.unwrap_or(0);

            let mut sql = scope.sql([VISIBLE_SELECT, "WHERE li.org_id = "]);
            sql.bind(org).push(" AND ");
            push_scope_where(&mut sql, caller_id, workspace_id, scope_filter);
            sql.push_bind(NEWEST_FIRST, limit.clamp(1, 200))
                .push_bind(" OFFSET ", offset.max(0));
            let rows = scope.all(sql).await?;
            Ok((rows, total))
        })
        .await
    }

    /// The items of `scope_filter` visible to `caller_id` within `workspace_id`, the last
    /// changed first, at most [`MAX_EXPORT_ITEMS`]: what an export writes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn library_items_to_export(
        &self,
        caller_id: &str,
        workspace_id: &str,
        scope_filter: PaperScope,
    ) -> Result<Vec<VisibleLibraryItemRow>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([VISIBLE_SELECT, "WHERE li.org_id = "]);
            sql.bind(scope.org()?).push(" AND ");
            push_scope_where(&mut sql, caller_id, workspace_id, scope_filter);
            sql.push_bind(NEWEST_FIRST, MAX_EXPORT_ITEMS);
            scope.all(sql).await
        })
        .await
    }
}
