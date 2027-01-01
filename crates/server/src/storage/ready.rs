//! Whether files can be stored and read: what the server's readiness check asks of the
//! file storage.

use bytes::Bytes;

use super::{FileBackend, StorageError};

/// The path the readiness check writes a file at, reads it back from and removes it
/// from. Nothing else stores a file at it: no stored path begins with a dot.
const READY_PATH: &str = ".fvoci-ready";

/// What the readiness check writes and expects to read back.
const READY_BYTES: &[u8] = b"fvoci readiness check";

impl FileBackend {
    /// Whether files can be stored and read, for the readiness check, unmeasured: a small
    /// file is written at a path of its own at the root of the storage, over one a check
    /// left there (the one write that replaces), read back and removed. On the object store that is one request of each,
    /// with the credentials the server uses for the files.
    ///
    /// # Errors
    ///
    /// Returns the backend's error if a step fails, and an I/O error if what is read back
    /// is not what was written.
    pub async fn check(&self) -> Result<(), StorageError> {
        let read = match self {
            Self::Local(files) => Bytes::from(files.check(READY_PATH, READY_BYTES).await?),
            Self::S3(files) => files.check(READY_PATH, READY_BYTES).await?,
            #[cfg(feature = "test-util")]
            Self::Faulty(inner, _, _) => return Box::pin(inner.check()).await,
        };
        if read == READY_BYTES {
            Ok(())
        } else {
            Err(StorageError::Io(std::io::Error::other(
                "the file read back is not the one written",
            )))
        }
    }
}
