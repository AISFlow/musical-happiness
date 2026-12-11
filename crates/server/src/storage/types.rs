//! Shared storage types, error classification, and stream aliases.

use std::fmt;

use bytes::Bytes;
use futures_util::stream::BoxStream;
use thiserror::Error;

/// An error of a file backend.
#[derive(Debug, Error)]
pub enum StorageError {
    /// No file exists at the path.
    #[error("file not found: {0}")]
    NotFound(String),
    /// A file is already stored at the path, and a write of a new file never replaces one.
    #[error("a file is already stored at {0}")]
    AlreadyExists(String),
    /// The path is not a place spelled the one way ([`fvoci_model::is_storage_path`]):
    /// one that could leave the storage root, or another spelling of a place.
    #[error("invalid file path: {0}")]
    InvalidPath(String),
    /// The backend cannot be set up from the configuration.
    #[error("invalid file storage configuration: {0}")]
    Config(String),
    /// A local file operation failed.
    #[error("file storage I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The object store reported an error.
    #[error("object store error: {0}")]
    ObjectStore(#[source] object_store::Error),
    /// Cloudflare R2 strict equal non-trailing part-length invariant violation (`400 InvalidPart`).
    #[error("{0}")]
    InvalidPart(String),
}

/// Whether `error` represents a real storage or transport failure rather than an expected
/// missing object or invalid path: a missing object as the object store reports it
/// (`NoSuchKey`, or `NoSuchUpload` for an upload in parts that is gone) is no failure of
/// the storage either, nor is a write refused because a file is already at its path.
pub(super) fn is_storage_failure(error: &StorageError) -> bool {
    !matches!(
        error,
        StorageError::NotFound(_)
            | StorageError::AlreadyExists(_)
            | StorageError::InvalidPath(_)
            | StorageError::ObjectStore(object_store::Error::NotFound { .. })
    )
}

/// The bytes of a stored file, as a stream of chunks.
pub type FileStream = BoxStream<'static, Result<Bytes, StorageError>>;

/// A stored file opened for reading ([`super::FileBackend::open`]): the bytes asked for,
/// and the length of the whole file as the backend found it in opening it, with no request
/// of its own.
pub struct OpenedFile {
    /// The bytes of the range asked for, or of the whole file.
    pub stream: FileStream,
    /// The length in bytes of the whole stored file, whatever range is read.
    pub size: u64,
    /// The `ETag` the store answered with the bytes; none on local disk.
    pub etag: Option<String>,
}

impl fmt::Debug for OpenedFile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenedFile")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// A stored file as a listing of the storage finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredObject {
    /// Its place: the path a record names it by.
    pub path: String,
    /// When it was last written, in milliseconds since the Unix epoch.
    pub modified_at: i64,
}

/// Every stored file, as a stream: read as it is taken, a page or a directory at a
/// time, in no order.
pub type ObjectListing = BoxStream<'static, Result<StoredObject, StorageError>>;

#[cfg(test)]
mod tests {
    use super::{StorageError, is_storage_failure};

    #[test]
    fn storage_failure_excludes_not_found_and_invalid_path() {
        for (err, expected) in [
            (StorageError::NotFound("a/b".into()), false),
            (StorageError::InvalidPath("../x".into()), false),
            (StorageError::AlreadyExists("a/b".into()), false),
            (StorageError::Config("bad".into()), true),
            (StorageError::Io(std::io::Error::other("io")), true),
            (
                StorageError::ObjectStore(object_store::Error::NotFound {
                    path: "a/b".into(),
                    source: "NoSuchUpload".into(),
                }),
                false,
            ),
            (
                StorageError::ObjectStore(object_store::Error::PermissionDenied {
                    path: "a/b".into(),
                    source: "AccessDenied".into(),
                }),
                true,
            ),
        ] {
            assert_eq!(is_storage_failure(&err), expected, "{err:?}");
        }
    }
}
