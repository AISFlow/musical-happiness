//! Final atomic TUS v1.0.0 completion path for WebDAV (`UploadPurpose::Dav`): attaches
//! deduplicated or freshly uploaded blobs directly to `dav_nodes` inside the same
//! transaction that settles the storage reservation and closes the upload session.

use fvoci_model::dav::{DavGuardReach, DavGuardTarget, DavWriteGuard};
use fvoci_store::dav::CommitDavShortHit;
use fvoci_store::{CompleteTusUpload, StoreError};

use super::PatchLeaseGuard;
use super::patch::{TusPatchOutcome, TusStreamState};
use crate::app::blob_sink::{Held, cleanup_dav_outcome, dav_uploaded, recorded_or_given_up};
use crate::app::dav::DavWriteError;
use crate::error::AppError;

/// A store failure of a TUS commit, a refusal of its guard as TUS answers it.
fn commit_failed(error: StoreError) -> AppError {
    DavWriteError::from(error).into_app_error()
}

impl TusStreamState<'_> {
    pub(super) async fn commit_final_dav(
        mut self,
        lease: &mut PatchLeaseGuard,
    ) -> Result<TusPatchOutcome, AppError> {
        let at = self.completion().await?;
        let (app, upload) = (self.app, self.upload);
        // The tree the request was let write, the only one the upload goes into.
        let root_id = lease
            .dav_root
            .clone()
            .ok_or_else(|| AppError::internal("dav upload patched with no root"))?;
        // The request checked the locks of the target before it sent the last bytes: a
        // lock another account took since stops the commit, the uploader's own do not.
        let tokens: Vec<String> = app
            .list_locks_blocking_dav_target(&upload.container_id, &upload.name, at.now)
            .await?
            .into_iter()
            .filter(|lock| lock.owner_user_id == upload.user_id)
            .map(|lock| lock.token)
            .collect();
        let targets = [DavGuardTarget {
            root_id: &root_id,
            node_id: None,
            parent_id: Some(&upload.container_id),
            name: &upload.name,
            membership: false,
            reach: DavGuardReach::Place,
            seen_etag: None,
        }];
        let patch_lease = self.lease.clone();
        let hit = CommitDavShortHit {
            parent_id: &upload.container_id,
            name: &upload.name,
            content_type: &upload.content_type,
            actor_id: &upload.user_id,
            mtime: upload.client_mtime,
            sha256: at.digest,
            size: upload.size,
            reservation_id: at.reservation.id,
            cap: at.reservation.cap,
            complete_upload: Some(CompleteTusUpload {
                upload_id: &upload.id,
                patch_lease: &patch_lease,
                expected_offset: upload.offset,
                completed_at: at.now,
            }),
            guard: DavWriteGuard {
                user_id: &upload.user_id,
                tokens: &tokens,
                targets: &targets,
                now: at.now,
            },
        };
        let held = self.hold_all().await?;
        let found = match held {
            Held::Buffered | Held::Spooled => (app.store())
                .commit_dav_short_blob_hit(hit)
                .await
                .map_err(commit_failed)?,
            Held::Parts => None,
        };
        let outcome = if let Some(outcome) = found {
            self.buffer.clear();
            outcome
        } else {
            self.write_held(held).await?;
            let recorded = (app.store())
                .commit_dav_uploaded_blob(dav_uploaded(hit, at.blob_id))
                .await;
            (recorded_or_given_up(app, &upload.path, recorded).await).map_err(commit_failed)?
        };
        cleanup_dav_outcome(app, &outcome).await;
        self.completed(lease).await;
        Ok(TusPatchOutcome {
            completed_dav_etag: Some(outcome.node.etag),
            ..self.patched()
        })
    }
}
