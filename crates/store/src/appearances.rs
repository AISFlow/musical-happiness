//! Storage and refcounted cover-blob lifecycle for [`PageAppearance`] (`page_appearances`).

mod row;

use fvoci_model::appearance::{
    AppearanceTargetKind, CoverKind, CoverMime, DEFAULT_COVER_POSITION, ExistingCoverBlob,
    PageAppearance, PutAppearanceRequest, ResolvedAppearancePut,
};
use fvoci_model::{ContainerKind, Refusals};

pub(crate) use self::row::{
    delete_appearance_in_tx, forget_block_in_tx, take_orphaned_in_tx,
    take_workspace_appearances_in_tx,
};
use self::row::{lock_target_in_tx, read_stored_in_tx, upsert_resolved_in_tx};
use crate::Store;
use crate::blobs;
use crate::db::Id;
use crate::error::StoreError;
use crate::storage_quota;

/// Owning container resolved for an appearance target inside a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAppearanceTarget {
    /// Owning container identifier.
    pub container_id: String,
    /// Kind of the owning container.
    pub container_kind: ContainerKind,
}

/// Stored cover blob metadata for streaming `GET .../appearances/.../cover`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCoverBlob {
    /// Content-addressed UUID blob identifier (`blobs.blob_id`).
    pub blob_id: String,
    /// Logical byte size (`1..=5_242_880`).
    pub size: i64,
    /// Verified raster MIME type.
    pub mime: CoverMime,
}

/// Outcome of mutating an appearance row, carrying any zeroed blob paths to delete post-commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppearanceMutation {
    /// Resulting appearance state.
    pub appearance: PageAppearance,
    /// Storage object paths (`blobs/{blob_id}`) whose `ref_count` dropped to `0`.
    pub doomed_paths: Vec<String>,
}

impl Store {
    /// Resolves the owning container `(id, kind)` of an appearance target inside `workspace_id`,
    /// or `Ok(None)` if no live non-builtin target matches.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on query failure.
    pub async fn resolve_appearance_target(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
    ) -> Result<Option<ResolvedAppearanceTarget>, StoreError> {
        self.with_conn(async |scope| {
            let row = match target_kind {
                AppearanceTargetKind::Container => {
                    let mut sql = scope.sql("SELECT id, kind FROM containers WHERE id = ");
                    sql.bind(Id(target_id))
                        .push_bind(" AND workspace_id = ", Id(workspace_id))
                        .push_bind(" AND is_builtin = ", false);
                    scope.fetch_optional(sql).await?
                }
                AppearanceTargetKind::Block => {
                    let mut sql = scope.sql(
                        "SELECT c.id, c.kind FROM blocks AS b \
                         JOIN containers AS c ON c.id = b.container_id WHERE b.id = ",
                    );
                    sql.bind(Id(target_id))
                        .push_bind(" AND c.workspace_id = ", Id(workspace_id))
                        .push_bind(" AND c.is_builtin = ", false)
                        .push(&scope.same_organization(&[("b", "c")]));
                    scope.fetch_optional(sql).await?
                }
            };
            let Some(row) = row else {
                return Ok(None);
            };
            let container_id = row.id(0)?;
            let container_kind: ContainerKind =
                row.text(1)?
                    .parse()
                    .map_err(
                        |e: fvoci_model::ParseContainerKindError| StoreError::Corrupt {
                            column: "kind",
                            reason: e.to_string(),
                        },
                    )?;
            Ok(Some(ResolvedAppearanceTarget {
                container_id,
                container_kind,
            }))
        })
        .await
    }

    /// Reads the stored [`PageAppearance`] of `(workspace_id, target_kind, target_id)`, or
    /// [`PageAppearance::empty`] when unset.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on query failure.
    pub async fn get_appearance(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
    ) -> Result<PageAppearance, StoreError> {
        self.with_conn(async |scope| {
            Ok(
                read_stored_in_tx(scope, workspace_id, target_kind, target_id)
                    .await?
                    .map_or_else(
                        || PageAppearance::empty(workspace_id, target_kind, target_id),
                        |stored| stored.appearance,
                    ),
            )
        })
        .await
    }

    /// Reads the attached [`StoredCoverBlob`] for `(workspace_id, target_kind, target_id)`,
    /// or `Ok(None)` when no blob cover is active.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on query failure.
    pub async fn get_appearance_cover_blob(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
    ) -> Result<Option<StoredCoverBlob>, StoreError> {
        self.with_conn(async |scope| {
            let Some(stored) =
                read_stored_in_tx(scope, workspace_id, target_kind, target_id).await?
            else {
                return Ok(None);
            };
            if stored.appearance.cover_kind != CoverKind::Blob {
                return Ok(None);
            }
            let (Some(blob_id), Some(mime)) = (stored.blob_id, stored.appearance.cover_mime) else {
                return Ok(None);
            };
            Ok(Some(StoredCoverBlob {
                blob_id,
                size: stored.blob_size,
                mime,
            }))
        })
        .await
    }

    /// Applies [`PutAppearanceRequest`] to `(workspace_id, target_kind, target_id)`,
    /// atomically releasing any displaced cover blob's `ref_count` and storage bytes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the target no longer exists in `workspace_id`, or
    /// [`StoreError::Database`] on failure.
    pub async fn put_appearance(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
        req: &PutAppearanceRequest,
    ) -> Result<Result<AppearanceMutation, Refusals>, StoreError> {
        self.transaction(async |scope| {
            lock_target_in_tx(scope, workspace_id, target_kind, target_id).await?;
            let current = read_stored_in_tx(scope, workspace_id, target_kind, target_id).await?;
            let (cur_icon, cur_kind, cur_preset, cur_pos, cur_blob) = match &current {
                Some(row) => (
                    row.appearance.icon.as_deref(),
                    row.appearance.cover_kind,
                    row.appearance.cover_preset,
                    row.appearance.cover_position,
                    row.blob_id
                        .as_deref()
                        .zip(row.appearance.cover_mime)
                        .map(|(id, mime)| (id.to_owned(), row.blob_size, mime)),
                ),
                None => (None, CoverKind::None, None, DEFAULT_COVER_POSITION, None),
            };
            let existing_blob = if cur_blob.is_some() {
                ExistingCoverBlob::Present
            } else {
                ExistingCoverBlob::Absent
            };
            let resolved = match req.resolve(cur_icon, cur_kind, cur_preset, existing_blob, cur_pos)
            {
                Ok(r) => r,
                Err(refusals) => return Ok(Err(refusals)),
            };
            let releasing = if resolved.cover_kind == CoverKind::Blob {
                None
            } else {
                cur_blob.as_ref().map(|(id, size, _)| (id.clone(), *size))
            };
            let kept = cur_blob
                .as_ref()
                .map(|(id, size, mime)| (id.as_str(), *size, *mime));
            let locked = match &releasing {
                Some((id, _)) => blobs::lock_blobs_in_tx(scope, &[id.as_str()]).await?,
                None => Vec::new(),
            };
            let appearance =
                upsert_resolved_in_tx(scope, workspace_id, target_kind, target_id, resolved, kept)
                    .await?;
            let mut doomed_paths = Vec::new();
            if let Some((old_id, old_size)) = releasing {
                doomed_paths =
                    blobs::apply_locked_deltas_in_tx(scope, &locked, &[(old_id, None, -1)])
                        .await?
                        .unwrap_or_default();
                if old_size > 0 {
                    storage_quota::adjust_used_bytes_in_tx(scope, None, -old_size).await?;
                }
            }
            Ok(Ok(AppearanceMutation {
                appearance,
                doomed_paths,
            }))
        })
        .await
    }

    /// Attaches a freshly committed cover blob (`ref_count` and quota already settled by
    /// `StreamingBlobSink`) to `(workspace_id, target_kind, target_id)`, releasing any
    /// previous cover blob atomically.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the target or `blob_id` does not exist, or
    /// [`StoreError::Database`] on query failure.
    pub async fn attach_appearance_cover(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
        blob_id: &str,
        size: i64,
        mime: CoverMime,
    ) -> Result<AppearanceMutation, StoreError> {
        self.transaction(async |scope| {
            lock_target_in_tx(scope, workspace_id, target_kind, target_id).await?;
            let current = read_stored_in_tx(scope, workspace_id, target_kind, target_id).await?;
            let (icon, pos, old_blob) = match current {
                Some(row) => (
                    row.appearance.icon,
                    row.appearance.cover_position,
                    row.blob_id.map(|id| (id, row.blob_size)),
                ),
                None => (None, DEFAULT_COVER_POSITION, None),
            };
            let mut to_lock = vec![blob_id];
            if let Some((ref old_id, _)) = old_blob {
                to_lock.push(old_id.as_str());
            }
            let locked = blobs::lock_blobs_in_tx(scope, &to_lock).await?;
            if !locked.iter().any(|(id, _, _, _)| id == blob_id) {
                return Err(StoreError::not_found("blob"));
            }
            let appearance = upsert_resolved_in_tx(
                scope,
                workspace_id,
                target_kind,
                target_id,
                ResolvedAppearancePut {
                    icon,
                    cover_kind: CoverKind::Blob,
                    cover_preset: None,
                    cover_position: pos,
                },
                Some((blob_id, size, mime)),
            )
            .await?;
            let mut doomed_paths = Vec::new();
            if let Some((old_id, old_size)) = old_blob {
                doomed_paths =
                    blobs::apply_locked_deltas_in_tx(scope, &locked, &[(old_id, None, -1)])
                        .await?
                        .unwrap_or_default();
                if old_size > 0 {
                    storage_quota::adjust_used_bytes_in_tx(scope, None, -old_size).await?;
                }
            }
            Ok(AppearanceMutation {
                appearance,
                doomed_paths,
            })
        })
        .await
    }

    /// Removes any custom appearance for `(workspace_id, target_kind, target_id)` and
    /// decrements any attached cover blob's `ref_count` and storage bytes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the target does not exist in `workspace_id`, or
    /// [`StoreError::Database`] on query failure.
    pub async fn delete_appearance(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            lock_target_in_tx(scope, workspace_id, target_kind, target_id).await?;
            delete_appearance_in_tx(scope, target_kind, target_id).await
        })
        .await
    }
}
