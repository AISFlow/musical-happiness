//! Staged storage-key witnesses ([`MarkedPlace`] and [`WrittenPlace`]) backed by
//! `loose_objects` marks, and their settlement or cleanup when a write or commit fails.

use std::time::Duration;

use fvoci_model::FileRecord;
use tokio::io::AsyncRead;

use super::App;
use super::UPLOAD_LIFETIME_MILLIS;
use crate::app::plans::StorageReservationGuard;
use crate::error::AppError;
use crate::storage::StorageError;

/// How far a write that is given up got: whether its object may yet appear or be held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Written {
    /// The write is over, and what is there is all there will be: the record failed.
    Settled,
    /// The write failed, and the storage or database may have taken it all the same, its
    /// answer lost; the sweep judges the object after [`WRITE_SETTLE_MILLIS`].
    Unsettled,
}

impl Written {
    /// How a staged object is given up after a store write failed: left for the settle
    /// window when `COMMIT`'s outcome is unknown, else doomed at once.
    #[must_use]
    pub(crate) const fn of_store_error(error: &fvoci_store::StoreError) -> Self {
        if error.is_commit_outcome_unknown() {
            Self::Unsettled
        } else {
            Self::Settled
        }
    }

    /// [`Self::of_store_error`] for an [`AppError`].
    #[must_use]
    pub(crate) fn of_app_error(error: &AppError) -> Self {
        if error.is_commit_outcome_unknown() {
            Self::Unsettled
        } else {
            Self::Settled
        }
    }
}

/// How long the object of a write that failed is left before it is removed: what the
/// storage took with its answer lost is there by then.
pub(crate) const WRITE_SETTLE_MILLIS: i64 = 60 * 60 * 1000;

/// The longest a write or a copy of an object may take before it is given up: an upload
/// session's life, well within [`super::WRITING_GRACE_MILLIS`], so that no write goes on
/// after the housekeeping took it for stopped.
pub(crate) const WRITE_TIMEOUT: Duration =
    Duration::from_millis(UPLOAD_LIFETIME_MILLIS.unsigned_abs());

/// A storage key marked in `loose_objects` as being written, awaiting bytes or copy.
#[must_use = "a marked object place must be written or given up"]
pub(crate) struct MarkedPlace {
    pub(super) app: App,
    pub(super) path: String,
}

/// A storage key whose bytes were written under a `loose_objects` mark, awaiting its DB
/// record or batch transaction commit.
#[must_use = "a written object place must be recorded in the store or given up"]
pub(crate) struct WrittenPlace {
    app: App,
    path: String,
    size: u64,
}

impl MarkedPlace {
    /// Writes `reader` to the marked storage key within [`WRITE_TIMEOUT`]. On timeout or
    /// storage failure, dooms the mark as unsettled.
    pub(crate) async fn write(
        self,
        reader: &mut (dyn AsyncRead + Send + Unpin),
    ) -> Result<WrittenPlace, AppError> {
        let Self { app, path } = self;
        match tokio::time::timeout(WRITE_TIMEOUT, app.files().write(&path, reader)).await {
            Ok(Ok(size)) => Ok(WrittenPlace::unheld(app, path, size)),
            failed => {
                app.give_up_writing(&path, Written::Unsettled).await;
                let error = match failed {
                    Ok(Err(error)) => error.to_string(),
                    _ => "it took longer than a write may take".to_owned(),
                };
                Err(AppError::internal(format_args!(
                    "unable to store the file in the files storage: {error}"
                )))
            }
        }
    }

    /// Writes `reader` within `timeout`, dooming the mark as unsettled on failure or
    /// timeout and returning `Err(None)` on timeout or `Err(Some(StorageError))` on I/O
    /// error.
    pub(crate) async fn write_within(
        self,
        reader: &mut (dyn AsyncRead + Send + Unpin),
        timeout: Duration,
    ) -> Result<WrittenPlace, Option<StorageError>> {
        let Self { app, path } = self;
        match tokio::time::timeout(timeout, app.files().write(&path, reader)).await {
            Ok(Ok(size)) => Ok(WrittenPlace::unheld(app, path, size)),
            Ok(Err(error)) => {
                app.give_up_writing(&path, Written::Unsettled).await;
                Err(Some(error))
            }
            Err(_) => {
                app.give_up_writing(&path, Written::Unsettled).await;
                Err(None)
            }
        }
    }

    /// Copies `from`, of `size` bytes, to this marked storage key within
    /// [`WRITE_TIMEOUT`]. On timeout or storage failure, dooms the mark as unsettled.
    pub(crate) async fn copy_from(
        self,
        from: &str,
        size: u64,
    ) -> Result<WrittenPlace, StorageError> {
        let Self { app, path } = self;
        let copied = tokio::time::timeout(WRITE_TIMEOUT, app.files().copy_sized(from, &path, size))
            .await
            .unwrap_or_else(|_| Err(StorageError::Io(std::io::ErrorKind::TimedOut.into())));
        match copied {
            Ok(()) => Ok(WrittenPlace::unheld(app, path, size)),
            Err(error) => {
                app.give_up_writing(&path, Written::Unsettled).await;
                Err(error)
            }
        }
    }

    /// Releases a marked key before any write to storage was started.
    pub(crate) async fn give_up_unused(self) {
        self.app.give_up_writing(&self.path, Written::Settled).await;
    }
}

impl WrittenPlace {
    fn unheld(app: App, path: String, size: u64) -> Self {
        Self { app, path, size }
    }

    /// Number of bytes written to storage.
    #[must_use]
    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    /// Storage key where the object was written.
    #[must_use]
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    /// Records the file (`Store::record_written_file`), dooming the object if that fails.
    pub(crate) async fn record(self, record: &FileRecord) -> Result<(), AppError> {
        match self.app.store().record_written_file(record).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(AppError::internal(
                "the file was given up while it was written",
            )),
            Err(error) => {
                self.app
                    .give_up_writing(&self.path, Written::of_store_error(&error))
                    .await;
                Err(error.into())
            }
        }
    }

    /// Dooms the written object when validation or a batch transaction rolls back.
    pub(crate) async fn give_up(self) {
        self.give_up_with(Written::Settled).await;
    }

    /// Gives up the written object as `written` (`Unsettled` when `COMMIT` may have kept it).
    pub(crate) async fn give_up_with(self, written: Written) {
        self.app.give_up_writing(&self.path, written).await;
    }

    /// Consumes the witness after a multi-file database transaction atomically recorded
    /// the file and cleared its `writing` mark (`loose_objects::record_written`).
    pub(crate) fn settled_in_transaction(self) {
        drop(self);
    }
}

/// Releases `reservation` and gives up every staged [`WrittenPlace`] as `written`.
///
/// The release is right whatever became of a `COMMIT` whose answer was lost: one that
/// committed settled the reservation and took its row, so the release finds nothing, and
/// one still in flight holds that row until it ends. The objects are what the outcome
/// decides: an unsettled one waits [`WRITE_SETTLE_MILLIS`] for the sweep to judge it.
pub(crate) async fn finish_failed_places(
    places: impl IntoIterator<Item = WrittenPlace>,
    reservation: Option<StorageReservationGuard>,
    written: Written,
) {
    StorageReservationGuard::release_optional(reservation).await;
    for place in places {
        place.give_up_with(written).await;
    }
}
