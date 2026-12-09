//! Atomic WebDAV resource `PUT` and TUS-over-DAV commit transactions.
//!
//! All three paths point the node at its new blob the same way (`swap_in_blob_in_tx`),
//! with the request's guard checked under the tree's lock, in the global lock rank order:
//! `Upload -> DavTree -> DavNode (sorted IDs) -> Blob (sorted IDs) -> OrgStorage`.

use fvoci_model::dav::{DavNode, DavNodeKind, DavWriteGuard, is_finder_metadata_chatter};
use fvoci_model::{BlobKey, BlobRef, Sha256Digest, new_id};

use crate::Store;
use crate::blobs::{self, CommitBlobFile, CompleteTusUpload, SettleReservation};
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::nodes::{find_child_in_tx, lock_dav_nodes_in_tx};
use crate::dav::{guard, tree};
use crate::db::{Id, OptId, Param, Scope, Time};
use crate::error::StoreError;
use crate::loose_objects::{self, LooseState};
use crate::storage_quota;
use crate::uploads;

/// Result of creating or replacing a WebDAV resource node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PutDavOutcome {
    /// Created or updated `dav_nodes` row.
    pub node: DavNode,
    /// `true` if a new resource was created (HTTP 201), `false` if an existing one was replaced (HTTP 204).
    pub created: bool,
    /// Non-empty blob object paths (`blobs/{blob_id}`) whose `ref_count` dropped to `0`
    /// when replacing an existing resource (caller should delete from S3 after commit).
    pub zeroed_blob_paths: Vec<String>,
    /// Newly uploaded duplicate blob path to delete after commit on a dedup race.
    pub discard_path: Option<String>,
}

/// Inputs for creating/replacing a 0-byte WebDAV resource (zero S3 writes, zero quota).
#[derive(Debug, Clone, Copy)]
pub struct PutEmptyDav<'a> {
    /// Parent collection UUID.
    pub parent_id: &'a str,
    /// Canonical NFC filename.
    pub name: &'a str,
    /// Media type (`application/octet-stream` default).
    pub content_type: &'a str,
    /// Actor user UUID.
    pub actor_id: &'a str,
    /// Optional client modification timestamp (ms since Unix epoch).
    pub mtime: Option<i64>,
    /// Optional storage reservation to settle (e.g. from `StreamingBlobSink` with 0 B).
    pub reservation: Option<(&'a str, i64)>,
    /// Optional TUS upload session to mark completed in the same transaction.
    pub complete_upload: Option<CompleteTusUpload<'a>>,
    /// What the request's checks found, checked again with the tree held.
    pub guard: DavWriteGuard<'a>,
}

/// Inputs for committing a `<= 10 MiB` WebDAV dedup hit (zero `PutObject`).
#[derive(Debug, Clone, Copy)]
pub struct CommitDavShortHit<'a> {
    /// Parent collection UUID.
    pub parent_id: &'a str,
    /// Canonical NFC filename.
    pub name: &'a str,
    /// Media type.
    pub content_type: &'a str,
    /// Actor user UUID.
    pub actor_id: &'a str,
    /// Optional client modification timestamp (ms since Unix epoch).
    pub mtime: Option<i64>,
    /// Content SHA-256 digest to look up in `blobs`.
    pub sha256: Sha256Digest,
    /// Logical byte size.
    pub size: i64,
    /// Active reservation ID to settle.
    pub reservation_id: &'a str,
    /// Effective organization storage cap.
    pub cap: i64,
    /// Optional TUS upload session to fence and complete atomically.
    pub complete_upload: Option<CompleteTusUpload<'a>>,
    /// What the request's checks found, checked again with the tree held.
    pub guard: DavWriteGuard<'a>,
}

/// Inputs for committing a freshly written `blobs/{new_blob_id}` object into a WebDAV node.
#[derive(Debug, Clone, Copy)]
pub struct CommitDavUploaded<'a> {
    /// Parent collection UUID.
    pub parent_id: &'a str,
    /// Canonical NFC filename.
    pub name: &'a str,
    /// Media type.
    pub content_type: &'a str,
    /// Actor user UUID.
    pub actor_id: &'a str,
    /// Optional client modification timestamp (ms since Unix epoch).
    pub mtime: Option<i64>,
    /// Newly written blob UUID.
    pub new_blob_id: &'a str,
    /// Content SHA-256 digest.
    pub sha256: Sha256Digest,
    /// Logical byte size.
    pub size: i64,
    /// Active reservation ID to settle.
    pub reservation_id: &'a str,
    /// Effective organization storage cap.
    pub cap: i64,
    /// Optional TUS upload session to fence and complete atomically.
    pub complete_upload: Option<CompleteTusUpload<'a>>,
    /// What the request's checks found, checked again with the tree held.
    pub guard: DavWriteGuard<'a>,
}

/// Locks parent + optional existing child in ascending `id` order under `LockRank::DavNode`,
/// returning `(parent, existing_child)`. Rejects missing/non-collection parent and
/// attempting to overwrite a collection with a resource.
async fn lock_parent_and_target_in_tx(
    scope: &mut Scope<'_>,
    parent_id: &str,
    name: &str,
) -> Result<(DavNode, Option<DavNode>), StoreError> {
    tree::lock_trees_in_tx(scope, &[parent_id]).await?;
    let peek_child = find_child_in_tx(scope, parent_id, name).await?;
    let mut ids = vec![parent_id];
    if let Some(ref child) = peek_child {
        ids.push(child.id.as_str());
    }
    let locked = lock_dav_nodes_in_tx(scope, &ids).await?;
    let Some(parent) = locked.iter().find(|n| n.id == parent_id).cloned() else {
        return Err(StoreError::not_found("dav_parent"));
    };
    if parent.kind != DavNodeKind::Collection {
        return Err(StoreError::InvalidInput("parent is not a collection"));
    }
    let existing = find_child_in_tx(scope, parent_id, name).await?;
    if let Some(ref node) = existing
        && node.kind == DavNodeKind::Collection
    {
        return Err(StoreError::InvalidInput(
            "cannot overwrite collection with resource",
        ));
    }
    Ok((parent, existing))
}

/// The content a node is pointed at, and where it is.
struct SwapIn<'a> {
    parent_id: &'a str,
    name: &'a str,
    content_type: &'a str,
    actor_id: &'a str,
    mtime: Option<i64>,
    sha256: Sha256Digest,
    size: i64,
    /// The blob to record the content as if the organization has none of it yet, or
    /// `None` to change nothing then.
    new_blob_id: Option<&'a str>,
    complete_upload: Option<CompleteTusUpload<'a>>,
    guard: DavWriteGuard<'a>,
}

/// A node pointed at the blob of its content.
struct Swapped {
    node: DavNode,
    created: bool,
    blob_id: String,
    zeroed_blob_paths: Vec<String>,
}

/// Inserts or updates the target `dav_nodes` row to point at `blob_id` and `size`.
async fn upsert_dav_resource_row_in_tx(
    scope: &mut Scope<'_>,
    input: &SwapIn<'_>,
    parent: &DavNode,
    existing: Option<&DavNode>,
    blob_id: &str,
) -> Result<(DavNode, bool), StoreError> {
    let now = scope.now_millis();
    let updated_at = input.mtime.unwrap_or(now);
    let etag = new_id();
    let id = existing.map_or_else(new_id, |old| old.id.clone());
    if existing.is_some() {
        let mut upd = scope.sql("UPDATE dav_nodes SET blob_id = ");
        upd.bind(Id(blob_id))
            .push_bind(", size = ", input.size)
            .push_bind(", etag = ", &etag)
            .push_bind(", content_type = ", input.content_type)
            .push_bind(", updated_at = ", Time(updated_at))
            .push_bind(" WHERE id = ", Id(&id));
        scope.execute(upd).await?;
    } else {
        let mut ins = scope.sql(
            "INSERT INTO dav_nodes \
             (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, \
              size, etag, content_type, is_metadata_hidden, created_by, created_at, updated_at) \
             VALUES (",
        );
        ins.bind(Id(&id))
            .push_bind(", ", parent.root_kind.as_str())
            .push_bind(", ", OptId(parent.owner_id.as_deref().unwrap_or_default()))
            .push_bind(
                ", ",
                OptId(parent.workspace_id.as_deref().unwrap_or_default()),
            )
            .push_bind(", ", Id(&parent.id))
            .push_bind(", ", input.name)
            .push(", 'resource'")
            .push_bind(", ", Id(blob_id))
            .push_bind(", ", input.size)
            .push_bind(", ", &etag)
            .push_bind(", ", input.content_type)
            .push_bind(", ", is_finder_metadata_chatter(input.name))
            .push_bind(", ", OptId(input.actor_id))
            .push_bind(", ", Time(now))
            .push_bind(", ", Time(updated_at))
            .push(")");
        scope.execute(ins).await?;
    }
    let mut sel = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
    sel.bind(Id(&id));
    let node = scope.first(sel).await?.ok_or(StoreError::NoRows)?;
    Ok((node, existing.is_none()))
}

async fn peek_blob_id_by_sha256(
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
async fn insert_blob_in_tx(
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

/// Points the node `(parent_id, name)` at the blob of its content, in place of what it
/// named, with the tree held. The blob of the content, if the organization has one, and
/// the blob the node named are held in one pass in the order of their identifiers, so
/// the write waits for no blob after that: two writes that swap the contents of two
/// files take them in the same order. The old blob loses a reference (one left with
/// none is doomed), the found one gains one, and the old bytes are given back. With no
/// blob of the content and no `new_blob_id`, nothing is changed and `None` returned.
async fn swap_in_blob_in_tx(
    scope: &mut Scope<'_>,
    input: SwapIn<'_>,
) -> Result<Option<Swapped>, StoreError> {
    let (parent, existing) =
        lock_parent_and_target_in_tx(scope, input.parent_id, input.name).await?;
    guard::check_in_tx(scope, &input.guard).await?;
    let old_blob_id = existing.as_ref().and_then(|n| n.blob_id.clone());
    let old_size = existing.as_ref().map_or(0, |n| n.size);
    let peeked = peek_blob_id_by_sha256(scope, input.sha256).await?;
    let ids: Vec<&str> = peeked
        .as_deref()
        .into_iter()
        .chain(old_blob_id.as_deref())
        .collect();
    let locked = blobs::lock_blobs_in_tx(scope, &ids).await?;
    let hit = peeked.filter(|id| locked.iter().any(|(held, ..)| held == id));
    let blob_id = match (&hit, input.new_blob_id) {
        (Some(id), _) => id.clone(),
        (None, Some(new)) => insert_blob_in_tx(scope, new, input.sha256, input.size).await?,
        (None, None) => return Ok(None),
    };
    let (node, created) =
        upsert_dav_resource_row_in_tx(scope, &input, &parent, existing.as_ref(), &blob_id).await?;
    // A blob just recorded has its reference already.
    let mut deltas = Vec::with_capacity(2);
    if hit.is_some() {
        deltas.push((blob_id.clone(), None, 1));
    }
    if let Some(old) = old_blob_id {
        deltas.push((old, None, -1));
    }
    let zeroed_blob_paths = blobs::apply_locked_deltas_in_tx(scope, &locked, &deltas)
        .await?
        .ok_or_else(|| StoreError::not_found("blob"))?;
    if let Some(complete) = input.complete_upload {
        uploads::mark_tus_upload_completed_in_tx(scope, complete, &node.id).await?;
    }
    // The old bytes go before the new ones are counted: a file saved again near the cap
    // fits as it did.
    storage_quota::adjust_used_bytes_in_tx(scope, None, -old_size).await?;
    Ok(Some(Swapped {
        node,
        created,
        blob_id,
        zeroed_blob_paths,
    }))
}

/// [`Store::put_dav_empty_resource`] in the caller's transaction.
pub(crate) async fn put_empty_in_tx(
    scope: &mut Scope<'_>,
    params: PutEmptyDav<'_>,
) -> Result<PutDavOutcome, StoreError> {
    if let Some(complete) = params.complete_upload {
        uploads::lock_and_verify_tus_lease_in_tx(scope, complete).await?;
    }
    let new_blob_id = new_id();
    let input = SwapIn {
        parent_id: params.parent_id,
        name: params.name,
        content_type: params.content_type,
        actor_id: params.actor_id,
        mtime: params.mtime,
        sha256: fvoci_model::dav::empty_blob_sha256(),
        size: 0,
        new_blob_id: Some(&new_blob_id),
        complete_upload: params.complete_upload,
        guard: params.guard,
    };
    let swapped = swap_in_blob_in_tx(scope, input)
        .await?
        .ok_or(StoreError::NoRows)?;
    if let Some((res_id, cap)) = params.reservation {
        storage_quota::settle_in_tx(scope, res_id, 0, cap).await?;
    }
    Ok(PutDavOutcome {
        node: swapped.node,
        created: swapped.created,
        zeroed_blob_paths: swapped.zeroed_blob_paths,
        discard_path: None,
    })
}

impl Store {
    /// Commits a 0-byte empty blob without touching S3 (used by `StreamingBlobSink` when
    /// total bytes == 0 so Finder's 0-byte `PUT` never writes an S3 object).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`], [`StoreError::NotFound`], or [`StoreError::Database`].
    pub async fn commit_empty_blob(
        &self,
        settle: Option<SettleReservation<'_>>,
        attach: Option<CommitBlobFile<'_>>,
    ) -> Result<BlobRef, StoreError> {
        self.transaction(async |scope| {
            if let Some(complete) = attach.and_then(|a| a.complete_upload) {
                uploads::lock_and_verify_tus_lease_in_tx(scope, complete).await?;
            }
            let blob = blobs::acquire_empty_blob_in_tx(scope).await?;
            if let Some(CommitBlobFile {
                file,
                complete_upload,
            }) = attach
            {
                let mut record = file.clone();
                record.path = blob.path();
                record.size = 0;
                record.blob_id = Some(blob.blob_id.clone());
                crate::files::check_new_path(&record.path)?;
                crate::files::save_file_record(scope, &record).await?;
                if let Some(complete) = complete_upload {
                    uploads::mark_tus_upload_completed_in_tx(scope, complete, &record.stored_name)
                        .await?;
                }
            }
            blobs::settle_written_blob_in_tx(scope, settle, 0).await?;
            Ok(blob)
        })
        .await
    }

    /// Creates or replaces a 0-byte WebDAV resource backed by the org's deduplicated empty
    /// blob (no S3 object written, 0 logical bytes consumed; decrements replaced blob if any).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::InvalidInput`] (target is a collection),
    /// or [`StoreError::Database`].
    pub async fn put_dav_empty_resource(
        &self,
        params: PutEmptyDav<'_>,
    ) -> Result<PutDavOutcome, StoreError> {
        self.transaction(async |scope| put_empty_in_tx(scope, params).await)
            .await
    }

    /// Attempts a zero-`PutObject` dedup commit for a `<= 10 MiB` WebDAV `PUT` or TUS
    /// completion. Returns `Ok(None)` on a blob miss without modifying state.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::InvalidInput`],
    /// [`StoreError::StorageFull`], [`StoreError::UploadOffsetConflict`], or [`StoreError::Database`].
    pub async fn commit_dav_short_blob_hit(
        &self,
        params: CommitDavShortHit<'_>,
    ) -> Result<Option<PutDavOutcome>, StoreError> {
        self.transaction(async |scope| {
            if let Some(complete) = params.complete_upload {
                uploads::lock_and_verify_tus_lease_in_tx(scope, complete).await?;
            }
            let input = SwapIn {
                parent_id: params.parent_id,
                name: params.name,
                content_type: params.content_type,
                actor_id: params.actor_id,
                mtime: params.mtime,
                sha256: params.sha256,
                size: params.size,
                new_blob_id: None,
                complete_upload: params.complete_upload,
                guard: params.guard,
            };
            let Some(swapped) = swap_in_blob_in_tx(scope, input).await? else {
                return Ok(None);
            };
            storage_quota::settle_in_tx(scope, params.reservation_id, params.size, params.cap)
                .await?;
            Ok(Some(PutDavOutcome {
                node: swapped.node,
                created: swapped.created,
                zeroed_blob_paths: swapped.zeroed_blob_paths,
                discard_path: None,
            }))
        })
        .await
    }

    /// Commits a freshly written `blobs/{new_blob_id}` object into a WebDAV resource node
    /// with atomic deduplication, old-blob refcount decrement, and quota settlement.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UploadGivenUp`], [`StoreError::NotFound`],
    /// [`StoreError::InvalidInput`], [`StoreError::StorageFull`], or [`StoreError::Database`].
    pub async fn commit_dav_uploaded_blob(
        &self,
        params: CommitDavUploaded<'_>,
    ) -> Result<PutDavOutcome, StoreError> {
        self.transaction(async |scope| {
            if let Some(complete) = params.complete_upload {
                uploads::lock_and_verify_tus_lease_in_tx(scope, complete).await?;
            }
            let new_path = BlobKey::for_id(params.new_blob_id);
            let mut clear_mark = scope.sql("DELETE FROM loose_objects WHERE path = ");
            clear_mark
                .bind(&new_path)
                .push_bind(" AND state = ", LooseState::Writing.as_str());
            if scope.execute(clear_mark).await? == 0 {
                return Err(StoreError::UploadGivenUp(new_path));
            }
            let input = SwapIn {
                parent_id: params.parent_id,
                name: params.name,
                content_type: params.content_type,
                actor_id: params.actor_id,
                mtime: params.mtime,
                sha256: params.sha256,
                size: params.size,
                new_blob_id: Some(params.new_blob_id),
                complete_upload: params.complete_upload,
                guard: params.guard,
            };
            let swapped = swap_in_blob_in_tx(scope, input)
                .await?
                .ok_or(StoreError::NoRows)?;
            // Another write recorded the content first: the object just written is not
            // needed.
            let discard_path = if swapped.blob_id == params.new_blob_id {
                None
            } else {
                loose_objects::doom(scope, &[(new_path.clone(), None)]).await?;
                Some(new_path)
            };
            storage_quota::settle_in_tx(scope, params.reservation_id, params.size, params.cap)
                .await?;
            Ok(PutDavOutcome {
                node: swapped.node,
                created: swapped.created,
                zeroed_blob_paths: swapped.zeroed_blob_paths,
                discard_path,
            })
        })
        .await
    }
}
