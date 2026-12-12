//! The references to blobs that an import counts before the transaction that records
//! its files (`staged_blob_refs`): each is listed with the blob's commit, under the file
//! it is for, and taken off the list by one transaction alone. The import's transaction
//! takes it as it records the file, and fails if it is gone; the import's own release,
//! when it fails, and the housekeeping's, past `release_after`, take it to give the
//! reference and its bytes back. A process that stops between the two leaves the list,
//! not the reference, to the housekeeping.

use std::collections::{BTreeMap, BTreeSet};

use fvoci_model::BlobRef;

use super::{apply_locked_deltas_in_tx, lock_blobs_in_tx, lock_free_blobs_in_tx};
use crate::Store;
use crate::db::{Id, LockRank, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::storage_quota;

/// The most listings one statement names, and the housekeeping takes at once.
const PER_STATEMENT: usize = 1_000;

/// The most organizations the housekeeping reads at once whose listings are past their
/// time.
const ORGANIZATIONS_AT_ONCE: i64 = 100;

/// The most statements in which the housekeeping reads an organization's lapsed listings
/// in one transaction, past those whose blobs another transaction holds.
const READS_AT_ONCE: usize = 10;

/// A listing taken off: its organization, its file and its blob.
pub(crate) struct Taken {
    org: String,
    pub(crate) file: String,
    pub(crate) blob: String,
}

/// Lists the reference to `blob` the transaction of `scope` counted for the file
/// `file_id`, to be given back from `release_after` if no file takes it by then. The
/// transaction takes the turn of its organization's blobs first
/// ([`super::share_blobs_turn_in_tx`]): a removal that reads the listings comes before it
/// or finds this one.
pub(crate) async fn list_in_tx(
    scope: &mut Scope<'_>,
    blob: &BlobRef,
    file_id: &str,
    release_after: i64,
) -> Result<(), StoreError> {
    let mut sql =
        scope.sql("INSERT INTO staged_blob_refs (file_id, blob_id, release_after) VALUES (");
    sql.bind(Id(file_id))
        .push_bind(", ", Id(&blob.blob_id))
        .push_bind(", ", Time(release_after))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// Takes off the listings of `file_ids` that are there, in the order of the files, and
/// returns them.
pub(crate) async fn take_in_tx(
    scope: &mut Scope<'_>,
    file_ids: &[&str],
) -> Result<Vec<Taken>, StoreError> {
    let mut sorted = file_ids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut taken = Vec::new();
    for batch in sorted.chunks(PER_STATEMENT) {
        let mut sql =
            scope.sql("SELECT org_id, file_id, blob_id FROM staged_blob_refs WHERE file_id IN (");
        sql.bind_list(batch.iter().map(|id| Id(id))).push(")");
        if let Some(org) = scope.named_org() {
            sql.push_bind(" AND org_id = ", org);
        }
        sql.push(" ORDER BY file_id").push_lock(scope.rows_lock(
            LockRank::StagedBlob,
            batch.iter().copied(),
            RowLock::Update,
        ));
        taken.extend(read_taken(scope, sql).await?);
    }
    remove_in_tx(scope, &taken).await?;
    Ok(taken)
}

/// Takes off every listing of the scope's organization, which its erasure removes: it
/// dooms every blob of the organization, whatever its count, so nothing is given back.
/// Before the erasure locks any blob, as each release takes a listing before its blob:
/// a release that took one first is waited for, and one that comes after finds none.
pub(crate) async fn take_of_organization_in_tx(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT file_id FROM staged_blob_refs WHERE org_id = ");
    sql.bind(scope.org()?).push(" ORDER BY file_id");
    let files: Vec<String> = scope.all(sql).await?;
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    take_in_tx(scope, &files).await?;
    Ok(())
}

/// Gives back the references and the bytes of the listings `taken` took off: the blobs
/// no reference holds any more are doomed, and their places returned.
pub(crate) async fn give_back_in_tx(
    scope: &mut Scope<'_>,
    taken: &[Taken],
) -> Result<Vec<String>, StoreError> {
    if taken.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&str> = taken.iter().map(|t| t.blob.as_str()).collect();
    let locked = lock_blobs_in_tx(scope, &ids).await?;
    give_back_locked_in_tx(scope, taken, &locked).await
}

/// Gives back as [`give_back_in_tx`] does the listings `taken`, whose blobs' rows
/// `locked` holds.
async fn give_back_locked_in_tx(
    scope: &mut Scope<'_>,
    taken: &[Taken],
    locked: &[(String, String, i64, i64)],
) -> Result<Vec<String>, StoreError> {
    let named = scope.has_org();
    let of_org = |taken: &Taken| (!named).then(|| taken.org.clone());
    let sizes: BTreeMap<(&str, &str), i64> = locked
        .iter()
        .map(|(blob_id, org_id, _, size)| ((blob_id.as_str(), org_id.as_str()), *size))
        .collect();
    let mut bytes: BTreeMap<&str, i64> = BTreeMap::new();
    let mut deltas = Vec::with_capacity(taken.len());
    for listing in taken {
        let key = (listing.blob.as_str(), listing.org.as_str());
        let size = sizes.get(&key).copied().unwrap_or(0);
        *bytes.entry(listing.org.as_str()).or_default() += size;
        deltas.push((listing.blob.clone(), of_org(listing), -1));
    }
    let zeroed = apply_locked_deltas_in_tx(scope, locked, &deltas).await?;
    for (org_id, size) in bytes {
        let org = (!named).then_some(org_id);
        storage_quota::adjust_used_bytes_in_tx(scope, org, -size).await?;
    }
    Ok(zeroed.unwrap_or_default())
}

/// Removes the listings `taken` holds, under the locks of their rows.
async fn remove_in_tx(scope: &mut Scope<'_>, taken: &[Taken]) -> Result<(), StoreError> {
    for batch in taken.chunks(PER_STATEMENT) {
        let mut sql = scope.sql("DELETE FROM staged_blob_refs WHERE (org_id, file_id) IN (");
        for (index, listing) in batch.iter().enumerate() {
            sql.push_bind(if index == 0 { "(" } else { ", (" }, Id(&listing.org))
                .push_bind(", ", Id(&listing.file))
                .push(")");
        }
        sql.push(")");
        scope.execute(sql).await?;
    }
    Ok(())
}

/// Locks the storage row of the organization `org_id` unless another transaction holds
/// it, and says whether it did.
async fn hold_free_storage(scope: &mut Scope<'_>, org_id: &str) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT org_id FROM org_storage WHERE org_id = ");
    sql.bind(Id(org_id))
        .push_lock(scope.skipping_held(RowLock::Update));
    Ok(scope.fetch_optional(sql).await?.is_some())
}

async fn read_taken(scope: &mut Scope<'_>, sql: crate::db::Sql) -> Result<Vec<Taken>, StoreError> {
    let mut taken = Vec::new();
    for row in scope.fetch_all(sql).await? {
        taken.push(Taken {
            org: row.id(0)?,
            file: row.id(1)?,
            blob: row.id(2)?,
        });
    }
    Ok(taken)
}

impl Store {
    /// Gives back what is still listed of the references an import counted for the
    /// files `file_ids` (`staged_blob_refs`), with their bytes, and returns the places
    /// of the blobs no reference holds any more, doomed. What another transaction took
    /// off the list (the import's that recorded the files, or a release before) is not
    /// given back again.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on transaction failure.
    pub async fn release_staged_blobs(
        &self,
        file_ids: &[String],
    ) -> Result<Vec<String>, StoreError> {
        if file_ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<&str> = file_ids.iter().map(String::as_str).collect();
        self.transaction(async |scope| {
            let taken = take_in_tx(scope, &ids).await?;
            give_back_in_tx(scope, &taken).await
        })
        .await
    }

    /// Lists until `release_after` the references still listed for the files
    /// `file_ids` whose time comes earlier, and returns how many of them are still
    /// listed: an import keeps what it counted while it goes on, and learns of what the
    /// housekeeping gave back. Takes the listings as a release does, in the order of the
    /// files.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on transaction failure.
    pub async fn keep_staged_blobs(
        &self,
        file_ids: &[String],
        release_after: i64,
    ) -> Result<usize, StoreError> {
        let mut sorted: Vec<&str> = file_ids.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        sorted.dedup();
        self.transaction(async |scope| {
            let mut kept = 0;
            for batch in sorted.chunks(PER_STATEMENT) {
                let mut sql =
                    scope.sql("SELECT org_id, file_id FROM staged_blob_refs WHERE file_id IN (");
                sql.bind_list(batch.iter().map(|id| Id(id))).push(")");
                if let Some(org) = scope.named_org() {
                    sql.push_bind(" AND org_id = ", org);
                }
                sql.push(" ORDER BY file_id").push_lock(scope.rows_lock(
                    LockRank::StagedBlob,
                    batch.iter().copied(),
                    RowLock::Update,
                ));
                let mut listed = Vec::new();
                for row in scope.fetch_all(sql).await? {
                    listed.push((row.id(0)?, row.id(1)?));
                }
                if listed.is_empty() {
                    continue;
                }
                kept += listed.len();
                let mut sql = scope.sql("UPDATE staged_blob_refs SET release_after = ");
                sql.bind(Time(release_after))
                    .push(" WHERE release_after < ")
                    .bind(Time(release_after))
                    .push(" AND (org_id, file_id) IN (");
                for (index, (org, file)) in listed.iter().enumerate() {
                    sql.push_bind(if index == 0 { "(" } else { ", (" }, Id(org))
                        .push_bind(", ", Id(file))
                        .push(")");
                }
                sql.push(")");
                scope.execute(sql).await?;
            }
            Ok(kept)
        })
        .await
    }

    /// The organizations with references still listed at `now` past their
    /// `release_after`, after `after` in their order, at most a hundred: the housekeeping
    /// gives back each one's apart ([`Store::release_lapsed_staged_blobs`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if they cannot be read.
    pub async fn lapsed_staged_organizations(
        &self,
        now: i64,
        after: Option<&str>,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let mut sql =
                scope.sql("SELECT DISTINCT org_id FROM staged_blob_refs WHERE release_after <= ");
            sql.bind(Time(now));
            if let Some(after) = after {
                sql.push_bind(" AND org_id > ", Id(after));
            }
            sql.push(" ORDER BY org_id LIMIT ")
                .bind(ORGANIZATIONS_AT_ONCE);
            scope.all(sql).await
        })
        .await
    }

    /// Gives back up to a thousand references of the organization `org_id` still listed
    /// at `now` past their `release_after`, with their bytes: their imports either
    /// recorded no file or never will. Waits for no row: what another transaction holds
    /// (a listing it is taking off, a blob, or the organization's storage, and with it
    /// every listing of the organization) is left to the next run, and the rest given
    /// back. Reads on in the order of the files past listings whose blobs are held, ten
    /// thousand at most. Returns how many it gave back and the places of the blobs no
    /// reference holds any more, doomed and due now: none once nothing is left to give
    /// back, or none could be.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on transaction failure.
    pub async fn release_lapsed_staged_blobs(
        &self,
        org_id: &str,
        now: i64,
    ) -> Result<(usize, Vec<String>), StoreError> {
        self.transaction(async |scope| {
            let mut after: Option<String> = None;
            let mut reads = 0;
            let (taken, locked) = loop {
                let mut sql = scope
                    .sql("SELECT org_id, file_id, blob_id FROM staged_blob_refs WHERE org_id = ");
                sql.bind(Id(org_id))
                    .push_bind(" AND release_after <= ", Time(now));
                if let Some(after) = &after {
                    sql.push_bind(" AND file_id > ", Id(after));
                }
                sql.push(" ORDER BY file_id LIMIT ")
                    .bind(i64::try_from(PER_STATEMENT).unwrap_or(i64::MAX))
                    .push_lock(scope.skipping_held(RowLock::Update));
                let lapsed = read_taken(scope, sql).await?;
                reads += 1;
                let ids: Vec<&str> = lapsed.iter().map(|t| t.blob.as_str()).collect();
                let locked = lock_free_blobs_in_tx(scope, &ids).await?;
                let free: BTreeSet<&str> = locked.iter().map(|(blob, ..)| blob.as_str()).collect();
                let read_all = lapsed.len() < PER_STATEMENT;
                after = lapsed.last().map(|listing| listing.file.clone());
                let taken: Vec<Taken> = lapsed
                    .into_iter()
                    .filter(|listing| free.contains(listing.blob.as_str()))
                    .collect();
                if !taken.is_empty() {
                    break (taken, locked);
                }
                if read_all || reads == READS_AT_ONCE {
                    return Ok((0, Vec::new()));
                }
            };
            if !hold_free_storage(scope, org_id).await? {
                return Ok((0, Vec::new()));
            }
            remove_in_tx(scope, &taken).await?;
            let zeroed = give_back_locked_in_tx(scope, &taken, &locked).await?;
            Ok((taken.len(), zeroed))
        })
        .await
    }
}
