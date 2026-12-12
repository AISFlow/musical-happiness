//! The pace of a body read while it holds one of the server's import slots: the pace a
//! large body is held to ([`super`]), with no permit of its own. A sender that stalls,
//! or falls behind, is cut off with 408 (`request_too_slow`) and gives its slot back,
//! so no one keeps the server's slots by sending slowly.

use std::future::Future;

use tokio::time::Instant;

use super::{Cut, LARGE_BODY_GRACE, LARGE_BODY_IDLE, at_the_floor};
use crate::api::limits::UNAUTHENTICATED_BODY_LIMIT;

/// How a body that holds a slot has come since its reading began.
#[derive(Debug)]
pub(crate) struct SlotPace {
    started: Instant,
    last: Instant,
    read: u64,
}

impl SlotPace {
    /// The pace of a body whose reading begins now.
    pub(crate) fn start() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            last: now,
            read: 0,
        }
    }

    /// Counts `bytes` more of the body as come now.
    pub(crate) fn came(&mut self, bytes: usize) {
        self.read = self
            .read
            .saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        self.last = Instant::now();
    }

    /// Waits for `piece`, the next piece of the body, for no longer than its pace allows.
    ///
    /// # Errors
    ///
    /// [`Cut::Slow`] for a body that paused for [`LARGE_BODY_IDLE`], or fell behind
    /// [`super::LARGE_BODY_RATE`] by more than [`LARGE_BODY_GRACE`], counting its first
    /// 64 KiB as sent at that rate.
    pub(crate) async fn wait_for<T>(&self, piece: impl Future<Output = T>) -> Result<T, Cut> {
        tokio::time::timeout_at(self.deadline(), piece)
            .await
            .map_err(|_elapsed| Cut::Slow)
    }

    fn deadline(&self) -> Instant {
        let floor = at_the_floor(self.read.max(UNAUTHENTICATED_BODY_LIMIT.0));
        (self.last + LARGE_BODY_IDLE).min(self.started + LARGE_BODY_GRACE + floor)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_body_that_pauses_or_falls_behind_is_cut_and_one_that_keeps_up_is_not() {
        let pace = SlotPace::start();
        let idle = pace.wait_for(std::future::pending::<()>()).await;
        assert_eq!(idle, Err(Cut::Slow), "a pause of the idle time cuts it");
        // 64 KiB a second keeps it, past the grace and the first 64 KiB.
        let mut pace = SlotPace::start();
        for _ in 0..30 {
            let piece = tokio::time::sleep(Duration::from_secs(1));
            assert_eq!(pace.wait_for(piece).await, Ok(()));
            pace.came(64 * 1024);
        }
        // Half of that falls behind once the grace is spent.
        let mut pace = SlotPace::start();
        let mut cut = None;
        for second in 0..60 {
            let piece = tokio::time::sleep(Duration::from_secs(1));
            if pace.wait_for(piece).await.is_err() {
                cut = Some(second);
                break;
            }
            pace.came(32 * 1024);
        }
        assert!(cut.is_some_and(|second| second > 10), "{cut:?}");
    }
}
