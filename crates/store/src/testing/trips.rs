//! What the tests of trips ask of the store beyond what a server asks: how the trip is
//! read.

use crate::Store;
use crate::error::StoreError;
use crate::trips::{notes_sql, read_trip_sql};

impl Store {
    /// The plans of the two statements that read the trip `trip_id` whole, as they ran
    /// (`EXPLAIN (ANALYZE, BUFFERS)`) where PostgreSQL is not to scan a table whole
    /// (`enable_seqscan` off): the lines of their plans. A table read whole all the same
    /// has no index for what a statement asks of it.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn plan_of_the_trip_read(&self, trip_id: &str) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let off = scope.sql_unchecked("SET LOCAL enable_seqscan = off");
            scope.execute(off).await?;
            let mut lines: Vec<String> = Vec::new();
            for sql in [read_trip_sql(scope, trip_id)?, notes_sql(scope, trip_id)?] {
                let plan: Vec<String> = scope.all(sql.explained()).await?;
                lines.extend(plan);
            }
            Ok(lines)
        })
        .await
    }
}
