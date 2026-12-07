//! The outbox's upkeep: what the drain's rest and the metrics read of it, and its
//! retention.

use std::collections::BTreeMap;

use fvoci_model::{MailKind, MailLane, MailOutcome};

use super::{parse, push_outcome};
use crate::Store;
use crate::db::{Id, RowLock, Time};
use crate::error::StoreError;
use crate::server_lock::{ServerFence, push_fence};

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
    /// Messages that waited past the retention without an outcome, given up now, counted
    /// by kind.
    pub given_up: BTreeMap<MailKind, u64>,
    /// Whether the batch filled its limit, so another batch may remain.
    pub more: bool,
}

/// The most rows one pass of [`Store::prune_mail_outbox_batch`] deletes or gives up in a
/// transaction.
const PRUNE_BATCH: i64 = 1000;

/// The lane the store keeps as `number`.
fn lane_of(number: i64) -> Result<MailLane, StoreError> {
    [MailLane::Recovery, MailLane::Invitations, MailLane::Notices]
        .into_iter()
        .find(|lane| i64::from(lane.number()) == number)
        .ok_or_else(|| StoreError::Schema(format!("no mail lane {number}")))
}

impl Store {
    /// When the next message that waits in `lanes`, passing over `passing`, is due, if
    /// one waits: one that is leased once its lease runs out, as one whose server
    /// stopped writing it is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn next_mail_due(
        &self,
        lanes: &[MailLane],
        passing: &[String],
    ) -> Result<Option<i64>, StoreError> {
        if lanes.is_empty() {
            return Ok(None);
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT min(GREATEST(not_before, COALESCE(leased_until, not_before))) \
                 FROM mail_outbox WHERE outcome IS NULL AND lane IN (",
            );
            sql.bind_list(lanes.iter().map(|lane| i64::from(lane.number())))
                .push(")");
            if !passing.is_empty() {
                sql.push(" AND id NOT IN (")
                    .bind_list(passing.iter().map(|id| Id(id)))
                    .push(")");
            }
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

    /// One batch of [`Store::prune_mail_outbox`]: deletes up to a thousand rows whose
    /// outcome was written before `before`, or, once fewer than that are left, gives up
    /// to a thousand rows queued before `before` that still have no outcome and no
    /// running lease at `now`, skipping rows held by another transaction and only while
    /// the lock `fence` proves is still held.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn prune_mail_outbox_batch(
        &self,
        fence: &ServerFence,
        before: i64,
        now: i64,
    ) -> Result<PrunedMail, StoreError> {
        let batch_limit = PRUNE_BATCH.unsigned_abs();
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
                sql.push(")) AND");
                push_fence(&mut sql, fence);
                scope.execute(sql).await
            })
            .await?;
        if removed >= batch_limit {
            return Ok(PrunedMail {
                removed,
                given_up: BTreeMap::new(),
                more: true,
            });
        }
        let given_up_rows = self
            .with_write_conn(async |scope| {
                let mut sql = scope.sql("UPDATE mail_outbox SET ");
                push_outcome(&mut sql, MailOutcome::GivenUp, now);
                sql.push(
                    ", recipient = CASE WHEN kind = 'edu_verification' THEN '' ELSE recipient END",
                )
                .push_bind(
                    " WHERE id = ANY(ARRAY(SELECT id FROM mail_outbox \
                     WHERE outcome IS NULL AND created_at < ",
                    Time(before),
                )
                .push_bind(" AND (leased_until IS NULL OR leased_until <= ", Time(now))
                .push_bind(") ORDER BY created_at, id LIMIT ", PRUNE_BATCH);
                sql.push_lock(scope.skipping_held(RowLock::Update));
                sql.push(")) AND");
                push_fence(&mut sql, fence);
                sql.push(" RETURNING kind");
                scope.fetch_all(sql).await
            })
            .await?;
        let more = u64::try_from(given_up_rows.len()).unwrap_or(0) >= batch_limit;
        let mut given_up = BTreeMap::new();
        for row in &given_up_rows {
            let kind: MailKind = parse(&row.text(0)?)?;
            *given_up.entry(kind).or_insert(0) += 1;
        }
        Ok(PrunedMail {
            removed,
            given_up,
            more,
        })
    }

    /// Removes the messages whose outcome was written before `before`, addresses and
    /// all, and gives up, at `now`, those queued before it that still have none and no
    /// lease that runs (one that ran out goes with it): the retention of
    /// `mail_outbox_retention_days`, only while the lock `fence` proves is still held.
    /// A thousand rows a transaction, passing over one another transaction holds.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; what went before stays
    /// gone.
    pub async fn prune_mail_outbox(
        &self,
        fence: &ServerFence,
        before: i64,
        now: i64,
    ) -> Result<PrunedMail, StoreError> {
        let mut pruned = PrunedMail::default();
        loop {
            let batch = self.prune_mail_outbox_batch(fence, before, now).await?;
            pruned.removed += batch.removed;
            for (kind, count) in batch.given_up {
                *pruned.given_up.entry(kind).or_insert(0) += count;
            }
            if !batch.more {
                break;
            }
        }
        Ok(pruned)
    }
}
