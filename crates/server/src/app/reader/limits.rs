//! How often one user makes the reader fetch: [`PER_MINUTE`] fetches a minute, and up
//! to [`BURST`] at once after a pause. Each user is counted apart; each outbound fetch
//! counts one.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use tokio::time::Instant;

/// The fetches a minute a user may ask for.
pub(super) const PER_MINUTE: u64 = 30;
/// The most a user saves up.
pub(super) const BURST: u64 = 10;
/// What one fetch costs: a fetch comes back every `COST / PER_MINUTE` milliseconds.
const COST: u64 = 60_000;
/// How many users are remembered before those whose allowance is whole are forgotten.
const MOST_USERS: usize = 10_000;

/// What is left of a user's allowance, and when it was so.
#[derive(Debug, Clone, Copy)]
struct Allowance {
    left: u64,
    at: Instant,
}

/// The allowances of the users.
#[derive(Debug, Default)]
pub(crate) struct Allowances {
    users: Mutex<HashMap<String, Allowance>>,
}

impl Allowances {
    /// Counts one fetch of `user_id` at `now`.
    ///
    /// # Errors
    ///
    /// Returns how long the user is to wait if they asked too often.
    pub(super) fn take(&self, user_id: &str, now: Instant) -> Result<(), Duration> {
        self.take_up_to(user_id, 1, now).map(|_| ())
    }

    /// Counts up to `wanted` fetches of `user_id` at `now`, returning how many (`1..=wanted`)
    /// fit in the remaining allowance. Returns `Ok(0)` when `wanted == 0`.
    ///
    /// # Errors
    ///
    /// Returns how long the user is to wait if not even one fetch fits.
    pub(super) fn take_up_to(
        &self,
        user_id: &str,
        wanted: usize,
        now: Instant,
    ) -> Result<usize, Duration> {
        if wanted == 0 {
            return Ok(0);
        }
        let full = BURST * COST;
        let mut users = self
            .users
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if users.len() >= MOST_USERS && !users.contains_key(user_id) {
            users.retain(|_, allowance| refilled(*allowance, now) < full);
        }
        let allowance = users.entry(user_id.to_owned()).or_insert(Allowance {
            left: full,
            at: now,
        });
        let left = refilled(*allowance, now);
        if left < COST {
            return Err(Duration::from_millis((COST - left).div_ceil(PER_MINUTE)));
        }
        let available = usize::try_from(left / COST).unwrap_or(usize::MAX);
        let taken = wanted.min(available);
        let spent = u64::try_from(taken)
            .unwrap_or(u64::MAX)
            .saturating_mul(COST);
        *allowance = Allowance {
            left: left.saturating_sub(spent),
            at: now,
        };
        Ok(taken)
    }
}

/// What is left of `allowance` at `now`: [`PER_MINUTE`] units come back a millisecond.
fn refilled(allowance: Allowance, now: Instant) -> u64 {
    let waited = now.saturating_duration_since(allowance.at).as_millis();
    let waited = u64::try_from(waited).unwrap_or(u64::MAX);
    allowance
        .left
        .saturating_add(waited.saturating_mul(PER_MINUTE))
        .min(BURST * COST)
}

#[cfg(test)]
mod tests {
    use super::{Allowances, BURST, PER_MINUTE};
    use std::time::Duration;
    use tokio::time::Instant;

    #[test]
    fn a_user_fetches_a_burst_and_then_at_the_rate() {
        let allowances = Allowances::default();
        let start = Instant::now();
        for _ in 0..BURST {
            allowances.take("a", start).expect("within the burst");
        }
        let wait = allowances.take("a", start).expect_err("the burst is spent");
        assert_eq!(wait, Duration::from_millis(60_000 / PER_MINUTE));
        allowances
            .take("b", start)
            .expect("another user is counted apart");
        allowances.take("a", start + wait).expect("one came back");
        allowances.take("a", start + wait).expect_err("only one");
    }

    #[test]
    fn take_up_to_charges_each_fetch_and_caps_at_remaining_allowance() {
        let allowances = Allowances::default();
        let start = Instant::now();
        assert_eq!(allowances.take_up_to("batch", 0, start), Ok(0));
        assert_eq!(allowances.take_up_to("batch", 5, start), Ok(5));
        assert_eq!(allowances.take_up_to("batch", 4, start), Ok(4));
        assert_eq!(
            allowances.take_up_to("batch", 5, start),
            Ok(1),
            "only one token left of the 10 burst"
        );
        assert!(
            allowances.take_up_to("batch", 5, start).is_err(),
            "exhausted after 10 fetches"
        );
    }
}
