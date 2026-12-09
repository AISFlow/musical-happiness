//! The cover photos of entries: each a counted reference of a blob, whose bytes count
//! against the organization's storage. Put on an entry in the transaction that commits
//! the uploaded photo, and given back in the transaction that takes it off, replaces it,
//! or removes its entry, its catalog or its workspace.

use std::collections::BTreeMap;

use fvoci_model::catalog::{CatalogCoverTarget, CoverImageType};
use fvoci_model::{BlobKey, BlobRef, Sha256Digest, is_id};

use super::{Writer, hold_catalog, hold_writer};
use crate::Store;
use crate::blobs;
use crate::db::{FromRow, Id, LockRank, OptId, Param, Row, RowLock, Scope, Sql, Time};
use crate::error::StoreError;
use crate::loose_objects;
use crate::storage_quota;

/// A cover given back: its blob, the organization where the scope names none, and its
/// bytes.
pub(crate) type ReleasedCover = (String, Option<String>, i64);

/// The bytes of the covers of an organization's entries, for the recount of its storage:
/// the start of a sum the caller ends with the organization bound and `), 0)`.
pub(crate) const COVER_BYTES_OF_ORG: &str = "COALESCE((SELECT SUM(b.size) FROM catalog_entries \
    AS ce JOIN blobs AS b ON b.org_id = ce.org_id AND b.blob_id = ce.cover_blob_id \
    WHERE ce.org_id = ";

/// What the transaction that commits a cover holds of the entry it is for: the cover it
/// had, by its blob and bytes, and any already-locked blob matching the new photo's digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldCover {
    old: Option<(String, i64)>,
    matched: Option<BlobRef>,
}

impl HeldCover {
    /// Any existing blob matching the new photo's digest, already locked under
    /// `LockRank::Blob` in canonical `blob_id` order.
    pub(crate) fn matched(&self) -> Option<&BlobRef> {
        self.matched.as_ref()
    }
}

/// A `blobs` row locked in `ORDER BY blob_id` inside [`hold_cover_target`].
struct LockedBlob {
    blob_id: String,
    sha256: Vec<u8>,
    size: i64,
}

impl FromRow for LockedBlob {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            blob_id: row.id(0)?,
            sha256: row.bytes(1)?,
            size: row.int(2)?,
        })
    }
}

/// Runs `sql`, a deletion of entries `e`, and gives back the covers of those it
/// deleted. Returns how many entries went.
pub(super) async fn delete_returning_covers(
    scope: &mut Scope<'_>,
    sql: Sql,
) -> Result<u64, StoreError> {
    let released = run_returning_covers(scope, sql).await?;
    let gone = released.len();
    let covers: Vec<ReleasedCover> = released.into_iter().flatten().collect();
    release(scope, &covers).await?;
    Ok(u64::try_from(gone).unwrap_or(u64::MAX))
}

/// Ends `sql`, a deletion of entries `e`, with what returns their covers, runs it, and
/// answers one item per entry deleted: its cover, if it had one.
async fn run_returning_covers(
    scope: &mut Scope<'_>,
    mut sql: Sql,
) -> Result<Vec<Option<ReleasedCover>>, StoreError> {
    let org = loose_objects::org_column(scope);
    sql.push(
        " RETURNING e.cover_blob_id, (SELECT b.size FROM blobs AS b \
         WHERE b.org_id = e.org_id AND b.blob_id = e.cover_blob_id)",
    );
    if org.is_some() {
        sql.push(", e.org_id");
    }
    let rows = scope.fetch_all(sql).await?;
    rows.iter()
        .map(|row| {
            let Some(blob_id) = row.opt_id(0)? else {
                return Ok(None);
            };
            let org_id = org.map(|_| row.id(2)).transpose()?;
            Ok(Some((blob_id, org_id, row.int(1)?)))
        })
        .collect()
}

/// Gives back covers taken off their entries: counts their blobs' references down in
/// one pass, dooming each that no longer has any, and their bytes off their
/// organizations' storage.
pub(super) async fn release(
    scope: &mut Scope<'_>,
    covers: &[ReleasedCover],
) -> Result<(), StoreError> {
    if covers.is_empty() {
        return Ok(());
    }
    let refs: Vec<(String, Option<String>)> = covers
        .iter()
        .map(|(blob_id, org_id, _)| (blob_id.clone(), org_id.clone()))
        .collect();
    blobs::dec_refs_in_tx(scope, &refs).await?;
    let mut freed: BTreeMap<Option<&str>, i64> = BTreeMap::new();
    for (_, org_id, bytes) in covers {
        *freed.entry(org_id.as_deref()).or_default() += bytes;
    }
    for (org_id, bytes) in freed {
        storage_quota::adjust_used_bytes_in_tx(scope, org_id, -bytes).await?;
    }
    Ok(())
}

/// Deletes every entry of a workspace that goes for good, and returns their covers for
/// the one pass that gives the blobs of the workspace back (`trash::remove_containers`).
/// Every entry, not only those with a cover in the statement's snapshot: an entry whose
/// cover a commit puts on meanwhile is waited for, and read again, rather than left to
/// the cascade of the workspace's row with a reference nobody gives back.
pub(crate) async fn release_workspace_covers(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<Vec<ReleasedCover>, StoreError> {
    let mut sql = scope.sql("DELETE FROM catalog_entries AS e WHERE e.workspace_id = ");
    sql.bind(Id(workspace_id));
    Ok(run_returning_covers(scope, sql)
        .await?
        .into_iter()
        .flatten()
        .collect())
}

/// Holds, for the transaction that commits an uploaded cover, the writer, the catalog,
/// the entry and then the blobs of its old cover and of the new photo in canonical
/// `ORDER BY blob_id` order (matching `blobs::lock_blobs_in_tx`).
pub(crate) async fn hold_cover_target(
    scope: &mut Scope<'_>,
    target: &CatalogCoverTarget,
    sha256: Sha256Digest,
) -> Result<HeldCover, StoreError> {
    let CatalogCoverTarget {
        workspace_id,
        catalog_id,
        entry_id,
        user_id,
        ..
    } = target;
    hold_writer(scope, workspace_id, user_id, RowLock::KeyShare).await?;
    hold_catalog(scope, workspace_id, catalog_id, RowLock::KeyShare).await?;
    if !is_id(entry_id) {
        return Err(StoreError::not_found("catalog entry"));
    }
    let lock = scope.row_lock(
        LockRank::CatalogEntry,
        entry_id,
        RowLock::NoKeyUpdate.of("e"),
    );
    let mut sql = scope.sql(
        "SELECT e.cover_blob_id, b.sha256, b.size FROM catalog_entries AS e \
         LEFT JOIN blobs AS b ON b.org_id = e.org_id AND b.blob_id = e.cover_blob_id \
         WHERE e.id = ",
    );
    sql.bind(Id(entry_id))
        .push_bind(" AND e.catalog_id = ", Id(catalog_id))
        .push_bind(" AND e.org_id = ", scope.org()?)
        .push_lock(lock);
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("catalog entry"))?;
    let mut digests = vec![sha256.as_slice().to_vec()];
    let old = match row.opt_id(0)? {
        Some(blob_id) => {
            let old_digest = row.bytes(1)?;
            if old_digest != sha256.as_slice() {
                digests.push(old_digest);
            }
            Some((blob_id, row.int(2)?))
        }
        None => None,
    };
    let mut sql = scope.sql("SELECT blob_id, sha256, size FROM blobs WHERE sha256 IN (");
    sql.bind_list(digests.into_iter().map(Param::Bytes))
        .push(") ORDER BY blob_id");
    let locked: Vec<LockedBlob> = scope.all_held(LockRank::Blob, sql, RowLock::Update).await?;
    let matched = locked
        .into_iter()
        .find(|blob| blob.sha256 == sha256.as_slice())
        .map(|blob| BlobRef {
            blob_id: blob.blob_id,
            sha256,
            size: blob.size,
        });
    Ok(HeldCover { old, matched })
}

/// Puts the committed photo `blob` on the entry [`hold_cover_target`] held, decrements
/// the previous cover's blob refcount, and returns the replaced cover's logical bytes so
/// the caller settles `storage_reservations -> org_storage` in canonical lock order.
pub(crate) async fn attach_cover_in_tx(
    scope: &mut Scope<'_>,
    target: &CatalogCoverTarget,
    held: HeldCover,
    blob: &BlobRef,
) -> Result<i64, StoreError> {
    set_cover(scope, &target.entry_id, Some((blob, target.content_type))).await?;
    if let Some((old_id, old_bytes)) = held.old {
        // The rows are held already: read as they are after the photo's own count.
        let mut sql =
            scope.sql("SELECT blob_id, org_id, ref_count, size FROM blobs WHERE blob_id = ");
        sql.bind(Id(&old_id));
        let row = scope.fetch_optional(sql).await?.ok_or(StoreError::NoRows)?;
        let locked = [(row.id(0)?, row.id(1)?, row.int(2)?, row.int(3)?)];
        blobs::apply_locked_deltas_in_tx(scope, &locked, &[(old_id, None, -1)]).await?;
        return Ok(old_bytes);
    }
    Ok(0)
}

/// Writes the cover of an entry: `Some` puts a committed photo on it, `None` takes the
/// cover off.
async fn set_cover(
    scope: &mut Scope<'_>,
    entry_id: &str,
    cover: Option<(&BlobRef, CoverImageType)>,
) -> Result<(), StoreError> {
    let (blob_id, mime) = cover.map_or(("", None), |(blob, kind)| {
        (blob.blob_id.as_str(), Some(kind.mime().to_owned()))
    });
    let mut sql = scope.sql("UPDATE catalog_entries SET cover_blob_id = ");
    sql.bind(OptId(blob_id))
        .push_bind(", cover_content_type = ", Param::OptText(mime))
        .push_bind(", updated_at = ", Time(scope.now_millis()))
        .push_bind(" WHERE id = ", Id(entry_id))
        .push_bind(" AND org_id = ", scope.org()?);
    scope.execute(sql).await?;
    Ok(())
}

impl Store {
    /// Takes the cover off an entry on behalf of `user_id`, a writer of the workspace,
    /// and gives it back. An entry without one is left as it is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for an entry that is not there for the user.
    pub async fn remove_catalog_cover(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        entry_id: &str,
        user_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            let _: Writer = hold_writer(scope, workspace_id, user_id, RowLock::KeyShare).await?;
            hold_catalog(scope, workspace_id, catalog_id, RowLock::KeyShare).await?;
            let held =
                super::entries::hold_entry(scope, catalog_id, entry_id, RowLock::NoKeyUpdate)
                    .await?;
            let Some((blob_id, bytes)) = held.cover else {
                return Ok(());
            };
            set_cover(scope, entry_id, None).await?;
            release(scope, &[(blob_id, None, bytes)]).await
        })
        .await
    }

    /// The stored object and format of an entry's cover, for serving it: `None` for an
    /// entry without one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for an entry that is not the catalog's.
    pub async fn catalog_cover(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        entry_id: &str,
    ) -> Result<Option<(String, i64, CoverImageType)>, StoreError> {
        if !is_id(workspace_id) || !is_id(catalog_id) || !is_id(entry_id) {
            return Err(StoreError::not_found("catalog entry"));
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT e.cover_blob_id, e.cover_content_type, b.size FROM catalog_entries AS e \
                 LEFT JOIN blobs AS b ON b.org_id = e.org_id AND b.blob_id = e.cover_blob_id \
                 WHERE e.id = ",
            );
            sql.bind(Id(entry_id))
                .push_bind(" AND e.catalog_id = ", Id(catalog_id))
                .push_bind(" AND e.workspace_id = ", Id(workspace_id))
                .push_bind(" AND e.org_id = ", scope.org()?);
            let row = scope
                .fetch_optional(sql)
                .await?
                .ok_or_else(|| StoreError::not_found("catalog entry"))?;
            let (Some(blob_id), Some(mime)) = (row.opt_id(0)?, row.opt_text(1)?) else {
                return Ok(None);
            };
            let kind =
                CoverImageType::from_content_type(&mime).ok_or_else(|| StoreError::Corrupt {
                    column: "catalog_entries.cover_content_type",
                    reason: format!("{mime} is no cover format"),
                })?;
            Ok(Some((BlobKey::for_id(&blob_id), row.int(2)?, kind)))
        })
        .await
    }
}
