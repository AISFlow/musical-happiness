//! The HTTP layer's limits: their defaults, and the bounds the service holds them to.

use std::time::Duration;

use tokio::sync::Semaphore;

use crate::image_guard::ImageLimits;

/// Default queue depth beyond the single active page.
pub const DEFAULT_MAX_QUEUE: usize = 4;

/// Default per-page wall-clock time limit, from admission: the body's upload, the wait for
/// the worker and recognition.
pub const DEFAULT_PAGE_TIMEOUT: Duration = Duration::from_secs(60);

/// Default `Retry-After` header value in seconds when the queue is full.
pub const DEFAULT_RETRY_AFTER_SECS: u64 = 10;

/// The most pages that may wait behind the executing one: one semaphore holds the places of
/// both, and it has at most [`Semaphore::MAX_PERMITS`].
pub const MAX_QUEUE: usize = Semaphore::MAX_PERMITS - 1;

/// The longest a page's time limit may be.
pub const MAX_PAGE_TIMEOUT: Duration = Duration::from_secs(3600);

/// HTTP-layer defensive configuration.
#[derive(Debug, Clone, Copy)]
pub struct ServiceLimits {
    /// Body size, pixel count, and side length limits.
    pub image: ImageLimits,
    /// Maximum number of requests allowed to wait behind the active page.
    pub max_queue: usize,
    /// End-to-end per-page time limit from admission (upload, queue wait and recognition).
    pub page_timeout: Duration,
    /// Value sent in `Retry-After` on `429 Too Many Requests`.
    pub retry_after_secs: u64,
}

impl Default for ServiceLimits {
    fn default() -> Self {
        Self {
            image: ImageLimits::default(),
            max_queue: DEFAULT_MAX_QUEUE,
            page_timeout: DEFAULT_PAGE_TIMEOUT,
            retry_after_secs: DEFAULT_RETRY_AFTER_SECS,
        }
    }
}

/// A limit past what the service can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LimitsError {
    /// More waiting places than the queue's semaphore can count.
    #[error("max_queue (OCR_LANE_MAX_QUEUE) is {0}; at most {MAX_QUEUE}")]
    QueueTooDeep(usize),
    /// A page time limit past [`MAX_PAGE_TIMEOUT`].
    #[error(
        "page_timeout (OCR_LANE_PAGE_TIMEOUT_SECS) is {} s; at most {} s",
        .0.as_secs(),
        MAX_PAGE_TIMEOUT.as_secs()
    )]
    PageTimeoutTooLong(Duration),
}

impl ServiceLimits {
    /// Checks the limits against [`MAX_QUEUE`] and [`MAX_PAGE_TIMEOUT`], so a service can
    /// refuse them before it starts.
    ///
    /// # Errors
    ///
    /// The first limit past its bound.
    pub fn check(&self) -> Result<(), LimitsError> {
        if self.max_queue > MAX_QUEUE {
            return Err(LimitsError::QueueTooDeep(self.max_queue));
        }
        if self.page_timeout > MAX_PAGE_TIMEOUT {
            return Err(LimitsError::PageTimeoutTooLong(self.page_timeout));
        }
        Ok(())
    }

    /// These limits with each one past its bound cut to it.
    #[must_use]
    pub fn bounded(self) -> Self {
        Self {
            max_queue: self.max_queue.min(MAX_QUEUE),
            page_timeout: self.page_timeout.min(MAX_PAGE_TIMEOUT),
            ..self
        }
    }
}
