//! Organization-scoped content-addressed blob catalog (`blobs`).
//!
//! Objects in storage are always keyed by UUID (`blobs/{blob_id}`), never by digest.
//! Reference counts are updated exclusively under `SELECT ... FOR UPDATE` so concurrent
//! identical uploads and deletes can never lose a count or delete an active object.
//! When `ref_count` drops to `0`, the `blobs` row is removed and `blobs/{blob_id}` is
//! doomed in `loose_objects` in the same transaction; callers also delete the object
//! immediately after commit so storage is reclaimed without waiting for housekeeping.

pub(crate) mod attach;

use std::collections::{BTreeSet, HashSet};

use fvoci_model::{BlobKey, BlobRef, FileRecord, Sha256Digest};

pub use self::attach::BlobAttach;
use self::attach::PrelockedBlob;

use crate::Store;
use crate::db::{Id, LockRank, Param, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::loose_objects::{self, BlobAccounting, LooseState};
use crate::storage_quota;
pub use crate::storage_quota::SettleReservation;

mod refs;
mod staged;

pub(crate) use refs::{
    adjust_refs_in_tx, adjust_refs_returning_zeroed_in_tx, apply_locked_deltas_in_tx,
    dec_refs_in_tx, lock_blobs_in_tx, lock_free_blobs_in_tx,
};
pub(crate) use staged::take_of_organization_in_tx as take_staged_of_organization_in_tx;

/// Fencing witness for completing a TUS file upload inside the blob commit transaction.
#[derive(Debug, Clone, Copy)]
pub struct CompleteTusUpload<'a> {
    /// TUS upload session identifier (`uploads.id`).
    pub upload_id: &'a str,
    /// Active `PATCH` fencing token (`uploads.patch_lease`).
    pub patch_lease: &'a str,
    /// Committed `uploads.upload_offset` expected before this final `PATCH`.
    pub expected_offset: i64,
    /// Completion timestamp recorded in `uploads.closed_at`.
    pub completed_at: i64,
}

/// Settles `settle`, the reservation that held a written blob's `bytes`, in the
/// transaction that commits the blob, giving back the `freed` bytes of what the blob
/// replaced; with none, the reservation still holds the bytes for a later transaction to
/// settle with the `files` row that refers to the blob, or to release with the blob's
/// reference ([`Store::release_held_blob`]). Until then the bytes count as reserved, as
/// they do when the counters are computed again from the rows, which know no file of the
/// blob yet.
pub(crate) async fn settle_written_blob_in_tx(
    scope: &mut Scope<'_>,
    settle: Option<SettleReservation<'_>>,
    bytes: i64,
    freed: i64,
) -> Result<(), StoreError> {
    match settle {
        Some(res) => {
            storage_quota::settle_replacing_in_tx(scope, res.id, bytes, freed, res.cap).await
        }
        None => storage_quota::adjust_used_bytes_in_tx(scope, None, -freed.max(0)).await,
    }
}

/// Takes the turn of the handle's organization's blobs, shared, first in a transaction
/// that commits a blob into it or lists an import's reference ([`LockRank::OrgBlobs`]).
/// No other change takes it, and commits never wait for each other: only for a removal
/// under way or queued ([`take_blobs_turn_in_tx`]), after which a read sees it gone (`NotFound`).
pub(crate) async fn share_blobs_turn_in_tx(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    blobs_turn(scope, "pg_advisory_xact_lock_shared", RowLock::Share).await?;
    let mut sql = scope.sql("SELECT 1 FROM organizations WHERE id = ");
    sql.bind(scope.org()?);
    match scope.fetch_optional(sql).await? {
        Some(_) => Ok(()),
        None => Err(StoreError::not_found("organization")),
    }
}

/// Takes the turn of the handle's organization's blobs alone, before its row, to remove it:
/// it waits for commits under way ([`share_blobs_turn_in_tx`]) and holds off later ones.
pub(crate) async fn take_blobs_turn_in_tx(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    blobs_turn(scope, "pg_advisory_xact_lock", RowLock::Update).await
}

/// The turn of the organization's blobs until the transaction ends, taken by `function`
/// as `lock` records it, keyed `hashtext('org_blobs'), hashtext(org_id::text)` as the
/// store's other turns of an organization are: two whose hashes meet may wait for each
/// other's removal (rare, and only a wait). Held by a commit's transaction alone, which
/// runs statements only: nothing waits on storage or the network while it is held.
async fn blobs_turn(
    scope: &mut Scope<'_>,
    function: &'static str,
    lock: RowLock,
) -> Result<(), StoreError> {
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    scope.record_lock(LockRank::OrgBlobs, &org_id, lock);
    let mut sql = scope.sql(["SELECT ", function, "(hashtext('org_blobs'), hashtext("]);
    sql.bind(scope.org()?).push("::text))");
    scope.fetch_optional(sql).await?;
    Ok(())
}

/// Result of atomically deduplicating or registering a freshly uploaded blob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobCommitOutcome {
    /// No existing blob matched `(org_id, sha256)`; the new UUID blob was inserted with
    /// `ref_count = 1`.
    Inserted(BlobRef),
    /// An existing blob matched `(org_id, sha256)`; its `ref_count` was incremented and
    /// `discard_path` (`blobs/{new_blob_id}`) was doomed for post-commit object deletion.
    Deduplicated {
        /// The canonical existing blob now referenced by the caller.
        existing: BlobRef,
        /// Newly uploaded duplicate object path to delete after commit.
        discard_path: String,
    },
}

impl BlobCommitOutcome {
    /// Returns the committed [`BlobRef`], whether newly inserted or deduplicated.
    #[must_use]
    pub fn blob_ref(&self) -> &BlobRef {
        match self {
            Self::Inserted(blob) | Self::Deduplicated { existing: blob, .. } => blob,
        }
    }

    /// Returns the newly uploaded duplicate object path to delete after commit, if any.
    #[must_use]
    pub fn discard_path(&self) -> Option<&str> {
        match self {
            Self::Inserted(_) => None,
            Self::Deduplicated { discard_path, .. } => Some(discard_path.as_str()),
        }
    }
}

/// Increments `ref_count` on an existing `(org_id, sha256)` blob (reusing a row already
/// locked by [`attach::hold`] in `blob_id` order, or locking it now under `LockRank::Blob`).
async fn find_and_inc_in_tx(
    scope: &mut Scope<'_>,
    sha256: Sha256Digest,
    prelocked: PrelockedBlob<'_>,
) -> Result<Option<BlobRef>, StoreError> {
    let existing = match prelocked {
        PrelockedBlob::Hit(blob) => blob.clone(),
        PrelockedBlob::Miss => return Ok(None),
        PrelockedBlob::NotLocked => {
            let mut sel = scope.sql("SELECT blob_id, size FROM blobs WHERE sha256 = ");
            sel.bind(Param::Bytes(sha256.as_slice().to_vec()));
            let Some((blob_id, size)) = scope
                .first_held::<(String, i64)>(LockRank::Blob, sel, RowLock::Update)
                .await?
            else {
                return Ok(None);
            };
            BlobRef {
                blob_id,
                sha256,
                size,
            }
        }
    };
    let mut upd = scope.sql("UPDATE blobs SET ref_count = ref_count + 1 WHERE blob_id = ");
    upd.bind(Id(&existing.blob_id));
    scope.execute(upd).await?;
    Ok(Some(existing))
}

/// Atomically deduplicates or inserts `new_blob_id` for `(org_id, sha256)` inside `scope`.
///
/// Uses `INSERT ... ON CONFLICT (org_id, sha256) DO UPDATE` after checking any existing
/// row so concurrent uploads with the same digest never lose a refcount or use subtransactions.
async fn dedup_or_insert_in_tx(
    scope: &mut Scope<'_>,
    new_blob_id: &str,
    sha256: Sha256Digest,
    size: i64,
    prelocked: PrelockedBlob<'_>,
) -> Result<BlobCommitOutcome, StoreError> {
    let discard_path = BlobKey::for_id(new_blob_id);
    if let Some(existing) = find_and_inc_in_tx(scope, sha256, prelocked).await? {
        loose_objects::doom(scope, &[(discard_path.clone(), None)]).await?;
        return Ok(BlobCommitOutcome::Deduplicated {
            existing,
            discard_path,
        });
    }
    let now = scope.now_millis();
    let mut ins =
        scope.sql("INSERT INTO blobs (blob_id, sha256, size, ref_count, created_at) VALUES (");
    ins.bind(Id(new_blob_id))
        .push_bind(", ", Param::Bytes(sha256.as_slice().to_vec()))
        .push_bind(", ", size)
        .push_bind(", 1, ", Time(now))
        .push(
            ") ON CONFLICT (org_id, sha256) DO UPDATE \
             SET ref_count = blobs.ref_count + 1 \
             RETURNING blob_id, size",
        );
    let row = scope.fetch_optional(ins).await?.ok_or(StoreError::NoRows)?;
    let committed_id = row.id(0)?;
    let committed_size = row.int(1)?;
    let blob_ref = BlobRef {
        blob_id: committed_id.clone(),
        sha256,
        size: committed_size,
    };
    if committed_id == new_blob_id {
        Ok(BlobCommitOutcome::Inserted(blob_ref))
    } else {
        loose_objects::doom(scope, &[(discard_path.clone(), None)]).await?;
        Ok(BlobCommitOutcome::Deduplicated {
            existing: blob_ref,
            discard_path,
        })
    }
}

/// The blob of `sha256` in the organization, if any, looked up without holding it: what
/// is found is held afterwards with the other blobs of the write, in their order.
pub(crate) async fn peek_blob_id_by_sha256(
    scope: &mut Scope<'_>,
    sha256: Sha256Digest,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql("SELECT blob_id FROM blobs WHERE sha256 = ");
    sql.bind(Param::Bytes(sha256.as_slice().to_vec()));
    scope.first(sql).await
}

/// Records the blob `blob_id` of `sha256` with one reference, or, if another write
/// recorded that content since it was looked for, adds a reference to that one. Returns
/// the blob that holds the content.
pub(crate) async fn insert_blob_in_tx(
    scope: &mut Scope<'_>,
    blob_id: &str,
    sha256: Sha256Digest,
    size: i64,
) -> Result<String, StoreError> {
    let now = scope.now_millis();
    let mut ins =
        scope.sql("INSERT INTO blobs (blob_id, sha256, size, ref_count, created_at) VALUES (");
    ins.bind(Id(blob_id))
        .push_bind(", ", Param::Bytes(sha256.as_slice().to_vec()))
        .push_bind(", ", size)
        .push_bind(", 1, ", Time(now))
        .push(
            ") ON CONFLICT (org_id, sha256) DO UPDATE SET ref_count = blobs.ref_count + 1 \
             RETURNING blob_id",
        );
    scope.first(ins).await?.ok_or(StoreError::NoRows)
}

/// Increments `ref_count` for each blob in `blob_ids` (handling duplicates) under
/// deterministic `ORDER BY blob_id FOR UPDATE` locking. Returns `true` if every distinct
/// requested blob existed in the organization, `false` if any was missing.
pub(crate) async fn inc_refs_in_tx(
    scope: &mut Scope<'_>,
    blob_ids: &[&str],
) -> Result<bool, StoreError> {
    let deltas: Vec<_> = blob_ids
        .iter()
        .map(|&id| (id.to_owned(), None, 1))
        .collect();
    adjust_refs_in_tx(scope, &deltas).await
}

/// Returns the subset of `paths` that refer to live `blobs` rows (`ref_count > 0`).
pub(crate) async fn held_blob_paths(
    scope: &mut Scope<'_>,
    paths: &[&str],
) -> Result<Vec<String>, StoreError> {
    let blob_ids: Vec<&str> = paths
        .iter()
        .filter_map(|path| BlobKey::parse(path).map(|key| key.blob_id))
        .collect();
    if blob_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = scope.sql("SELECT blob_id FROM blobs WHERE ref_count > 0 AND blob_id IN (");
    sql.bind_list(blob_ids.iter().map(|id| Id(id))).push(")");
    let rows = scope.fetch_all(sql).await?;
    rows.iter()
        .map(|row| Ok(BlobKey::for_id(&row.id(0)?)))
        .collect()
}

/// Acquires or creates the 0-byte empty blob row (`size = 0`) without touching S3.
pub(crate) async fn acquire_empty_blob_in_tx(
    scope: &mut Scope<'_>,
    prelocked: PrelockedBlob<'_>,
) -> Result<BlobRef, StoreError> {
    let sha256 = fvoci_model::dav::empty_blob_sha256();
    if let Some(existing) = find_and_inc_in_tx(scope, sha256, prelocked).await? {
        return Ok(existing);
    }
    let new_id = fvoci_model::new_id();
    let now = scope.now_millis();
    let mut ins =
        scope.sql("INSERT INTO blobs (blob_id, sha256, size, ref_count, created_at) VALUES (");
    ins.bind(Id(&new_id))
        .push_bind(", ", Param::Bytes(sha256.as_slice().to_vec()))
        .push_bind(", 0, 1, ", Time(now))
        .push(
            ") ON CONFLICT (org_id, sha256) DO UPDATE \
             SET ref_count = blobs.ref_count + 1 \
             RETURNING blob_id",
        );
    let blob_id: String = scope.first(ins).await?.ok_or(StoreError::NoRows)?;
    Ok(BlobRef {
        blob_id,
        sha256,
        size: 0,
    })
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

impl Store {
    /// Checks `(org_id, sha256)`, increments `ref_count` under `FOR UPDATE`, records any
    /// attached `files` row, and settles `settle` atomically (dedup hit); with no
    /// reservation to settle, the caller's still holds the bytes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`], [`StoreError::StorageFull`],
    /// [`StoreError::UploadOffsetConflict`], [`StoreError::NotFound`], or [`StoreError::Database`].
    pub async fn commit_short_blob_hit(
        &self,
        sha256: Sha256Digest,
        logical_bytes: i64,
        settle: Option<SettleReservation<'_>>,
        attach: Option<BlobAttach<'_>>,
    ) -> Result<Option<BlobRef>, StoreError> {
        self.transaction(async |scope| {
            share_blobs_turn_in_tx(scope).await?;
            let held = attach::hold(scope, attach, sha256).await?;
            let Some(blob) = find_and_inc_in_tx(scope, sha256, held.prelocked_blob()).await? else {
                return Ok(None);
            };
            let freed = attach::attach_in_tx(scope, &blob, held).await?;
            settle_written_blob_in_tx(scope, settle, logical_bytes, freed).await?;
            Ok(Some(blob))
        })
        .await
    }

    /// Atomically deduplicates or inserts `new_blob_id`, clears its `writing` mark,
    /// records any attached `files` row, and settles `settle`; with no reservation to
    /// settle, the caller's still holds the bytes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`], [`StoreError::StorageFull`],
    /// [`StoreError::UploadOffsetConflict`], [`StoreError::NotFound`], or [`StoreError::Database`].
    pub async fn commit_uploaded_blob(
        &self,
        new_blob_id: &str,
        sha256: Sha256Digest,
        size: i64,
        settle: Option<SettleReservation<'_>>,
        attach: Option<BlobAttach<'_>>,
    ) -> Result<BlobCommitOutcome, StoreError> {
        self.transaction(async |scope| {
            share_blobs_turn_in_tx(scope).await?;
            let held = attach::hold(scope, attach, sha256).await?;
            let path = BlobKey::for_id(new_blob_id);
            let mut clear_mark = scope.sql("DELETE FROM loose_objects WHERE path = ");
            clear_mark
                .bind(&path)
                .push_bind(" AND state = ", LooseState::Writing.as_str());
            if scope.execute(clear_mark).await? == 0 {
                return Err(StoreError::UploadGivenUp(path));
            }
            let outcome =
                dedup_or_insert_in_tx(scope, new_blob_id, sha256, size, held.prelocked_blob())
                    .await?;
            let freed = attach::attach_in_tx(scope, outcome.blob_ref(), held).await?;
            settle_written_blob_in_tx(scope, settle, size, freed).await?;
            Ok(outcome)
        })
        .await
    }

    /// Reads the `ref_count` of `blob_id` in the handle's organization, or `None` if gone.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn blob_ref_count(&self, blob_id: &str) -> Result<Option<i64>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT ref_count FROM blobs WHERE blob_id = ");
            sql.bind(Id(blob_id));
            scope.first(sql).await
        })
        .await
    }

    /// Gives up a blob committed with its reservation held before any `files` row
    /// came to refer to it: releases the reservation `reservation_id` and, only if it was
    /// still held, the reference to `blob_id` it was held for, dooming the blob when that
    /// was its last; answers with the paths doomed. Asked again, or after the reservation
    /// was settled with the blob's file, it changes nothing: the reservation is gone, so
    /// no reference is given back twice.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on transaction failure.
    pub async fn release_held_blob(
        &self,
        blob_id: &str,
        reservation_id: &str,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            if !storage_quota::release_in_tx(scope, reservation_id, None).await? {
                return Ok(Vec::new());
            }
            dec_refs_in_tx(scope, &[(blob_id.to_owned(), None)]).await
        })
        .await
    }
}
