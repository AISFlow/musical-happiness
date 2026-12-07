//! Organization-scoped content-addressed blob catalog (`blobs`).
//!
//! Objects in storage are always keyed by UUID (`blobs/{blob_id}`), never by digest.
//! Reference counts are updated exclusively under `SELECT ... FOR UPDATE` so concurrent
//! identical uploads and deletes can never lose a count or delete an active object.
//! When `ref_count` drops to `0`, the `blobs` row is removed and `blobs/{blob_id}` is
//! doomed in `loose_objects` in the same transaction; callers also delete the object
//! immediately after commit so storage is reclaimed without waiting for housekeeping.

use std::collections::{BTreeMap, BTreeSet};

use fvoci_model::{BlobKey, BlobRef, FileRecord, Sha256Digest};

use crate::Store;
use crate::db::{Id, LockRank, Param, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::files;
use crate::loose_objects::{self, LooseState};
use crate::storage_quota;
use crate::uploads;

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

/// Optional `files` row (and completed TUS upload) committed atomically inside the
/// same transaction as blob deduplication/insertion and storage-reservation settlement.
#[derive(Debug, Clone, Copy)]
pub struct CommitBlobFile<'a> {
    /// File metadata to record (`path`, `size`, and `blob_id` are set from the committed blob).
    pub file: &'a FileRecord,
    /// Optional TUS upload session to fence and mark completed in the same transaction.
    pub complete_upload: Option<CompleteTusUpload<'a>>,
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

/// Looks up `(org_id, sha256)` under `FOR UPDATE` and increments `ref_count` on hit.
pub(crate) async fn find_and_inc_in_tx(
    scope: &mut Scope<'_>,
    sha256: Sha256Digest,
) -> Result<Option<BlobRef>, StoreError> {
    let key = sha256.to_hex();
    let mut sel = scope.sql("SELECT blob_id, size FROM blobs WHERE sha256 = ");
    sel.bind(Param::Bytes(sha256.as_slice().to_vec()))
        .push_lock(scope.row_lock(LockRank::Blob, &key, RowLock::Update));
    let Some(row) = scope.fetch_optional(sel).await? else {
        return Ok(None);
    };
    let blob_id = row.id(0)?;
    let size = row.int(1)?;
    let mut upd = scope.sql("UPDATE blobs SET ref_count = ref_count + 1 WHERE blob_id = ");
    upd.bind(Id(&blob_id));
    scope.execute(upd).await?;
    Ok(Some(BlobRef {
        blob_id,
        sha256,
        size,
    }))
}

/// Atomically deduplicates or inserts `new_blob_id` for `(org_id, sha256)` inside `scope`.
///
/// First locks any existing `(org_id, sha256)` row with `SELECT ... FOR UPDATE`; if none
/// exists, uses `INSERT ... ON CONFLICT (org_id, sha256) DO UPDATE` so two concurrent
/// uploads with the same digest never lose a reference count and never use subtransactions.
pub(crate) async fn dedup_or_insert_in_tx(
    scope: &mut Scope<'_>,
    new_blob_id: &str,
    sha256: Sha256Digest,
    size: i64,
) -> Result<BlobCommitOutcome, StoreError> {
    let discard_path = BlobKey::for_id(new_blob_id);
    if let Some(existing) = find_and_inc_in_tx(scope, sha256).await? {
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

/// Increments `ref_count` for each blob in `blob_ids` (handling duplicates) under
/// deterministic `ORDER BY blob_id FOR UPDATE` locking. Returns `true` if every distinct
/// requested blob existed in the organization, `false` if any was missing.
pub(crate) async fn inc_refs_in_tx(
    scope: &mut Scope<'_>,
    blob_ids: &[&str],
) -> Result<bool, StoreError> {
    if blob_ids.is_empty() {
        return Ok(true);
    }
    let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
    for &id in blob_ids {
        *counts.entry(id).or_default() += 1;
    }
    let keys: Vec<&str> = counts.keys().copied().collect();
    let mut lock = scope.sql("SELECT blob_id FROM blobs WHERE blob_id IN (");
    lock.bind_list(keys.iter().map(|id| Id(id)))
        .push(") ORDER BY blob_id")
        .push_lock(scope.rows_lock(LockRank::Blob, keys.iter().copied(), RowLock::Update));
    let found = scope.fetch_all(lock).await?;
    if found.len() != keys.len() {
        return Ok(false);
    }
    for (blob_id, delta) in counts {
        let mut upd = scope.sql("UPDATE blobs SET ref_count = ref_count + ");
        upd.bind(delta).push_bind(" WHERE blob_id = ", Id(blob_id));
        scope.execute(upd).await?;
    }
    Ok(true)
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

/// Decrements `ref_count` for each `(blob_id, optional_org_id)` under deterministic
/// `ORDER BY blob_id FOR UPDATE` locking.
///
/// Any blob whose `ref_count` reaches `0` is deleted from `blobs` and recorded in
/// `loose_objects` (`doomed`) in the same transaction. Returns the `blobs/{blob_id}` paths
/// that reached `0` so callers can delete them from storage right after commit.
pub(crate) async fn dec_refs_in_tx(
    scope: &mut Scope<'_>,
    refs: &[(String, Option<String>)],
) -> Result<Vec<String>, StoreError> {
    if refs.is_empty() {
        return Ok(Vec::new());
    }
    let mut counts: BTreeMap<(&str, Option<&str>), i64> = BTreeMap::new();
    for (blob_id, org_id) in refs {
        *counts
            .entry((blob_id.as_str(), org_id.as_deref()))
            .or_default() += 1;
    }
    let unique_ids: Vec<&str> = counts
        .keys()
        .map(|(id, _)| *id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut lock = scope.sql("SELECT blob_id, org_id, ref_count FROM blobs WHERE blob_id IN (");
    lock.bind_list(unique_ids.iter().map(|id| Id(id)))
        .push(") ORDER BY blob_id")
        .push_lock(scope.rows_lock(LockRank::Blob, unique_ids.iter().copied(), RowLock::Update));
    let rows = scope.fetch_all(lock).await?;
    let mut zeroed_paths = Vec::new();
    let mut doomed = Vec::new();
    for row in &rows {
        let blob_id = row.id(0)?;
        let row_org = row.id(1)?;
        let cur_ref = row.int(2)?;
        let dec = counts
            .iter()
            .filter(|((id, org), _)| *id == blob_id && org.is_none_or(|wanted| wanted == row_org))
            .map(|(_, count)| *count)
            .sum::<i64>();
        if dec == 0 {
            continue;
        }
        let next_ref = cur_ref.saturating_sub(dec);
        if next_ref == 0 {
            let mut del = scope.sql("DELETE FROM blobs WHERE blob_id = ");
            del.bind(Id(&blob_id))
                .push_bind(" AND org_id = ", Id(&row_org));
            scope.execute(del).await?;
            let path = BlobKey::for_id(&blob_id);
            let org_for_doom = loose_objects::org_column(scope).map(|_| row_org);
            doomed.push((path.clone(), org_for_doom));
            zeroed_paths.push(path);
        } else {
            let mut upd = scope.sql("UPDATE blobs SET ref_count = ");
            upd.bind(next_ref)
                .push_bind(" WHERE blob_id = ", Id(&blob_id))
                .push_bind(" AND org_id = ", Id(&row_org));
            scope.execute(upd).await?;
        }
    }
    loose_objects::doom(scope, &doomed).await?;
    Ok(zeroed_paths)
}

/// Applies signed `ref_count` deltas (`+inc` / `-dec`) across multiple blobs in one
/// sorted `ORDER BY blob_id FOR UPDATE` lock acquisition, preventing `(Blob, id)` rank
/// inversions when a transaction both increments new blobs and decrements old/pruned ones.
///
/// Returns `Ok(false)` if any blob with a positive net delta does not exist.
pub(crate) async fn adjust_refs_in_tx(
    scope: &mut Scope<'_>,
    deltas: &[(String, Option<String>, i64)],
) -> Result<bool, StoreError> {
    let mut net: BTreeMap<&str, i64> = BTreeMap::new();
    for (blob_id, _, delta) in deltas {
        *net.entry(blob_id.as_str()).or_default() += *delta;
    }
    net.retain(|_, delta| *delta != 0);
    if net.is_empty() {
        return Ok(true);
    }
    let keys: Vec<&str> = net.keys().copied().collect();
    let mut lock = scope.sql("SELECT blob_id, org_id, ref_count FROM blobs WHERE blob_id IN (");
    lock.bind_list(keys.iter().map(|id| Id(id)))
        .push(") ORDER BY blob_id")
        .push_lock(scope.rows_lock(LockRank::Blob, keys.iter().copied(), RowLock::Update));
    let rows = scope.fetch_all(lock).await?;
    let positive_needed = net.values().filter(|&&d| d > 0).count();
    let mut positive_found = 0_usize;
    let mut doomed = Vec::new();
    for row in &rows {
        let blob_id = row.id(0)?;
        let row_org = row.id(1)?;
        let cur_ref = row.int(2)?;
        let Some(&delta) = net.get(blob_id.as_str()) else {
            continue;
        };
        if delta > 0 {
            positive_found += 1;
        }
        let next_ref = cur_ref.saturating_add(delta).max(0);
        if next_ref == 0 {
            let mut del = scope.sql("DELETE FROM blobs WHERE blob_id = ");
            del.bind(Id(&blob_id))
                .push_bind(" AND org_id = ", Id(&row_org));
            scope.execute(del).await?;
            let path = BlobKey::for_id(&blob_id);
            let org_for_doom = loose_objects::org_column(scope).map(|_| row_org);
            doomed.push((path, org_for_doom));
        } else {
            let mut upd = scope.sql("UPDATE blobs SET ref_count = ");
            upd.bind(next_ref)
                .push_bind(" WHERE blob_id = ", Id(&blob_id))
                .push_bind(" AND org_id = ", Id(&row_org));
            scope.execute(upd).await?;
        }
    }
    if positive_found != positive_needed {
        return Ok(false);
    }
    loose_objects::doom(scope, &doomed).await?;
    Ok(true)
}

/// Completes a staged file batch at the end of a transaction: takes one sorted
/// `LockRank::Blob` pass, attaches `files.blob_id`, and updates `org_storage.used_bytes`.
pub(crate) async fn attach_staged_files_in_tx(
    scope: &mut Scope<'_>,
    staged: &[FileRecord],
) -> Result<(), StoreError> {
    if staged.is_empty() {
        return Ok(());
    }
    let blob_links: Vec<(&str, &str)> = staged
        .iter()
        .filter_map(|file| Some((file.id.as_str(), file.blob_id.as_deref()?)))
        .collect();
    if !blob_links.is_empty() {
        let blob_ids: Vec<&str> = blob_links.iter().map(|(_, blob_id)| *blob_id).collect();
        if !inc_refs_in_tx(scope, &blob_ids).await? {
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
    let total_bytes = staged
        .iter()
        .map(|file| file.size)
        .fold(0_i64, i64::saturating_add);
    storage_quota::adjust_used_bytes_in_tx(scope, None, total_bytes).await
}

/// Inserts the attached `files` row (bound to `blob`) and marks any completed TUS upload
/// inside the caller's settle transaction.
async fn commit_attached_file_in_tx(
    scope: &mut Scope<'_>,
    blob: &BlobRef,
    attach: Option<CommitBlobFile<'_>>,
) -> Result<(), StoreError> {
    let Some(CommitBlobFile {
        file,
        complete_upload,
    }) = attach
    else {
        return Ok(());
    };
    let mut record = file.clone();
    record.path = blob.path();
    record.size = blob.size;
    record.blob_id = Some(blob.blob_id.clone());
    files::check_new_path(&record.path)?;
    files::save_file_record(scope, &record).await?;
    if let Some(complete) = complete_upload {
        uploads::mark_tus_upload_completed_in_tx(scope, complete, &record.stored_name).await?;
    }
    Ok(())
}

impl Store {
    /// Checks for an existing blob matching `sha256` in the handle's organization,
    /// increments its `ref_count` under `FOR UPDATE`, records any attached `files` row
    /// (and marks its completed upload session), and settles `reservation_id` into
    /// `used_bytes` in one atomic transaction (short-stream zero-`PutObject` dedup hit).
    ///
    /// Returns `Ok(None)` on a miss without touching the reservation or writing any file row.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`], [`StoreError::StorageFull`],
    /// [`StoreError::UploadOffsetConflict`], [`StoreError::NotFound`], or [`StoreError::Database`].
    pub async fn commit_short_blob_hit(
        &self,
        sha256: Sha256Digest,
        logical_bytes: i64,
        reservation_id: &str,
        cap: i64,
        attach: Option<CommitBlobFile<'_>>,
    ) -> Result<Option<BlobRef>, StoreError> {
        self.transaction(async |scope| {
            if let Some(complete) = attach.and_then(|a| a.complete_upload) {
                uploads::lock_and_verify_tus_lease_in_tx(scope, complete).await?;
            }
            let Some(blob) = find_and_inc_in_tx(scope, sha256).await? else {
                return Ok(None);
            };
            commit_attached_file_in_tx(scope, &blob, attach).await?;
            storage_quota::settle_in_tx(scope, reservation_id, logical_bytes, cap).await?;
            Ok(Some(blob))
        })
        .await
    }

    /// Atomically deduplicates or inserts `new_blob_id` (already written at
    /// `blobs/{new_blob_id}`), clears any `writing` loose-object mark, records any
    /// attached `files` row (and marks its completed upload session), and settles
    /// `reservation_id` into `org_storage.used_bytes` in one transaction.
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
        reservation_id: &str,
        cap: i64,
        attach: Option<CommitBlobFile<'_>>,
    ) -> Result<BlobCommitOutcome, StoreError> {
        self.transaction(async |scope| {
            if let Some(complete) = attach.and_then(|a| a.complete_upload) {
                uploads::lock_and_verify_tus_lease_in_tx(scope, complete).await?;
            }
            let path = BlobKey::for_id(new_blob_id);
            let mut clear_mark = scope.sql("DELETE FROM loose_objects WHERE path = ");
            clear_mark
                .bind(&path)
                .push_bind(" AND state = ", LooseState::Writing.as_str());
            scope.execute(clear_mark).await?;
            let outcome = dedup_or_insert_in_tx(scope, new_blob_id, sha256, size).await?;
            commit_attached_file_in_tx(scope, outcome.blob_ref(), attach).await?;
            storage_quota::settle_in_tx(scope, reservation_id, size, cap).await?;
            Ok(outcome)
        })
        .await
    }

    /// Releases one reference to `blob_id` and subtracts `logical_bytes` from
    /// `org_storage.used_bytes` in one transaction.
    ///
    /// Used when a caller successfully committed a [`BlobRef`] via `StreamingBlobSink`
    /// without attaching it in the same transaction and later rolled back. Returns
    /// `Some(path)` if `ref_count` dropped to `0` so the caller can delete `path`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn release_unattached_blob(
        &self,
        blob_id: &str,
        logical_bytes: i64,
    ) -> Result<Option<String>, StoreError> {
        self.transaction(async |scope| {
            let zeroed = dec_refs_in_tx(scope, &[(blob_id.to_owned(), None)]).await?;
            storage_quota::adjust_used_bytes_in_tx(scope, None, -logical_bytes.max(0)).await?;
            Ok(zeroed.into_iter().next())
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
}
