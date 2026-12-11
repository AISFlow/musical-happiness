//! The query lane's breakers: a provider that failed [`FAILURES_TO_OPEN`] times in a row
//! is left alone for [`OPEN_FOR`], the searches meanwhile going on by their words alone
//! at once rather than wait out its timeout; then one search tries it again, and its
//! answer closes the breaker or opens it again. One breaker for the platform's lane, and
//! one for each organization's own provider: an organization's failing key leaves the
//! others' searches as they were.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How many failures in a row open a breaker.
pub(super) const FAILURES_TO_OPEN: u32 = 3;

/// How long an open breaker leaves its provider alone.
pub(super) const OPEN_FOR: Duration = Duration::from_secs(30);

/// The most breakers kept: past it, the closed ones are forgotten first.
const MOST_KEPT: usize = 1_024;

/// Whose provider a breaker is of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Whose {
    /// The platform's query lane.
    Platform,
    /// An organization's own provider.
    Org(String),
}

#[derive(Debug, Clone, Copy, Default)]
struct State {
    failures: u32,
    open_until: Option<Instant>,
    /// Since when a search is trying the provider again after it was open: a try whose
    /// search was given up before its answer lets another try after [`OPEN_FOR`].
    trying_since: Option<Instant>,
}

impl State {
    /// Whether this entry still holds an active open window or in-flight probe at `now`.
    fn is_active_open(&self, now: Instant) -> bool {
        self.open_until.is_some_and(|until| now < until)
            || self
                .trying_since
                .is_some_and(|since| now < since + OPEN_FOR)
    }
}

/// The breakers, by whose provider they are of.
#[derive(Debug, Default)]
pub(crate) struct Breakers(Mutex<HashMap<Whose, State>>);

impl Breakers {
    fn with<T>(&self, work: impl FnOnce(&mut HashMap<Whose, State>) -> T) -> T {
        work(
            &mut self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Whether a search may call `whose` provider at `now`: its breaker is closed, or it
    /// was open long enough and this search is the one that tries it again.
    pub(crate) fn admits(&self, whose: &Whose, now: Instant) -> bool {
        self.with(|states| {
            let Some(state) = states.get_mut(whose) else {
                return true;
            };
            let tried_long_ago = state
                .trying_since
                .is_none_or(|since| now >= since + OPEN_FOR);
            match state.open_until {
                None => true,
                Some(until) if now >= until && tried_long_ago => {
                    state.trying_since = Some(now);
                    true
                }
                Some(_) => false,
            }
        })
    }

    /// `whose` provider answered: its breaker closes.
    pub(crate) fn succeeded(&self, whose: &Whose) {
        self.with(|states| {
            states.remove(whose);
        });
    }

    /// `whose` provider failed at `now`: its breaker opens at the
    /// [`FAILURES_TO_OPEN`]th failure in a row, and again at the failure of a try.
    pub(crate) fn failed(&self, whose: &Whose, now: Instant) {
        self.with(|states| {
            if states.len() >= MOST_KEPT && !states.contains_key(whose) {
                states.retain(|key, state| *key == Whose::Platform || state.is_active_open(now));
                if states.len() >= MOST_KEPT {
                    if *whose == Whose::Platform {
                        if let Some(evict) = states
                            .keys()
                            .find(|key| matches!(key, Whose::Org(_)))
                            .cloned()
                        {
                            states.remove(&evict);
                        }
                    } else {
                        return;
                    }
                }
            }
            let state = states.entry(whose.clone()).or_default();
            state.failures = state.failures.saturating_add(1);
            if state.trying_since.is_some() || state.failures >= FAILURES_TO_OPEN {
                state.open_until = Some(now + OPEN_FOR);
                state.trying_since = None;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_breaker_opens_at_the_third_failure_in_a_row_and_one_search_tries_again_after() {
        let breakers = Breakers::default();
        let platform = Whose::Platform;
        let now = Instant::now();
        for _ in 0..FAILURES_TO_OPEN - 1 {
            breakers.failed(&platform, now);
            assert!(breakers.admits(&platform, now), "closed before the third");
        }
        breakers.failed(&platform, now);
        assert!(!breakers.admits(&platform, now), "open at the third");
        assert!(
            breakers.admits(&Whose::Org("o".to_owned()), now),
            "another's provider is not the platform's"
        );
        let later = now + OPEN_FOR;
        assert!(breakers.admits(&platform, later), "one search tries again");
        assert!(!breakers.admits(&platform, later), "and only one");
        breakers.failed(&platform, later);
        assert!(
            !breakers.admits(&platform, later),
            "a failed try opens it again"
        );
        let after = later + OPEN_FOR;
        assert!(breakers.admits(&platform, after));
        assert!(
            breakers.admits(&platform, after + OPEN_FOR),
            "a try given up before its answer lets another try"
        );
        breakers.succeeded(&platform);
        assert!(
            breakers.admits(&platform, after) && breakers.admits(&platform, after),
            "closed"
        );
    }

    #[test]
    fn expired_breakers_are_evicted_at_capacity_and_platform_keeps_a_slot() {
        let breakers = Breakers::default();
        let now = Instant::now();
        for i in 0..MOST_KEPT {
            let org = Whose::Org(format!("org-{i}"));
            for _ in 0..FAILURES_TO_OPEN {
                breakers.failed(&org, now);
            }
            assert!(!breakers.admits(&org, now));
        }
        // While all MOST_KEPT org breakers are actively open, the platform still gets a slot.
        for _ in 0..FAILURES_TO_OPEN {
            breakers.failed(&Whose::Platform, now);
        }
        assert!(
            !breakers.admits(&Whose::Platform, now),
            "platform breaker opens even when tenant breakers are at capacity"
        );
        // Once all entries expire past OPEN_FOR, a fresh org can accumulate failures and open.
        let later = now + OPEN_FOR + Duration::from_secs(1);
        let fresh = Whose::Org("fresh-org".to_owned());
        for _ in 0..FAILURES_TO_OPEN {
            breakers.failed(&fresh, later);
        }
        assert!(
            !breakers.admits(&fresh, later),
            "expired entries must be evicted so fresh providers can open"
        );
    }
}
