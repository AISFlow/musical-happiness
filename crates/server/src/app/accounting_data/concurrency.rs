//! Bounded concurrency caps for outbound requests to the accounting data service.
//!
//! Enforces three independent ceilings — global, per-organization, and per-user — so no
//! single user or tenant can exhaust Tokio workers or server memory by piling up bridge
//! calls. Exceeding any ceiling fails fast with HTTP `429 Too Many Requests` and
//! `Retry-After`, reusing the generic rate-limit problem type (zero secret-module
//! disclosure in `/problems`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::AppError;

/// Maximum concurrent in-flight accounting bridge requests across the server.
pub(super) const MAX_CONCURRENT_GLOBAL: usize = 16;
/// Maximum concurrent in-flight accounting bridge requests per organization.
pub(super) const MAX_CONCURRENT_PER_ORG: usize = 8;
/// Maximum concurrent in-flight accounting bridge requests per user.
pub(super) const MAX_CONCURRENT_PER_USER: usize = 4;
/// `Retry-After` hint returned when a bridge concurrency cap is reached.
const BUSY_RETRY_AFTER: Duration = Duration::from_secs(5);

/// Global, per-organization, and per-user concurrency limiter for [`super::AccountingBridge`].
#[derive(Debug)]
pub(super) struct BridgeConcurrency {
    global: Arc<Semaphore>,
    per_org_cap: usize,
    per_user_cap: usize,
    per_org: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    per_user: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
}

impl BridgeConcurrency {
    /// Creates a limiter with the production global, per-organization, and per-user caps.
    pub(super) fn new() -> Self {
        Self::with_caps(
            MAX_CONCURRENT_GLOBAL,
            MAX_CONCURRENT_PER_ORG,
            MAX_CONCURRENT_PER_USER,
        )
    }

    /// Creates a limiter with explicit caps (used by tests to exercise each ceiling).
    pub(super) fn with_caps(global: usize, per_org: usize, per_user: usize) -> Self {
        Self {
            global: Arc::new(Semaphore::new(global.max(1))),
            per_org_cap: per_org.max(1),
            per_user_cap: per_user.max(1),
            per_org: Arc::new(Mutex::new(HashMap::new())),
            per_user: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Tries to acquire global, per-org, and per-user permits without blocking.
    ///
    /// # Errors
    ///
    /// Returns HTTP `429` with `Retry-After` if any ceiling is exhausted.
    pub(super) fn try_acquire(&self, org_id: &str, user_id: &str) -> Result<BridgeSlot, AppError> {
        let global = Arc::clone(&self.global)
            .try_acquire_owned()
            .map_err(|_| AppError::rate_limited(BUSY_RETRY_AFTER))?;
        let org = try_acquire_keyed(&self.per_org, org_id, self.per_org_cap)?;
        let user = try_acquire_keyed(&self.per_user, user_id, self.per_user_cap)?;
        Ok(BridgeSlot {
            _global: global,
            _org: org,
            _user: user,
        })
    }
}

/// RAII guard holding global, per-organization, and per-user bridge concurrency permits.
#[derive(Debug)]
#[must_use = "hold the bridge slot for the duration of the outbound request"]
pub(super) struct BridgeSlot {
    _global: OwnedSemaphorePermit,
    _org: KeyedPermit,
    _user: KeyedPermit,
}

#[derive(Debug)]
struct KeyedPermit {
    map: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    key: String,
    permit: Option<OwnedSemaphorePermit>,
}

impl Drop for KeyedPermit {
    fn drop(&mut self) {
        let Some(permit) = self.permit.take() else {
            return;
        };
        let sem = Arc::clone(permit.semaphore());
        drop(permit);
        let mut map = self
            .map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // One reference in `map` + one in local `sem` means no other holder remains.
        if Arc::strong_count(&sem) == 2 {
            map.remove(&self.key);
        }
        // Given back under the lock: a holder released at once with this one counts it
        // until then, so one of the two always finds itself the last and reclaims the
        // entry.
        drop(sem);
        drop(map);
    }
}

fn try_acquire_keyed(
    map: &Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    key: &str,
    cap: usize,
) -> Result<KeyedPermit, AppError> {
    let sem = {
        let mut guard = map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(
            guard
                .entry(key.to_owned())
                .or_insert_with(|| Arc::new(Semaphore::new(cap))),
        )
    };
    if let Ok(permit) = sem.try_acquire_owned() {
        return Ok(KeyedPermit {
            map: Arc::clone(map),
            key: key.to_owned(),
            permit: Some(permit),
        });
    }
    let mut guard = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.get(key).is_some_and(|s| Arc::strong_count(s) == 1) {
        guard.remove(key);
    }
    Err(AppError::rate_limited(BUSY_RETRY_AFTER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_per_user_per_org_and_global_caps_and_reclaims_on_drop() {
        let limiter = BridgeConcurrency::with_caps(4, 3, 2);
        let u1_a = limiter.try_acquire("org-a", "user-1").expect("slot 1");
        let u1_b = limiter.try_acquire("org-a", "user-1").expect("slot 2");
        let err = limiter
            .try_acquire("org-a", "user-1")
            .expect_err("per-user cap");
        assert_eq!(err.status(), 429);

        // Another user in the same org can take the 3rd org slot, then org cap trips.
        let u2_a = limiter.try_acquire("org-a", "user-2").expect("org slot 3");
        let err = limiter
            .try_acquire("org-a", "user-2")
            .expect_err("per-org cap");
        assert_eq!(err.status(), 429);

        // Another org can take the 4th global slot, then global cap trips.
        let u3_a = limiter
            .try_acquire("org-b", "user-3")
            .expect("global slot 4");
        let err = limiter
            .try_acquire("org-c", "user-4")
            .expect_err("global cap");
        assert_eq!(err.status(), 429);

        // Dropping releases permits and cleans up keyed semaphore entries.
        drop((u1_a, u1_b, u2_a, u3_a));
        assert!(limiter.per_org.lock().expect("unpoisoned").is_empty());
        assert!(limiter.per_user.lock().expect("unpoisoned").is_empty());
        assert!(limiter.try_acquire("org-a", "user-1").is_ok());
    }

    #[test]
    fn the_last_two_holders_released_at_once_leave_no_entry() {
        let limiter = BridgeConcurrency::with_caps(4, 4, 4);
        for round in 0..2_000 {
            let slots = [
                limiter.try_acquire("org-a", "user-1").expect("slot 1"),
                limiter.try_acquire("org-a", "user-1").expect("slot 2"),
            ];
            let start = std::sync::Barrier::new(2);
            std::thread::scope(|scope| {
                for slot in slots {
                    let start = &start;
                    scope.spawn(move || {
                        start.wait();
                        drop(slot);
                    });
                }
            });
            let left = limiter.per_user.lock().expect("unpoisoned").len();
            assert_eq!(left, 0, "round {round}");
            assert!(
                limiter.per_org.lock().expect("unpoisoned").is_empty(),
                "round {round}"
            );
        }
    }
}
