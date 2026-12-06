//! The outbox's upkeep: what the drain's rest and the metrics read of it, and its
//! retention.

use fvoci_model::{MailKind, MailLane, MailOutcome};

use super::{lane_of, parse, push_outcome};
use crate::Store;
use crate::db::{RowLock, Time};
use crate::error::StoreError;

/// The messages that wait, in one lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneDepth {
    /// The lane.
    pub lane: MailLane,
    /// Messages without an outcome: due, waiting for another attempt, or being sent.
    pub waiting: i64,
    /// When the earliest of them that is due became so, if one is.
    pub oldest_due: Option<i64>,
}

/// What one pruning of the outbox did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrunedMail {
    /// Rows with an outcome that went, addresses and all.
    pub removed: u64,
    /// Messages that waited past the retention without an outcome, given up now, by
    /// kind.
    pub given_up: Vec<MailKind>,
}

/// The most rows one pass of [`Store::prune_mail_outbox`] deletes in a transaction.
const PRUNE_BATCH: i64 = 1000;

impl Store {
    /// When the next message that waits is due, if one waits: one that is leased
    /// once its lease runs out, as one whose server stopped writing it is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn next_mail_due(&self) -> Result<Option<i64>, StoreError> {
        self.with_conn(async |scope| {
            let sql = scope.sql(
                "SELECT min(GREATEST(not_before, COALESCE(leased_until, not_before))) \
                 FROM mail_outbox WHERE outcome IS NULL",
            );
            match scope.fetch_optional(sql).await? {
                Some(row) => row.opt_time(0),
                None => Ok(None),
            }
        })
        .await
    }

    /// The messages that wait in each lane at `now`, for the metrics; a lane none waits
    /// in is left out.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn mail_outbox_depth(&self, now: i64) -> Result<Vec<LaneDepth>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope
                .sql("SELECT lane::bigint, count(*), min(not_before) FILTER (WHERE not_before <= ");
            sql.bind(Time(now))
                .push(") FROM mail_outbox WHERE outcome IS NULL GROUP BY lane ORDER BY lane");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| {
                    Ok(LaneDepth {
                        lane: lane_of(row.int(0)?)?,
                        waiting: row.int(1)?,
                        oldest_due: row.opt_time(2)?,
                    })
                })
                .collect()
        })
        .await
    }

    /// Removes the messages whose outcome was written before `before`, addresses and
    /// all, and gives up, at `now`, those queued before it that still have none and no
    /// lease that runs (one that ran out goes with it): the retention of
    /// `mail_outbox_retention_days`. A thousand rows a transaction, the oldest first and
    /// found by their outcome's time, passing over one another transaction holds.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; what went before stays
    /// gone.
    pub async fn prune_mail_outbox(&self, before: i64, now: i64) -> Result<PrunedMail, StoreError> {
        let mut pruned = PrunedMail::default();
        loop {
            let removed = self
                .with_write_conn(async |scope| {
                    // `ARRAY(…)` is read first, so the rows are found by their keys
                    // rather than by a scan of the table that joins them.
                    let mut sql = scope.sql(
                        "DELETE FROM mail_outbox WHERE id = ANY(ARRAY(SELECT id FROM \
                         mail_outbox WHERE outcome IS NOT NULL AND outcome_at < ",
                    );
                    sql.bind(Time(before))
                        .push_bind(" ORDER BY outcome_at LIMIT ", PRUNE_BATCH);
                    sql.push_lock(scope.skipping_held(RowLock::Update));
                    sql.push("))");
                    scope.execute(sql).await
                })
                .await?;
            pruned.removed += removed;
            if removed < PRUNE_BATCH.unsigned_abs() {
                break;
            }
        }
        let given_up = self
            .with_write_conn(async |scope| {
                let mut sql = scope.sql("UPDATE mail_outbox SET ");
                push_outcome(&mut sql, MailOutcome::GivenUp, now);
                sql.push_bind(" WHERE outcome IS NULL AND created_at < ", Time(before))
                    .push_bind(" AND (leased_until IS NULL OR leased_until <= ", Time(now))
                    .push(") RETURNING kind");
                scope.fetch_all(sql).await
            })
            .await?;
        pruned.given_up = given_up
            .iter()
            .map(|row| parse(&row.text(0)?))
            .collect::<Result<_, StoreError>>()?;
        Ok(pruned)
    }
}
