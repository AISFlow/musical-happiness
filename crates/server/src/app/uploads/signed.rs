//! Uploads a browser sends to the bucket itself, on URLs the server signs
//! (`signed_uploads`), beside TUS when the file storage is S3 with a public URL.
//!
//! The ask goes through the checks of a TUS create. The server gives a fresh key, marked
//! as being written, and signs a `PUT` of the whole file (one part) or of each part (more):
//! each URL for five minutes, the length, and for a whole file its type and
//! `If-None-Match: *`. URLs are signed for an hour. The commit then makes the object a file
//! ([`commit`]). An object nobody commits is deleted by the sweep a quarter hour after
//! that hour, with its row.

mod commit;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fvoci_model::{BlobKey, MAX_UPLOAD_PARTS, SignedUpload, UploadPurpose, new_id};

use super::TusCreateRequest;
use crate::app::App;
use crate::app::loose_objects::Written;
use crate::auth::now_millis;
use crate::error::AppError;
use crate::storage::{S3Files, SIGNED_REQUEST_LIFETIME, SignedRequest};

pub(crate) use commit::extraction_without_capture;

/// How long after it is asked for URLs are signed for an upload.
const SIGNED_UPLOAD_LIFETIME_MILLIS: i64 = 60 * 60 * 1000;

/// How long after its last URL may be signed a commit may still begin.
const COMMIT_WINDOW_MILLIS: i64 = 15 * 60 * 1000;

/// A commit that has not said it is at work for this long has stopped, and another may
/// take the upload.
const STALE_COMMIT_MILLIS: i64 = 5 * 60 * 1000;

/// How long the object's writing mark outlives the time the sweep takes its row, should
/// the sweep fail on it: then the housekeeping removes the object.
const MARK_OUTLIVES_ROW_MILLIS: i64 = 60 * 60 * 1000;

/// How long a closed row is kept, for a commit sent again to answer with its file.
const CLOSED_ROW_KEPT_MILLIS: i64 = 10 * 60 * 1000;

/// The most part URLs one request signs.
pub const MAX_SIGNED_PARTS_PER_REQUEST: usize = 32;

/// The most signed uploads one sweep takes.
const SWEEP_BATCH: i64 = 100;

/// How far the sweep moves a row it failed on.
const SWEEP_RETRY_MILLIS: i64 = 15 * 60 * 1000;

/// The type a URL signs when the browser declared none, or one no header can carry.
const UNTYPED: &str = "application/octet-stream";

/// The length of every part but the last.
/// [`fvoci_model::BLOB_PART_BYTES`], which a test holds it to.
const PART_BYTES: u64 = 10 * 1024 * 1024;

/// The parts `req` is sent in: a board's file of at least one byte, in at most
/// [`MAX_UPLOAD_PARTS`] parts.
fn signable_parts(req: &TusCreateRequest) -> Result<usize, AppError> {
    if req.purpose != UploadPurpose::File {
        return Err(AppError::bad_request(
            "a signed upload is of a board's file",
        ));
    }
    if req.size == 0 {
        return Err(AppError::bad_request(
            "an empty file is sent through the server",
        ));
    }
    let parts = part_count(req.size);
    if i64::try_from(parts).unwrap_or(i64::MAX) > MAX_UPLOAD_PARTS {
        return Err(AppError::too_large(
            format_args!("a signed upload is sent in at most {MAX_UPLOAD_PARTS} parts"),
            PART_BYTES.saturating_mul(MAX_UPLOAD_PARTS.unsigned_abs()),
        ));
    }
    Ok(parts)
}

/// A signed upload as the server opened it.
#[derive(Debug)]
pub struct OpenedSignedUpload {
    /// The upload: its identifier, length, type and when URLs stop being signed.
    pub upload: SignedUpload,
    /// The length of every part but the last.
    pub part_size: u64,
    /// How many parts the file is sent in: one is a `PUT` of the whole file.
    pub part_count: usize,
    /// The `PUT` of the whole file, for a file of one part.
    pub put: Option<SignedRequest>,
    /// When the URL of `put` stops being good.
    pub put_expires_at: i64,
}

/// URLs signed for an upload, and when they stop being good.
#[derive(Debug)]
pub struct SignedUrls {
    /// The part number (0 for the whole file) and its request.
    pub requests: Vec<(usize, SignedRequest)>,
    /// When every one of them stops being good.
    pub expires_at: i64,
}

/// How many parts a file of `size` bytes is sent in.
fn part_count(size: u64) -> usize {
    usize::try_from(size.div_ceil(PART_BYTES)).unwrap_or(usize::MAX)
}

/// The length of part `number` (from 1) of a file of `size` bytes, if it has that part.
pub(super) fn part_length(size: u64, number: usize) -> Option<u64> {
    let index = u64::try_from(number.checked_sub(1)?).ok()?;
    let start = index.checked_mul(PART_BYTES)?;
    (start < size).then(|| (size - start).min(PART_BYTES))
}

/// The type a URL signs for the `declared` one: itself when a header carries it.
fn signable_type(declared: &str) -> String {
    let sendable = !declared.is_empty()
        && declared
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ');
    if sendable {
        declared.to_owned()
    } else {
        UNTYPED.to_owned()
    }
}

/// `millis` since the Unix epoch as a time to sign at.
fn instant_of(millis: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(u64::try_from(millis).unwrap_or(0))
}

/// The lifetime of one signed URL in milliseconds.
fn url_lifetime_millis() -> i64 {
    i64::try_from(SIGNED_REQUEST_LIFETIME.as_millis()).unwrap_or(i64::MAX)
}

impl App {
    /// The bucket browsers send files to, when the server signs uploads to it.
    pub fn upload_bucket(&self) -> Option<&S3Files> {
        self.files().multipart().filter(|s3| s3.signs_uploads())
    }

    /// The storage the organization may fill, if a file of `size` bytes is within its
    /// largest: the first check of every new file upload, TUS or signed.
    pub(super) async fn file_storage_cap(&self, size: u64) -> Result<i64, AppError> {
        let limits = self.file_limits().await?;
        if size > limits.largest_file {
            return Err(limits.file_too_large());
        }
        Ok(limits.max_storage_bytes)
    }

    /// Opens a signed upload of `user_id` for `req`, which the caller made as for a TUS
    /// create and checked the board of, and signs the `PUT` of a file of one part.
    ///
    /// # Errors
    ///
    /// `404` when the server signs no uploads, `400` for an import or an empty file, and
    /// the refusals of a TUS create: `413`, `429` and `507`.
    pub async fn open_signed_upload(
        &self,
        user_id: &str,
        req: TusCreateRequest,
    ) -> Result<OpenedSignedUpload, AppError> {
        let bucket = self
            .upload_bucket()
            .ok_or_else(|| AppError::not_found("signed uploads"))?;
        let parts = signable_parts(&req)?;
        let storage_cap = self.file_storage_cap(req.size).await?;
        let size =
            i64::try_from(req.size).map_err(|_| AppError::internal("upload length exceeds i64"))?;
        let content_type = signable_type(&req.content_type);
        let blob_id = new_id();
        let path = BlobKey::for_id(&blob_id);

        let now = now_millis();
        let expires_at = now.saturating_add(SIGNED_UPLOAD_LIFETIME_MILLIS);
        let sweep_after = expires_at.saturating_add(COMMIT_WINDOW_MILLIS);
        let doom_at = sweep_after.saturating_add(MARK_OUTLIVES_ROW_MILLIS);
        self.store().mark_writing(&path, doom_at).await?;
        let multipart_id = if parts > 1 {
            match bucket.create_multipart(&path).await {
                Ok(id) => id,
                Err(error) => {
                    self.give_up_writing(&path, Written::Settled).await;
                    return Err(error.into());
                }
            }
        } else {
            String::new()
        };
        let put_expires_at = if parts == 1 {
            now.saturating_add(url_lifetime_millis())
        } else {
            now
        };
        let upload = SignedUpload {
            id: new_id(),
            user_id: user_id.to_owned(),
            container_id: req.container_id,
            name: req.filename.as_str().to_owned(),
            size,
            content_type,
            blob_id,
            path,
            multipart_id,
            created_at: now,
            expires_at,
            signed_until: put_expires_at,
            sweep_after,
            ..SignedUpload::default()
        };
        let opened = {
            // As a TUS create: the count of open uploads is read and the row made in turn.
            let _turn = self.opening_upload_turn().await;
            match self
                .check_pending_upload_limits(user_id, req.size, now)
                .await
            {
                Ok(()) => self
                    .store()
                    .open_signed_upload(&upload, storage_cap, doom_at)
                    .await
                    .map_err(AppError::from),
                Err(error) => Err(error),
            }
        };
        let upload = match opened {
            Ok(upload) => upload,
            Err(error) => {
                self.forget_unopened(&upload).await;
                return Err(error);
            }
        };
        let put = if parts == 1 {
            Some(self.sign_whole_put(bucket, &upload, req.size, now).await?)
        } else {
            None
        };
        Ok(OpenedSignedUpload {
            upload,
            part_size: PART_BYTES,
            part_count: parts,
            put,
            put_expires_at,
        })
    }

    /// Signs the `PUT` of `upload`, a file of one part and `size` bytes just opened at
    /// `now`; one that cannot be signed is given up, not left to count against the
    /// user's uploads for an hour.
    async fn sign_whole_put(
        &self,
        bucket: &S3Files,
        upload: &SignedUpload,
        size: u64,
        now: i64,
    ) -> Result<SignedRequest, AppError> {
        let signed = bucket
            .sign_new_object(&upload.path, size, &upload.content_type, instant_of(now))
            .await;
        match signed {
            Ok(put) => Ok(put),
            Err(error) => {
                if let Err(cancel) = self.cancel_signed_upload(&upload.user_id, &upload.id).await {
                    tracing::warn!(error = %cancel, "an unsigned upload stayed open");
                }
                Err(error.into())
            }
        }
    }

    /// Lets go of what was made for `upload` before its row could be: its upload in
    /// parts and the writing mark of its key, at which nothing can have been sent.
    async fn forget_unopened(&self, upload: &SignedUpload) {
        if !upload.multipart_id.is_empty()
            && let Some(bucket) = self.files().multipart()
            && let Err(error) = bucket
                .abort_multipart(&upload.path, &upload.multipart_id)
                .await
        {
            tracing::warn!(%error, "the parts of an unopened signed upload could not be aborted");
        }
        self.give_up_writing(&upload.path, Written::Settled).await;
    }

    /// The board the signed upload `upload_id` of `user_id` sends its file to.
    ///
    /// # Errors
    ///
    /// `404` when the user asked for no such upload.
    pub async fn signed_upload_board(
        &self,
        user_id: &str,
        upload_id: &str,
    ) -> Result<String, AppError> {
        let upload = self.store().signed_upload(upload_id, user_id).await?;
        Ok(upload
            .ok_or_else(|| AppError::not_found("upload"))?
            .container_id)
    }

    /// Signs URLs for the open upload `upload_id` of `user_id`: the `PUT` of the whole
    /// file when `parts` is empty, else of each part it names.
    ///
    /// # Errors
    ///
    /// `404` when there is no such open upload of the user, it is under a commit or no
    /// URL is signed for it any more; `400` for parts it does not have.
    pub async fn sign_signed_upload(
        &self,
        user_id: &str,
        upload_id: &str,
        parts: &[usize],
    ) -> Result<SignedUrls, AppError> {
        let bucket = self
            .upload_bucket()
            .ok_or_else(|| AppError::not_found("signed uploads"))?;
        if parts.len() > MAX_SIGNED_PARTS_PER_REQUEST {
            return Err(AppError::bad_request(format_args!(
                "at most {MAX_SIGNED_PARTS_PER_REQUEST} parts are signed at once"
            )));
        }
        let now = now_millis();
        let expires_at = now.saturating_add(url_lifetime_millis());
        let upload = self
            .store()
            .sign_signed_upload(upload_id, user_id, now, expires_at)
            .await?
            .ok_or_else(|| AppError::not_found("upload"))?;
        let size = u64::try_from(upload.size).unwrap_or(0);
        let at = instant_of(now);
        let mut requests = Vec::with_capacity(parts.len().max(1));
        if upload.multipart_id.is_empty() {
            if !parts.is_empty() {
                return Err(AppError::bad_request("a file of one part is sent whole"));
            }
            let put = bucket
                .sign_new_object(&upload.path, size, &upload.content_type, at)
                .await?;
            requests.push((0, put));
        } else {
            if parts.is_empty() {
                return Err(AppError::bad_request("name the parts to sign"));
            }
            for &number in parts {
                let length = part_length(size, number).ok_or_else(|| {
                    AppError::bad_request(format_args!("the file has no part {number}"))
                })?;
                let put = bucket
                    .sign_part(&upload.path, &upload.multipart_id, number, length, at)
                    .await?;
                requests.push((number, put));
            }
        }
        Ok(SignedUrls {
            requests,
            expires_at,
        })
    }

    /// Sweeps at most [`SWEEP_BATCH`] signed uploads whose time came at `now`: an open
    /// one is given up, its parts aborted and its object removed; a closed one is
    /// forgotten. A row the sweep fails on is moved behind the others. Returns how many
    /// were swept and how many were left.
    pub(super) async fn sweep_signed_uploads(&self, now: i64) -> (usize, usize) {
        let stale_before = now.saturating_sub(STALE_COMMIT_MILLIS);
        let due = match self
            .store()
            .signed_uploads_to_sweep((now, stale_before), SWEEP_BATCH)
            .await
        {
            Ok(due) => due,
            Err(error) => {
                tracing::warn!(%error, "the signed uploads to sweep could not be read");
                return (0, 1);
            }
        };
        let (mut swept, mut left) = (0, 0);
        for upload in due {
            match self
                .store()
                .delete_signed_upload(&upload.id, (now, stale_before))
                .await
            {
                Ok(Some(deleted)) => {
                    if !deleted.path.is_empty() {
                        self.forget_uncommitted(&deleted).await;
                    }
                    swept += 1;
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, upload_id = upload.id, "a signed upload could not be swept");
                    left += 1;
                    let later = now.saturating_add(SWEEP_RETRY_MILLIS);
                    if let Err(error) = self.store().defer_signed_sweep(&upload.id, later).await {
                        tracing::warn!(%error, upload_id = upload.id, "a signed upload the sweep failed on could not be moved on");
                    }
                }
            }
        }
        (swept, left)
    }

    /// Removes what an upload nobody committed left in the bucket, its row gone: every
    /// URL of it has ended, so the object goes now. Parts that cannot be aborted are
    /// ended by the sweep of orphan uploads, or by the bucket's own rule.
    async fn forget_uncommitted(&self, upload: &SignedUpload) {
        if !upload.multipart_id.is_empty()
            && let Some(bucket) = self.files().multipart()
            && let Err(error) = bucket
                .abort_multipart(&upload.path, &upload.multipart_id)
                .await
        {
            tracing::warn!(%error, upload_id = upload.id, "the parts of a swept signed upload could not be aborted");
        }
        self.give_up_writing(&upload.path, Written::Settled).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_cut_into_parts_of_the_blob_part_length() {
        assert_eq!(
            usize::try_from(PART_BYTES),
            Ok(fvoci_model::BLOB_PART_BYTES)
        );
        assert_eq!(part_count(1), 1);
        assert_eq!(part_count(PART_BYTES), 1);
        assert_eq!(part_count(PART_BYTES + 1), 2);
        assert_eq!(part_length(PART_BYTES + 1, 1), Some(PART_BYTES));
        assert_eq!(part_length(PART_BYTES + 1, 2), Some(1));
        assert_eq!(part_length(PART_BYTES + 1, 3), None);
        assert_eq!(part_length(PART_BYTES, 0), None);
    }

    #[test]
    fn a_type_no_header_carries_is_signed_as_untyped() {
        assert_eq!(signable_type("image/png"), "image/png");
        assert_eq!(
            signable_type("text/plain; charset=utf-8"),
            "text/plain; charset=utf-8"
        );
        assert_eq!(signable_type(""), UNTYPED);
        assert_eq!(
            signable_type("text/plain\r\nx-amz-acl: public-read"),
            UNTYPED
        );
        assert_eq!(signable_type("tekst/ü"), UNTYPED);
    }
}
