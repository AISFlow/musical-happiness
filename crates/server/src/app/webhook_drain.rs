//! Posting what the webhooks of the organizations are owed (`webhook_deliveries`),
//! every few seconds, by the server that holds the lock: a few posted at once, each
//! settled as it went, and the log kept no longer than `webhook_retention_days`.
//!
//! A run claims ([`Store::claim_webhook_deliveries`](fvoci_store::Store::claim_webhook_deliveries))
//! as many rows as there are posts free ([`POSTS_AT_ONCE`]), and claims again as posts
//! end, and every interval while they last, so that a row due meanwhile waits for no
//! slow post: up to [`POSTS_A_RUN`] posts, before the next run takes over. The claim is
//! fair: no more than [`POSTS_PER_ENDPOINT`] posts are under way to one endpoint, nor
//! [`POSTS_PER_ORG`] to one organization's. An endpoint that answers slowly, but in
//! time, is never counted as failing; it holds up no more than its organization's
//! posts, unless the endpoints of so many organizations are that slow at once that their
//! posts take every place: then the others wait for one to end.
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
//! A run claims no more rows than are posted at once, so that no row waits for
//! another's post: what an administrator changes once a row is claimed (the endpoint
//! turned off or deleted, its address or its secret) reaches every row but those whose
//! post is under way, which go out as they were claimed.

use std::time::Duration;

use futures_util::stream::FuturesUnordered;
use futures_util::{FutureExt as _, StreamExt as _};
use fvoci_store::{Attempt, ClaimLimits, ClaimedDelivery, DeliveryLimits, Settled};
use tokio_util::sync::CancellationToken;

use super::App;
use crate::auth::now_millis;
use crate::error::AppError;
use crate::metrics::{Job, JobOutcome};
use crate::scheduler::RecurringTask;
use crate::webhook::secret_context;

/// How often the deliveries are worked off.
const UPKEEP_INTERVAL: Duration = Duration::from_secs(2);

/// How many posts are under way at once.
const POSTS_AT_ONCE: usize = 16;

/// How many posts are under way at once to one endpoint.
const POSTS_PER_ENDPOINT: i64 = 2;

/// How many posts are under way at once to the endpoints of one organization.
const POSTS_PER_ORG: i64 = 4;

/// How many posts one run makes at most, before the next run takes over.
const POSTS_A_RUN: usize = 256;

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
///
/// # Panics
///
/// Panics if the operating system cannot supply random bytes, as
/// [`new_signing_secret`](crate::webhook::new_signing_secret) does.
fn jitter() -> u32 {
    let mut bytes = [0_u8; 4];
    getrandom::fill(&mut bytes)
        .expect("the operating system's random number generator supplies bytes");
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
    let context = secret_context(&claimed.org_id, &claimed.endpoint_id);
    let open = |sealed: &str| {
        let key = app.config().secret_key.as_ref()?;
        key.open(sealed, &context).ok()
    };
    let attempt = match open(&claimed.secret_sealed) {
        Some(secret) => {
            let body =
                crate::webhook::format::encode_payload(claimed.payload_format, &claimed.event)
                    .map_err(|error| AppError::internal(format!("an event as JSON: {error}")))?;
            // The secret a rotation replaced signs too, while it does; one that does not
            // open signs nothing, and the post goes out signed with the new one.
            let previous = claimed.previous_secret_sealed.as_deref().and_then(open);
            let secrets: Vec<&str> = std::iter::once(secret.as_str())
                .chain(previous.as_deref())
                .collect();
            let posting = app.inner.webhooks.post(
                &claimed.url,
                &claimed.event.id,
                &secrets,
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

/// Works off what is due, claiming as posts end, and forgets what is past the
/// retention; claims nothing more once `stop` is cancelled or the lock of the server is
/// lost.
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
    let mut posts = FuturesUnordered::new();
    let mut ended = Vec::new();
    let mut budget = POSTS_A_RUN;
    // A claim that fails ends the claims of the run, not the posts under way.
    let mut unclaimed = None;
    // A claim is made as posts end: one that finds fewer rows than places is made again
    // once a post ends (its endpoint may take another), or an interval has passed.
    loop {
        let free = POSTS_AT_ONCE.saturating_sub(posts.len()).min(budget);
        if free > 0 && !stop.is_cancelled() && app.holds_server_lock() {
            let now = now_millis();
            let limits = ClaimLimits {
                rows: i64::try_from(free).unwrap_or(i64::MAX),
                per_endpoint: POSTS_PER_ENDPOINT,
                per_org: POSTS_PER_ORG,
            };
            let claiming =
                app.store()
                    .claim_webhook_deliveries(now, now.saturating_add(lease), limits);
            match beside(claiming, &mut posts, &mut ended).await {
                Ok(claimed) => {
                    budget = budget.saturating_sub(claimed.len());
                    posts.extend(
                        claimed
                            .into_iter()
                            .map(|claimed| deliver(app, claimed, stop)),
                    );
                }
                Err(error) => {
                    unclaimed = Some(error);
                    budget = 0;
                }
            }
        }
        if posts.is_empty() && ended.is_empty() {
            break;
        }
        // Posts that ended while the claim was made fill their places at once.
        if ended.is_empty() {
            let next = tokio::select! {
                next = posts.next() => next,
                () = tokio::time::sleep(UPKEEP_INTERVAL), if budget > 0 => None,
            };
            ended.extend(next);
        }
        // Every post that has ended by now, so that one claim fills their places.
        while let Some(Some(next)) = posts.next().now_or_never() {
            ended.push(next);
        }
        for error in ended.drain(..).filter_map(Result::err) {
            // Its row is due again once its lease is past.
            tracing::warn!(%error, "a webhook delivery could not be settled");
            outcome = JobOutcome::Failed;
        }
    }
    // Lost meanwhile, the lock took with it the posts under way and the claims to come.
    if !app.holds_server_lock() {
        outcome = JobOutcome::Failed;
    }
    match unclaimed {
        Some(error) => Err(error.into()),
        None => Ok(outcome),
    }
}

/// Waits for `work` while the posts under way go on, keeping in `ended` what those that
/// end meanwhile come to: a post not polled while a claim waits for the database
/// would find its timeout past once polled again, and take an answer it had for none.
async fn beside<T, P: Future>(
    work: impl Future<Output = T>,
    posts: &mut FuturesUnordered<P>,
    ended: &mut Vec<P::Output>,
) -> T {
    let mut work = std::pin::pin!(work);
    loop {
        tokio::select! {
            done = &mut work => return done,
            Some(post) = posts.next(), if !posts.is_empty() => ended.push(post),
        }
    }
}

/// Posts what the webhooks are owed, once, now: what the server's task does every
/// interval, for a server that holds the lock. One run at a time: a second one waits
/// for the first. The server does it by itself while it serves; this is for its tests.
///
/// Every call is counted as a run of the job `post_webhooks`: failed if this process
/// does not hold the lock of the server, or loses it during the run, if the deliveries
/// could not be read or written, or if one could not be settled. Returns whether it did
/// all its work.
pub async fn tend(app: &App) -> bool {
    tend_until(app, &CancellationToken::new()).await == JobOutcome::Done
}

/// As [`tend`], leaving the posts under way once `stop` is cancelled.
async fn tend_until(app: &App, stop: &CancellationToken) -> JobOutcome {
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
    outcome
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
            async move {
                tend_until(&app, &stop).await;
            }
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A claim that waits on the database holds up no post under way: the post ends,
    /// and what it came to is kept, while the claim is still made.
    #[tokio::test]
    async fn the_posts_under_way_go_on_while_a_claim_is_made() {
        let (answered, heard) = tokio::sync::oneshot::channel();
        let mut posts = FuturesUnordered::new();
        posts.push(async move {
            answered.send(()).expect("the claim waits");
            "posted"
        });
        let mut ended = Vec::new();
        // The claim ends only once the post has.
        let claiming = async { heard.await.expect("the post ended") };
        let waited = tokio::time::timeout(
            Duration::from_secs(5),
            beside(claiming, &mut posts, &mut ended),
        );
        waited.await.expect("the claim is made beside the post");
        assert_eq!(ended, ["posted"]);
        assert!(posts.is_empty());
    }

    #[test]
    fn no_endpoint_nor_organization_takes_every_post() {
        let at_once = i64::try_from(POSTS_AT_ONCE).expect("a few");
        assert!(POSTS_PER_ENDPOINT < POSTS_PER_ORG && POSTS_PER_ORG < at_once);
        const { assert!(POSTS_A_RUN >= POSTS_AT_ONCE) };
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
