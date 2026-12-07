//! Atomic WebDAV resource `PUT` and TUS-over-DAV commit transactions.
//!
//! All three paths (`put_dav_empty_resource`, `commit_dav_short_blob_hit`, and
//! `commit_dav_uploaded_blob`) enforce the global lock rank order:
//! `Upload -> DavNode (sorted IDs) -> Blob (sorted IDs) -> OrgStorage`.

use fvoci_model::dav::{DavNode, DavNodeKind, is_finder_metadata_chatter};
use fvoci_model::{BlobKey, BlobRef, Sha256Digest, new_id};

use crate::Store;
use crate::blobs::{self, CommitBlobFile, CompleteTusUpload};
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::nodes::{find_child_in_tx, lock_dav_nodes_in_tx};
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
}

/// Locks parent + optional existing child in ascending `id` order under `LockRank::DavNode`,
/// returning `(parent, existing_child)`. Rejects missing/non-collection parent and
/// attempting to overwrite a collection with a resource.
async fn lock_parent_and_target_in_tx(
    scope: &mut Scope<'_>,
    parent_id: &str,
    name: &str,
) -> Result<(DavNode, Option<DavNode>), StoreError> {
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

struct UpsertResource<'a> {
    parent: &'a DavNode,
    existing: Option<&'a DavNode>,
    name: &'a str,
    blob_id: &'a str,
    size: i64,
    content_type: &'a str,
    actor_id: &'a str,
    mtime: Option<i64>,
}

/// Inserts or updates the target `dav_nodes` row to point at `blob_id` and `size`.
async fn upsert_dav_resource_row_in_tx(
    scope: &mut Scope<'_>,
    input: UpsertResource<'_>,
) -> Result<(DavNode, bool), StoreError> {
    let now = scope.now_millis();
    let updated_at = input.mtime.unwrap_or(now);
    let etag = new_id();
    if let Some(old) = input.existing {
        let mut upd = scope.sql("UPDATE dav_nodes SET blob_id = ");
        upd.bind(Id(input.blob_id))
            .push_bind(", size = ", input.size)
            .push_bind(", etag = ", &etag)
            .push_bind(", content_type = ", input.content_type)
            .push_bind(", updated_at = ", Time(updated_at))
            .push_bind(" WHERE id = ", Id(&old.id));
        scope.execute(upd).await?;
        let mut sel = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
        sel.bind(Id(&old.id));
        let node = scope.first(sel).await?.ok_or(StoreError::NoRows)?;
        return Ok((node, false));
    }
    let id = new_id();
    let hidden = is_finder_metadata_chatter(input.name);
    let mut ins = scope.sql(
        "INSERT INTO dav_nodes \
         (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, \
          size, etag, content_type, is_metadata_hidden, created_by, created_at, updated_at) \
         VALUES (",
    );
    ins.bind(Id(&id))
        .push_bind(", ", input.parent.root_kind.as_str())
        .push_bind(
            ", ",
            OptId(input.parent.owner_id.as_deref().unwrap_or_default()),
        )
        .push_bind(
            ", ",
            OptId(input.parent.workspace_id.as_deref().unwrap_or_default()),
        )
        .push_bind(", ", Id(&input.parent.id))
        .push_bind(", ", input.name)
        .push(", 'resource'")
        .push_bind(", ", Id(input.blob_id))
        .push_bind(", ", input.size)
        .push_bind(", ", &etag)
        .push_bind(", ", input.content_type)
        .push_bind(", ", hidden)
        .push_bind(", ", OptId(input.actor_id))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(updated_at))
        .push(")");
    scope.execute(ins).await?;
    let mut sel = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
    sel.bind(Id(&id));
    let node = scope.first(sel).await?.ok_or(StoreError::NoRows)?;
    Ok((node, true))
}

async fn peek_blob_id_by_sha256(
    scope: &mut Scope<'_>,
    sha256: Sha256Digest,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql("SELECT blob_id FROM blobs WHERE sha256 = ");
    sql.bind(Param::Bytes(sha256.as_slice().to_vec()));
    scope.first(sql).await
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
        reservation_id: &str,
        cap: i64,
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
            storage_quota::settle_in_tx(scope, reservation_id, 0, cap).await?;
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
        self.transaction(async |scope| {
            if let Some(complete) = params.complete_upload {
                uploads::lock_and_verify_tus_lease_in_tx(scope, complete).await?;
            }
            let (parent, existing) =
                lock_parent_and_target_in_tx(scope, params.parent_id, params.name).await?;
            let old_blob_id = existing.as_ref().and_then(|n| n.blob_id.clone());
            let old_size = existing.as_ref().map_or(0, |n| n.size);

            let empty_sha = fvoci_model::dav::empty_blob_sha256();
            let now = scope.now_millis();
            let new_empty_id = new_id();
            let mut ins = scope
                .sql("INSERT INTO blobs (blob_id, sha256, size, ref_count, created_at) VALUES (");
            ins.bind(Id(&new_empty_id))
                .push_bind(", ", Param::Bytes(empty_sha.as_slice().to_vec()))
                .push_bind(", 0, 1, ", Time(now))
                .push(
                    ") ON CONFLICT (org_id, sha256) DO UPDATE \
                     SET ref_count = blobs.ref_count + 1 \
                     RETURNING blob_id",
                );
            let empty_blob_id: String = scope.first(ins).await?.ok_or(StoreError::NoRows)?;

            let (node, created) = upsert_dav_resource_row_in_tx(
                scope,
                UpsertResource {
                    parent: &parent,
                    existing: existing.as_ref(),
                    name: params.name,
                    blob_id: &empty_blob_id,
                    size: 0,
                    content_type: params.content_type,
                    actor_id: params.actor_id,
                    mtime: params.mtime,
                },
            )
            .await?;
            let zeroed_blob_paths = if let Some(old_id) = old_blob_id {
                blobs::dec_refs_in_tx(scope, &[(old_id, None)]).await?
            } else {
                Vec::new()
            };
            if let Some(complete) = params.complete_upload {
                uploads::mark_tus_upload_completed_in_tx(scope, complete, &node.id).await?;
            }
            if let Some((res_id, cap)) = params.reservation {
                storage_quota::settle_in_tx(scope, res_id, 0, cap).await?;
            }
            if old_size > 0 {
                storage_quota::adjust_used_bytes_in_tx(scope, None, -old_size).await?;
            }
            Ok(PutDavOutcome {
                node,
                created,
                zeroed_blob_paths,
                discard_path: None,
            })
        })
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
            let (parent, existing) =
                lock_parent_and_target_in_tx(scope, params.parent_id, params.name).await?;
            let Some(found_blob_id) = peek_blob_id_by_sha256(scope, params.sha256).await? else {
                return Ok(None);
            };
            let old_blob_id = existing.as_ref().and_then(|n| n.blob_id.clone());
            let old_size = existing.as_ref().map_or(0, |n| n.size);

            let mut lock_ids = vec![found_blob_id.as_str()];
            if let Some(ref old_id) = old_blob_id {
                lock_ids.push(old_id.as_str());
            }
            let locked = blobs::lock_blobs_in_tx(scope, &lock_ids).await?;
            if !locked.iter().any(|(id, _, _, _)| id == &found_blob_id) {
                return Ok(None);
            }
            let (node, created) = upsert_dav_resource_row_in_tx(
                scope,
                UpsertResource {
                    parent: &parent,
                    existing: existing.as_ref(),
                    name: params.name,
                    blob_id: &found_blob_id,
                    size: params.size,
                    content_type: params.content_type,
                    actor_id: params.actor_id,
                    mtime: params.mtime,
                },
            )
            .await?;
            let mut deltas = vec![(found_blob_id, None, 1_i64)];
            if let Some(old_id) = old_blob_id {
                deltas.push((old_id, None, -1_i64));
            }
            let zeroed_blob_paths = blobs::apply_locked_deltas_in_tx(scope, &locked, &deltas)
                .await?
                .ok_or_else(|| StoreError::not_found("blob"))?;
            if let Some(complete) = params.complete_upload {
                uploads::mark_tus_upload_completed_in_tx(scope, complete, &node.id).await?;
            }
            storage_quota::settle_in_tx(scope, params.reservation_id, params.size, params.cap)
                .await?;
            if old_size > 0 {
                storage_quota::adjust_used_bytes_in_tx(scope, None, -old_size).await?;
            }
            Ok(Some(PutDavOutcome {
                node,
                created,
                zeroed_blob_paths,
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
            let (parent, existing) =
                lock_parent_and_target_in_tx(scope, params.parent_id, params.name).await?;
            let old_blob_id = existing.as_ref().and_then(|n| n.blob_id.clone());
            let old_size = existing.as_ref().map_or(0, |n| n.size);

            let new_path = BlobKey::for_id(params.new_blob_id);
            let mut clear_mark = scope.sql("DELETE FROM loose_objects WHERE path = ");
            clear_mark
                .bind(&new_path)
                .push_bind(" AND state = ", LooseState::Writing.as_str());
            if scope.execute(clear_mark).await? == 0 {
                return Err(StoreError::UploadGivenUp(new_path));
            }
            let now = scope.now_millis();
            let mut ins = scope
                .sql("INSERT INTO blobs (blob_id, sha256, size, ref_count, created_at) VALUES (");
            ins.bind(Id(params.new_blob_id))
                .push_bind(", ", Param::Bytes(params.sha256.as_slice().to_vec()))
                .push_bind(", ", params.size)
                .push_bind(", 1, ", Time(now))
                .push(
                    ") ON CONFLICT (org_id, sha256) DO UPDATE \
                     SET ref_count = blobs.ref_count + 1 \
                     RETURNING blob_id",
                );
            let committed_blob_id: String = scope.first(ins).await?.ok_or(StoreError::NoRows)?;
            let discard_path = if committed_blob_id == params.new_blob_id {
                None
            } else {
                loose_objects::doom(scope, &[(new_path.clone(), None)]).await?;
                Some(new_path)
            };
            let (node, created) = upsert_dav_resource_row_in_tx(
                scope,
                UpsertResource {
                    parent: &parent,
                    existing: existing.as_ref(),
                    name: params.name,
                    blob_id: &committed_blob_id,
                    size: params.size,
                    content_type: params.content_type,
                    actor_id: params.actor_id,
                    mtime: params.mtime,
                },
            )
            .await?;
            let zeroed_blob_paths = if let Some(old_id) = old_blob_id {
                blobs::dec_refs_in_tx(scope, &[(old_id, None)]).await?
            } else {
                Vec::new()
            };
            if let Some(complete) = params.complete_upload {
                uploads::mark_tus_upload_completed_in_tx(scope, complete, &node.id).await?;
            }
            storage_quota::settle_in_tx(scope, params.reservation_id, params.size, params.cap)
                .await?;
            if old_size > 0 {
                storage_quota::adjust_used_bytes_in_tx(scope, None, -old_size).await?;
            }
            Ok(PutDavOutcome {
                node,
                created,
                zeroed_blob_paths,
                discard_path,
            })
        })
        .await
    }
}
