//! Uploads to the object store made part by part across requests.

use std::fmt::Write as _;
use std::time::Duration;

use bytes::Bytes;
use md5::{Digest as _, Md5};
use object_store::multipart::MultipartStore;
use object_store::path::Path;
use object_store::{ObjectStoreExt as _, PutPayload};

use super::r2_guard;
use super::{OpenMultipartUpload, S3Files, StorageError};
use crate::metrics::FilesOperation;

/// How many times a completion is sent again after one that met no answer.
const COMPLETION_RETRIES: u32 = 2;

/// Uploads made part by part across requests. The object
/// is not there until the upload is completed. Each step is measured here, with
/// `S3Files::measure`, as the operations of every backend are in `FileBackend`.
impl S3Files {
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
    /// parts make ([`completed_from`]). Nothing else tells: R2 aborts an upload whose
    /// completion it refuses, so an upload gone says nothing of whose object is there.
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
/// `parts` (their `ETag`s, in order) when it completes it: the MD5 of the parts' MD5s,
/// `-`, and their count. Where the parts' `ETag`s are no MD5s, as R2 answers an
/// `UploadPart`, only the count after the `-` can be told; the object is then the
/// upload's by its key, which is new and taken by no other write, and its length,
/// which the caller checks.
pub(super) fn completed_from(parts: &[String], found: Option<&str>) -> bool {
    let Some(found) = found.map(|found| found.trim_matches('"')) else {
        return false;
    };
    let Some((digest, count)) = found.rsplit_once('-') else {
        return false;
    };
    if count != parts.len().to_string() {
        return false;
    }
    let mut digests = Vec::with_capacity(parts.len().saturating_mul(16));
    for etag in parts {
        let Some(part) = md5_of(etag.trim_matches('"')) else {
            return true;
        };
        digests.extend_from_slice(&part);
    }
    let mut made = String::with_capacity(32);
    for byte in Md5::digest(&digests) {
        let _ = write!(made, "{byte:02x}");
    }
    digest.eq_ignore_ascii_case(&made)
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
