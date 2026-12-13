//! What the tests of the member's own download ask of the store beyond what a server
//! asks: the plan PostgreSQL makes of a page of a container's blocks, as the role the
//! server runs as.

use crate::Store;
use crate::error::StoreError;
use crate::personal_export::{MadeAt, OwnBlocks, TrashedAt, page_sql, trashed_page_sql};

impl Store {
    /// The plan of the page of [`Store::blocks_for_container_page`] after `after`, as it
    /// ran where PostgreSQL is to read the blocks through an index in their order
    /// (`enable_seqscan`, `enable_bitmapscan` and `enable_sort` off): the lines of its
    /// `EXPLAIN (ANALYZE, BUFFERS)`.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn plan_of_a_block_page(
        &self,
        blocks: OwnBlocks<'_>,
        after: &MadeAt,
        limit: i64,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            for off in [
                "SET LOCAL enable_seqscan = off",
                "SET LOCAL enable_bitmapscan = off",
                "SET LOCAL enable_sort = off",
            ] {
                let off = scope.sql_unchecked(off);
                scope.execute(off).await?;
            }
            let sql = page_sql(scope, blocks, Some(after), limit, i64::MAX);
            scope.all(sql.explained()).await
        })
        .await
    }

    /// The plan of the page of [`Store::own_trashed_blocks_page`] after `after`, with
    /// sequential scans, bitmap scans and sorts disabled so PostgreSQL must serve the
    /// query directly through `deleted_blocks_container_type_deleted_at_idx`.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn plan_of_a_trashed_block_page(
        &self,
        blocks: OwnBlocks<'_>,
        after: &TrashedAt,
        limit: i64,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            for off in [
                "SET LOCAL enable_seqscan = off",
                "SET LOCAL enable_bitmapscan = off",
                "SET LOCAL enable_sort = off",
            ] {
                let off = scope.sql_unchecked(off);
                scope.execute(off).await?;
            }
            let sql = trashed_page_sql(scope, blocks, Some(after), limit, i64::MAX);
            scope.all(sql.explained()).await
        })
        .await
    }
}
