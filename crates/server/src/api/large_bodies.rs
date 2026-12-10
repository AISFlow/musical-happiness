//! A bound on the large JSON bodies in flight: how many bodies over 64 KiB
//! ([`UNAUTHENTICATED_BODY_LIMIT`]) the routes that take JSON read and decode at once.
//!
//! One body is bounded by `max_request_bytes` (12 MiB unless set), but decoding it costs
//! a multiple of that: about 21 times its length into a [`serde_json::Value`], as a
//! document and a message to the MCP endpoint are decoded. Nothing else bounds how many
//! are decoded together. So a body takes a [`Permit`] of its account's as what it has
//! sent passes 64 KiB, whatever length it declares: a body is large for what it sends,
//! not for what it says it will. It holds the permit until its handler has answered.
//!
//! Until it has arrived whole, a body that holds a permit must keep coming: a pause of
//! more than [`LARGE_BODY_IDLE`], or less than [`LARGE_BODY_RATE`] on average once
//! [`LARGE_BODY_GRACE`] has passed, gives the permit back at once, and the request is
//! answered 408 (`request_too_slow`). So the time a body may hold a permit follows its
//! length, and a sender that stalls or drips holds one for seconds; one whose client is
//! gone ([`ClientGone`]) gives it back at once.
//!
//! One account holds at most `max_concurrent_large_bodies_per_account` permits, so that
//! it cannot take the whole server's `max_concurrent_large_bodies`. A body that finds
//! none free is refused with 429 (`large_bodies_busy`) and `Retry-After`. A smaller body
//! never takes a permit.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::ClientGone;
use super::limits::UNAUTHENTICATED_BODY_LIMIT;
use crate::config::large_bodies::LargeBodySettings;
use crate::error::AppError;

/// The longest a body that holds a permit may send nothing: a sender that stalls gives
/// the permit back after this, whatever length it declared.
pub(crate) const LARGE_BODY_IDLE: Duration = Duration::from_secs(5);

/// How long a body that holds a permit has before it must have kept
/// [`LARGE_BODY_RATE`]: the shortest time a body that drips holds a permit.
pub(crate) const LARGE_BODY_GRACE: Duration = Duration::from_secs(10);

/// The slowest a body that holds a permit may come on average, past 64 KiB, in bytes a
/// second (512 kbit/s): 12 MiB may take up to about 3 minutes 20 seconds.
pub(crate) const LARGE_BODY_RATE: u64 = 64 * 1024;

/// The `Retry-After` of a refusal, in seconds: a body is decoded in well under one.
const RETRY_AFTER_SECONDS: u64 = 1;

/// Why no code that holds the lock of [`LargeBodies`] panics, so that it is never poisoned.
const NEVER_POISONED: &str = "the counts of the permits are changed without a panic";

/// The permits for large bodies: how many the server and each account hold.
#[derive(Debug)]
pub(crate) struct LargeBodies {
    /// How many one account may hold at once.
    per_account: usize,
    /// How many the server gives out at once.
    server: usize,
    held: Mutex<Held>,
}

/// The permits given out.
#[derive(Debug, Default)]
struct Held {
    /// By every account.
    total: usize,
    /// By each account that holds any, by its user's identifier.
    by_account: HashMap<String, usize>,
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

    /// Takes a permit for a body of `account`, the identifier of the user who sends it.
    ///
    /// # Errors
    ///
    /// Returns 429 (`large_bodies_busy`, with `Retry-After`) where the account or the
    /// server holds as many permits as it may.
    pub(crate) fn take(self: &Arc<Self>, account: &str) -> Result<Permit, AppError> {
        let mut held = self.held.lock().expect(NEVER_POISONED);
        let of_account = held.by_account.get(account).copied().unwrap_or(0);
        if held.total >= self.server || of_account >= self.per_account {
            return Err(AppError::large_bodies_busy(RETRY_AFTER_SECONDS));
        }
        held.total += 1;
        *held.by_account.entry(account.to_owned()).or_default() += 1;
        Ok(Permit {
            bodies: Arc::clone(self),
            account: account.to_owned(),
        })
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
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut held = self.bodies.held.lock().expect(NEVER_POISONED);
        held.total = held.total.saturating_sub(1);
        if let Some(count) = held.by_account.get_mut(&self.account) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                held.by_account.remove(&self.account);
            }
        }
    }
}

/// The large body of one request whose account may send one: the permit it took once it
/// passed 64 KiB, and how it has come since.
#[derive(Debug)]
pub(crate) struct AccountBody {
    bodies: Arc<LargeBodies>,
    account: String,
    held: Option<Pace>,
    /// Cancelled once the request's client is gone, where the request tells.
    gone: Option<CancellationToken>,
}

/// A permit a body holds, and how the body has come since it took it.
#[derive(Debug)]
struct Pace {
    _permit: Permit,
    /// When the body took the permit.
    taken: Instant,
    /// When the last piece of the body came.
    last: Instant,
    /// How many bytes of the body came past 64 KiB.
    past: u64,
}

impl AccountBody {
    /// The body of a request of `account`'s, which has taken no permit yet.
    pub(crate) fn new(bodies: Arc<LargeBodies>, account: String) -> Self {
        Self {
            bodies,
            account,
            held: None,
            gone: None,
        }
    }

    /// Gives the permit back as soon as the request's client is gone, while the body is
    /// still to come.
    pub(crate) fn watch(&mut self, ClientGone(gone): &ClientGone) {
        self.gone = Some(gone.clone());
    }

    /// Counts the body as read up to `length` bytes, as each piece comes: past 64 KiB it
    /// takes its permit, unless it holds it already.
    ///
    /// # Errors
    ///
    /// As [`LargeBodies::take`].
    pub(crate) fn read_up_to(&mut self, length: u64) -> Result<(), AppError> {
        let Some(past) = length
            .checked_sub(UNAUTHENTICATED_BODY_LIMIT.0)
            .filter(|past| *past > 0)
        else {
            return Ok(());
        };
        let now = Instant::now();
        match &mut self.held {
            Some(pace) => {
                pace.last = now;
                pace.past = past;
            }
            None => {
                self.held = Some(Pace {
                    _permit: self.bodies.take(&self.account)?,
                    taken: now,
                    last: now,
                    past,
                });
            }
        }
        Ok(())
    }

    /// Waits for `piece`, the next piece of the body: while the body holds its permit, no
    /// longer than its pace allows, nor once its client is gone.
    ///
    /// # Errors
    ///
    /// Returns 408 (`request_too_slow`) for a body that fell behind its pace, and 400 for
    /// one whose client is gone.
    pub(crate) async fn wait_for<T>(&self, piece: impl Future<Output = T>) -> Result<T, AppError> {
        let Some(pace) = &self.held else {
            return Ok(piece.await);
        };
        let paced = tokio::time::timeout_at(pace.deadline(), piece);
        let Some(gone) = &self.gone else {
            return paced.await.map_err(|_elapsed| AppError::request_too_slow());
        };
        tokio::select! {
            piece = paced => piece.map_err(|_elapsed| AppError::request_too_slow()),
            () = gone.cancelled() => Err(AppError::bad_request(
                "the client went away before its request body came",
            )),
        }
    }

    /// Gives the permit back, as a body that is refused does before what is left of it
    /// is read and thrown away.
    pub(crate) fn give_back(&mut self) {
        self.held = None;
    }
}

impl Pace {
    /// The pause of [`LARGE_BODY_IDLE`] after the last piece, or where the body would
    /// fall under [`LARGE_BODY_RATE`] past [`LARGE_BODY_GRACE`], whichever comes first.
    fn deadline(&self) -> Instant {
        let idle = self.last + LARGE_BODY_IDLE;
        let kept = Duration::from_millis(self.past.saturating_mul(1000) / LARGE_BODY_RATE);
        self.taken
            .checked_add(LARGE_BODY_GRACE.saturating_add(kept))
            .map_or(idle, |paced| idle.min(paced))
    }
}

#[cfg(test)]
mod tests;
