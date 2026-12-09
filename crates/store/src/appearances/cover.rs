//! A cover image committed with its blob in one transaction.
//!
//! The blob's reference, the row that names it, the reference the replaced cover gives
//! up and the bytes of both are settled together with the upload's reservation: no
//! crash, dropped request or failed second statement leaves a blob counted that no
//! cover names, nor a cover naming a blob that was never counted. The locks follow the
//! global order `Container -> Blob (sorted IDs) -> OrgStorage`, as a WebDAV `PUT` takes
//! them (`dav::put`): the target, then the blob of the content (if the organization has
//! one) and the replaced one in one pass in the order of their identifiers, so two
//! uploads that swap the covers of two pages take them in the same order.

use fvoci_model::BlobKey;
use fvoci_model::Sha256Digest;
use fvoci_model::appearance::{
    AppearanceTargetKind, CoverKind, CoverMime, DEFAULT_COVER_POSITION, ResolvedAppearancePut,
};

use super::AppearanceMutation;
use super::row::{lock_target_in_tx, read_stored_in_tx, upsert_resolved_in_tx};
use crate::Store;
use crate::blobs;
use crate::db::Scope;
use crate::error::StoreError;
use crate::loose_objects::{self, LooseState};
use crate::storage_quota::{self, SettleReservation};

/// A streamed cover image to commit as the cover of a page or a board.
#[derive(Debug, Clone, Copy)]
pub struct CommitCover<'a> {
    /// Workspace of the target.
    pub workspace_id: &'a str,
    /// Whether the target is a board or a block.
    pub target_kind: AppearanceTargetKind,
    /// The board or block whose cover this becomes.
    pub target_id: &'a str,
    /// The raster type its first bytes showed.
    pub mime: CoverMime,
    /// Digest of the whole image.
    pub sha256: Sha256Digest,
    /// Its length in bytes (`1..=COVER_MAX_BYTES`).
    pub size: i64,
    /// The upload's storage reservation, settled with the cover.
    pub reservation: SettleReservation<'a>,
}

impl Store {
    /// Makes the organization's blob of `cover.sha256`, if it has one, the cover of the
    /// target, with the reservation settled and the replaced cover's blob released, all
    /// in one transaction. Without such a blob nothing is changed and `None` returned:
    /// the caller writes the object and commits it with
    /// [`Store::commit_uploaded_cover`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the target is gone, [`StoreError::StorageFull`],
    /// or [`StoreError::Database`]; nothing is changed then.
    pub async fn commit_cover_blob_hit(
        &self,
        cover: CommitCover<'_>,
    ) -> Result<Option<AppearanceMutation>, StoreError> {
        self.transaction(async |scope| {
            let Some((mutation, _)) = swap_in_cover_in_tx(scope, cover, None).await? else {
                return Ok(None);
            };
            Ok(Some(mutation))
        })
        .await
    }

    /// Records the object just written at `blobs/{new_blob_id}` as the blob of
    /// `cover.sha256` (or, if another upload recorded that content first, dooms it and
    /// takes a reference to that one) and makes it the cover of the target, in one
    /// transaction with the clearing of its `writing` mark, the settling of the
    /// reservation and the release of the replaced cover's blob.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UploadGivenUp`] if the object's mark is gone,
    /// [`StoreError::NotFound`] if the target is gone, [`StoreError::StorageFull`], or
    /// [`StoreError::Database`]; nothing is changed then, and the object is the caller's
    /// to give up.
    pub async fn commit_uploaded_cover(
        &self,
        cover: CommitCover<'_>,
        new_blob_id: &str,
    ) -> Result<AppearanceMutation, StoreError> {
        self.transaction(async |scope| {
            let new_path = BlobKey::for_id(new_blob_id);
            let mut clear_mark = scope.sql("DELETE FROM loose_objects WHERE path = ");
            clear_mark
                .bind(&new_path)
                .push_bind(" AND state = ", LooseState::Writing.as_str());
            if scope.execute(clear_mark).await? == 0 {
                return Err(StoreError::UploadGivenUp(new_path));
            }
            let (mut mutation, blob_id) = swap_in_cover_in_tx(scope, cover, Some(new_blob_id))
                .await?
                .ok_or(StoreError::NoRows)?;
            if blob_id != new_blob_id {
                loose_objects::doom(scope, &[(new_path.clone(), None)]).await?;
                mutation.doomed_paths.push(new_path);
            }
            Ok(mutation)
        })
        .await
    }
}

/// Points the target's cover at the blob of `cover.sha256` (the organization's, else
/// `new_blob_id` recorded with one reference) in place of the cover it had, and settles
/// the bytes: the replaced blob's go before the new ones are counted, so an image
/// uploaded again near the storage cap fits as it did. Returns the new appearance, the
/// paths of blobs left with no reference, and the blob the cover now names; `None`, with
/// nothing changed, when the organization has no blob of the content and no
/// `new_blob_id` is given.
async fn swap_in_cover_in_tx(
    scope: &mut Scope<'_>,
    cover: CommitCover<'_>,
    new_blob_id: Option<&str>,
) -> Result<Option<(AppearanceMutation, String)>, StoreError> {
    let CommitCover {
        workspace_id,
        target_kind,
        target_id,
        ..
    } = cover;
    lock_target_in_tx(scope, workspace_id, target_kind, target_id).await?;
    let current = read_stored_in_tx(scope, workspace_id, target_kind, target_id).await?;
    let (icon, cover_position, old) = match current {
        Some(row) => (
            row.appearance.icon,
            row.appearance.cover_position,
            row.blob_id.map(|id| (id, row.blob_size)),
        ),
        None => (None, DEFAULT_COVER_POSITION, None),
    };
    let peeked = blobs::peek_blob_id_by_sha256(scope, cover.sha256).await?;
    let ids: Vec<&str> = peeked
        .as_deref()
        .into_iter()
        .chain(old.as_ref().map(|(id, _)| id.as_str()))
        .collect();
    let locked = blobs::lock_blobs_in_tx(scope, &ids).await?;
    let hit = peeked.filter(|id| locked.iter().any(|(held, ..)| held == id));
    let blob_id = match (&hit, new_blob_id) {
        (Some(id), _) => id.clone(),
        (None, Some(new)) => blobs::insert_blob_in_tx(scope, new, cover.sha256, cover.size).await?,
        (None, None) => return Ok(None),
    };
    let resolved = ResolvedAppearancePut {
        icon,
        cover_kind: CoverKind::Blob,
        cover_preset: None,
        cover_position,
    };
    let attached = Some((blob_id.as_str(), cover.size, cover.mime));
    let appearance = upsert_resolved_in_tx(
        scope,
        workspace_id,
        target_kind,
        target_id,
        resolved,
        attached,
    )
    .await?;
    // A blob just recorded has its reference already.
    let mut deltas = Vec::with_capacity(2);
    if hit.is_some() {
        deltas.push((blob_id.clone(), None, 1));
    }
    if let Some((old_id, _)) = &old {
        deltas.push((old_id.clone(), None, -1));
    }
    let doomed_paths = blobs::apply_locked_deltas_in_tx(scope, &locked, &deltas)
        .await?
        .ok_or_else(|| StoreError::not_found("blob"))?;
    if let Some((_, old_size)) = old
        && old_size > 0
    {
        storage_quota::adjust_used_bytes_in_tx(scope, None, -old_size).await?;
    }
    let SettleReservation { id, cap } = cover.reservation;
    storage_quota::settle_in_tx(scope, id, cover.size, cap).await?;
    Ok(Some((
        AppearanceMutation {
            appearance,
            doomed_paths,
        },
        blob_id,
    )))
}
