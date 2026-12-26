//! What the tests of the automations of boards ask of the store beyond what a server
//! asks: what the rules cost a write.

use fvoci_model::{BlockPatch, JsonMapRef, PropertyChanges};

use crate::Store;
use crate::blocks;
use crate::board_automations::{self, rows};
use crate::body_versions::BodyWrite;
use crate::db::Scope;
use crate::error::StoreError;
use crate::notification_noting::Telling;

/// How many times the table of rules was read in the transaction so far: by a
/// sequential scan, and by an index.
async fn scans_of_rules(scope: &mut Scope<'_>) -> Result<(i64, i64), StoreError> {
    let sql = scope.sql_unchecked(
        "SELECT COALESCE(sum(seq_scan), 0)::bigint, COALESCE(sum(idx_scan), 0)::bigint \
         FROM pg_stat_xact_user_tables WHERE relname = 'board_automations'",
    );
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok((row.int(0)?, row.int(1)?)),
        None => Ok((0, 0)),
    }
}

impl Store {
    /// Sweeps the deadlines reached at `now` as [`Store::fire_due_automations`] does,
    /// running `between` once the cards are chosen and before any is settled: what a
    /// write does to a card in that time.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn fire_due_automations_after(
        &self,
        now: i64,
        between: impl AsyncFnOnce(),
    ) -> Result<Vec<board_automations::DueFired>, StoreError> {
        let chosen = self.choose_due(now).await?;
        between().await;
        self.settle_chosen(chosen, now).await
    }

    /// Sets `values` among the values of the card `card_id` as a person's write does,
    /// settling the rules of its board, and answers how many times that read the table
    /// of rules, by a sequential scan and by an index, as PostgreSQL counted them in the
    /// transaction (`pg_stat_xact_user_tables`).
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn rule_scans_of_a_write(
        &self,
        card_id: &str,
        values: impl Into<JsonMapRef<'_>>,
        user_id: &str,
    ) -> Result<(i64, i64), StoreError> {
        let patch = BlockPatch {
            property_changes: PropertyChanges {
                updated: values.into().into(),
                ..PropertyChanges::default()
            },
            ..BlockPatch::default()
        };
        self.transaction(async |scope| {
            let (seq, idx) = scans_of_rules(scope).await?;
            blocks::patch_block(
                scope,
                card_id,
                &patch,
                user_id,
                BodyWrite::Whole,
                Telling::of(scope),
            )
            .await?;
            board_automations::settle_written(scope, &mut []).await?;
            let (seq_after, idx_after) = scans_of_rules(scope).await?;
            Ok((seq_after - seq, idx_after - idx))
        })
        .await
    }

    /// The plan PostgreSQL makes of the one query of rules a write asks, where it is not
    /// to scan the table whole (`enable_seqscan` off): the lines of its `EXPLAIN`.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn plan_of_the_rules_query(&self, board_id: &str) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let off = scope.sql_unchecked("SET LOCAL enable_seqscan = off");
            scope.execute(off).await?;
            let sql = rows::rules_running_sql(scope, board_id).explained();
            scope.all(sql).await
        })
        .await
    }

    /// The cards the sweep of the board `board_id` at `now` chooses, by identifier: those
    /// whose deadline a rule has reached and not taken, as the sweep's SQL keys what the
    /// rules took.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn due_candidates(
        &self,
        board_id: &str,
        now: i64,
    ) -> Result<Vec<String>, StoreError> {
        self.with_conn(async |scope| {
            let Some(sql) =
                board_automations::due::candidates_sql(scope, board_id, now, None).await?
            else {
                return Ok(Vec::new());
            };
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| row.id(0))
                .collect()
        })
        .await
    }

    /// The plan of the sweep's query of the cards of the board `board_id` at `now`, as
    /// it ran (`EXPLAIN (ANALYZE, BUFFERS)`): the lines of its plan.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn plan_of_the_due_candidates(
        &self,
        board_id: &str,
        now: i64,
    ) -> Result<Vec<String>, StoreError> {
        self.with_conn(async |scope| {
            match board_automations::due::candidates_sql(scope, board_id, now, None).await? {
                Some(sql) => scope.all(sql.explained()).await,
                None => Ok(Vec::new()),
            }
        })
        .await
    }
}
