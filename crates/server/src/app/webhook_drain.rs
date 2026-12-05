//! Posting what the webhooks of the organizations are owed (`webhook_deliveries`),
//! every few seconds, by the server that holds the lock: claimed a round at a time
//! ([`Store::claim_webhook_deliveries`](fvoci_store::Store::claim_webhook_deliveries)),
//! a few posted at once, each settled as it went, and the log kept no longer than
//! `webhook_retention_days`.
//!
//! A delivery that fails is tried again after a wait that doubles from
//! [`FIRST_RETRY_MILLIS`] up to [`LONGEST_RETRY_MILLIS`], less up to a fifth of it at
//! random so that the deliveries of one outage do not all come back at once; past
//! `webhook_max_attempts` it fails for good, and an administrator may ask for it again.
//! A server that stops while it posts leaves the rows it claimed due again once their
//! lease is past: they are posted again, under the same event identifier. One that is
//! told to stop, or loses the lock of the server, claims nothing more and leaves the
//! posts under way at once, so that a receiver that does not answer holds up no
//! shutdown; its rows come back the same way.
//!
//! A round claims no more rows than are posted at once, so that no row waits for
//! another's post: what an administrator changes once a row is claimed (the endpoint
//! turned off or deleted, its address or its secret) reaches every row but those whose
//! post is under way, which go out as they were claimed.

use std::time::Duration;

use futures_util::StreamExt as _;
use fvoci_store::{Attempt, ClaimedDelivery, DeliveryLimits, Settled};
use tokio_util::sync::CancellationToken;

use super::App;
use crate::auth::now_millis;
use crate::error::AppError;
use crate::metrics::{Job, JobOutcome};
use crate::scheduler::RecurringTask;
use crate::webhook::secret_context;

/// How often the deliveries are worked off.
const UPKEEP_INTERVAL: Duration = Duration::from_secs(2);

/// How many deliveries one round claims: as many as are posted at once.
const ROUND: i64 = 8;

/// How many rounds one run works off at most, before the next run takes over.
const ROUNDS_A_RUN: usize = 32;

/// How many posts are under way at once.
const POSTS_AT_ONCE: usize = 8;

/// How long past the time of a post a claim holds its row: past it, a server that
/// stopped meanwhile has its rows posted again.
const LEASE_MARGIN_MILLIS: i64 = 60_000;

/// The wait after a first failure.
pub(crate) const FIRST_RETRY_MILLIS: i64 = 30_000;

/// The longest wait between two attempts.
pub(crate) const LONGEST_RETRY_MILLIS: i64 = 6 * 60 * 60 * 1000;

/// When to try again a delivery that failed its `attempt`th attempt (1 for the first)
/// at `now`, `jitter` (of `u32::MAX`) taking up to a fifth off the wait.
pub(crate) fn retry_at(now: i64, attempt: i64, jitter: u32) -> i64 {
    let doublings = u32::try_from(attempt.saturating_sub(1).clamp(0, 30)).unwrap_or(30);
    let wait = FIRST_RETRY_MILLIS
        .saturating_mul(1_i64 << doublings)
        .min(LONGEST_RETRY_MILLIS);
    // A fifth of six hours in milliseconds times `u32::MAX` is far inside an i64.
    let off = (wait / 5).saturating_mul(i64::from(jitter)) / i64::from(u32::MAX);
    now.saturating_add(wait - off)
}

/// A number from 0 to `u32::MAX`, at random.
fn jitter() -> u32 {
    let mut bytes = [0_u8; 4];
    if getrandom::fill(&mut bytes).is_err() {
        return u32::MAX / 2;
    }
    u32::from_le_bytes(bytes)
}

/// Opens the secret, posts the event and settles the attempt; leaves it, settling
/// nothing, once `stop` is cancelled or the lock of the server is lost.
async fn deliver(
    app: &App,
    claimed: ClaimedDelivery,
    stop: &CancellationToken,
) -> Result<Settled, AppError> {
    if stop.is_cancelled() || !app.holds_server_lock() {
        return Ok(Settled::Stale);
    }
    let settings = &app.config().webhooks;
    let secret = app.config().secret_key.as_ref().and_then(|key| {
        key.open(
            &claimed.secret_sealed,
            &secret_context(&claimed.org_id, &claimed.endpoint_id),
        )
        .ok()
    });
    let attempt = match secret {
        Some(secret) => {
            let body = serde_json::to_vec(&claimed.event)
                .map_err(|error| AppError::internal(format!("an event as JSON: {error}")))?;
            let posting = app.inner.webhooks.post(
                &claimed.url,
                &claimed.event.id,
                &secret,
                body,
                now_millis() / 1000,
            );
            let posted = tokio::select! {
                biased;
                () = stop.cancelled() => return Ok(Settled::Stale),
                () = app.server_lock_lost() => return Ok(Settled::Stale),
                posted = posting => posted,
            };
            Attempt {
                at: now_millis(),
                latency_ms: posted.latency_ms,
                status: posted.status,
                error: posted.error,
            }
        }
        // Nothing is posted unsigned: without the key it was sealed with, it fails.
        None => Attempt {
            at: now_millis(),
            latency_ms: 0,
            status: None,
            error: Some(fvoci_model::WebhookDeliveryError::SecretUnreadable),
        },
    };
    let limits = DeliveryLimits {
        max_attempts: i64::from(settings.webhook_max_attempts),
        disable_after: i64::from(settings.webhook_disable_after_failures),
    };
    let retry = retry_at(attempt.at, claimed.attempt, jitter());
    let settled = app
        .store()
        .settle_webhook_delivery(&claimed, attempt, retry, limits)
        .await?;
    if settled == Settled::EndpointDisabled {
        tracing::warn!(
            org_id = claimed.org_id,
            endpoint_id = claimed.endpoint_id,
            "a webhook endpoint failed too often in a row and was turned off"
        );
    }
    Ok(settled)
}

/// Works off what is due, a round at a time, and forgets what is past the retention;
/// claims nothing more once `stop` is cancelled or the lock of the server is lost.
async fn work_off(app: &App, stop: &CancellationToken) -> Result<JobOutcome, AppError> {
    let settings = &app.config().webhooks;
    let retention = i64::try_from(settings.retention().as_millis()).unwrap_or(i64::MAX);
    app.store()
        .purge_webhook_deliveries(now_millis().saturating_sub(retention))
        .await?;
    let lease = i64::try_from(settings.timeout().as_millis())
        .unwrap_or(i64::MAX)
        .saturating_add(LEASE_MARGIN_MILLIS);
    let mut outcome = JobOutcome::Done;
    for _ in 0..ROUNDS_A_RUN {
        if stop.is_cancelled() || !app.holds_server_lock() {
            break;
        }
        let now = now_millis();
        let claimed = app
            .store()
            .claim_webhook_deliveries(now, now.saturating_add(lease), ROUND)
            .await?;
        if claimed.is_empty() {
            break;
        }
        let failures = futures_util::stream::iter(claimed)
            .map(|claimed| deliver(app, claimed, stop))
            .buffer_unordered(POSTS_AT_ONCE)
            .filter_map(|settled| async move { settled.err() })
            .collect::<Vec<_>>()
            .await;
        for error in failures {
            // Its row is due again once its lease is past.
            tracing::warn!(%error, "a webhook delivery could not be settled");
            outcome = JobOutcome::Failed;
        }
    }
    Ok(outcome)
}

/// Posts what the webhooks are owed, once, now: what the server's task does every
/// interval, for a server that holds the lock. One run at a time: a second one waits
/// for the first. The server does it by itself while it serves; this is for its tests.
///
/// Every call is counted as a run of the job `post_webhooks`: failed if this process
/// does not hold the lock of the server, if the deliveries could not be read or
/// written, or if one could not be settled.
pub async fn tend(app: &App) {
    tend_until(app, &CancellationToken::new()).await;
}

/// As [`tend`], leaving the posts under way once `stop` is cancelled.
async fn tend_until(app: &App, stop: &CancellationToken) {
    let _turn = app.inner.posting_webhooks.lock().await;
    #[expect(clippy::disallowed_methods, reason = "webhook delivery job")]
    let app = app.housekeeping();
    let outcome = if app.holds_server_lock() {
        work_off(&app, stop).await.unwrap_or_else(|error| {
            tracing::error!(%error, "the webhook deliveries could not be worked off");
            JobOutcome::Failed
        })
    } else {
        JobOutcome::Failed
    };
    app.metrics().job_ran(Job::PostWebhooks, outcome);
}

/// Starts the task that posts the webhooks ([`tend`]), which leaves the posts under way
/// once `stop` is cancelled (the server stops); `None` where they are posted only when
/// it is called.
pub(crate) fn start_upkeep(app: &App, stop: &CancellationToken) -> Option<RecurringTask> {
    if app.config().webhooks.webhooks_by_hand {
        return None;
    }
    let (app, stop) = (app.clone(), stop.clone());
    Some(RecurringTask::spawn_starting_now(
        "postWebhooks",
        UPKEEP_INTERVAL,
        move || {
            let (app, stop) = (app.clone(), stop.clone());
            async move { tend_until(&app, &stop).await }
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_claims_no_more_than_are_posted_at_once() {
        assert_eq!(usize::try_from(ROUND), Ok(POSTS_AT_ONCE));
    }

    #[test]
    fn a_delivery_that_failed_waits_twice_as_long_each_time_up_to_six_hours() {
        assert_eq!(retry_at(1000, 1, 0), 1000 + FIRST_RETRY_MILLIS);
        assert_eq!(retry_at(1000, 2, 0), 1000 + 2 * FIRST_RETRY_MILLIS);
        assert_eq!(retry_at(0, 4, 0), 8 * FIRST_RETRY_MILLIS);
        assert_eq!(retry_at(0, 30, 0), LONGEST_RETRY_MILLIS);
        assert_eq!(retry_at(0, i64::MAX, 0), LONGEST_RETRY_MILLIS);
        assert_eq!(retry_at(0, 0, 0), FIRST_RETRY_MILLIS);
        assert_eq!(retry_at(0, 1, u32::MAX), FIRST_RETRY_MILLIS * 4 / 5);
        let jittered = retry_at(0, 3, jitter());
        assert!(
            (4 * FIRST_RETRY_MILLIS * 4 / 5..=4 * FIRST_RETRY_MILLIS).contains(&jittered),
            "{jittered}"
        );
    }
}
