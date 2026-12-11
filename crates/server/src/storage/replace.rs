//! The one write that replaces a stored file, for tests that set one up: the server's own
//! writes put a new file where none is, and are refused where one is.
#![cfg(feature = "test-util")]

use bytes::Bytes;

use super::{FileBackend, StorageError};

impl FileBackend {
    /// Puts `bytes` at `path`, replacing any file there: a test's setting up of a file the
    /// storage holds differently from its record.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidPath`] or the backend's error.
    pub async fn replace(&self, path: &str, bytes: Bytes) -> Result<(), StorageError> {
        match self {
            Self::Local(files) => files.replace(path, bytes).await,
            Self::S3(files) => files.replace(path, bytes).await,
            Self::Faulty(inner, _, _) => Box::pin(inner.replace(path, bytes)).await,
        }
    }
}
