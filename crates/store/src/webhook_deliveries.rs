//! The deliveries of the webhooks (`webhook_deliveries`, noted by
//! [`crate::webhook_outbox`]): claimed by the server that holds the lock, posted, and
//! settled; read and asked again by the organization's administrators.
//!
//! A claim leases a row for the time its post may take (`leased_until`, and `due_at`
//! with it), counts the attempt and takes the row's next `claim`, in a transaction of
//! its own that skips the rows a write holds: a server that stops between the claim
//! and the settling leaves the row due again once the lease is past, and it is posted
//! again under the same event identifier. An attempt is settled only under the claim it
//! was made under: a row claimed again, or asked for again by an administrator while it
//! was posted, has moved on, and the late settling changes nothing.
//!
//! A claim is fair ([`ClaimLimits`]): it goes from endpoint to endpoint, not down one
//! queue of the whole server, and takes no row of an endpoint, nor of an organization,
//! that has as many posts under way as it may. An endpoint that answers slowly, or a
//! long backlog, holds up its own rows, and no one else's. Of the organizations, the one
//! served the longest ago has its turn first (`webhook_endpoints.served_at`), so that
//! more of them than a claim takes go in turn. A claim waits for no row: it passes by
//! one another holds, a delivery or an endpoint.
//!
//! Settling holds the endpoint's row before the delivery's, in the order a deletion of
//! the endpoint takes them (its row, then its deliveries with it), so that the two wait
//! for each other rather than deadlock. A settled row is kept
//! `webhook_retention_days` from when it was settled (`settled_at`); the rows of an
//! endpoint that is off, which nothing settles, from when they were noted.
//!
//! An endpoint whose attempts fail [`DeliveryLimits::disable_after`] times in a row is
//! turned off by the server, in the transaction that settles the last of them, and each
//! administrator of its organization is noted to be told (`webhook_disabled`). The rows
//! of an endpoint that is off are due at no time until it is on again
//! ([`crate::webhook_endpoints`]).

use fvoci_model::{WebhookDelivery, WebhookDeliveryError, WebhookEvent};

use crate::Store;
use crate::db::{Id, OptTime, Param, Scope, Time};
use crate::error::StoreError;
use crate::org_admin::hold_organization_row;
use crate::webhook_endpoints::turn_off_failing;

mod rows;

use rows::error_word;

/// How long after a rotation the secret it replaced still signs beside the new one, in
/// milliseconds: a day, for the receiver to take the new one.
pub const PREVIOUS_SECRET_SIGNS_MILLIS: i64 = 24 * 60 * 60 * 1000;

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
    /// The secret it had before its last rotation, sealed, for
    /// [`PREVIOUS_SECRET_SIGNS_MILLIS`] after it: posts are signed with both meanwhile.
    pub previous_secret_sealed: Option<String>,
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

/// How many rows a claim takes, and how many posts may be under way at once to one
/// endpoint and to the endpoints of one organization, those it claims included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimLimits {
    /// The most rows the claim takes.
    pub rows: i64,
    /// The most posts under way to one endpoint.
    pub per_endpoint: i64,
    /// The most posts under way to the endpoints of one organization.
    pub per_org: i64,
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
    /// The organization has as many deliveries asked for again and not yet settled as
    /// it may: nothing is asked.
    TooMany,
    /// A test of the endpoint, another, is still to be posted, and an endpoint has one at
    /// most: nothing is asked.
    TestPending,
}

/// What came of asking for a test of an endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotedTest {
    /// The test event: a new one, or the one still to be posted.
    pub event_id: String,
    /// When it was noted.
    pub created_at: i64,
}

impl Store {
    /// Claims rows that are due at `now`, of endpoints that are on, as `limits` allows,
    /// and leases each until `lease_until`: for the handle of the server's drain, which
    /// reaches every organization. Of each endpoint the longest due come first; across
    /// them, each organization's first row before any one's second, that of the one
    /// served the longest ago first, and each endpoint's before any one's next. Notes
    /// the endpoints of the rows claimed served at `now`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails, and
    /// [`StoreError::Corrupt`] for a row that does not read as an event.
    pub async fn claim_webhook_deliveries(
        &self,
        now: i64,
        lease_until: i64,
        limits: ClaimLimits,
    ) -> Result<Vec<ClaimedDelivery>, StoreError> {
        self.transaction(async |scope| {
            let sql = rows::claim(scope, now, lease_until, limits);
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
                let retry_at = enabled.then_some(retry_at);
                if !settle_row(scope, claimed, attempt, retry_at, limits).await? {
                    // Claimed or asked for again since the endpoint was counted: the
                    // count goes back with the transaction.
                    return Err(StoreError::NoRows);
                }
                if attempt.error.is_none() || !enabled || failures < limits.disable_after {
                    return Ok(Settled::Done);
                }
                turn_off_failing(scope, &claimed.org_id, &claimed.endpoint_id, attempt.at).await?;
                Ok(Settled::EndpointDisabled)
            })
            .await;
        match settled {
            Err(StoreError::NoRows) => Ok(Settled::Stale),
            settled => settled,
        }
    }

    /// Deletes up to a batch of the rows settled before `before`, and up to a batch of
    /// the rows of endpoints that are off noted before it, which nothing settles: those
    /// due at no time, and those whose post was under way and never settled (a server
    /// stopped), whose lease is past. For the drain's retention. Returns how many went.
    /// Forgets the secrets that rotations replaced [`PREVIOUS_SECRET_SIGNS_MILLIS`] ago
    /// besides.
    ///
    /// A row is deleted as it is when its turn comes: one asked for again, or of an
    /// endpoint turned on again, since the batch was picked is settled no more, or due
    /// again with no lease, and stays. Each statement says so twice, of the rows it picks
    /// and of the row it deletes, which PostgreSQL reads again when another wrote it
    /// meanwhile.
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
                .push_bind(") AND settled_at < ", Time(before));
            let settled = scope.execute(sql).await?;
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "DELETE FROM webhook_deliveries WHERE (org_id, endpoint_id, event_id) IN \
                 (SELECT d.org_id, d.endpoint_id, d.event_id FROM webhook_endpoints AS e \
                 JOIN webhook_deliveries AS d ON d.org_id = e.org_id AND d.endpoint_id = e.id \
                 WHERE NOT e.enabled AND d.state = 'pending' \
                 AND (d.due_at IS NULL OR d.leased_until <= ",
            );
            sql.bind(Time(now))
                .push_bind(") AND d.created_at < ", Time(before))
                .push_bind(" ORDER BY d.created_at LIMIT ", PURGE_BATCH)
                .push_bind(
                    ") AND state = 'pending' AND (due_at IS NULL OR leased_until <= ",
                    Time(now),
                )
                .push_bind(") AND created_at < ", Time(before));
            let unsettled = scope.execute(sql).await?;
            let mut sql = scope.sql(
                "UPDATE webhook_endpoints SET previous_secret_sealed = NULL \
                 WHERE previous_secret_sealed IS NOT NULL AND secret_rotated_at <= ",
            );
            sql.bind(Time(now.saturating_sub(PREVIOUS_SECRET_SIGNS_MILLIS)));
            scope.execute(sql).await?;
            Ok(settled + unsettled)
        })
        .await
    }

    /// Notes a test of the endpoint `endpoint_id` of the handle's organization, as the
    /// event `event_id`, due now. An endpoint has one test at most still to be posted:
    /// asked for another, that one is answered, due now unless its post is under way.
    /// Returns the test; `None` for an endpoint that is off, or none. The organization's
    /// row is held meanwhile, as a test asked for again holds it
    /// ([`Store::redeliver_webhook`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn note_webhook_test(
        &self,
        endpoint_id: &str,
        event_id: &str,
    ) -> Result<Option<NotedTest>, StoreError> {
        self.transaction(async |scope| {
            hold_organization_row(scope).await?;
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO webhook_deliveries AS d (org_id, endpoint_id, event_id, \
                 event_type, created_at, due_at) SELECT org_id, id, ",
            );
            sql.bind(Id(event_id))
                .push_bind(", ", "webhook.test")
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push_bind(" FROM webhook_endpoints WHERE org_id = ", scope.org()?)
                .push_bind(" AND id = ", Id(endpoint_id))
                .push(
                    " AND enabled ON CONFLICT (org_id, endpoint_id) \
                     WHERE event_type = 'webhook.test' AND state = 'pending' \
                     DO UPDATE SET due_at = CASE WHEN d.leased_until > ",
                )
                .bind(Time(now))
                .push_bind(" THEN d.due_at ELSE ", Time(now))
                .push(" END RETURNING event_id, created_at");
            match scope.fetch_optional(sql).await? {
                Some(row) => Ok(Some(NotedTest {
                    event_id: row.id(0)?,
                    created_at: row.time(1)?,
                })),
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
    /// every attempt again, whatever came of it before; unless its organization has
    /// `most_asked` deliveries asked for again and not yet settled, this one aside, or
    /// it is a test and another test of the endpoint is still to be posted. The
    /// organization's row is held meanwhile, as the tests noted and the changes of its
    /// endpoints hold it: two requests at once are answered one after the other.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn redeliver_webhook(
        &self,
        endpoint_id: &str,
        event_id: &str,
        most_asked: i64,
    ) -> Result<Redelivery, StoreError> {
        self.transaction(async |scope| {
            hold_organization_row(scope).await?;
            let mut sql = scope.sql("SELECT enabled FROM webhook_endpoints WHERE org_id = ");
            sql.bind(scope.org()?)
                .push_bind(" AND id = ", Id(endpoint_id));
            match scope.fetch_optional(sql).await? {
                None => return Ok(Redelivery::NotFound),
                Some(row) if !row.bool(0)? => return Ok(Redelivery::EndpointDisabled),
                Some(_) => {}
            }
            // One test at most is still to be posted (`webhook_deliveries_pending_test_key`).
            let mut sql = scope.sql(
                "SELECT d.event_type = 'webhook.test' AND EXISTS (SELECT 1 \
                 FROM webhook_deliveries AS t WHERE t.org_id = d.org_id \
                 AND t.endpoint_id = d.endpoint_id AND t.event_type = 'webhook.test' \
                 AND t.state = 'pending' AND t.event_id <> d.event_id) \
                 FROM webhook_deliveries AS d WHERE d.org_id = ",
            );
            sql.bind(scope.org()?)
                .push_bind(" AND d.endpoint_id = ", Id(endpoint_id))
                .push_bind(" AND d.event_id = ", Id(event_id));
            match scope.fetch_optional(sql).await? {
                None => return Ok(Redelivery::NotFound),
                Some(row) if row.bool(0)? => return Ok(Redelivery::TestPending),
                Some(_) => {}
            }
            // Asked for again, a row has had more claims than attempts until it settles
            // (`webhook_deliveries_redelivered_idx`).
            let mut sql = scope.sql("SELECT count(*) FROM webhook_deliveries WHERE org_id = ");
            sql.bind(scope.org()?)
                .push(" AND state = 'pending' AND claim > attempts AND NOT (endpoint_id = ")
                .bind(Id(endpoint_id))
                .push_bind(" AND event_id = ", Id(event_id))
                .push(")");
            let asked: i64 = scope.first(sql).await?.unwrap_or_default();
            if asked >= most_asked {
                return Ok(Redelivery::TooMany);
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

/// Settles the row of `claimed` as `attempt` went, if it is still under its claim, and
/// ends its lease: delivered, due again at `retry_at` (at no time, `None`, for an
/// endpoint that is off), or failed for good past [`DeliveryLimits::max_attempts`].
/// Returns whether it was.
async fn settle_row(
    scope: &mut Scope<'_>,
    claimed: &ClaimedDelivery,
    attempt: Attempt,
    retry_at: Option<i64>,
    limits: DeliveryLimits,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("UPDATE webhook_deliveries SET leased_until = NULL, last_status = ");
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
            .push_bind(" END, due_at = ", OptTime(retry_at));
    }
    sql.push_bind(" WHERE org_id = ", Id(&claimed.org_id))
        .push_bind(" AND endpoint_id = ", Id(&claimed.endpoint_id))
        .push_bind(" AND event_id = ", Id(&claimed.event.id))
        .push_bind(" AND state = ", "pending")
        .push_bind(" AND claim = ", claimed.claim);
    Ok(scope.execute(sql).await? > 0)
}

#[cfg(any(test, feature = "test-util"))]
impl Store {
    /// Makes every pending delivery that is due at some time due at `at`: for the tests
    /// of the retries. Those of an endpoint that is off stay due at none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn make_webhook_deliveries_due(&self, at: i64) -> Result<u64, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE webhook_deliveries SET due_at = ");
            sql.bind(Time(at))
                .push(" WHERE state = 'pending' AND due_at IS NOT NULL");
            scope.execute(sql).await
        })
        .await
    }
}
