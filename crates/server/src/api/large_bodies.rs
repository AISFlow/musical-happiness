//! A bound on the large JSON bodies in flight: how many bodies over 64 KiB
//! ([`UNAUTHENTICATED_BODY_LIMIT`]) the routes that take JSON read and decode at once.
//!
//! One body is bounded by `max_request_bytes` (12 MiB unless set), but decoding it costs
//! a multiple of that: about 21 times its length into a [`serde_json::Value`], as a
//! document and a message to the MCP endpoint are decoded. Nothing else bounds how many
//! are decoded together. So a body takes a [`Permit`] of its account's as what it has
//! sent passes 64 KiB (the line), whatever length it declares: a body is large for what
//! it sends, not for what it says it will. It holds the permit until its handler has
//! answered.
//!
//! A body must keep coming until it has arrived whole, or it is cut off with 408
//! (`request_too_slow`) and gives its permit back at once:
//!
//! - It may pause for no more than [`LARGE_BODY_IDLE`], below the line or past it.
//! - Below it, holding no permit, it must reach the line within [`LARGE_BODY_GRACE`] and
//!   the second its 64 KiB take at [`LARGE_BODY_RATE`]: a body cannot wait there.
//! - Past it, from the moment it took its permit, it must have come at
//!   [`LARGE_BODY_RATE`] on average, counting the 64 KiB before the line, which give it a
//!   second in hand. Its account's grace gives one of its bodies at a time
//!   [`LARGE_BODY_GRACE`] more, and at most half the server's permits are lent a grace at
//!   once. A body that falls behind its second in hand needs the grace, and its account
//!   has none for [`LARGE_BODY_GRACE_COOLDOWN`] after it ends.
//!
//! So a permit costs whoever keeps it 64 KiB a second however its requests are sent,
//! but for an account's grace: ten seconds for one of its bodies, once in 71. A body
//! whose client is gone ([`ClientGone`]) gives its permit back at once. What the bound
//! costs in numbers is said where it is configured ([`crate::config::large_bodies`]).
//!
//! One account holds at most `max_concurrent_large_bodies_per_account` permits, so that
//! it cannot take the whole server's `max_concurrent_large_bodies`. A body that finds
//! none free is refused with 429 (`large_bodies_busy`) and a `Retry-After` of about as
//! long as permits are held ([`retry_after`]): a permit is held while its body comes,
//! which at the floor is minutes, so a client told to come back in a second would only be
//! refused again. A smaller body never takes a permit.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::ClientGone;
use super::limits::UNAUTHENTICATED_BODY_LIMIT;
use crate::config::large_bodies::LargeBodySettings;
use crate::error::AppError;

pub(crate) mod slot_pace;

/// The longest a body may send nothing, below the line or past it.
pub(crate) const LARGE_BODY_IDLE: Duration = Duration::from_secs(5);

/// How far behind [`LARGE_BODY_RATE`] an account's grace lets one of its bodies fall,
/// and how long a body below the line has to reach it, besides the second its 64 KiB
/// take at that rate.
pub(crate) const LARGE_BODY_GRACE: Duration = Duration::from_secs(10);

/// How long an account has no grace after a body of its needed it.
pub(crate) const LARGE_BODY_GRACE_COOLDOWN: Duration = Duration::from_secs(60);

/// The slowest a body may come on average, in bytes a second (512 kbit/s): 12 MiB may
/// take 3 minutes 12 seconds, and 10 seconds more on its account's grace.
pub(crate) const LARGE_BODY_RATE: u64 = 64 * 1024;

/// The longest `Retry-After` of a refusal: a client is told to try again within a
/// minute, though a body at its floor may hold its permit for longer.
const MOST_RETRY_AFTER: Duration = Duration::from_secs(60);

/// Why no code that holds the lock of [`LargeBodies`] panics, so that it is never poisoned.
const NEVER_POISONED: &str = "the counts of the permits are changed without a panic";

/// The `Retry-After` of a refusal, in whole seconds: `holding`, how long permits are held,
/// from one second to [`MOST_RETRY_AFTER`].
fn retry_after(holding: Duration) -> u64 {
    let seconds = holding.as_secs() + u64::from(holding.subsec_nanos() > 0);
    seconds.clamp(1, MOST_RETRY_AFTER.as_secs())
}

/// How long `bytes` of a body take at [`LARGE_BODY_RATE`].
fn at_the_floor(bytes: u64) -> Duration {
    Duration::from_micros(bytes.saturating_mul(1_000_000) / LARGE_BODY_RATE)
}

/// The permits for large bodies: how many the server and each account hold, and the
/// accounts' graces.
#[derive(Debug)]
pub(crate) struct LargeBodies {
    /// How many one account may hold at once.
    per_account: usize,
    /// How many the server gives out at once.
    server: usize,
    held: Mutex<Held>,
}

/// The permits given out, and the graces lent and spent.
#[derive(Debug, Default)]
struct Held {
    /// By every account.
    total: usize,
    /// By each account that holds any, by its user's identifier.
    by_account: HashMap<String, usize>,
    /// How many graces are lent.
    lent: usize,
    /// The accounts whose grace is lent or spent, by their users' identifiers.
    graces: HashMap<String, Grace>,
    /// How long permits have been held lately: each permit given back moves it half the
    /// way to how long that one was held.
    holding: Duration,
    /// The permits held, by their accounts and when they were taken.
    holders: Vec<(String, Instant)>,
}

/// An account's grace, where it has not got it to lend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grace {
    /// Lent to one of its bodies.
    Lent,
    /// Spent by one of its bodies, until then.
    Spent(Instant),
}

impl LargeBodies {
    /// The permits of a server configured with `settings`.
    pub(crate) fn new(settings: LargeBodySettings) -> Self {
        let count = |setting: u32| usize::try_from(setting).unwrap_or(usize::MAX).max(1);
        Self {
            per_account: count(settings.max_concurrent_large_bodies_per_account),
            server: count(settings.max_concurrent_large_bodies),
            held: Mutex::default(),
        }
    }

    /// Takes a permit for a body of `account`, the identifier of the user who sends it,
    /// with the account's grace where it has it to lend and fewer than half the server's
    /// permits are lent one.
    ///
    /// # Errors
    ///
    /// Returns 429 (`large_bodies_busy`, with `Retry-After`) where the account or the
    /// server holds as many permits as it may.
    pub(crate) fn take(self: &Arc<Self>, account: &str) -> Result<Permit, AppError> {
        let now = Instant::now();
        let mut held = self.held.lock().expect(NEVER_POISONED);
        let of_account = held.by_account.get(account).copied().unwrap_or(0);
        let account_full = of_account >= self.per_account;
        if account_full || held.total >= self.server {
            // The wait is as long as permits have been held lately, or as the youngest of
            // those in the way has been so far: the account's own where it holds all it may.
            let in_the_way = held
                .holders
                .iter()
                .filter(|(holder, _)| !account_full || holder == account)
                .map(|(_, taken)| now.saturating_duration_since(*taken))
                .min()
                .unwrap_or_default();
            let holding = held.holding.max(in_the_way);
            return Err(AppError::large_bodies_busy(retry_after(holding)));
        }
        held.total += 1;
        held.holders.push((account.to_owned(), now));
        *held.by_account.entry(account.to_owned()).or_default() += 1;
        let to_lend = match held.graces.get(account) {
            None => true,
            Some(Grace::Spent(until)) => *until <= now,
            Some(Grace::Lent) => false,
        };
        let graced = to_lend && held.lent < self.server.div_ceil(2);
        if graced {
            held.lent += 1;
            held.graces.insert(account.to_owned(), Grace::Lent);
        }
        Ok(Permit {
            bodies: Arc::clone(self),
            account: account.to_owned(),
            graced,
            taken: now,
        })
    }

    /// Takes back the grace `account` lent, spent until `spent` where its body needed
    /// it. Graces spent that have come back are forgotten.
    fn give_grace_back(&self, account: &str, spent: Option<Instant>) {
        let mut held = self.held.lock().expect(NEVER_POISONED);
        held.lent = held.lent.saturating_sub(1);
        match spent {
            None => {
                held.graces.remove(account);
            }
            Some(until) => {
                let now = Instant::now();
                held.graces
                    .retain(|_, grace| !matches!(grace, Grace::Spent(back) if *back <= now));
                held.graces.insert(account.to_owned(), Grace::Spent(until));
            }
        }
    }

    /// How many permits are held, by every account.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.held.lock().expect(NEVER_POISONED).total
    }
}

/// A permit to read and decode one large body, given back when it is dropped.
#[derive(Debug)]
#[must_use = "the permit is given back as soon as it is dropped"]
pub(crate) struct Permit {
    bodies: Arc<LargeBodies>,
    account: String,
    /// Whether it came with its account's grace.
    graced: bool,
    /// When it was taken.
    taken: Instant,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut held = self.bodies.held.lock().expect(NEVER_POISONED);
        held.holding = (held.holding + self.taken.elapsed()) / 2;
        let this = (&self.account, self.taken);
        if let Some(at) = held
            .holders
            .iter()
            .position(|(holder, taken)| (holder, *taken) == this)
        {
            held.holders.swap_remove(at);
        }
        held.total = held.total.saturating_sub(1);
        if let Some(count) = held.by_account.get_mut(&self.account) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                held.by_account.remove(&self.account);
            }
        }
    }
}

/// Why a body was cut off before it came whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cut {
    /// It fell behind its pace: answered 408 (`request_too_slow`), once what is left of
    /// it has been read and thrown away.
    Slow,
    /// Its client is gone: answered 400, with nothing left to read.
    Gone,
}

impl From<Cut> for AppError {
    fn from(cut: Cut) -> Self {
        match cut {
            Cut::Slow => Self::request_too_slow(),
            Cut::Gone => Self::bad_request("the client went away before its request body came"),
        }
    }
}

/// The body of one request whose account may send a large one: how it has come, and the
/// permit it took once it passed the line.
#[derive(Debug)]
pub(crate) struct AccountBody {
    bodies: Arc<LargeBodies>,
    account: String,
    /// When it was first waited for.
    started: Option<Instant>,
    /// When its last bytes came.
    last: Option<Instant>,
    /// How many bytes came.
    read: u64,
    held: Option<Pace>,
    /// Cancelled once the request's client is gone, where the request tells.
    gone: Option<CancellationToken>,
}

/// A permit a body holds, and how the body has come since it took it.
#[derive(Debug)]
struct Pace {
    permit: Permit,
    /// When the body took the permit.
    taken: Instant,
    /// How many bytes of the body came past the line.
    past: u64,
    /// Whether the body still has its account's grace to give back.
    owes_grace: bool,
}

impl AccountBody {
    /// The body of a request of `account`'s, which has taken no permit yet.
    pub(crate) fn new(bodies: Arc<LargeBodies>, account: String) -> Self {
        Self {
            bodies,
            account,
            started: None,
            last: None,
            read: 0,
            held: None,
            gone: None,
        }
    }

    /// Gives the permit back as soon as the request's client is gone, while the body is
    /// still to come.
    pub(crate) fn watch(&mut self, ClientGone(gone): &ClientGone) {
        self.gone = Some(gone.clone());
    }

    /// Counts the body as read up to `length` bytes, as each piece comes: past the line
    /// it takes its permit, unless it holds it already.
    ///
    /// # Errors
    ///
    /// As [`LargeBodies::take`].
    pub(crate) fn read_up_to(&mut self, length: u64) -> Result<(), AppError> {
        let now = Instant::now();
        if length > self.read {
            self.read = length;
            self.last = Some(now);
        }
        let Some(past) = length
            .checked_sub(UNAUTHENTICATED_BODY_LIMIT.0)
            .filter(|past| *past > 0)
        else {
            return Ok(());
        };
        if let Some(pace) = &mut self.held {
            pace.past = past;
            return Ok(());
        }
        let permit = self.bodies.take(&self.account)?;
        self.held = Some(Pace {
            owes_grace: permit.graced,
            permit,
            taken: now,
            past,
        });
        Ok(())
    }

    /// Settles the account's grace now that the body has come whole: it keeps its permit
    /// until its handler has answered, but needs no more grace.
    pub(crate) fn arrived(&mut self) {
        if let Some(pace) = &mut self.held {
            pace.settle(Instant::now());
        }
    }

    /// Waits for `piece`, the next piece of the body: no longer than its pace allows, nor
    /// once its client is gone.
    ///
    /// # Errors
    ///
    /// Returns [`Cut::Slow`] for a body that fell behind its pace, and [`Cut::Gone`] for
    /// one whose client is gone.
    pub(crate) async fn wait_for<T>(&mut self, piece: impl Future<Output = T>) -> Result<T, Cut> {
        let paced = tokio::time::timeout_at(self.deadline(), piece);
        let Some(gone) = &self.gone else {
            return paced.await.map_err(|_elapsed| Cut::Slow);
        };
        tokio::select! {
            piece = paced => piece.map_err(|_elapsed| Cut::Slow),
            () = gone.cancelled() => Err(Cut::Gone),
        }
    }

    /// Gives the permit back, as a body that is refused does before what is left of it
    /// is read and thrown away.
    pub(crate) fn give_back(&mut self) {
        self.held = None;
    }

    /// When the body is cut off unless more of it has come: a pause of
    /// [`LARGE_BODY_IDLE`], or where it falls behind its pace.
    fn deadline(&mut self) -> Instant {
        let started = *self.started.get_or_insert_with(Instant::now);
        let idle = self.last.unwrap_or(started) + LARGE_BODY_IDLE;
        let paced = match &self.held {
            Some(pace) => pace.deadline(),
            None => {
                started.checked_add(LARGE_BODY_GRACE + at_the_floor(UNAUTHENTICATED_BODY_LIMIT.0))
            }
        };
        paced.map_or(idle, |paced| idle.min(paced))
    }
}

impl Pace {
    /// Where the body falls behind [`LARGE_BODY_RATE`] since it took its permit, counting
    /// the 64 KiB before the line, with its account's grace where it was lent it.
    fn deadline(&self) -> Option<Instant> {
        let grace = if self.permit.graced {
            LARGE_BODY_GRACE
        } else {
            Duration::ZERO
        };
        self.taken.checked_add(grace.saturating_add(self.kept()))
    }

    /// How long what the body sent, the 64 KiB before the line with it, keeps it at the
    /// floor since it took its permit.
    fn kept(&self) -> Duration {
        at_the_floor(UNAUTHENTICATED_BODY_LIMIT.0.saturating_add(self.past))
    }

    /// Gives the account's grace back, if the body was lent it, as the body ends at
    /// `end`: spent for [`LARGE_BODY_GRACE_COOLDOWN`] where the body was behind the floor
    /// then, and so needed it.
    fn settle(&mut self, end: Instant) {
        if !std::mem::replace(&mut self.owes_grace, false) {
            return;
        }
        let behind = self
            .taken
            .checked_add(self.kept())
            .is_some_and(|kept| end > kept);
        let spent = behind.then(|| end + LARGE_BODY_GRACE_COOLDOWN);
        self.permit
            .bodies
            .give_grace_back(&self.permit.account, spent);
    }
}

impl Drop for Pace {
    fn drop(&mut self) {
        self.settle(Instant::now());
    }
}

#[cfg(test)]
mod tests;
