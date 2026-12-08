//! Application methods for page & container appearances (`icon`, gradient presets, and
//! refcounted cover image blobs).

use fvoci_model::appearance::{
    AppearanceTargetKind, CoverMime, PageAppearance, PutAppearanceRequest,
};
use fvoci_store::StoredCoverBlob;

use super::App;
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

    /// Attaches a committed cover blob to `(workspace_id, target_kind, target_id)`. If the
    /// target was concurrently removed during upload streaming, releases the committed blob
    /// reference and quota immediately so zero leaked objects remain.
    pub(crate) async fn attach_appearance_cover(
        &self,
        workspace_id: &str,
        target_kind: AppearanceTargetKind,
        target_id: &str,
        blob_id: &str,
        size: i64,
        mime: CoverMime,
    ) -> Result<PageAppearance, AppError> {
        match self
            .store()
            .attach_appearance_cover(workspace_id, target_kind, target_id, blob_id, size, mime)
            .await
        {
            Ok(outcome) => {
                self.sweep_doomed_now(&outcome.doomed_paths).await;
                Ok(outcome.appearance)
            }
            Err(error) => {
                if let Ok(zeroed) = self
                    .store()
                    .release_staged_blobs(&[(blob_id.to_owned(), size)])
                    .await
                {
                    self.sweep_doomed_now(&zeroed).await;
                }
                Err(error.into())
            }
        }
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
            let _ = self.remove_doomed_now(path).await;
        }
    }
}
