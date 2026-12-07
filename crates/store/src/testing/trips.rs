//! What the tests of trips ask of the store beyond what a server asks: how the trip is
//! read.

use crate::Store;
use crate::error::StoreError;
use crate::trips::read_trip_sql;

impl Store {
    /// The plan of the one statement that reads the trip `trip_id` whole, as it ran
    /// (`EXPLAIN (ANALYZE, BUFFERS)`) where PostgreSQL is not to scan a table whole
    /// (`enable_seqscan` off): the lines of its plan. A table read whole all the same
    /// has no index for what the statement asks of it.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn plan_of_the_trip_read(&self, trip_id: &str) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let off = scope.sql_unchecked("SET LOCAL enable_seqscan = off");
            scope.execute(off).await?;
            let sql = read_trip_sql(scope, trip_id)?.explained();
            scope.all(sql).await
        })
        .await
    }
}
