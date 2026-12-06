//! How many messages each key (an account, a workspace, an organization) was given
//! within the last hour.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::time::Instant;

use crate::auth::limiter::RetryAfter;

/// The window the hourly limit counts messages in.
const WINDOW: Duration = Duration::from_hours(1);

/// Identifies one recorded quota entry so [`HourlyQuota::give_back`] removes only the
/// caller's own reservation (never a concurrent caller's or an already-expired entry).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) struct Reservation(u64);

/// Why messages were not taken; nothing was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal<E> {
    /// The key would pass its limit; enough earlier messages leave after this.
    Limit(RetryAfter),
    /// The messages fit within the hour, but finding a place for them failed so.
    Unplaced(E),
}

/// One recorded batch inside a key's sliding window.
#[derive(Debug, Clone, Copy)]
struct Entry {
    id: Reservation,
    at: Instant,
    count: u32,
}

/// Messages admitted per key, as oldest-first entries, kept in memory.
#[derive(Debug, Default)]
pub(super) struct HourlyQuota {
    next_id: AtomicU64,
    admitted: Mutex<HashMap<String, VecDeque<Entry>>>,
}

impl HourlyQuota {
    fn next_reservation(&self) -> Reservation {
        Reservation(self.next_id.fetch_add(1, Ordering::Relaxed))
    }

    /// Records `messages` for `key` if they fit within `per_hour` over the last hour
    /// and `place` finds room for them, returning its [`Reservation`] and what `place`
    /// found. Both are decided under one lock, so no other request is counted in
    /// between. The limit is the caller's, as it may differ from key to key.
    ///
    /// # Errors
    /// Returns [`Refusal::Limit`] with how long until enough earlier messages leave the
    /// window, or [`Refusal::Unplaced`] with what `place` failed with; nothing is
    /// recorded.
    pub(super) fn take<T, E>(
        &self,
        key: &str,
        messages: u32,
        per_hour: u32,
        now: Instant,
        place: impl FnOnce() -> Result<T, E>,
    ) -> Result<(Reservation, T), Refusal<E>> {
        let mut admitted = self.admitted.lock().expect("mail quota lock poisoned");
        // Forget keys with nothing in the window, so the map stays as small as the
        // keys that were given mail within the hour.
        admitted.retain(|_, entries| {
            while entries
                .front()
                .is_some_and(|entry| now.saturating_duration_since(entry.at) >= WINDOW)
            {
                entries.pop_front();
            }
            !entries.is_empty()
        });
        let earlier = admitted.get(key);
        let mut used: u32 = earlier.map_or(0, |entries| entries.iter().map(|e| e.count).sum());
        if used.saturating_add(messages) > per_hour {
            // The configuration keeps a request's messages within every hourly limit,
            // so the window always empties far enough.
            let mut wait = WINDOW;
            for entry in earlier.into_iter().flatten() {
                used -= entry.count;
                if used.saturating_add(messages) <= per_hour {
                    wait = (entry.at + WINDOW).saturating_duration_since(now);
                    break;
                }
            }
            return Err(Refusal::Limit(RetryAfter(wait)));
        }
        let placed = place().map_err(Refusal::Unplaced)?;
        let id = self.next_reservation();
        admitted
            .entry(key.to_owned())
            .or_default()
            .push_back(Entry {
                id,
                at: now,
                count: messages,
            });
        Ok((id, placed))
    }

    /// Checks each key in `keys` against `per_hour` at `now` under one lock, recording
    /// one message for each key that fits within its hourly window and returning
    /// `Some(Reservation)` at its index, or `None` without recording anything for keys
    /// already at `per_hour`.
    pub(super) fn take_each<S: AsRef<str>>(
        &self,
        keys: &[S],
        per_hour: u32,
        now: Instant,
    ) -> Vec<Option<Reservation>> {
        let mut admitted = self.admitted.lock().expect("mail quota lock poisoned");
        admitted.retain(|_, entries| {
            while entries
                .front()
                .is_some_and(|entry| now.saturating_duration_since(entry.at) >= WINDOW)
            {
                entries.pop_front();
            }
            !entries.is_empty()
        });
        keys.iter()
            .map(|key| {
                let key = key.as_ref();
                let used: u32 = admitted
                    .get(key)
                    .map_or(0, |entries| entries.iter().map(|e| e.count).sum());
                if used.saturating_add(1) > per_hour {
                    None
                } else {
                    let id = self.next_reservation();
                    admitted
                        .entry(key.to_owned())
                        .or_default()
                        .push_back(Entry {
                            id,
                            at: now,
                            count: 1,
                        });
                    Some(id)
                }
            })
            .collect()
    }

    /// Gives `key` back the exact entry recorded under `reservation`: one that was not
    /// queued after all. A reservation that already expired or was refunded is a no-op,
    /// leaving concurrent callers' entries untouched.
    pub(super) fn give_back(&self, key: &str, reservation: Reservation) {
        let mut admitted = self.admitted.lock().expect("mail quota lock poisoned");
        if let Some(entries) = admitted.get_mut(key) {
            if let Some(pos) = entries.iter().position(|entry| entry.id == reservation) {
                entries.remove(pos);
            }
            if entries.is_empty() {
                admitted.remove(key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(quota: &HourlyQuota, key: &str, messages: u32, at: Instant) -> Option<Duration> {
        match quota.take(key, messages, 5, at, || Ok::<_, ()>(())) {
            Ok(_) => None,
            Err(Refusal::Limit(RetryAfter(wait))) => Some(wait),
            Err(Refusal::Unplaced(())) => panic!("placing always succeeds here"),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_message_given_back_frees_its_place_in_the_hour() {
        let quota = HourlyQuota::default();
        let start = Instant::now();
        let (first, ()) = quota
            .take("u1", 4, 5, start, || Ok::<_, ()>(()))
            .expect("first");
        let (second, ()) = quota
            .take("u1", 1, 5, start, || Ok::<_, ()>(()))
            .expect("second");
        assert!(take(&quota, "u1", 1, start).is_some(), "the hour is full");
        // Refunding `first` removes only its batch of 4, leaving `second` (1) intact.
        quota.give_back("u1", first);
        assert_eq!(take(&quota, "u1", 4, start), None, "first batch freed");
        assert!(
            take(&quota, "u1", 1, start).is_some(),
            "second reservation still counts"
        );
        // Refunding `first` again is a no-op.
        quota.give_back("u1", first);
        assert!(take(&quota, "u1", 1, start).is_some());
        quota.give_back("u1", second);
        assert_eq!(take(&quota, "u1", 1, start), None, "second freed");
        quota.give_back("nobody", first);
        assert!(quota.admitted.lock().expect("lock").get("nobody").is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn giving_back_an_expired_reservation_does_not_remove_a_newer_entry() {
        let quota = HourlyQuota::default();
        let start = Instant::now();
        let (old, ()) = quota
            .take("u1", 1, 1, start, || Ok::<_, ()>(()))
            .expect("old");
        let later = start + WINDOW;
        let (_fresh, ()) = quota
            .take("u1", 1, 1, later, || Ok::<_, ()>(()))
            .expect("fresh after window");
        // `old` was pruned when `fresh` was taken; giving `old` back must not drop `fresh`.
        quota.give_back("u1", old);
        assert!(
            quota.take("u1", 1, 1, later, || Ok::<_, ()>(())).is_err(),
            "fresh reservation must remain accounted for"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_key_waits_until_its_oldest_messages_leave_the_hour() {
        let quota = HourlyQuota::default();
        let start = Instant::now();
        assert_eq!(take(&quota, "w1", 3, start), None);
        assert_eq!(take(&quota, "w1", 2, start + Duration::from_mins(10)), None);
        assert_eq!(
            take(&quota, "w1", 1, start + Duration::from_mins(15)),
            Some(Duration::from_mins(45)),
            "the first batch leaves first"
        );
        assert_eq!(
            take(&quota, "w2", 5, start + Duration::from_mins(15)),
            None,
            "another key counts on its own"
        );
        assert_eq!(
            take(&quota, "w1", 4, start + Duration::from_mins(15)),
            Some(Duration::from_mins(55)),
            "needs both batches gone"
        );
        assert_eq!(
            take(&quota, "w1", 3, start + WINDOW),
            None,
            "the first batch left the window"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn messages_without_a_place_take_nothing_of_the_hour() {
        let quota = HourlyQuota::default();
        let start = Instant::now();
        assert_eq!(
            quota.take("w1", 5, 5, start, || Err::<(), _>("full")),
            Err(Refusal::Unplaced("full"))
        );
        assert_eq!(take(&quota, "w1", 5, start), None, "the hour is untouched");
        let mut asked = false;
        let refused = quota.take("w1", 1, 5, start, || {
            asked = true;
            Ok::<_, ()>(())
        });
        assert_eq!(
            refused,
            Err(Refusal::Limit(RetryAfter(WINDOW))),
            "the limit is told before a place is looked for"
        );
        assert!(!asked);
    }
}
