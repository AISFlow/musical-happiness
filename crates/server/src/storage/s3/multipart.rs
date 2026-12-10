//! Uploads to the object store made part by part across requests.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use md5::{Digest as _, Md5};
use object_store::multipart::MultipartStore;
use object_store::path::Path;
use object_store::{ObjectStoreExt as _, PutPayload};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::r2_guard;
use super::{OpenMultipartUpload, S3Files, StorageError};
use crate::metrics::{FilesBackend, FilesOperation};
use crate::storage::measure::measured;

/// How many times a completion is sent again after one that met no answer.
const COMPLETION_RETRIES: u32 = 2;

/// The commits of uploads a browser sent that read their object at once: each reads a
/// whole file.
const COMMITS_READING: usize = 4;

/// The commits that are let in at once, reading or waiting to: one more is told to come
/// back, and none waits where nothing bounds how many do.
const COMMITS_ADMITTED: usize = 16;

/// The room the bucket has for commits of the uploads a browser sent it.
#[derive(Debug, Clone)]
pub(super) struct CommitRoom {
    admitted: Arc<Semaphore>,
    reading: Arc<Semaphore>,
}

impl Default for CommitRoom {
    fn default() -> Self {
        Self {
            admitted: Arc::new(Semaphore::new(COMMITS_ADMITTED)),
            reading: Arc::new(Semaphore::new(COMMITS_READING)),
        }
    }
}

/// Uploads made part by part across requests. The object
/// is not there until the upload is completed. Each step is measured here, with
/// `S3Files::measure`, as the operations of every backend are in `FileBackend`.
impl S3Files {
    /// Runs `work`, the step `operation` of an upload in parts, measured.
    async fn measure<T>(
        &self,
        operation: FilesOperation,
        work: impl Future<Output = Result<T, StorageError>>,
    ) -> Result<T, StorageError> {
        measured(&self.multipart_metrics, FilesBackend::S3, operation, work).await
    }

    /// Sets multipart metrics alone when an outer `FileBackend::Faulty` wrapper owns
    /// non-multipart operation measurement.
    #[cfg(feature = "test-util")]
    pub(in crate::storage) fn measured_multipart(
        self,
        multipart_metrics: crate::metrics::Metrics,
    ) -> Self {
        Self {
            multipart_metrics,
            ..self
        }
    }

    /// [`S3Files::new`] whose own requests of the store go through `connector`: a test's
    /// HTTP client, which may lose an answer on its way back.
    ///
    /// # Errors
    ///
    /// As [`S3Files::new`].
    #[cfg(feature = "test-util")]
    pub fn through(
        config: &crate::config::S3Config,
        connector: impl object_store::client::HttpConnector,
    ) -> Result<Self, StorageError> {
        let keyed = object_store::aws::AmazonS3Builder::new()
            .with_access_key_id(&config.access_key_id)
            .with_secret_access_key(&config.secret_access_key);
        Self::with_builder(keyed.with_http_connector(connector), config)
    }

    /// Lets a commit of an upload a browser sent in, if there is room for one more to
    /// read or wait (`COMMITS_ADMITTED`); the commit holds what it is given until it
    /// ends. `None` when there is none: the commit is to be sent again.
    #[must_use]
    pub fn admit_commit(&self) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.commits.admitted).try_acquire_owned().ok()
    }

    /// Waits for the turn of a commit that was let in to read its object
    /// (`COMMITS_READING` read at once); `None` when the server is stopping.
    pub async fn commit_reading_turn(&self) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.commits.reading).acquire_owned().await.ok()
    }

    /// The `ETag` the store gives the object the upload of `parts` (their `ETag`s, in
    /// order) is completed as: the MD5 of the parts' MD5s, `-`, and their count. `None`
    /// when a part's `ETag` is no MD5: then no `ETag` tells what the parts make.
    #[must_use]
    pub fn etag_of_parts(parts: &[String]) -> Option<String> {
        let mut digests = Vec::with_capacity(parts.len().saturating_mul(16));
        for etag in parts {
            digests.extend_from_slice(&md5_of(etag.trim_matches('"'))?);
        }
        let mut made = String::with_capacity(40);
        for byte in Md5::digest(&digests) {
            let _ = write!(made, "{byte:02x}");
        }
        let _ = write!(made, "-{}", parts.len());
        Some(made)
    }

    /// Starts an S3 multipart upload at `path` and returns its upload identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidPath`] or the object store's error.
    pub async fn create_multipart(&self, path: &str) -> Result<String, StorageError> {
        let result = self
            .measure(FilesOperation::MultipartCreate, async {
                let key = self.key(path)?;
                self.watched(async {
                    self.multipart
                        .create_multipart(&key)
                        .await
                        .map_err(StorageError::ObjectStore)
                })
                .await
            })
            .await;
        if let Ok(upload_id) = &result {
            self.part_lengths.clear_aborted(upload_id);
        }
        self.record_result(&result);
        result
    }

    /// Uploads part `index` (`0`-based) of an open multipart upload and returns its `ETag`.
    ///
    /// # Errors
    /// Returns [`StorageError::InvalidPath`] or the object store's error.
    pub async fn put_part(
        &self,
        path: &str,
        upload_id: &str,
        index: usize,
        chunks: Vec<Bytes>,
    ) -> Result<String, StorageError> {
        let byte_len = r2_guard::sum_chunk_bytes(&chunks);
        let result = self
            .measure(FilesOperation::MultipartPart, async {
                let key = self.key(path)?;
                let payload = chunks.into_iter().collect::<PutPayload>();
                let part = self
                    .watched(async {
                        self.multipart
                            .put_part(&key, &upload_id.to_owned(), index, payload)
                            .await
                            .map_err(StorageError::ObjectStore)
                    })
                    .await?;
                Ok(part.content_id)
            })
            .await;
        if result.is_ok() {
            self.part_lengths.record(upload_id, index, byte_len);
        }
        self.record_result(&result);
        result
    }

    /// Completes the multipart upload after enforcing R2's equal non-trailing part invariant,
    /// only if no object is at `path` (`If-None-Match: *`).
    ///
    /// # Errors
    /// Returns [`StorageError::AlreadyExists`] if an object is there,
    /// [`StorageError::InvalidPart`], [`StorageError::InvalidPath`], or store error.
    pub async fn complete_multipart(
        &self,
        path: &str,
        upload_id: &str,
        parts: Vec<String>,
    ) -> Result<(), StorageError> {
        self.complete_multipart_with_sizes(path, upload_id, parts, None)
            .await
    }

    /// Completes the multipart upload, validating both locally tracked part sizes and any
    /// caller-persisted `explicit_sizes` against Cloudflare R2's equal part-size rule.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidPart`], [`StorageError::InvalidPath`], or S3 errors.
    pub async fn complete_multipart_with_sizes(
        &self,
        path: &str,
        upload_id: &str,
        parts: Vec<String>,
        explicit_sizes: Option<&[u64]>,
    ) -> Result<(), StorageError> {
        self.part_lengths
            .validate_and_take(upload_id, parts.len(), explicit_sizes)?;
        let length = explicit_sizes.map(|sizes| sizes.iter().sum::<u64>());
        let result = self
            .measure(FilesOperation::MultipartComplete, async {
                let key = self.key(path)?;
                // Boxed: the retries and the reading back are many awaits deep.
                let completion = Box::pin(self.complete_new(&key, path, upload_id, &parts, length));
                self.watched(completion).await
            })
            .await;
        self.record_result(&result);
        result
    }

    /// Completes the upload at `key` where no object is, sending the request again after
    /// one that met no answer or a fault of the store's, as `object_store` sends its own
    /// ([`COMPLETION_RETRIES`] times at most). An attempt that met no answer may have
    /// completed it: a later one that finds an object there, or no upload, takes it for
    /// the upload's only if it is `length` bytes long and its `ETag` is the one these
    /// parts make ([`completed_from`]). Nothing else tells: R2 ends an upload whose
    /// completion it refuses for an object there, so an upload gone says nothing of
    /// whose object that is.
    async fn complete_new(
        &self,
        key: &Path,
        path: &str,
        upload_id: &str,
        parts: &[String],
        length: Option<u64>,
    ) -> Result<(), StorageError> {
        let mut unanswered = 0_u32;
        loop {
            let error = match self
                .requests
                .complete_new(key.as_ref(), path, upload_id, parts)
                .await
            {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            match error {
                StorageError::AlreadyExists(_) | StorageError::NotFound(_) if unanswered > 0 => {
                    return match self.store.head(key).await {
                        Ok(meta)
                            if length == Some(meta.size)
                                && completed_from(parts, meta.e_tag.as_deref()) =>
                        {
                            Ok(())
                        }
                        Ok(_) => Err(error),
                        Err(head) => {
                            tracing::warn!(%head, "an unanswered completion could not be read");
                            Err(error)
                        }
                    };
                }
                StorageError::Io(_) if unanswered < COMPLETION_RETRIES => {
                    unanswered += 1;
                    tokio::time::sleep(Duration::from_millis(250 * u64::from(unanswered))).await;
                }
                error => return Err(error),
            }
        }
    }

    /// Aborts a multipart upload and discards its tracked part lengths.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidPath`] or the object store's error.
    pub async fn abort_multipart(&self, path: &str, upload_id: &str) -> Result<(), StorageError> {
        self.part_lengths.mark_aborted(upload_id);
        let result = self
            .measure(FilesOperation::MultipartAbort, async {
                let key = self.key(path)?;
                self.watched(async {
                    match self
                        .multipart
                        .abort_multipart(&key, &upload_id.to_owned())
                        .await
                    {
                        Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
                        Err(error) => Err(StorageError::ObjectStore(error)),
                    }
                })
                .await
            })
            .await;
        self.record_result(&result);
        result
    }

    /// Returns whether an in-process `S3Files::write` (`BufWriter`) currently targets `path`.
    #[must_use]
    pub fn is_write_active(&self, path: &str) -> bool {
        self.active_writes.is_active(path)
    }

    /// Lists all open multipart uploads in the bucket under this backend's key prefix.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Io`] or [`StorageError::ObjectStore`] on request failure.
    pub async fn list_multipart_uploads(&self) -> Result<Vec<OpenMultipartUpload>, StorageError> {
        let result = self.requests.list_all().await;
        self.record_result(&result);
        result
    }
}

/// Whether `found`, the `ETag` of an object, is the one the store gives the upload of
/// `parts` when it completes it ([`S3Files::etag_of_parts`]). Parts whose `ETag`s are
/// no MD5s prove nothing: a count of parts and a length are another upload's as well.
pub(super) fn completed_from(parts: &[String], found: Option<&str>) -> bool {
    match (S3Files::etag_of_parts(parts), found) {
        (Some(made), Some(found)) => found.trim_matches('"').eq_ignore_ascii_case(&made),
        _ => false,
    }
}

/// The MD5 that `hex` writes, if it is one.
fn md5_of(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 {
        return None;
    }
    let mut digest = [0_u8; 16];
    for (byte, pair) in digest.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(digest)
}
