//! The drain of the outbox (`mail_outbox`), run by the server that holds the lock: it
//! claims a due message as a sending is free, in the order of the lanes, sends it in a
//! task of its own outside any transaction, and writes what became of it.
//!
//! The sendings: `mail_drain_concurrency` at once, of which invitations, due reminders
//! and yearly notices take all but one, left for recovery; and among those, one
//! organization takes all but one while another organization's messages are due, and
//! all of them while none is. Each attempt waits for its turn of the pace (`pace.rs`).
//!
//! What follows an attempt: the way took it (`sent`), refused it for good (`refused`),
//! or its recipient is on the suppression list (`suppressed`), and the message has its
//! outcome; or the way asked for later, and the message waits a backoff that grows
//! fourfold from a second, at most an hour, with jitter, and never less than the way
//! asked, until it had `mail_attempts` (`given_up`); or the way was closed, and the
//! message waits a minute without the attempt being counted. A recovery message other
//! than `email_changed` is given up a quarter of an hour after it was queued: its link
//! would be old; `email_changed` carries a seven-day revert link and stays deliverable
//! across outages while keeping recovery priority. A message whose cause no longer
//! stands when it is written is `withdrawn`.
//!
//! A message can reach its recipient twice. Every kind is written so that the second
//! does no harm: a confirmation or change-of-address link is made anew at each attempt,
//! ending the one before; a reset makes a fresh single-use link, and consuming any one
//! ends them all; a guest's invitation makes a new link (revoking one on confirmed
//! non-delivery, or preserving and reusing the same link across uncertain timeouts); a
//! member's invitation and the link back of a changed address carry the one link; and a
//! notice says the same twice.
//! The windows are these: the way took the message but its answer was lost (a timeout,
//! a connection that broke), and the message is tried again; the server stopped, or
//! lost its lock, between the way's answer and the outcome's write, and the next server
//! sends the message again when it starts ([`fvoci_store::Store::release_mail_leases`]);
//! the outcome's write failed three times in a row, and the message is sent again once
//! its lease of an hour ran out.
//!
//! A server that lost its lock sends nothing it had not begun to send: its claims ask
//! the database for the lock it took ([`fvoci_store::ServerFence`]), and so does the
//! look, as a message's turn comes, at whether the message is still its claim's
//! ([`fvoci_store::Store::still_claimed`]); both are refused from the moment the lock
//! is gone, before the server has seen it. Once it has, the drain stops and the
//! messages that wait for their turns are let go of. What it lets go of, tries again
//! or ends is written only while the lease is still its claim's, so nothing it writes
//! ends the next server's claim; only that a message was sent is written whoever
//! holds it, which keeps the next server from sending it again if it has not yet.

mod attempt;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fvoci_model::{MailError, MailLane, MailOutcome};
use fvoci_store::{ClaimedMail, MailAttempt, MailClaim, MailPayload, ServerFence};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use tokio_util::task::task_tracker::TaskTrackerToken;
use tracing::Instrument as _;

use super::Letter;
use crate::app::App;
use crate::auth::now_millis;
use crate::config::smtp::SmtpSettings;
use crate::error::AppError;

/// How long a claim leases its message: longer than it waits for its turn and its
/// attempt.
const LEASE: Duration = Duration::from_hours(1);
/// The wait after the first attempt the way asked to try later; each next is four times
/// as long.
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
/// The longest wait between two attempts.
const LONGEST_BACKOFF: Duration = Duration::from_hours(1);
/// How long a recovery message may wait from when it was queued: a reset link is good
/// for an hour, and one that comes late is no help.
const RECOVERY_DEADLINE: Duration = Duration::from_mins(15);
/// How long a message waits for a closed way before it is claimed again.
const CLOSED_WAY_WAIT: Duration = Duration::from_mins(1);
/// How often the outbox is pruned of what its retention passed.
const PRUNE_INTERVAL: Duration = Duration::from_hours(1);
/// The longest the drain rests without looking at the outbox.
const LONGEST_REST: Duration = Duration::from_mins(5);
/// How long the drain rests after the store failed it.
const STORE_PAUSE: Duration = Duration::from_secs(5);
/// How many times the end of an attempt is written while the database fails.
const WRITES: u32 = 3;
/// The wait before the end of an attempt is written again, doubled each time.
const WRITE_PAUSE: Duration = Duration::from_millis(500);

/// Every lane, first first.
const LANES: [MailLane; 3] = [MailLane::Recovery, MailLane::Invitations, MailLane::Notices];

/// The sendings of the outbox, and what wakes its drain.
#[derive(Debug)]
pub(in crate::app) struct Drain {
    connections: Arc<Semaphore>,
    /// One less than `connections`: what invitations, reminders and notices take.
    others: Arc<Semaphore>,
    /// The most one organization sends at once while another's messages are due.
    per_org: usize,
    /// `mail_attempts`.
    attempts: i64,
    /// `mail_outbox_retention_days`.
    pub(super) retention: Duration,
    wake: Notify,
    sending: Mutex<Sending>,
}

/// The messages being sent, and how many of them each organization's are; and while
/// the drain runs, the wakes it has not taken up, each the server's background work
/// until it has (`App::finish_background` waits for them).
#[derive(Debug, Default)]
struct Sending {
    ids: HashSet<String>,
    orgs: HashMap<String, usize>,
    running: bool,
    waking: Vec<TaskTrackerToken>,
}

/// The drain running: until it is dropped, a wake is kept as background work.
struct Running(Arc<Drain>);

impl Running {
    fn new(drain: Arc<Drain>) -> Self {
        drain.sending().running = true;
        Self(drain)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut sending = self.0.sending();
        sending.running = false;
        sending.waking.clear();
    }
}

/// What a message holds while it is sent, given back on drop, which wakes the drain:
/// the wake is background work until the drain took it up, as the message's sending
/// was.
struct Held {
    drain: Arc<Drain>,
    /// The proof of the lock the message was claimed under.
    fence: ServerFence,
    id: Option<String>,
    org: Option<String>,
    token: Option<TaskTrackerToken>,
    _connection: OwnedSemaphorePermit,
    _other: Option<OwnedSemaphorePermit>,
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut sending = self.drain.sending();
        if sending.running
            && let Some(token) = self.token.take()
        {
            sending.waking.push(token);
        }
        if let Some(id) = &self.id {
            sending.ids.remove(id);
        }
        if let Some(org) = &self.org
            && let Some(count) = sending.orgs.get_mut(org)
        {
            *count = count.saturating_sub(1);
            if *count == 0 {
                sending.orgs.remove(org);
            }
        }
        drop(sending);
        self.drain.wake.notify_one();
    }
}

/// What a message was written as when its attempt came.
pub(in crate::app) enum Written {
    /// The message, and the guest link made or reused for it, if one was.
    Letter(Letter, Option<Box<GuestLink>>),
    /// What it was written of no longer stands.
    Withdrawn,
    /// A secret it carries did not open, or its payload did not read.
    Unreadable,
    /// The message is no longer held by this claim, or the server's lock was lost.
    NotHeld,
}

/// A guest link made or reused for one recipient of an invitation, by the sender.
pub(in crate::app) struct GuestLink {
    pub(in crate::app) sender: String,
    pub(in crate::app) workspace_id: String,
    pub(in crate::app) id: String,
    /// True when reused from a prior uncertain delivery attempt (never auto-revoked).
    pub(in crate::app) reused: bool,
    /// Updated outbox payload carrying the sealed child link, persisted on uncertain
    /// delivery timeout so the retry reuses this link instead of minting another.
    pub(in crate::app) retry_payload: Option<MailPayload>,
}

/// What one claim of [`App::claim_mail`] found.
enum Claimed {
    /// A message to send, with what it holds while it is sent.
    Message(Box<(ClaimedMail, Held)>),
    /// Nothing due in `lanes`, passing over `passing`.
    Nothing {
        lanes: &'static [MailLane],
        passing: Vec<String>,
    },
}

/// How [`App::prune_mail_outbox`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PruneStop {
    /// Pruning finished (or logged a store error and left the rest for the next pass).
    Done,
    /// Shutdown stopped the drain.
    Stopped,
    /// The server's advisory lock was lost.
    LockLost,
}

/// What follows an attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ended {
    /// The message's outcome, and why its last attempt did not send it.
    Finished(MailOutcome, Option<MailError>),
    /// Another attempt after this, for this reason, the attempt counted or not,
    /// optionally persisting an updated payload for the next attempt.
    Later {
        after: Duration,
        error: Option<MailError>,
        attempt: MailAttempt,
        payload: Option<MailPayload>,
    },
    /// The message is no longer the claim's, or the lock is lost: nothing is written.
    NotHeld,
}

impl Drain {
    /// The drain of `settings`.
    ///
    /// # Errors
    /// Fails for a concurrency that does not fit in memory.
    pub(super) fn new(settings: &SmtpSettings) -> anyhow::Result<Self> {
        let connections = usize::try_from(settings.mail_drain_concurrency)?;
        Ok(Self {
            connections: Arc::new(Semaphore::new(connections)),
            others: Arc::new(Semaphore::new(connections.saturating_sub(1))),
            per_org: connections.saturating_sub(2).max(1),
            attempts: i64::from(settings.mail_attempts),
            retention: Duration::from_hours(24) * settings.mail_outbox_retention_days,
            wake: Notify::new(),
            sending: Mutex::default(),
        })
    }

    fn sending(&self) -> std::sync::MutexGuard<'_, Sending> {
        self.sending
            .lock()
            .expect("the sendings of the outbox are never held across a panic")
    }

    /// Wakes the drain: a message was queued, which is background work of the server's
    /// (`token`) until the drain has taken up what is due. A server whose drain does not
    /// run lets it go at once.
    fn wake(&self, token: TaskTrackerToken) {
        let mut sending = self.sending();
        if sending.running {
            sending.waking.push(token);
        }
        drop(sending);
        self.wake.notify_one();
    }

    /// The wakes the drain has not taken up yet.
    fn take_wakes(&self) -> Vec<TaskTrackerToken> {
        std::mem::take(&mut self.sending().waking)
    }

    /// The wait before the attempt after `attempts`, which the way asked to try later
    /// in `asked` at least: the backoff of `attempts` with its upper half random.
    pub(super) fn backoff(attempts: i64, asked: Option<Duration>) -> Duration {
        let exponent = u32::try_from(attempts.saturating_sub(1).clamp(0, 12)).unwrap_or(12);
        let full = FIRST_BACKOFF
            .saturating_mul(4_u32.saturating_pow(exponent))
            .min(LONGEST_BACKOFF);
        let mut byte = [0_u8; 1];
        let jitter = match getrandom::fill(&mut byte) {
            Ok(()) => full / 2 * u32::from(byte[0]) / 255,
            Err(_) => full / 2,
        };
        (full / 2 + jitter).max(asked.unwrap_or_default())
    }
}

/// Lets go of the messages that wait for their turns, as the lock of the server is lost.
fn stop_sending(sends: &CancellationToken) {
    tracing::error!(
        "the lock of the server is lost: the drain of the outbox stops, and claims and \
         sends nothing more"
    );
    sends.cancel();
}

/// Milliseconds of `duration`, for a time of the store.
fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

impl App {
    /// Works the outbox off until `stop`, or until the lock `fence` proves is lost:
    /// first lets go of the leases a server before left, then claims the due messages
    /// as sendings are free, and prunes the outbox every hour. Rests until a message is
    /// queued, a sending is free, or the next is due. The messages that wait for their
    /// turns are let go of at `stop`, and at the loss of the lock.
    pub(in crate::app) async fn drain_mail(&self, fence: ServerFence, stop: CancellationToken) {
        let mailer = &self.inner.mail;
        let drain = Arc::clone(&mailer.drain);
        let sends = stop.child_token();
        let lost = self.server_lock_lost();
        tokio::pin!(lost);
        match self
            .release_mail_leases_at_start(&fence, &stop, lost.as_mut())
            .await
        {
            PruneStop::Done => {}
            PruneStop::Stopped => return,
            PruneStop::LockLost => return stop_sending(&sends),
        }
        let _running = Running::new(Arc::clone(&drain));
        // The wakes taken up, let go of once a claim found nothing more to send: every
        // message queued before them was claimed by then, or is not due.
        let mut woken = Vec::new();
        let mut next_prune = tokio::time::Instant::now();
        loop {
            if tokio::time::Instant::now() >= next_prune {
                match self
                    .prune_mail_outbox(&fence, drain.retention, &stop, lost.as_mut())
                    .await
                {
                    PruneStop::Done => {
                        next_prune = tokio::time::Instant::now() + PRUNE_INTERVAL;
                    }
                    PruneStop::Stopped => return,
                    PruneStop::LockLost => return stop_sending(&sends),
                }
            }
            let connection = tokio::select! {
                () = stop.cancelled() => return,
                () = &mut lost => return stop_sending(&sends),
                permit = Arc::clone(&drain.connections).acquire_owned() => {
                    permit.expect("the sendings of the outbox are never closed")
                }
            };
            woken.extend(drain.take_wakes());
            let asked = now_millis();
            let rest = match self.claim_mail(&drain, fence, connection).await {
                Ok(Claimed::Message(claimed)) => {
                    let (mail, held) = *claimed;
                    let app = self.clone();
                    let sends = sends.clone();
                    // Every line of the sending names its message, as the line of its
                    // queuing does in the span of the request that queued it.
                    let span = tracing::info_span!("mail", mail_id = %mail.id);
                    self.spawn_background(
                        async move { app.send_mail(mail, held, sends).await }.instrument(span),
                    );
                    continue;
                }
                Ok(Claimed::Nothing { lanes, passing }) => {
                    self.rest_of_drain(asked, lanes, &passing).await
                }
                Err(error) => {
                    tracing::error!(%error, "the outbox could not be read");
                    STORE_PAUSE
                }
            };
            woken.clear();
            let until_prune = next_prune.saturating_duration_since(tokio::time::Instant::now());
            tokio::select! {
                () = stop.cancelled() => return,
                () = &mut lost => return stop_sending(&sends),
                () = drain.wake.notified() => {}
                () = tokio::time::sleep(rest.min(until_prune)) => {}
            }
        }
    }

    /// Prunes expired `mail_outbox` rows periodically while outbound mail sending is
    /// disabled, under the server lock `fence` proves, until `stop` or lock loss.
    pub(in crate::app) async fn prune_mail_loop(
        &self,
        fence: ServerFence,
        stop: CancellationToken,
    ) {
        let retention = self.inner.mail.drain.retention;
        let lost = self.server_lock_lost();
        tokio::pin!(lost);
        loop {
            match self
                .prune_mail_outbox(&fence, retention, &stop, lost.as_mut())
                .await
            {
                PruneStop::Done => {}
                PruneStop::Stopped | PruneStop::LockLost => return,
            }
            tokio::select! {
                () = stop.cancelled() => return,
                () = &mut lost => return,
                () = tokio::time::sleep(PRUNE_INTERVAL) => {}
            }
        }
    }

    /// Retries releasing leases left behind by a prior server at startup until the
    /// database accepts the update, or `stop` / `lost` fires.
    async fn release_mail_leases_at_start(
        &self,
        fence: &ServerFence,
        stop: &CancellationToken,
        mut lost: std::pin::Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> PruneStop {
        loop {
            match self.store().release_mail_leases(fence).await {
                Ok(0) => return PruneStop::Done,
                Ok(released) => {
                    tracing::warn!(
                        released,
                        "mail a server before left being sent is sent again: it may have left \
                         already"
                    );
                    return PruneStop::Done;
                }
                Err(error) => {
                    tracing::error!(
                        %error,
                        "the leases of the outbox were not let go of; retrying"
                    );
                    tokio::select! {
                        () = stop.cancelled() => return PruneStop::Stopped,
                        () = lost.as_mut() => return PruneStop::LockLost,
                        () = tokio::time::sleep(STORE_PAUSE) => {}
                    }
                }
            }
        }
    }

    /// Wakes the drain of the outbox: a message was queued, and is the server's
    /// background work until the drain has taken it up.
    pub(in crate::app) fn wake_mail(&self) {
        self.inner.mail.drain.wake(self.inner.background.token());
    }

    /// How long the drain rests when a claim of `lanes` (passing over `passing`) at
    /// `asked` found nothing: until the next message in `lanes` outside `passing` is
    /// due. One due by then could not be claimed (held by another transaction, or the
    /// lock was lost): the drain rests until it is woken rather than spin.
    async fn rest_of_drain(&self, asked: i64, lanes: &[MailLane], passing: &[String]) -> Duration {
        match self.store().next_mail_due(lanes, passing).await {
            Ok(Some(due)) if due <= asked => LONGEST_REST,
            Ok(Some(due)) => {
                let wait = due.saturating_sub(now_millis());
                Duration::from_millis(u64::try_from(wait).unwrap_or(0)).min(LONGEST_REST)
            }
            Ok(None) => LONGEST_REST,
            Err(error) => {
                tracing::error!(%error, "the outbox could not be read");
                STORE_PAUSE
            }
        }
    }

    /// Claims the next message `connection` may send: a recovery message only, unless
    /// one of the others' sendings is free; and passing over the organizations that
    /// send their share already, unless no other's message is due.
    async fn claim_mail(
        &self,
        drain: &Arc<Drain>,
        fence: ServerFence,
        connection: OwnedSemaphorePermit,
    ) -> Result<Claimed, AppError> {
        let other = Arc::clone(&drain.others).try_acquire_owned().ok();
        let lanes: &'static [MailLane] = if other.is_some() { &LANES } else { &LANES[..1] };
        let (passing, crowded) = {
            let sending = drain.sending();
            let crowded: Vec<String> = sending
                .orgs
                .iter()
                .filter(|(_, count)| **count >= drain.per_org)
                .map(|(org, _)| org.clone())
                .collect();
            (sending.ids.iter().cloned().collect::<Vec<_>>(), crowded)
        };
        let now = now_millis();
        let mut claim = MailClaim {
            now,
            lease_until: now.saturating_add(millis(LEASE)),
            lanes,
            passing_orgs: &crowded,
            passing: &passing,
        };
        let mut claimed = self.store().claim_mail(&fence, &claim).await?;
        if claimed.is_none() && !crowded.is_empty() {
            claim.passing_orgs = &[];
            claimed = self.store().claim_mail(&fence, &claim).await?;
        }
        let Some(mail) = claimed else {
            return Ok(Claimed::Nothing { lanes, passing });
        };
        let mut sending = drain.sending();
        sending.ids.insert(mail.id.clone());
        if let Some(org) = &mail.org_id {
            *sending.orgs.entry(org.clone()).or_default() += 1;
        }
        drop(sending);
        let held = Held {
            drain: Arc::clone(drain),
            fence,
            id: Some(mail.id.clone()),
            org: mail.org_id.clone(),
            token: Some(self.inner.background.token()),
            _connection: connection,
            _other: other.filter(|_| mail.kind.lane() != MailLane::Recovery),
        };
        Ok(Claimed::Message(Box::new((mail, held))))
    }

    /// Removes the messages whose outcome is older than `retention`, and gives up those
    /// that waited as long without one, one batch at a time under `fence`; stops before
    /// or between batches if `stop` or `lost` fires. What fails is logged and left for
    /// the next pass.
    async fn prune_mail_outbox(
        &self,
        fence: &ServerFence,
        retention: Duration,
        stop: &CancellationToken,
        mut lost: std::pin::Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> PruneStop {
        let now = now_millis();
        let before = now.saturating_sub(millis(retention));
        let mut removed = 0_u64;
        let mut given_up = 0_u64;
        let ended = loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => break PruneStop::Stopped,
                () = lost.as_mut() => break PruneStop::LockLost,
                () = std::future::ready(()) => {}
            }
            match self
                .store()
                .prune_mail_outbox_batch(fence, before, now)
                .await
            {
                Ok(batch) => {
                    removed += batch.removed;
                    for (kind, count) in batch.given_up {
                        given_up += count;
                        self.metrics().mail_outcomes(
                            kind.as_str(),
                            MailOutcome::GivenUp.as_str(),
                            count,
                        );
                    }
                    if !batch.more {
                        break PruneStop::Done;
                    }
                }
                Err(error) => {
                    tracing::error!(%error, "the outbox could not be pruned");
                    break PruneStop::Done;
                }
            }
        };
        if removed > 0 || given_up > 0 {
            tracing::info!(removed, given_up, "the outbox was pruned");
        }
        ended
    }
}
