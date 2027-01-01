//! What the transaction that commits an uploaded blob records with it: a `files` row
//! (and the TUS upload it completes), or the cover of a catalog entry. And what ends a
//! transaction that staged `files` rows without their blobs: the blobs are attached in
//! one sorted pass of locks (`attach_staged_files_in_tx`), and the references counted for
//! them before the transaction are taken off their listing (`take_staged_in_tx`).

use std::collections::{BTreeSet, HashSet};

use fvoci_model::catalog::CatalogCoverTarget;
use fvoci_model::{BlobRef, FileRecord, Sha256Digest};

use super::{CompleteTusUpload, inc_refs_in_tx, lock_blobs_in_tx, staged};
use crate::catalogs::{self, HeldCover};
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;
use crate::loose_objects::{BlobAccounting, LooseState};
use crate::{files, storage_quota, uploads};

/// What a committed blob is recorded as, in the transaction that commits it.
#[derive(Debug, Clone, Copy)]
pub enum BlobAttach<'a> {
    /// A `files` row, and the TUS upload it completes, fenced and marked completed in the
    /// same transaction.
    File {
        /// File metadata to record (`path`, `size`, and `blob_id` are set from the
        /// committed blob).
        file: &'a FileRecord,
        /// Optional TUS upload session to fence and mark completed.
        complete_upload: Option<CompleteTusUpload<'a>>,
    },
    /// A `files` row, and the signed upload it completes (`signed_uploads`), fenced by
    /// the commit's lease and closed in the same transaction.
    SignedFile {
        /// File metadata to record, as for [`Self::File`].
        file: &'a FileRecord,
        /// The signed upload the file is made of.
        upload_id: &'a str,
        /// The lease of the commit that holds the upload.
        commit_lease: &'a str,
        /// When the upload is closed, and until when its closed row is kept.
        closed: (i64, i64),
        /// When the object the upload sent may be removed, if the organization holds
        /// its content already and the file takes that blob: not while a URL of the
        /// upload is good, which would put an object back at the key.
        discard_after: i64,
    },
    /// The cover photo of a catalog entry, which replaces and gives back the cover it had.
    CatalogCover(&'a CatalogCoverTarget),
    /// Nothing yet: the reference is listed for the file `file_id`, which an import's
    /// transaction records later, and given back from `release_after` if none has.
    Staged {
        /// The file the reference is counted for.
        file_id: &'a str,
        /// When the reference may be given back, in milliseconds.
        release_after: i64,
    },
}

/// What the commit holds before it takes the blob, in the order of the lock ranks.
pub(crate) enum Held<'a> {
    /// Nothing is recorded with the blob.
    Nothing,
    /// A `files` row, its upload's lease checked.
    File(&'a FileRecord, Option<CompleteTusUpload<'a>>),
    /// A `files` row, its signed upload's lease checked: the upload, the lease, and the
    /// times it is closed, kept until, and its own object removed after.
    SignedFile(&'a FileRecord, &'a str, &'a str, (i64, i64, i64)),
    /// A cover, its entry and the blobs of its old and new photo held.
    Cover(&'a CatalogCoverTarget, HeldCover),
    /// A listing of the reference for a file yet to be recorded, and when it lapses.
    Staged(&'a str, i64),
}

/// Whether [`hold`] already locked the `blobs` rows for the upload's digest.
pub(crate) enum PrelockedBlob<'a> {
    /// `blobs` has not been locked yet; look up by digest normally.
    NotLocked,
    /// `blobs` was locked in canonical `blob_id` order and no row matched the digest.
    Miss,
    /// `blobs` was locked in canonical `blob_id` order and this row matched the digest.
    Hit(&'a BlobRef),
}

impl Held<'_> {
    /// Reports whether [`hold`] already locked the blob table for the target digest.
    pub(crate) fn prelocked_blob(&self) -> PrelockedBlob<'_> {
        match self {
            Self::Cover(_, held) => match held.matched() {
                Some(blob) => PrelockedBlob::Hit(blob),
                None => PrelockedBlob::Miss,
            },
            Self::Nothing | Self::File(..) | Self::SignedFile(..) | Self::Staged(..) => {
                PrelockedBlob::NotLocked
            }
        }
    }
}

/// Holds what `attach` records the blob of `sha256` as, before the blob is taken: the
/// lease of a completed upload, or the writer, catalog, entry and blobs of a cover.
pub(crate) async fn hold<'a>(
    scope: &mut Scope<'_>,
    attach: Option<BlobAttach<'a>>,
    sha256: Sha256Digest,
) -> Result<Held<'a>, StoreError> {
    match attach {
        None => Ok(Held::Nothing),
        Some(BlobAttach::File {
            file,
            complete_upload,
        }) => {
            if let Some(complete) = complete_upload {
                uploads::lock_and_verify_tus_lease_in_tx(scope, complete).await?;
            }
            Ok(Held::File(file, complete_upload))
        }
        Some(BlobAttach::SignedFile {
            file,
            upload_id,
            commit_lease,
            closed: (closed_at, keep_until),
            discard_after,
        }) => {
            uploads::lock_and_verify_signed_lease_in_tx(scope, upload_id, commit_lease).await?;
            let times = (closed_at, keep_until, discard_after);
            Ok(Held::SignedFile(file, upload_id, commit_lease, times))
        }
        Some(BlobAttach::CatalogCover(target)) => {
            let held = catalogs::hold_cover_target(scope, target, sha256).await?;
            Ok(Held::Cover(target, held))
        }
        Some(BlobAttach::Staged {
            file_id,
            release_after,
        }) => Ok(Held::Staged(file_id, release_after)),
    }
}

/// Records the committed `blob` as [`hold`] held it, returning any logical bytes freed
/// by replacing an existing attachment (such as a catalog cover).
pub(crate) async fn attach_in_tx(
    scope: &mut Scope<'_>,
    blob: &BlobRef,
    held: Held<'_>,
) -> Result<i64, StoreError> {
    match held {
        Held::Nothing => Ok(0),
        Held::File(file, complete) => {
            commit_attached_file_in_tx(scope, blob, file, complete).await?;
            Ok(0)
        }
        Held::SignedFile(file, upload_id, lease, (closed_at, keep_until, discard_after)) => {
            if blob.path() != file.path {
                // The blob is one the organization held: the object sent was doomed as
                // due now (`dedup_or_insert_in_tx`), and waits for its URLs to end.
                let mut wait = scope.sql("UPDATE loose_objects SET retry_at = ");
                wait.bind(Time(discard_after))
                    .push_bind(" WHERE path = ", &file.path)
                    .push_bind(" AND state = ", LooseState::Doomed.as_str());
                scope.execute(wait).await?;
            }
            let stored_name = save_attached_file_in_tx(scope, blob, file).await?;
            let closed = (closed_at, keep_until);
            uploads::mark_signed_upload_completed_in_tx(
                scope,
                upload_id,
                lease,
                &stored_name,
                closed,
            )
            .await?;
            Ok(0)
        }
        Held::Cover(target, held) => catalogs::attach_cover_in_tx(scope, target, held, blob).await,
        Held::Staged(file_id, release_after) => {
            super::staged::list_in_tx(scope, blob, file_id, release_after).await?;
            Ok(0)
        }
    }
}

/// Inserts the attached `files` row (bound to `blob`) and marks any completed TUS upload
/// inside the caller's settle transaction.
async fn commit_attached_file_in_tx(
    scope: &mut Scope<'_>,
    blob: &BlobRef,
    file: &FileRecord,
    complete_upload: Option<CompleteTusUpload<'_>>,
) -> Result<(), StoreError> {
    let stored_name = save_attached_file_in_tx(scope, blob, file).await?;
    if let Some(complete) = complete_upload {
        uploads::mark_tus_upload_completed_in_tx(scope, complete, &stored_name).await?;
    }
    Ok(())
}

/// Inserts the attached `files` row bound to `blob`, and returns its stored name.
async fn save_attached_file_in_tx(
    scope: &mut Scope<'_>,
    blob: &BlobRef,
    file: &FileRecord,
) -> Result<String, StoreError> {
    let mut record = file.clone();
    record.path = blob.path();
    record.size = blob.size;
    record.blob_id = Some(blob.blob_id.clone());
    files::check_new_path(&record.path)?;
    files::save_file_record(scope, &record).await?;
    Ok(record.stored_name)
}

/// Completes a staged file batch at the end of a transaction: takes one sorted
/// `LockRank::Blob` pass, attaches `files.blob_id`, and settles quota unless already done.
pub(crate) async fn attach_staged_files_in_tx(
    scope: &mut Scope<'_>,
    staged: &[FileRecord],
    settlement: Option<storage_quota::SettleReservation<'_>>,
    accounting: BlobAccounting,
) -> Result<(), StoreError> {
    let already_committed = accounting != BlobAccounting::IncrementNew;
    let blob_links: Vec<(&str, &str)> = staged
        .iter()
        .filter_map(|file| Some((file.id.as_str(), file.blob_id.as_deref()?)))
        .collect();
    if !blob_links.is_empty() {
        let blob_ids: Vec<&str> = blob_links.iter().map(|(_, blob_id)| *blob_id).collect();
        if already_committed {
            if accounting == BlobAccounting::Staged {
                take_staged_in_tx(scope, staged, &blob_links).await?;
            }
            let locked = lock_blobs_in_tx(scope, &blob_ids).await?;
            let unique: BTreeSet<&str> = blob_ids.iter().copied().collect();
            if locked.len() != unique.len() {
                return Err(StoreError::not_found("blob"));
            }
        } else if !inc_refs_in_tx(scope, &blob_ids).await? {
            return Err(StoreError::not_found("blob"));
        }
        for chunk in blob_links.chunks(500) {
            let mut sql = scope.sql("UPDATE files AS f SET blob_id = v.blob_id FROM (VALUES ");
            for (index, &(file_id, blob_id)) in chunk.iter().enumerate() {
                sql.push_bind(if index == 0 { "(" } else { ", (" }, Id(file_id))
                    .push_bind(", ", Id(blob_id))
                    .push(")");
            }
            sql.push(") AS v (id, blob_id) WHERE f.id = v.id");
            scope.execute(sql).await?;
        }
    }
    if already_committed {
        return Ok(());
    }
    let total_bytes = staged
        .iter()
        .map(|file| file.size)
        .fold(0_i64, i64::saturating_add);
    if let Some(res) = settlement {
        storage_quota::settle_in_tx(scope, res.id, total_bytes, res.cap).await
    } else {
        storage_quota::adjust_used_bytes_in_tx(scope, None, total_bytes).await
    }
}

/// Takes off the listings of the references `blob_links` counted for their files before
/// the transaction (`staged_blob_refs`): each must be there, for its file's blob, or the
/// reference was given back and the file is not recorded.
async fn take_staged_in_tx(
    scope: &mut Scope<'_>,
    staged: &[FileRecord],
    blob_links: &[(&str, &str)],
) -> Result<(), StoreError> {
    let file_ids: Vec<&str> = blob_links.iter().map(|(file_id, _)| *file_id).collect();
    let taken = staged::take_in_tx(scope, &file_ids).await?;
    let listed: HashSet<(&str, &str)> = taken
        .iter()
        .map(|listing| (listing.file.as_str(), listing.blob.as_str()))
        .collect();
    match blob_links.iter().find(|link| !listed.contains(*link)) {
        Some(&(file_id, _)) => {
            let file = staged.iter().find(|file| file.id == file_id);
            let path = file.map_or_default(|file| file.path.clone());
            Err(StoreError::UploadGivenUp(path))
        }
        None => Ok(()),
    }
}
