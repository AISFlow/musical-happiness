//! The deliveries of the webhooks (`webhook_deliveries`, noted by
//! [`crate::webhook_outbox`]): claimed by the server that holds the lock, posted, and
//! settled; read and asked again by the organization's administrators.
//!
//! A claim moves a row's `due_at` past the time its post may take, counts the attempt
//! and takes the row's next `claim`, in a transaction of its own that skips the rows
//! another claim holds: a server that stops between the claim and the settling leaves
//! the row due again once that time is past, and it is posted again under the same
//! event identifier. An attempt is settled only under the claim it was made under: a
//! row claimed again, or asked for again by an administrator while it was posted, has
//! moved on, and the late settling changes nothing.
//!
//! Settling holds the endpoint's row before the delivery's, in the order a deletion of
//! the endpoint takes them (its row, then its deliveries with it), so that the two wait
//! for each other rather than deadlock. A settled row is kept
//! `webhook_retention_days` from when it was settled (`settled_at`); the rows of an
//! endpoint that is off, which nothing settles, from when they were noted.
//!
//! An endpoint whose attempts fail [`DeliveryLimits::disable_after`] times in a row is
//! turned off by the server, in the transaction that settles the last of them, and each
//! administrator of its organization is noted to be told (`webhook_disabled`).

use fvoci_model::{NotificationKind, OrgRole, WebhookDelivery, WebhookDeliveryError, WebhookEvent};

use crate::Store;
use crate::db::{Id, Param, RowLock, Scope, Time};
use crate::error::StoreError;

mod rows;

use rows::error_word;

/// The columns of a claimed row, as [`ClaimedDelivery::from_row`] reads them.
const CLAIMED_COLUMNS: &str = "d.org_id, d.endpoint_id, d.event_id, d.event_type, \
     d.workspace_id, d.board_id, d.card_id, d.comment_id, d.form_id, d.member_id, \
     d.member_role, d.actor_id, d.created_at, d.attempts, d.claim, e.url, \
     e.secret_sealed";

/// The columns of a row of the log, as [`WebhookDelivery::from_row`] reads them.
const LOG_COLUMNS: &str = "event_id, event_type, created_at, state, attempts, due_at, \
     last_attempt_at, last_status, last_latency_ms, last_error, delivered_at";

/// How many settled rows one statement of the retention deletes.
const PURGE_BATCH: i64 = 1000;

/// A row the drain claimed: what to post, where, and with which secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedDelivery {
    /// The organization.
    pub org_id: String,
    /// The endpoint.
    pub endpoint_id: String,
    /// Where to post.
    pub url: String,
    /// The endpoint's secret, sealed.
    pub secret_sealed: String,
    /// The attempt this is: 1 for the first.
    pub attempt: i64,
    /// The claim it was made under: the attempt is settled only while it is the row's.
    pub claim: i64,
    /// What is posted.
    pub event: WebhookEvent,
}

/// How an attempt went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attempt {
    /// When it ended.
    pub at: i64,
    /// How long it took, in milliseconds.
    pub latency_ms: i64,
    /// The status the endpoint answered; `None` where it gave none.
    pub status: Option<u16>,
    /// Why it failed; `None` if the endpoint took it (2xx).
    pub error: Option<WebhookDeliveryError>,
}

/// The bounds of the deliveries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeliveryLimits {
    /// How many times a delivery is attempted before it fails for good.
    pub max_attempts: i64,
    /// How many attempts to an endpoint fail in a row before it is turned off.
    pub disable_after: i64,
}

/// What came of settling an attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// The row was settled as the attempt went.
    Done,
    /// The row was settled, and its endpoint turned off for its failures.
    EndpointDisabled,
    /// Nothing: the row was asked again, or deleted, meanwhile.
    Stale,
}

/// What came of asking for a delivery again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redelivery {
    /// It is due now.
    Queued,
    /// The endpoint has no such delivery.
    NotFound,
    /// The endpoint is turned off: nothing is posted to it.
    EndpointDisabled,
}

impl Store {
    /// Claims up to `limit` rows that are due at `now`, of endpoints that are on, the
    /// longest due first, and makes each due again at `lease_until`: for the handle of
    /// the server's drain, which reaches every organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails, and
    /// [`StoreError::Corrupt`] for a row that does not read as an event.
    pub async fn claim_webhook_deliveries(
        &self,
        now: i64,
        lease_until: i64,
        limit: i64,
    ) -> Result<Vec<ClaimedDelivery>, StoreError> {
        self.transaction(async |scope| {
            let skip_held = scope.skipping_held(RowLock::Update);
            let mut sql = scope.sql("UPDATE webhook_deliveries AS d SET due_at = ");
            sql.bind(Time(lease_until))
                .push_bind(", last_attempt_at = ", Time(now))
                .push(
                    ", attempts = d.attempts + 1, claim = d.claim + 1 \
                     FROM webhook_endpoints AS e \
                     WHERE e.org_id = d.org_id AND e.id = d.endpoint_id \
                     AND (d.org_id, d.endpoint_id, d.event_id) IN (\
                     SELECT org_id, endpoint_id, event_id FROM webhook_deliveries AS q \
                     WHERE q.state = 'pending' AND q.due_at <= ",
                )
                .bind(Time(now))
                .push(
                    " AND EXISTS (SELECT 1 FROM webhook_endpoints AS on_e \
                     WHERE on_e.org_id = q.org_id AND on_e.id = q.endpoint_id \
                     AND on_e.enabled) ORDER BY q.due_at, q.org_id, q.endpoint_id LIMIT ",
                )
                .bind(limit)
                .push_lock(skip_held)
                .push([") RETURNING ", CLAIMED_COLUMNS]);
            scope.all(sql).await
        })
        .await
    }

    /// Settles the attempt `claimed` as `attempt` says: delivered, due again at
    /// `retry_at`, or failed for good past [`DeliveryLimits::max_attempts`]. Counts the
    /// endpoint's failures in a row, and turns it off past
    /// [`DeliveryLimits::disable_after`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is settled then.
    pub async fn settle_webhook_delivery(
        &self,
        claimed: &ClaimedDelivery,
        attempt: Attempt,
        retry_at: i64,
        limits: DeliveryLimits,
    ) -> Result<Settled, StoreError> {
        let settled = self
            .transaction(async |scope| {
                let Some((failures, enabled)) = count_failures(scope, claimed, attempt).await?
                else {
                    return Ok(Settled::Stale);
                };
                if !settle_row(scope, claimed, attempt, retry_at, limits).await? {
                    // Claimed or asked for again since the endpoint was counted: the
                    // count goes back with the transaction.
                    return Err(StoreError::NoRows);
                }
                if attempt.error.is_none() || !enabled || failures < limits.disable_after {
                    return Ok(Settled::Done);
                }
                turn_off(scope, claimed, attempt.at).await?;
                Ok(Settled::EndpointDisabled)
            })
            .await;
        match settled {
            Err(StoreError::NoRows) => Ok(Settled::Stale),
            settled => settled,
        }
    }

    /// Deletes up to a batch of the rows settled before `before`, and up to a batch of
    /// the rows of endpoints that are off noted before it, which nothing settles: for
    /// the drain's retention. Returns how many went.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn purge_webhook_deliveries(&self, before: i64) -> Result<u64, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql(
                "DELETE FROM webhook_deliveries WHERE (org_id, endpoint_id, event_id) IN \
                 (SELECT org_id, endpoint_id, event_id FROM webhook_deliveries \
                 WHERE settled_at < ",
            );
            sql.bind(Time(before))
                .push_bind(" ORDER BY settled_at LIMIT ", PURGE_BATCH)
                .push(")");
            let settled = scope.execute(sql).await?;
            let mut sql = scope.sql(
                "DELETE FROM webhook_deliveries WHERE (org_id, endpoint_id, event_id) IN \
                 (SELECT d.org_id, d.endpoint_id, d.event_id FROM webhook_endpoints AS e \
                 JOIN webhook_deliveries AS d ON d.org_id = e.org_id AND d.endpoint_id = e.id \
                 WHERE NOT e.enabled AND d.state = 'pending' AND d.created_at < ",
            );
            sql.bind(Time(before))
                .push_bind(" ORDER BY d.created_at LIMIT ", PURGE_BATCH)
                .push(")");
            Ok(settled + scope.execute(sql).await?)
        })
        .await
    }

    /// Notes a test of the endpoint `endpoint_id` of the handle's organization, as the
    /// event `event_id`, due now. Returns when it was noted, which its posts say;
    /// `None` for an endpoint that is off, or none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn note_webhook_test(
        &self,
        endpoint_id: &str,
        event_id: &str,
    ) -> Result<Option<i64>, StoreError> {
        self.with_write_conn(async |scope| {
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO webhook_deliveries (org_id, endpoint_id, event_id, event_type, \
                 created_at, due_at) SELECT org_id, id, ",
            );
            sql.bind(Id(event_id))
                .push_bind(", ", "webhook.test")
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push_bind(" FROM webhook_endpoints WHERE org_id = ", scope.org()?)
                .push_bind(" AND id = ", Id(endpoint_id))
                .push(" AND enabled RETURNING created_at");
            match scope.fetch_optional(sql).await? {
                Some(row) => Ok(Some(row.time(0)?)),
                None => Ok(None),
            }
        })
        .await
    }

    /// One page of the deliveries of the endpoint `endpoint_id`, the newest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn webhook_deliveries(
        &self,
        endpoint_id: &str,
        paging: crate::Paging,
    ) -> Result<Vec<WebhookDelivery>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", LOG_COLUMNS, " FROM webhook_deliveries"]);
            sql.push_bind(" WHERE org_id = ", scope.org()?)
                .push_bind(" AND endpoint_id = ", Id(endpoint_id))
                .push(" ORDER BY created_at DESC, event_id DESC")
                .push_page(paging);
            scope.all(sql).await
        })
        .await
    }

    /// Makes the delivery of `event_id` to the endpoint `endpoint_id` due now, with
    /// every attempt again, whatever came of it before.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn redeliver_webhook(
        &self,
        endpoint_id: &str,
        event_id: &str,
    ) -> Result<Redelivery, StoreError> {
        self.transaction(async |scope| {
            let mut sql = scope.sql("SELECT enabled FROM webhook_endpoints WHERE org_id = ");
            sql.bind(scope.org()?)
                .push_bind(" AND id = ", Id(endpoint_id));
            match scope.fetch_optional(sql).await? {
                None => return Ok(Redelivery::NotFound),
                Some(row) if !row.bool(0)? => return Ok(Redelivery::EndpointDisabled),
                Some(_) => {}
            }
            let mut sql = scope.sql(
                "UPDATE webhook_deliveries SET state = 'pending', attempts = 0, \
                 claim = claim + 1, delivered_at = NULL, settled_at = NULL, due_at = ",
            );
            sql.bind(Time(scope.now_millis()))
                .push_bind(" WHERE org_id = ", scope.org()?)
                .push_bind(" AND endpoint_id = ", Id(endpoint_id))
                .push_bind(" AND event_id = ", Id(event_id));
            Ok(if scope.execute(sql).await? > 0 {
                Redelivery::Queued
            } else {
                Redelivery::NotFound
            })
        })
        .await
    }
}

/// Counts the attempt among the endpoint's failures in a row, or forgets them for one
/// that went through, if the attempt is still its row's latest claim: the endpoint's
/// row is held from here to the end of the transaction, before the delivery's. Returns
/// the failures in a row and whether the endpoint is on; `None` for an attempt the row
/// moved on from, or an endpoint gone.
async fn count_failures(
    scope: &mut Scope<'_>,
    claimed: &ClaimedDelivery,
    attempt: Attempt,
) -> Result<Option<(i64, bool)>, StoreError> {
    let mut sql = scope.sql("UPDATE webhook_endpoints AS e SET failures = ");
    if attempt.error.is_none() {
        sql.push("0");
    } else {
        sql.push("e.failures + 1");
    }
    sql.push_bind(" WHERE e.org_id = ", Id(&claimed.org_id))
        .push_bind(" AND e.id = ", Id(&claimed.endpoint_id))
        .push(
            " AND EXISTS (SELECT 1 FROM webhook_deliveries AS d WHERE d.org_id = e.org_id \
             AND d.endpoint_id = e.id AND d.state = 'pending' AND d.event_id = ",
        )
        .bind(Id(&claimed.event.id))
        .push_bind(" AND d.claim = ", claimed.claim)
        .push(") RETURNING e.failures, e.enabled");
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok(Some((row.int(0)?, row.bool(1)?))),
        None => Ok(None),
    }
}

/// Settles the row of `claimed` as `attempt` went, if it is still under its claim:
/// delivered, due again at `retry_at`, or failed for good past
/// [`DeliveryLimits::max_attempts`]. Returns whether it was.
async fn settle_row(
    scope: &mut Scope<'_>,
    claimed: &ClaimedDelivery,
    attempt: Attempt,
    retry_at: i64,
    limits: DeliveryLimits,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("UPDATE webhook_deliveries SET last_status = ");
    sql.bind(Param::OptInt(attempt.status.map(i64::from)))
        .push_bind(", last_latency_ms = ", attempt.latency_ms.max(0))
        .push_bind(
            ", last_error = ",
            Param::OptText(attempt.error.map(|error| error_word(error).to_owned())),
        );
    if attempt.error.is_none() {
        sql.push_bind(", state = 'delivered', delivered_at = ", Time(attempt.at))
            .push_bind(", settled_at = ", Time(attempt.at));
    } else {
        sql.push_bind(", state = CASE WHEN attempts >= ", limits.max_attempts)
            .push_bind(
                " THEN 'failed' ELSE 'pending' END, settled_at = CASE WHEN attempts >= ",
                limits.max_attempts,
            )
            .push_bind(" THEN ", Time(attempt.at))
            .push_bind(" END, due_at = ", Time(retry_at));
    }
    sql.push_bind(" WHERE org_id = ", Id(&claimed.org_id))
        .push_bind(" AND endpoint_id = ", Id(&claimed.endpoint_id))
        .push_bind(" AND event_id = ", Id(&claimed.event.id))
        .push_bind(" AND state = ", "pending")
        .push_bind(" AND claim = ", claimed.claim);
    Ok(scope.execute(sql).await? > 0)
}

/// Turns the endpoint of `claimed` off for its failures in a row, at `at`, and notes its
/// administrators to be told.
async fn turn_off(
    scope: &mut Scope<'_>,
    claimed: &ClaimedDelivery,
    at: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "UPDATE webhook_endpoints SET enabled = false, disabled_reason = 'failing', \
         disabled_at = ",
    );
    sql.bind(Time(at))
        .push_bind(", updated_at = ", Time(at))
        .push_bind(" WHERE org_id = ", Id(&claimed.org_id))
        .push_bind(" AND id = ", Id(&claimed.endpoint_id));
    scope.execute(sql).await?;
    note_disabled(scope, claimed, at).await
}

/// Notes each administrator of the endpoint's organization to be told it was turned
/// off: of the endpoint itself, which a notification of it names in every place.
async fn note_disabled(
    scope: &mut Scope<'_>,
    claimed: &ClaimedDelivery,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO notification_outbox (org_id, recipient_id, kind, source_id, block_id, \
         container_id, seq, due_at) SELECT om.org_id, om.user_id, ",
    );
    sql.bind(NotificationKind::WebhookDisabled.as_str())
        .push_bind(", ", Id(&claimed.endpoint_id))
        .push_bind(", ", Id(&claimed.endpoint_id))
        .push_bind(", ", Id(&claimed.endpoint_id))
        .push_bind(", ", now)
        .push_bind(", ", Time(now))
        .push(" FROM organization_members AS om JOIN users AS u ON u.id = om.user_id")
        .push_bind(" WHERE om.org_id = ", Id(&claimed.org_id))
        .push_bind(" AND om.role = ", OrgRole::Admin.as_str())
        .push(
            " AND u.erased_at IS NULL ORDER BY om.user_id \
             ON CONFLICT (org_id, recipient_id, kind, source_id) DO UPDATE SET \
             seq = notification_outbox.seq + 1, due_at = excluded.due_at, attempts = 0",
        );
    scope.execute(sql).await?;
    Ok(())
}

#[cfg(any(test, feature = "test-util"))]
impl Store {
    /// Makes every pending delivery due at `at`: for the tests of the retries.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn make_webhook_deliveries_due(&self, at: i64) -> Result<u64, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE webhook_deliveries SET due_at = ");
            sql.bind(crate::db::OptTime(Some(at)))
                .push(" WHERE state = 'pending'");
            scope.execute(sql).await
        })
        .await
    }
}
