//! File storage: where uploaded images and attachments live.
//!
//! Two backends exist, selected by the `file_storage` setting: a directory on the local
//! disk and an S3-compatible object store. Both use the same relative key layout so data
//! can be migrated between a local directory and an object bucket.
//!
//! A backend given the metrics (`FileBackend::measured`) measures every operation, by
//! the backend and the operation, at this boundary; but the listing, which is no
//! operation of a request's.

pub mod basemap;
#[cfg(feature = "test-util")]
mod faults;
mod local;
mod measure;
mod replace;
mod s3;
mod types;

use std::ops::Range;
use std::time::Duration;

use bytes::Bytes;
use tokio::io::AsyncRead;

pub use basemap::{BasemapMeta, BasemapStore, OpenedBasemap};
#[cfg(feature = "test-util")]
pub use faults::{Faults, FaultyOp, RecordedOpen};
pub use local::{LocalFiles, WRITING_DIR};
pub use s3::{
    OpenMultipartUpload, S3Files, SIGNED_REQUEST_LIFETIME, SignedRequest, validate_r2_part_sizes,
};
use types::is_storage_failure;
pub use types::{FileStream, ObjectListing, OpenedFile, StorageError, StoredObject};

use crate::config::Configuration;
use crate::metrics::{FilesBackend, FilesOperation, Metrics};

/// How long a request of the object store may go unanswered before the readiness check
/// probes the bucket again rather than keep a passing answer: twice the two seconds a
/// readiness check may take.
pub(crate) const UNANSWERED_FOR: Duration = Duration::from_secs(4);

/// The path the readiness check writes a file at, reads it back from and removes it
/// from. Nothing else stores a file at it: no stored path begins with a dot.
const READY_PATH: &str = ".fvoci-ready";

/// What the readiness check writes and expects to read back.
const READY_BYTES: &[u8] = b"fvoci readiness check";

/// Opaque metrics handle carried by [`FileBackend::Faulty`] under `test-util`.
#[cfg(feature = "test-util")]
#[derive(Debug, Clone, Default)]
pub struct FaultyMetrics(Option<(Metrics, FilesBackend)>);

/// The configured file backend.
#[derive(Debug, Clone)]
pub enum FileBackend {
    /// A directory on the local disk.
    Local(LocalFiles),
    /// An S3-compatible object store.
    S3(S3Files),
    /// A backend that fails when a test asks it to (the feature `test-util`, under
    /// which every backend made from the configuration is one). Metrics are held at
    /// this outer boundary so injected faults are counted identically to real I/O
    /// failures.
    #[cfg(feature = "test-util")]
    Faulty(Box<Self>, std::sync::Arc<Faults>, FaultyMetrics),
}

impl FileBackend {
    /// Creates the backend that the configuration selects.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Config`] if `file_storage` names no known backend or the
    /// S3 settings cannot be used.
    pub fn from_config(config: &Configuration) -> Result<Self, StorageError> {
        let backend = match config.file_storage.as_str() {
            "local" => Self::Local(LocalFiles::new(&config.file_storage_path)),
            "s3" => Self::S3(S3Files::new(&config.file_storage_s3)?),
            other => {
                return Err(StorageError::Config(format!(
                    "unknown file_storage {other:?}"
                )));
            }
        };
        #[cfg(feature = "test-util")]
        let backend = Self::Faulty(
            Box::new(backend),
            std::sync::Arc::default(),
            FaultyMetrics::default(),
        );
        Ok(backend)
    }

    /// The failures a test can ask this backend for, if it is one that takes them.
    #[cfg(feature = "test-util")]
    pub fn faults(&self) -> Option<&Faults> {
        match self {
            Self::Faulty(_, faults, _) => Some(faults),
            _ => None,
        }
    }

    /// Which storage backend kind this handle ultimately drives.
    #[cfg(feature = "test-util")]
    fn backend_kind(&self) -> FilesBackend {
        match self {
            Self::Local(_) => FilesBackend::Local,
            Self::S3(_) => FilesBackend::S3,
            Self::Faulty(inner, _, _) => inner.backend_kind(),
        }
    }

    /// The same backend, measuring its operations into `metrics`.
    #[must_use]
    pub(crate) fn measured(self, metrics: Metrics) -> Self {
        match self {
            Self::Local(files) => {
                metrics.files_known(FilesBackend::Local);
                Self::Local(files.measured(metrics))
            }
            Self::S3(files) => {
                metrics.files_known(FilesBackend::S3);
                Self::S3(files.measured(metrics))
            }
            #[cfg(feature = "test-util")]
            Self::Faulty(inner, faults, _) => {
                let kind = inner.backend_kind();
                metrics.files_known(kind);
                let inner = Box::new(inner.with_multipart_metrics(metrics.clone()));
                Self::Faulty(inner, faults, FaultyMetrics(Some((metrics, kind))))
            }
        }
    }

    #[cfg(feature = "test-util")]
    fn with_multipart_metrics(self, metrics: Metrics) -> Self {
        match self {
            Self::Local(files) => Self::Local(files),
            Self::S3(files) => Self::S3(files.measured_multipart(metrics)),
            Self::Faulty(inner, faults, measured) => Self::Faulty(
                Box::new(inner.with_multipart_metrics(metrics)),
                faults,
                measured,
            ),
        }
    }

    /// The metrics the operations are measured into, and the backend they are of;
    /// `None` for an unmeasured backend.
    fn metrics(&self) -> Option<(&Metrics, FilesBackend)> {
        match self {
            Self::Local(files) => Some((&files.metrics, FilesBackend::Local)),
            Self::S3(files) => Some((&files.metrics, FilesBackend::S3)),
            #[cfg(feature = "test-util")]
            Self::Faulty(_, _, measured) => {
                measured.0.as_ref().map(|(metrics, kind)| (metrics, *kind))
            }
        }
    }

    /// Runs `work`, which is `operation` on this backend, measured.
    async fn measure<T>(
        &self,
        operation: FilesOperation,
        work: impl Future<Output = Result<T, StorageError>>,
    ) -> Result<T, StorageError> {
        match self.metrics() {
            Some((metrics, backend)) => measure::measured(metrics, backend, operation, work).await,
            None => work.await,
        }
    }

    /// Records a real S3 storage/transport failure on the underlying S3 backend if `result`
    /// failed with an operational error (excluding `NotFound` and `InvalidPath`).
    fn observe_s3_result<T>(&self, result: &Result<T, StorageError>) {
        if let Err(error) = result
            && is_storage_failure(error)
            && let Some(s3) = self.multipart()
        {
            s3.note_failure();
        }
    }

    /// Current S3 failure epoch if this backend is S3-backed, or `None` for local disk.
    pub(crate) fn s3_failure_epoch(&self) -> Option<u64> {
        self.multipart().map(S3Files::failure_epoch)
    }

    /// Writes an exact in-memory payload at `path`, where no file may be, via one
    /// `PutObject` with `If-None-Match: *` (or a local write). A file of those very
    /// bytes there is the write done: a write sent again after its answer was lost.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::AlreadyExists`] if another file is at `path`,
    /// [`StorageError::InvalidPath`], or the backend's error.
    pub async fn put_bytes(&self, path: &str, bytes: Bytes) -> Result<(), StorageError> {
        let result = self
            .measure(FilesOperation::Put, async {
                match self {
                    Self::Local(files) => files.put_bytes(path, bytes).await,
                    Self::S3(files) => Box::pin(files.put_bytes(path, bytes)).await,
                    #[cfg(feature = "test-util")]
                    Self::Faulty(inner, faults, _) => {
                        faults.check(FaultyOp::Write, path)?;
                        Box::pin(inner.put_bytes(path, bytes)).await?;
                        faults.check(FaultyOp::WriteAnswerLost, path)
                    }
                }
            })
            .await;
        self.observe_s3_result(&result);
        result
    }

    /// Stores everything `reader` yields at `path`, where no file may be, and returns the
    /// number of bytes written.
    ///
    /// On S3, what fits one part (`BLOB_PART_BYTES`) is a `PutObject` with `If-None-Match:
    /// *`; more goes through an upload in parts `object_store` completes unconditionally,
    /// so `path` must be a fresh key, as every caller's is (a new blob's).
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::AlreadyExists`] if another file is at `path` (on S3, for
    /// what fits one part), [`StorageError::InvalidPath`] for a path that is no place of the
    /// storage, or the backend's error if reading or writing fails.
    pub async fn write(
        &self,
        path: &str,
        reader: &mut (dyn AsyncRead + Send + Unpin),
    ) -> Result<u64, StorageError> {
        let measuring = self.metrics().and_then(|(metrics, backend)| {
            measure::Measuring::start(metrics, backend, FilesOperation::Put)
        });
        let mut input = measure::WatchedInput::new(reader);
        let result = self.store(path, &mut input).await;
        if let Some(measuring) = measuring {
            measuring.end(input.outcome(&result));
        }
        if !input.failed() {
            self.observe_s3_result(&result);
        }
        result
    }

    /// Stores everything `reader` yields at `path`, unmeasured.
    async fn store(
        &self,
        path: &str,
        reader: &mut (dyn AsyncRead + Send + Unpin),
    ) -> Result<u64, StorageError> {
        match self {
            Self::Local(files) => files.write(path, reader).await,
            Self::S3(files) => Box::pin(files.write(path, reader)).await,
            #[cfg(feature = "test-util")]
            Self::Faulty(inner, faults, _) => {
                faults.check(FaultyOp::Write, path)?;
                let written = Box::pin(inner.write(path, reader)).await?;
                faults.check(FaultyOp::WriteAnswerLost, path)?;
                Ok(written)
            }
        }
    }

    /// Returns the size in bytes of the file at `path`, or `None` if there is none.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidPath`] for a path that is no place of the
    /// storage, or the backend's error if the lookup fails.
    pub async fn size(&self, path: &str) -> Result<Option<u64>, StorageError> {
        let result = self
            .measure(FilesOperation::Head, async {
                match self {
                    Self::Local(files) => files.size(path).await,
                    Self::S3(files) => files.size(path).await,
                    #[cfg(feature = "test-util")]
                    Self::Faulty(inner, _, _) => Box::pin(inner.size(path)).await,
                }
            })
            .await;
        self.observe_s3_result(&result);
        result
    }

    /// Returns `true` if a file exists at `path`. A path that is no place of the
    /// storage, as an old record may name, holds none.
    ///
    /// # Errors
    ///
    /// The backend's error if the lookup fails.
    pub async fn exists(&self, path: &str) -> Result<bool, StorageError> {
        match self.size(path).await {
            Ok(size) => Ok(size.is_some()),
            Err(StorageError::InvalidPath(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Opens the file at `path` and returns the given byte range of it, or all of it.
    /// What is measured is the time until the bytes can be read; an error while they
    /// are is counted as a failure of the same operation.
    ///
    /// The range must lie within the file.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotFound`] if there is no file at `path`,
    /// [`StorageError::InvalidPath`] for a path that is no place of the storage, or the
    /// backend's error if the file cannot be opened.
    pub async fn read(
        &self,
        path: &str,
        range: Option<Range<u64>>,
    ) -> Result<FileStream, StorageError> {
        Ok(self.open(path, range).await?.stream)
    }

    /// [`FileBackend::read`] of the whole file at `path`, which its record says holds
    /// `size` bytes. An empty file is read empty without the storage: the organization's
    /// one empty blob is recorded and never written.
    ///
    /// # Errors
    ///
    /// As [`FileBackend::read`].
    pub async fn read_sized(&self, path: &str, size: i64) -> Result<FileStream, StorageError> {
        if size == 0 {
            return Ok(Box::pin(futures_util::stream::empty()));
        }
        self.read(path, None).await
    }

    /// [`FileBackend::read`], with the length of the whole file as the backend found it
    /// in opening it: the object store's answer to the one `GET`, the file's metadata on
    /// the disk. A caller that knows the length a record gives tells by it that the
    /// bytes are not the record's.
    ///
    /// # Errors
    ///
    /// As [`FileBackend::read`].
    pub async fn open(
        &self,
        path: &str,
        range: Option<Range<u64>>,
    ) -> Result<OpenedFile, StorageError> {
        let result = self
            .measure(FilesOperation::Get, async {
                match self {
                    Self::Local(files) => files.open(path, range).await,
                    Self::S3(files) => files.open(path, range).await,
                    #[cfg(feature = "test-util")]
                    Self::Faulty(inner, faults, _) => faults.open(inner, path, range).await,
                }
            })
            .await;
        self.observe_s3_result(&result);
        let mut opened = result?;
        if let Some((metrics, backend)) = self.metrics() {
            opened.stream = measure::counting_failures(opened.stream, metrics, backend);
        }
        Ok(opened)
    }

    /// Copies the file at `from` to `to`, where no file may be.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotFound`] if there is no file at `from`,
    /// [`StorageError::AlreadyExists`] if one is at `to`, or the backend's error.
    pub async fn copy(&self, from: &str, to: &str) -> Result<(), StorageError> {
        let result = self
            .measure(FilesOperation::Copy, async {
                match self {
                    Self::Local(files) => files.copy(from, to).await,
                    Self::S3(files) => Box::pin(files.copy(from, to)).await,
                    #[cfg(feature = "test-util")]
                    Self::Faulty(inner, faults, _) => {
                        faults.check(FaultyOp::Copy, to)?;
                        Box::pin(inner.copy(from, to)).await
                    }
                }
            })
            .await;
        self.observe_s3_result(&result);
        result
    }

    /// [`FileBackend::copy`] of a file whose record says it holds `size` bytes. An empty
    /// file is written empty rather than copied: the organization's one empty blob is
    /// recorded and never written, so there may be no object to copy.
    ///
    /// # Errors
    ///
    /// As [`FileBackend::copy`], and [`FileBackend::put_bytes`] for an empty file.
    pub async fn copy_sized(&self, from: &str, to: &str, size: u64) -> Result<(), StorageError> {
        if size == 0 {
            return self.put_bytes(to, Bytes::new()).await;
        }
        self.copy(from, to).await
    }

    /// Removes the file at `path`. Removing a file that is not there succeeds.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidPath`] for a path that is no place of the
    /// storage, and the backend's error if the file cannot be removed.
    pub async fn delete(&self, path: &str) -> Result<(), StorageError> {
        let result = self
            .measure(FilesOperation::Delete, async {
                match self {
                    Self::Local(files) => files.delete(path).await,
                    Self::S3(files) => files.delete(path).await,
                    #[cfg(feature = "test-util")]
                    Self::Faulty(inner, faults, _) => {
                        faults.check(FaultyOp::Delete, path)?;
                        Box::pin(inner.delete(path)).await
                    }
                }
            })
            .await;
        self.observe_s3_result(&result);
        result
    }

    /// Moves the file at `from` to `to`, where no file may be.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotFound`] if there is no file at `from`,
    /// [`StorageError::AlreadyExists`] if one is at `to`, or the backend's error.
    pub async fn rename(&self, from: &str, to: &str) -> Result<(), StorageError> {
        let result = self
            .measure(FilesOperation::Rename, async {
                match self {
                    Self::Local(files) => files.rename(from, to).await,
                    Self::S3(files) => Box::pin(files.rename(from, to)).await,
                    #[cfg(feature = "test-util")]
                    Self::Faulty(inner, _, _) => Box::pin(inner.rename(from, to)).await,
                }
            })
            .await;
        self.observe_s3_result(&result);
        result
    }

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

    /// Lists every stored file: on the local disk, the files under the root but for
    /// those in a directory at the root whose name starts with a dot (the files being
    /// written, the temporary files), in a directory the server may not read, or whose
    /// name is no text; in the object store, the objects under the path prefix, by
    /// their keys as the object store encodes them.
    pub fn list(&self) -> ObjectListing {
        match self {
            Self::Local(files) => files.list(),
            Self::S3(files) => files.list(),
            #[cfg(feature = "test-util")]
            Self::Faulty(inner, _, _) => inner.list(),
        }
    }

    /// The object store that takes uploads part by part across requests, if the backend
    /// is one: the local disk is not.
    pub fn multipart(&self) -> Option<&S3Files> {
        match self {
            Self::Local(_) => None,
            Self::S3(files) => Some(files),
            #[cfg(feature = "test-util")]
            Self::Faulty(inner, _, _) => inner.multipart(),
        }
    }
}
