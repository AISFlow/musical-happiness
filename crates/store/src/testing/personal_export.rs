//! What the tests of the member's own download ask of the store beyond what a server
//! asks: the plan PostgreSQL makes of a page of a container's blocks, as the role the
//! server runs as.

use fvoci_model::BlockType;

use crate::Store;
use crate::error::StoreError;
use crate::personal_export::page_sql;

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
        container_id: &str,
        block_type: BlockType,
        after: (i64, &str),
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
            let sql = page_sql(
                scope,
                container_id,
                block_type,
                Some(after),
                limit,
                i64::MAX,
            );
            scope.all(sql.explained()).await
        })
        .await
    }
}
