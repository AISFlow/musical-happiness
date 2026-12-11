//! What an organization's plan refuses: `403 plan_limit`, which names the capability for
//! the organization's own people, and the `429 form_quota` whoever answers its form is
//! told, which says nothing of its plan. Also the refusals for want of the server's room
//! (`uploads_busy`, `large_bodies_busy`, `server_imports_busy`): each a 429 with the
//! `Retry-After` to send the same request again after, nothing having been done.

use fvoci_model::Capability;
use fvoci_store::OverPlan;

use super::{AppError, ErrorKind, Reason};

impl From<OverPlan> for AppError {
    fn from(over: OverPlan) -> Self {
        match over {
            OverPlan::Limit(capability) => Self::plan_limit(capability),
            OverPlan::FormQuota => Self::form_quota(),
        }
    }
}

impl AppError {
    /// A 403 error with the reason `plan_limit`: the organization's plan allows no more
    /// of `capability`, which the problem names.
    pub(crate) fn plan_limit(capability: Capability) -> Self {
        let mut error = Self::forbidden(format_args!(
            "the organization's plan allows no more of {capability}"
        ))
        .with_reason(Reason::PlanLimit);
        error.more().capability = Some(capability);
        error
    }

    /// A 429 error with the reason `form_quota`, without a limit or a time to wait: the
    /// form takes no more answers this month.
    pub(crate) fn form_quota() -> Self {
        Self::new(
            ErrorKind::RateLimited,
            "the form takes no more answers for now",
        )
        .with_reason(Reason::FormQuota)
    }

    /// A 507 `storage_full` error naming the organization's storage ceiling in bytes.
    pub fn storage_full(limit: u64) -> Self {
        let mut error = Self::new(
            ErrorKind::InsufficientStorage,
            format_args!(
                "storing the file would exceed the organization's storage limit of {limit} bytes"
            ),
        )
        .with_reason(Reason::StorageFull);
        error.more().limit = Some(limit);
        error
    }

    /// A 460 Checksum Mismatch error for TUS v1.0.0 `Upload-Checksum` verification.
    pub fn checksum_mismatch(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorKind::ChecksumMismatch, message)
    }

    /// Sets `Retry-After` (rounded up to whole seconds, at least 1) on the response
    /// header and problem body.
    #[must_use]
    pub fn with_retry_after(mut self, wait: std::time::Duration) -> Self {
        let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
        self.more().retry_after = Some(seconds.max(1));
        self
    }

    /// A 429 error with `Retry-After` when concurrent large uploads hit the configured cap.
    pub fn uploads_busy(retry_after_seconds: u64) -> Self {
        let mut error = Self::new(
            ErrorKind::RateLimited,
            "too many concurrent large uploads; retry later",
        )
        .with_reason(Reason::UploadsBusy);
        error.more().retry_after = Some(retry_after_seconds.max(1));
        error
    }

    /// A 429 error with `Retry-After` when the server runs as many imports as it may
    /// (`max_concurrent_imports`): nothing was done, and the upload an import names stays.
    pub(crate) fn imports_busy(retry_after_seconds: u64) -> Self {
        let mut error = Self::new(
            ErrorKind::RateLimited,
            "the server runs as many imports as it may; try again later",
        )
        .with_reason(Reason::ServerImportsBusy);
        error.more().retry_after = Some(retry_after_seconds.max(1));
        error
    }

    /// A 429 error with `Retry-After` for a JSON body over 64 KiB while its account, or
    /// the server, reads and decodes as many as it may.
    pub fn large_bodies_busy(retry_after_seconds: u64) -> Self {
        let mut error = Self::new(
            ErrorKind::RateLimited,
            "too many large request bodies are being read at once; retry later",
        )
        .with_reason(Reason::LargeBodiesBusy);
        error.more().retry_after = Some(retry_after_seconds.max(1));
        error
    }

    /// A 408 error for a JSON body over 64 KiB that stopped coming, or fell behind the
    /// pace it must keep while it holds a permit (`api::large_bodies`).
    pub fn request_too_slow() -> Self {
        Self::new(
            ErrorKind::RequestTimeout,
            "the request body stopped coming, or came too slowly",
        )
        .with_reason(Reason::RequestTooSlow)
    }
}
