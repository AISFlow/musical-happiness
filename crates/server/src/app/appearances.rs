//! Application methods for page & container appearances (`icon`, gradient presets, and
//! refcounted cover image blobs).

use fvoci_model::appearance::{AppearanceTargetKind, PageAppearance, PutAppearanceRequest};
use fvoci_store::StoredCoverBlob;

use super::App;
use super::{CoverPlace, StreamingBlobSink};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

impl App {
    /// Verifies that `(workspace_id, target_kind, target_id)` exists and `user_id` holds
    /// `permission` on its owning container, returning uniform `404` when absent or unread.
    pub(crate) async fn require_appearance_permission(
        &self,
        workspace_id: &str,
        user_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
        permission: ContainerPermission,
        denial: &str,
    ) -> Result<(), AppError> {
        let what = target_kind.as_str();
        let Some(resolved) = self
            .store()
            .resolve_appearance_target(workspace_id, target_kind, target_id)
            .await?
        else {
            return Err(AppError::not_found(what));
        };
        self.reach(user_id, &resolved.container_id)
            .await?
            .require_through(permission, denial, what)?;
        Ok(())
    }

    /// Reads the [`PageAppearance`] of an authorized target (`PageAppearance::empty` when unset).
    pub(crate) async fn get_appearance(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
    ) -> Result<PageAppearance, AppError> {
        Ok(self
            .store()
            .get_appearance(workspace_id, target_kind, target_id)
            .await?)
    }

    /// Reads the [`StoredCoverBlob`] of an authorized target, or `404` when no blob cover exists.
    pub(crate) async fn get_appearance_cover_blob(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
    ) -> Result<StoredCoverBlob, AppError> {
        self.store()
            .get_appearance_cover_blob(workspace_id, target_kind, target_id)
            .await?
            .ok_or_else(|| AppError::not_found("cover"))
    }

    /// Updates the [`PageAppearance`] of an authorized target and deletes any zeroed cover
    /// blob objects from storage post-commit.
    pub(crate) async fn put_appearance(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
        req: &PutAppearanceRequest,
    ) -> Result<PageAppearance, AppError> {
        let outcome = self
            .store()
            .put_appearance(workspace_id, target_kind, target_id, req)
            .await??;
        self.sweep_doomed_now(&outcome.doomed_paths).await;
        Ok(outcome.appearance)
    }

    /// Commits a streamed cover image with the cover of `place` that names it, in one
    /// transaction with its blob and the release of the cover it replaces
    /// ([`StreamingBlobSink::finish_cover`]), and deletes the objects left with no
    /// reference.
    ///
    /// # Errors
    ///
    /// Returns `404` if the target was removed while the image streamed in, `507`, or
    /// storage/database errors; nothing is counted then.
    pub(crate) async fn finish_appearance_cover(
        &self,
        sink: StreamingBlobSink,
        place: CoverPlace<'_>,
    ) -> Result<PageAppearance, AppError> {
        let outcome = sink.finish_cover(place).await?;
        self.sweep_doomed_now(&outcome.doomed_paths).await;
        Ok(outcome.appearance)
    }

    /// Clears any custom appearance on an authorized target and deletes any zeroed cover
    /// blob objects from storage post-commit.
    pub(crate) async fn delete_appearance(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
    ) -> Result<(), AppError> {
        let doomed = self
            .store()
            .delete_appearance(workspace_id, target_kind, target_id)
            .await?;
        self.sweep_doomed_now(&doomed).await;
        Ok(())
    }

    async fn sweep_doomed_now(&self, paths: &[String]) {
        for path in paths {
            if !self.remove_doomed_now(path).await {
                tracing::warn!(path, "post-commit delete of a cover blob deferred to sweep");
            }
        }
    }
}
