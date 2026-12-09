//! What the tests of the questions of the notes ask of the store beyond what a server
//! asks: the plans PostgreSQL makes of them, as the role the server runs as, whose wall
//! between organizations holds them.

use fvoci_model::knowledge::NoteQuery;

use crate::Store;
use crate::error::StoreError;
use crate::pages::notes::{alias_search_sql, note_query_sql};

impl Store {
    /// The plan of the question `query` of the wikis `wiki_ids` of the workspace, as it
    /// ran where the tables are not to be scanned whole (`enable_seqscan` off): the
    /// lines of its `EXPLAIN (ANALYZE, BUFFERS)`.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn plan_of_the_note_query(
        &self,
        workspace_id: &str,
        wiki_ids: &[&str],
        query: &NoteQuery,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let off = scope.sql_unchecked("SET LOCAL enable_seqscan = off");
            scope.execute(off).await?;
            let sql = note_query_sql(scope, workspace_id, wiki_ids, query)?.explained();
            scope.all(sql).await
        })
        .await
    }

    /// The plan of a search of the other names of the pages for `words`, as
    /// [`Store::plan_of_the_note_query`] gives one.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn plan_of_the_alias_search(
        &self,
        workspace_id: &str,
        wiki_ids: &[&str],
        words: &[String],
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let off = scope.sql_unchecked("SET LOCAL enable_seqscan = off");
            scope.execute(off).await?;
            let sql = alias_search_sql(scope, workspace_id, wiki_ids, words, 20).explained();
            scope.all(sql).await
        })
        .await
    }
}
