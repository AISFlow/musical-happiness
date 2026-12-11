//! The commit of a signed upload: the object the browser sent becomes a file.
//!
//! The first commit's parts stay on the row: the upload becomes the object they make and
//! no other. The server completes an upload in parts with them and their planned
//! lengths, and opens the object once. Where the store did not complete it now (the
//! upload is gone, or an object is at the key), the object is taken only by the `ETag`
//! those parts make. The length the store answers must be the one asked for, before a
//! byte is read; the bytes read are hashed and counted, and for a short file captured
//! for its text as TUS captures it. The file is then recorded as TUS records one, with
//! the blob, in the transaction that closes the upload row. The commit says it is at
//! work all the while. A refusal closes the row and removes the object once its last
//! URL has ended; a failure that may pass lets the upload go for the commit to be sent
//! again.

use std::time::Duration;

use futures_util::StreamExt as _;
use fvoci_model::{CleanFilename, FileRecord, Sha256Digest, SignedUpload, new_id};
use fvoci_store::{BlobAttach, SettleReservation, StoreError};
use sha2::{Digest as _, Sha256};

use super::{
    CLOSED_ROW_KEPT_MILLIS, COMMIT_WINDOW_MILLIS, STALE_COMMIT_MILLIS, extraction_without_capture,
    part_count, part_length,
};
use crate::app::App;
use crate::app::files::{
    StoredTextExtraction, apply_text_extraction, extract_captured_upload, stored_extension,
};
use crate::app::loose_objects::{WRITE_SETTLE_MILLIS, Written};
use crate::app::upload_limits::UPLOAD_BUSY_RETRY_AFTER_SECONDS;
use crate::app::uploads::{CompletedTusFile, PART_IDLE_TIMEOUT};
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::AppError;
use crate::file_text::CaptureSpill;
use crate::storage::{S3Files, StorageError};

/// The longest `ETag` a part may be committed with.
const MAX_ETAG_CHARS: usize = 256;

/// How often a commit at work says that it is: many times in the five minutes after
/// which one that says nothing has stopped.
const COMMIT_BEAT: Duration = Duration::from_secs(10);

/// Why a commit did not make the file.
enum Failure {
    /// The object is not the one asked for: the upload is given up.
    Refused(AppError),
    /// A failure that may pass: the upload is let go for the commit to be sent again.
    Again(AppError),
}

impl App {
    /// Makes the object of the signed upload `upload_id` of `user_id` a file, in a task
    /// of its own that a dropped request does not stop and the server's stop waits for.
    /// `etags` are those of its parts in order, for a file sent in parts. A commit sent
    /// again after one that made the file answers with that file.
    ///
    /// # Errors
    ///
    /// `404` when there is no such upload of the user, or it was given up or ended;
    /// `429` (`uploads_busy`) when another commit holds it, or as many commits are at
    /// work or waiting as the server lets in; `409` when the object is not the one asked
    /// for (the upload is then given up) or the parts are not those the first commit
    /// named; `400` for parts that are not the file's (the upload is given up).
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
        // Let in before its task is made: a commit there is no room for waits nowhere.
        let admitted = self
            .files()
            .multipart()
            .ok_or_else(|| AppError::not_found("signed uploads"))?
            .admit_commit()
            .ok_or_else(|| AppError::uploads_busy(UPLOAD_BUSY_RETRY_AFTER_SECONDS))?;
        let app = self.clone();
        let (user_id, upload_id) = (user_id.to_owned(), upload_id.to_owned());
        self.spawn_tracked(async move {
            let _admitted = admitted;
            app.commit_signed(&user_id, &upload_id, etags).await
        })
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
        let bucket = self
            .files()
            .multipart()
            .ok_or_else(|| AppError::not_found("signed uploads"))?;
        // Taken before the upload: a commit that waits here holds no lease to go stale.
        let _turn = bucket
            .commit_reading_turn()
            .await
            .ok_or_else(|| AppError::internal("the commit's reads are closed"))?;
        let lease = new_id();
        let upload = self
            .take_signed_upload(user_id, upload_id, &lease, Some(&etags))
            .await?;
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
        let made = self
            .while_held(
                &upload.id,
                &lease,
                self.make_signed_file(bucket, &upload, &lease, &etags),
            )
            .await;
        match made {
            Ok(file) => Ok(file),
            Err(Failure::Refused(error)) => {
                if let Err(close) = self.refuse_signed_upload(&upload, &lease).await {
                    tracing::warn!(error = %close, upload_id = upload.id, "a refused signed upload could not be closed");
                }
                Err(error)
            }
            Err(Failure::Again(error)) => {
                self.let_go_of_signed_upload(&upload.id, &lease).await;
                Err(error)
            }
        }
    }

    /// Runs `work`, the commit `lease` of the upload `upload_id`, saying every
    /// [`COMMIT_BEAT`] that it is at work: through the store's completion, which may
    /// take long, as through the reading. A commit that can no longer say so stops, for
    /// whoever took the upload from it.
    async fn while_held<T>(
        &self,
        upload_id: &str,
        lease: &str,
        work: impl Future<Output = Result<T, Failure>>,
    ) -> Result<T, Failure> {
        let mut work = std::pin::pin!(work);
        let mut beat = tokio::time::interval(COMMIT_BEAT);
        beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        beat.tick().await;
        loop {
            tokio::select! {
                made = &mut work => return made,
                _ = beat.tick() => {}
            }
            match self
                .store()
                .refresh_signed_commit(upload_id, lease, now_millis())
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

    /// Lets go of the upload the commit `lease` holds, for a commit sent again to take.
    pub(super) async fn let_go_of_signed_upload(&self, upload_id: &str, lease: &str) {
        if let Err(error) = self.store().release_signed_commit(upload_id, lease).await {
            tracing::warn!(%error, upload_id, "a signed upload's commit could not let it go");
        }
    }

    /// Takes the upload `upload_id` of `user_id` under `lease`, if it is open and within
    /// its commit window; one closed or past it comes back untaken. The parts a commit
    /// names (`manifest`) stay on the row if it names the first.
    pub(super) async fn take_signed_upload(
        &self,
        user_id: &str,
        upload_id: &str,
        lease: &str,
        manifest: Option<&[String]>,
    ) -> Result<SignedUpload, AppError> {
        let now = now_millis();
        let window = (
            now,
            now.saturating_sub(STALE_COMMIT_MILLIS),
            now.saturating_sub(COMMIT_WINDOW_MILLIS),
        );
        match self
            .store()
            .begin_signed_commit(upload_id, user_id, (lease, manifest), window)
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

    /// Gives up `upload`, which the commit `lease` holds: closes its row and frees its
    /// reservation, then removes its object an hour on, when no URL of it is good.
    /// `false` when the lease no longer holds it: nothing is closed.
    ///
    /// # Errors
    ///
    /// The store's error when the row could not be closed.
    pub(super) async fn refuse_signed_upload(
        &self,
        upload: &SignedUpload,
        lease: &str,
    ) -> Result<bool, AppError> {
        let now = now_millis();
        let kept = now.saturating_add(CLOSED_ROW_KEPT_MILLIS);
        if !self
            .store()
            .give_up_signed_upload(&upload.id, lease, (now, kept))
            .await?
        {
            return Ok(false);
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
        Ok(true)
    }

    async fn make_signed_file(
        &self,
        bucket: &S3Files,
        upload: &SignedUpload,
        lease: &str,
        etags: &[String],
    ) -> Result<CompletedTusFile, Failure> {
        if upload.manifest.as_deref() != Some(etags) {
            return Err(Failure::Again(AppError::conflict(
                "the commit names other parts than the one before it",
            )));
        }
        let size = u64::try_from(upload.size).unwrap_or(0);
        let parts = if part_count(size) == 1 {
            0
        } else {
            part_count(size)
        };
        if etags.len() != parts {
            return Err(Failure::Refused(AppError::bad_request(format_args!(
                "the file is sent in {parts} parts, not {}",
                etags.len()
            ))));
        }
        let made_of = if parts == 0 {
            None
        } else {
            self.complete_signed_parts(bucket, upload, etags).await?
        };
        let filename = CleanFilename::parse(&upload.name).map_err(|e| {
            Failure::Again(AppError::internal(format_args!(
                "stored filename invalid: {e}"
            )))
        })?;
        let extension = stored_extension(filename.as_str());
        let (digest, extraction) = self
            .read_signed_object(upload, &extension, made_of.as_deref())
            .await?;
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

    /// Completes the upload in parts of `upload` with `parts`, the `ETag`s its row
    /// names, only where no object is. Where the store did not complete it now (its
    /// upload is gone, or an object is at the key), a commit before this one may have
    /// and not lived to record the file: the `ETag` returned is the one the object read
    /// must then have, the one these parts make. Parts whose `ETag`s make none prove
    /// nothing of an object there, and the upload is refused: its object is left to be
    /// removed, and no file is recorded of it.
    async fn complete_signed_parts(
        &self,
        bucket: &S3Files,
        upload: &SignedUpload,
        parts: &[String],
    ) -> Result<Option<String>, Failure> {
        let not_these = || AppError::conflict("the parts are not those of the file asked for");
        if upload.multipart_id.is_empty() {
            return Err(Failure::Refused(not_these()));
        }
        let size = u64::try_from(upload.size).unwrap_or(0);
        let sizes: Vec<u64> = (1..=parts.len())
            .map(|number| part_length(size, number).unwrap_or(0))
            .collect();
        match bucket
            .complete_multipart_with_sizes(
                &upload.path,
                &upload.multipart_id,
                parts.to_vec(),
                Some(&sizes),
            )
            .await
        {
            Ok(()) => Ok(None),
            Err(StorageError::AlreadyExists(_) | StorageError::NotFound(_)) => {
                match S3Files::etag_of_parts(parts) {
                    Some(made) => Ok(Some(made)),
                    None => Err(Failure::Refused(not_these())),
                }
            }
            Err(StorageError::InvalidPart(_)) => Err(Failure::Refused(not_these())),
            Err(error) => Err(Failure::Again(error.into())),
        }
    }

    /// Reads the object of `upload` once: its length as the store answers must be the
    /// one asked for before a byte is read, and its `ETag` be `made_of` where that is
    /// what tells it is the upload's; the bytes are hashed and counted, and the text of
    /// a file of one part is read from them as TUS reads it.
    async fn read_signed_object(
        &self,
        upload: &SignedUpload,
        extension: &str,
        made_of: Option<&str>,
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
        let found = opened.etag.as_deref().map(|etag| etag.trim_matches('"'));
        if made_of.is_some_and(|made| !found.is_some_and(|found| found.eq_ignore_ascii_case(made)))
        {
            return Err(Failure::Refused(AppError::conflict(
                "the stored file is not the one the parts make",
            )));
        }
        let settled = extraction_without_capture(extension, upload.size);
        let mut spill = settled
            .is_none()
            .then(|| CaptureSpill::with_declared_len(self.config().tmp_dir(), Some(asked)));
        let mut hasher = Sha256::new();
        let mut read = 0_u64;
        let mut stream = opened.stream;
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
    /// taken, and the object sent is then doomed in that transaction for when its URLs
    /// have ended. Nothing is removed here: a `PUT` on a URL that is still good would
    /// put an object back at a key nothing lists any more.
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
        let attach = BlobAttach::SignedFile {
            file: record,
            upload_id: &upload.id,
            commit_lease: lease,
            closed: (now, now.saturating_add(CLOSED_ROW_KEPT_MILLIS)),
            discard_after: upload
                .signed_until
                .max(now)
                .saturating_add(WRITE_SETTLE_MILLIS),
        };
        self.store()
            .commit_uploaded_blob(
                &upload.blob_id,
                digest,
                upload.size,
                Some(SettleReservation::new(reservation, cap)),
                Some(attach),
            )
            .await
            .map_err(|error| match error {
                StoreError::UploadGivenUp(_) => Failure::Refused(AppError::not_found("upload")),
                error => Failure::Again(error.into()),
            })?;
        Ok(())
    }
}
