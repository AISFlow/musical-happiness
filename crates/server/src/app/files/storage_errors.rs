//! What an error of the file storage is as an answer.

use super::FILE;
use crate::error::AppError;
use crate::storage::StorageError;

/// Returns a storage error as a not-found when it is one, so callers can tell a missing
/// file from a real failure, and a place already taken as a conflict.
impl From<StorageError> for AppError {
    fn from(error: StorageError) -> Self {
        match error {
            StorageError::NotFound(_) => {
                tracing::debug!(%error, "not found in the file storage");
                Self::not_found(FILE)
            }
            // A new file's place is fresh, and a write never replaces a file: one taken is
            // a conflict, never a success.
            StorageError::AlreadyExists(_) => {
                tracing::warn!(%error, "a new file's place in the file storage was taken");
                Self::conflict("the file storage already holds a file at this place")
            }
            other => Self::internal(other),
        }
    }
}
