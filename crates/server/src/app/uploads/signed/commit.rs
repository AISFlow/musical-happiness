//! The commit of a signed upload: the object the browser sent becomes a file.
//!
//! The server completes an upload in parts with the parts' planned lengths, and opens the
//! object once. The length the store answers must be the one asked for, before a byte is
//! read; the bytes read are hashed and counted, and for a short file captured for its text
//! as TUS captures it. The file is then recorded as TUS records one, with the blob, in the
//! transaction that closes the upload row. A refusal closes the row and removes the object
//! once its last URL has ended; a failure that may pass lets the upload go for the commit
//! to be sent again.

use std::time::Instant;

use futures_util::StreamExt as _;
use fvoci_model::{CleanFilename, FileRecord, Sha256Digest, SignedUpload, new_id};
use fvoci_store::{BlobAttach, SettleReservation, StoreError};
use sha2::{Digest as _, Sha256};
use tokio::sync::Semaphore;

use super::{
    CLOSED_ROW_KEPT_MILLIS, COMMIT_WINDOW_MILLIS, PART_BYTES, STALE_COMMIT_MILLIS, part_count,
    part_length,
};
use crate::app::App;
use crate::app::blob_sink::finish_blob_outcome;
use crate::app::files::{
    StoredTextExtraction, apply_text_extraction, extract_captured_upload, stored_extension,
};
use crate::app::loose_objects::Written;
use crate::app::upload_limits::UPLOAD_BUSY_RETRY_AFTER_SECONDS;
use crate::app::uploads::{CompletedTusFile, PART_IDLE_TIMEOUT, PATCH_LEASE_REFRESH_INTERVAL};
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::AppError;
use crate::file_text::{
    CaptureSpill, ExtractedText, ExtractionClass, MAX_EXTRACT_INPUT_BYTES, extraction_class,
};
use crate::storage::StorageError;

/// The commits of the process that read an object at once: each reads a whole file.
static READING: Semaphore = Semaphore::const_new(4);

/// The longest `ETag` a part may be committed with.
const MAX_ETAG_CHARS: usize = 256;

/// Why a commit did not make the file.
enum Failure {
    /// The object is not the one asked for: the upload is given up.
    Refused(AppError),
    /// A failure that may pass: the upload is let go for the commit to be sent again.
    Again(AppError),
}

/// The text of a file of `extension` and `size` bytes as TUS records it without its
/// bytes, or `None` when TUS reads the text from bytes it holds (a file of one part).
pub(crate) fn extraction_without_capture(
    extension: &str,
    size: i64,
) -> Option<StoredTextExtraction> {
    let class = extraction_class(extension);
    if class == ExtractionClass::NoText {
        return Some(StoredTextExtraction::Completed(ExtractedText::EMPTY));
    }
    if u64::try_from(size).unwrap_or(u64::MAX) <= PART_BYTES {
        return None;
    }
    if size > i64::try_from(MAX_EXTRACT_INPUT_BYTES).unwrap_or(i64::MAX) {
        return Some(StoredTextExtraction::Completed(ExtractedText {
            text: String::new(),
            truncated: class == ExtractionClass::Document,
        }));
    }
    // Longer than a part and short enough: read when it is asked for, as TUS leaves it.
    Some(StoredTextExtraction::TransientFailure)
}

impl App {
    /// Makes the object of the signed upload `upload_id` of `user_id` a file, in a task
    /// of its own that a dropped request does not stop. `etags` are those of its parts in
    /// order, for a file sent in parts. A commit sent again after one that made the file
    /// answers with that file.
    ///
    /// # Errors
    ///
    /// `404` when there is no such upload of the user, or it was given up or ended;
    /// `409` when another commit holds it, or the object is not the one asked for (the
    /// upload is then given up); `400` for parts that are not the file's.
    pub async fn commit_signed_upload(
        &self,
        user_id: &str,
        upload_id: &str,
        etags: Vec<String>,
    ) -> Result<CompletedTusFile, AppError> {
        if etags
            .iter()
            .any(|etag| etag.is_empty() || etag.chars().count() > MAX_ETAG_CHARS)
        {
            return Err(AppError::bad_request("a part's ETag is empty or too long"));
        }
        let app = self.clone();
        let (user_id, upload_id) = (user_id.to_owned(), upload_id.to_owned());
        tokio::spawn(async move { app.commit_signed(&user_id, &upload_id, etags).await })
            .await
            .map_err(|error| {
                AppError::internal(format_args!("a signed upload's commit stopped: {error}"))
            })?
    }

    async fn commit_signed(
        &self,
        user_id: &str,
        upload_id: &str,
        etags: Vec<String>,
    ) -> Result<CompletedTusFile, AppError> {
        // Taken before the upload: a commit that waits here holds no lease to go stale.
        let _permit = READING
            .acquire()
            .await
            .map_err(|_| AppError::internal("the commit's reads are closed"))?;
        let lease = new_id();
        let upload = self.take_signed_upload(user_id, upload_id, &lease).await?;
        if upload.closed_at.is_some() {
            if upload.completed_file_id.is_empty() {
                return Err(AppError::not_found("upload"));
            }
            return Ok(CompletedTusFile {
                file_id: upload.completed_file_id,
                name: upload.name,
            });
        }
        if upload.commit_lease.as_deref() != Some(lease.as_str()) {
            return Err(AppError::not_found("upload"));
        }
        match self.make_signed_file(&upload, &lease, &etags).await {
            Ok(file) => Ok(file),
            Err(Failure::Refused(error)) => {
                self.refuse_signed_upload(&upload, &lease).await;
                Err(error)
            }
            Err(Failure::Again(error)) => {
                if let Err(release) = self.store().release_signed_commit(&upload.id, &lease).await {
                    tracing::warn!(error = %release, "a signed upload's commit could not let it go");
                }
                Err(error)
            }
        }
    }

    /// Gives up the upload `upload_id` of `user_id` before it was committed: its row is
    /// closed, its reservation freed and its object removed an hour on. An upload closed
    /// already, or past its commit, is left as it is.
    ///
    /// # Errors
    ///
    /// `404` when there is no such upload of the user; `429` (`uploads_busy`) while a
    /// commit holds it.
    pub async fn cancel_signed_upload(
        &self,
        user_id: &str,
        upload_id: &str,
    ) -> Result<(), AppError> {
        let lease = new_id();
        let upload = self.take_signed_upload(user_id, upload_id, &lease).await?;
        if upload.commit_lease.as_deref() == Some(lease.as_str()) {
            self.refuse_signed_upload(&upload, &lease).await;
        }
        Ok(())
    }

    /// Takes the upload `upload_id` of `user_id` under `lease`, if it is open and within
    /// its commit window; one closed or past it comes back untaken.
    async fn take_signed_upload(
        &self,
        user_id: &str,
        upload_id: &str,
        lease: &str,
    ) -> Result<SignedUpload, AppError> {
        let now = now_millis();
        let window = (
            now,
            now.saturating_sub(STALE_COMMIT_MILLIS),
            now.saturating_sub(COMMIT_WINDOW_MILLIS),
        );
        match self
            .store()
            .begin_signed_commit(upload_id, user_id, lease, window)
            .await
        {
            Ok(Some(upload)) => Ok(upload),
            Ok(None) => Err(AppError::not_found("upload")),
            // Another commit is at work: one sent again after it ends is answered.
            Err(StoreError::UploadBusy) => {
                Err(AppError::uploads_busy(UPLOAD_BUSY_RETRY_AFTER_SECONDS))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Gives up `upload`, which the commit `lease` refused: closes its row and frees its
    /// reservation, then removes its object an hour on, when no URL of it is good.
    async fn refuse_signed_upload(&self, upload: &SignedUpload, lease: &str) {
        let now = now_millis();
        let kept = now.saturating_add(CLOSED_ROW_KEPT_MILLIS);
        match self
            .store()
            .give_up_signed_upload(&upload.id, lease, (now, kept))
            .await
        {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(%error, upload_id = upload.id, "a refused signed upload could not be closed");
                return;
            }
        }
        if !upload.multipart_id.is_empty()
            && let Some(bucket) = self.files().multipart()
            && let Err(error) = bucket
                .abort_multipart(&upload.path, &upload.multipart_id)
                .await
        {
            tracing::debug!(%error, upload_id = upload.id, "the parts of a refused signed upload were not aborted");
        }
        self.give_up_writing(&upload.path, Written::Unsettled).await;
    }

    async fn make_signed_file(
        &self,
        upload: &SignedUpload,
        lease: &str,
        etags: &[String],
    ) -> Result<CompletedTusFile, Failure> {
        if !upload.multipart_id.is_empty() {
            self.complete_signed_parts(upload, etags).await?;
        } else if !etags.is_empty() {
            return Err(Failure::Again(AppError::bad_request(
                "a file sent whole has no parts",
            )));
        }
        let filename = CleanFilename::parse(&upload.name).map_err(|e| {
            Failure::Again(AppError::internal(format_args!(
                "stored filename invalid: {e}"
            )))
        })?;
        let extension = stored_extension(filename.as_str());
        let (digest, extraction) = self.read_signed_object(upload, lease, &extension).await?;
        let now = now_millis();
        let stored_name = format!("{}{extension}", new_secret());
        let mut record = FileRecord {
            id: new_id(),
            container_id: upload.container_id.clone(),
            stored_name: stored_name.clone(),
            name: filename.as_str().to_owned(),
            extension,
            size: upload.size,
            path: upload.path.clone(),
            created_at: now,
            updated_at: None,
            version: 1,
            created_by: upload.user_id.clone(),
            search_text: String::new(),
            search_text_extracted: false,
            search_text_truncated: false,
            blob_id: Some(upload.blob_id.clone()),
        };
        apply_text_extraction(&mut record, extraction);
        self.record_signed_file(upload, lease, digest, &record, now)
            .await?;
        Ok(CompletedTusFile {
            file_id: stored_name,
            name: record.name,
        })
    }

    /// Completes the upload in parts of `upload` with `etags`, unless a commit before
    /// this one did: then the object is there.
    async fn complete_signed_parts(
        &self,
        upload: &SignedUpload,
        etags: &[String],
    ) -> Result<(), Failure> {
        let size = u64::try_from(upload.size).unwrap_or(0);
        if etags.len() != part_count(size) {
            return Err(Failure::Again(AppError::bad_request(format_args!(
                "the file is sent in {} parts, not {}",
                part_count(size),
                etags.len()
            ))));
        }
        let bucket = self
            .files()
            .multipart()
            .ok_or_else(|| Failure::Again(AppError::internal("S3 backend missing")))?;
        match self.files().size(&upload.path).await {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => {}
            Err(error) => return Err(Failure::Again(error.into())),
        }
        let sizes: Vec<u64> = (1..=etags.len())
            .map(|number| part_length(size, number).unwrap_or(0))
            .collect();
        match bucket
            .complete_multipart_with_sizes(
                &upload.path,
                &upload.multipart_id,
                etags.to_vec(),
                Some(&sizes),
            )
            .await
        {
            // Made by a completion that met no answer; its length is checked as read.
            Ok(()) | Err(StorageError::AlreadyExists(_)) => Ok(()),
            Err(StorageError::NotFound(_) | StorageError::InvalidPart(_)) => Err(Failure::Refused(
                AppError::conflict("the parts are not those of the file asked for"),
            )),
            Err(error) => Err(Failure::Again(error.into())),
        }
    }

    /// Reads the object of `upload` once: its length as the store answers must be the
    /// one asked for before a byte is read, the bytes are hashed and counted, and the
    /// text of a file of one part is read from them as TUS reads it.
    async fn read_signed_object(
        &self,
        upload: &SignedUpload,
        lease: &str,
        extension: &str,
    ) -> Result<(Sha256Digest, StoredTextExtraction), Failure> {
        let asked = u64::try_from(upload.size).unwrap_or(0);
        let opened = match self.files().open(&upload.path, None).await {
            Ok(opened) => opened,
            Err(StorageError::NotFound(_)) => {
                return Err(Failure::Refused(AppError::conflict(
                    "the file was not uploaded",
                )));
            }
            Err(error) => return Err(Failure::Again(error.into())),
        };
        if opened.size != asked {
            return Err(Failure::Refused(AppError::conflict(
                "the uploaded file is not of the length asked for",
            )));
        }
        let settled = extraction_without_capture(extension, upload.size);
        let mut spill = settled
            .is_none()
            .then(|| CaptureSpill::with_declared_len(self.config().tmp_dir(), Some(asked)));
        let mut hasher = Sha256::new();
        let mut read = 0_u64;
        let mut stream = opened.stream;
        let mut refreshed = Instant::now();
        loop {
            let chunk = match tokio::time::timeout(PART_IDLE_TIMEOUT, stream.next()).await {
                Ok(Some(Ok(chunk))) => chunk,
                Ok(None) => break,
                Ok(Some(Err(error))) => return Err(Failure::Again(error.into())),
                Err(_) => {
                    return Err(Failure::Again(AppError::internal(
                        "the stored file stopped coming",
                    )));
                }
            };
            read = read.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
            if read > asked {
                break;
            }
            hasher.update(&chunk);
            if let Some(spill) = spill.as_mut() {
                spill.observe(&chunk).await;
            }
            if refreshed.elapsed() >= PATCH_LEASE_REFRESH_INTERVAL {
                refreshed = Instant::now();
                match self
                    .store()
                    .refresh_signed_commit(&upload.id, lease, now_millis())
                    .await
                {
                    Ok(true) => {}
                    Ok(false) => {
                        return Err(Failure::Again(AppError::conflict(
                            "the commit lost the upload",
                        )));
                    }
                    Err(error) => return Err(Failure::Again(error.into())),
                }
            }
        }
        if read != asked {
            return Err(Failure::Refused(AppError::conflict(
                "the uploaded file is not of the length asked for",
            )));
        }
        let digest = Sha256Digest::from(<[u8; 32]>::from(hasher.finalize()));
        let extraction = match (settled, spill) {
            (Some(settled), _) => settled,
            (None, Some(spill)) => extract_captured_upload(self, spill.into_captured().await).await,
            (None, None) => StoredTextExtraction::TransientFailure,
        };
        Ok((digest, extraction))
    }

    /// Records `record` with the blob of `digest`, closing `upload` in the same
    /// transaction, as TUS records its file: a blob the organization holds already is
    /// taken, and the object sent is then removed once its URLs have ended.
    async fn record_signed_file(
        &self,
        upload: &SignedUpload,
        lease: &str,
        digest: Sha256Digest,
        record: &FileRecord,
        now: i64,
    ) -> Result<(), Failure> {
        let reservation = upload.reservation_id.as_deref().ok_or_else(|| {
            Failure::Again(AppError::internal("signed upload missing its reservation"))
        })?;
        let cap = self
            .file_limits()
            .await
            .map_err(Failure::Again)?
            .max_storage_bytes;
        let attach = || BlobAttach::SignedFile {
            file: record,
            upload_id: &upload.id,
            commit_lease: lease,
            closed: (now, now.saturating_add(CLOSED_ROW_KEPT_MILLIS)),
        };
        let store = self.store();
        let hit = store
            .commit_short_blob_hit(
                digest,
                upload.size,
                Some(SettleReservation::new(reservation, cap)),
                Some(attach()),
            )
            .await
            .map_err(|error| Failure::Again(error.into()))?;
        if hit.is_some() {
            self.give_up_writing(&upload.path, Written::Unsettled).await;
            return Ok(());
        }
        let outcome = store
            .commit_uploaded_blob(
                &upload.blob_id,
                digest,
                upload.size,
                Some(SettleReservation::new(reservation, cap)),
                Some(attach()),
            )
            .await
            .map_err(|error| match error {
                fvoci_store::StoreError::UploadGivenUp(_) => {
                    Failure::Refused(AppError::not_found("upload"))
                }
                error => Failure::Again(error.into()),
            })?;
        finish_blob_outcome(self, outcome).await;
        Ok(())
    }
}
