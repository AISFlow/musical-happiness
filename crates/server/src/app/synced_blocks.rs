//! Application operations for workspace-scoped bi-directional synced blocks:
//! permission checks on `source_container_id`, caller-scoped usage visibility filtering,
//! diary exclusion, optimistic concurrency, and live WebSocket broadcast.

use std::collections::HashMap;

use fvoci_model::synced_block::{
    AttachSyncedBlockUsageRequest, CreateSyncedBlockRequest, SYNCED_BLOCK_BODY_MAX_BYTES,
    SYNCED_BLOCK_USAGES_MAX, SYNCED_BLOCKS_PER_WORKSPACE, SyncedBlockError, SyncedBlockUsage,
    SyncedBlockView, UpdateSyncedBlockRequest, validate_synced_block_content,
};
use fvoci_model::{ContainerKind, new_id};
use fvoci_store::synced_blocks::{
    AttachUsageOutcome, CreateSyncedBlockOutcome, NewSyncedBlock, StoredSyncedBlock,
    UpdateSyncedBlockOutcome,
};

use super::App;
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;
use crate::realtime::SyncedBlockChange;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditAccess {
    ReadOnly,
    ReadWrite,
}

const WHAT: &str = "synced block";
const CREATE_DENIED: &str = "access denied to create a synced block in this container";
const EDIT_DENIED: &str = "access denied to edit this synced block";
const USAGE_DENIED: &str = "access denied to attach or detach a synced block in this container";
const DELETE_DENIED: &str = "access denied to delete this synced block";

impl App {
    /// Creates a new synced block owned by `request.source_container_id` inside `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns 404 if the source container is unreadable, missing, or a diary; 403 if the
    /// caller lacks `Edit` permission on it; 400 on body/title/recursion violations; 409 if
    /// the workspace reached [`SYNCED_BLOCKS_PER_WORKSPACE`].
    pub(crate) async fn create_synced_block(
        &self,
        workspace_id: &str,
        user_id: &str,
        request: CreateSyncedBlockRequest,
    ) -> Result<SyncedBlockView, AppError> {
        validate_synced_block_content(&request.title, &request.body_json, &request.body_markdown)
            .map_err(map_validation_error)?;
        let reached = self.reach(user_id, &request.source_container_id).await?;
        let source = reached.require(ContainerPermission::ManageCards, CREATE_DENIED)?;
        if source.kind == ContainerKind::Diary {
            return Err(AppError::not_found("container"));
        }
        let id = new_id();
        let outcome = self
            .store()
            .create_synced_block(NewSyncedBlock {
                id: &id,
                workspace_id,
                source_container_id: &request.source_container_id,
                title: &request.title,
                body_json: &request.body_json,
                body_markdown: &request.body_markdown,
                initial_block_id: request.block_id.as_deref(),
                created_by: user_id,
            })
            .await?;
        let created = match outcome {
            CreateSyncedBlockOutcome::Created(stored) => *stored,
            CreateSyncedBlockOutcome::LimitReached => {
                return Err(AppError::conflict("workspace synced block limit reached")
                    .with_reason(Reason::SyncedBlockLimit)
                    .with_limit(u64::try_from(SYNCED_BLOCKS_PER_WORKSPACE).unwrap_or(u64::MAX)));
            }
            CreateSyncedBlockOutcome::SourceNotFound => {
                return Err(AppError::not_found("container"));
            }
            CreateSyncedBlockOutcome::BlockNotFound => {
                return Err(AppError::not_found("block"));
            }
        };
        self.to_synced_block_view(user_id, created, EditAccess::ReadWrite)
            .await
    }

    /// Reads one synced block, verifying `View` on `source_container_id` (returning uniform
    /// 404 otherwise) and filtering `usages` to containers readable by `user_id`.
    ///
    /// # Errors
    ///
    /// Returns uniform 404 when the synced block does not exist or its source container is
    /// unreadable to the caller.
    pub(crate) async fn get_synced_block(
        &self,
        workspace_id: &str,
        user_id: &str,
        synced_block_id: &str,
    ) -> Result<SyncedBlockView, AppError> {
        let stored = self
            .store()
            .get_synced_block(workspace_id, synced_block_id)
            .await?
            .ok_or_else(|| AppError::not_found(WHAT))?;
        let reached = self.reach(user_id, &stored.source_container_id).await?;
        if !reached.grant().allows(ContainerPermission::View) {
            return Err(AppError::not_found(WHAT));
        }
        let access = if reached.grant().allows(ContainerPermission::ManageCards) {
            EditAccess::ReadWrite
        } else {
            EditAccess::ReadOnly
        };
        self.to_synced_block_view(user_id, stored, access).await
    }

    /// Updates a synced block's content with optimistic concurrency and broadcasts a live
    /// refresh event to authorized workspace listeners.
    ///
    /// # Errors
    ///
    /// Returns 404 if missing or unreadable, 403 if read-only, 400 on invalid content or
    /// nested synced blocks, and `409 version_conflict` on stale `expectedVersion`.
    pub(crate) async fn update_synced_block(
        &self,
        workspace_id: &str,
        user_id: &str,
        synced_block_id: &str,
        request: UpdateSyncedBlockRequest,
    ) -> Result<SyncedBlockView, AppError> {
        if request.expected_version < 1 {
            return Err(map_validation_error(
                SyncedBlockError::InvalidExpectedVersion,
            ));
        }
        let title_check = request.title.as_deref().unwrap_or("");
        validate_synced_block_content(title_check, &request.body_json, &request.body_markdown)
            .map_err(map_validation_error)?;
        let existing = self
            .store()
            .get_synced_block(workspace_id, synced_block_id)
            .await?
            .ok_or_else(|| AppError::not_found(WHAT))?;
        let reached = self.reach(user_id, &existing.source_container_id).await?;
        reached.require_through(ContainerPermission::ManageCards, EDIT_DENIED, WHAT)?;

        let outcome = self
            .store()
            .update_synced_block(
                workspace_id,
                synced_block_id,
                request.title.as_deref(),
                &request.body_json,
                &request.body_markdown,
                request.expected_version,
            )
            .await?;
        let updated = match outcome {
            UpdateSyncedBlockOutcome::Updated(stored) => *stored,
            UpdateSyncedBlockOutcome::VersionConflict { current_version } => {
                return Err(AppError::conflict(format_args!(
                    "synced block version conflict: expected {}, current {current_version}",
                    request.expected_version
                ))
                .with_reason(Reason::VersionConflict));
            }
            UpdateSyncedBlockOutcome::NotFound => return Err(AppError::not_found(WHAT)),
        };
        self.notify_synced_block_changed(
            workspace_id,
            &updated.source_container_id,
            &updated.id,
            updated.version,
            SyncedBlockChange::Updated,
        );
        self.to_synced_block_view(user_id, updated, EditAccess::ReadWrite)
            .await
    }

    /// Records a host block usage of `synced_block_id` after verifying `View` on the synced
    /// block's source container and `Edit` on the target host container (never a diary).
    ///
    /// # Errors
    ///
    /// Returns 404 if the synced block or host container/block is missing, unreadable, or a
    /// diary; 403 if the caller lacks `Edit` on the host container; 409 on usage limit.
    pub(crate) async fn attach_synced_block_usage(
        &self,
        workspace_id: &str,
        user_id: &str,
        synced_block_id: &str,
        request: AttachSyncedBlockUsageRequest,
    ) -> Result<(), AppError> {
        let existing = self
            .store()
            .get_synced_block(workspace_id, synced_block_id)
            .await?
            .ok_or_else(|| AppError::not_found(WHAT))?;
        let source_reach = self.reach(user_id, &existing.source_container_id).await?;
        if !source_reach.grant().allows(ContainerPermission::View) {
            return Err(AppError::not_found(WHAT));
        }
        let target_reach = self.reach(user_id, &request.container_id).await?;
        let target = target_reach.require(ContainerPermission::ManageCards, USAGE_DENIED)?;
        if target.kind == ContainerKind::Diary {
            return Err(AppError::not_found("container"));
        }
        match self
            .store()
            .attach_synced_block_usage(
                workspace_id,
                synced_block_id,
                &request.container_id,
                &request.block_id,
            )
            .await?
        {
            AttachUsageOutcome::Attached {
                source_container_id,
                version,
            } => {
                self.notify_synced_block_changed(
                    workspace_id,
                    &source_container_id,
                    synced_block_id,
                    version,
                    SyncedBlockChange::Updated,
                );
                Ok(())
            }
            AttachUsageOutcome::SyncedBlockNotFound => Err(AppError::not_found(WHAT)),
            AttachUsageOutcome::TargetNotFound => Err(AppError::not_found("block")),
            AttachUsageOutcome::LimitReached => {
                Err(AppError::conflict("synced block usage limit reached")
                    .with_reason(Reason::SyncedBlockLimit)
                    .with_limit(u64::try_from(SYNCED_BLOCK_USAGES_MAX).unwrap_or(u64::MAX)))
            }
        }
    }

    /// Detaches one host block usage of `synced_block_id`.
    ///
    /// # Errors
    ///
    /// Returns 404 if the synced block is missing or unreadable; 403 if the caller lacks
    /// `Edit` on both the host container and the source container.
    pub(crate) async fn detach_synced_block_usage(
        &self,
        workspace_id: &str,
        user_id: &str,
        synced_block_id: &str,
        block_id: &str,
    ) -> Result<(), AppError> {
        let target = self
            .store()
            .get_synced_block_usage_target(workspace_id, synced_block_id, block_id)
            .await?
            .ok_or_else(|| AppError::not_found(WHAT))?;
        let source_reach = self.reach(user_id, &target.source_container_id).await?;
        if !source_reach.grant().allows(ContainerPermission::View) {
            return Err(AppError::not_found(WHAT));
        }
        let mut allowed = source_reach
            .grant()
            .allows(ContainerPermission::ManageCards);
        if !allowed && let Some(usage_container_id) = target.usage_container_id.as_deref() {
            let usage_reach = self.reach(user_id, usage_container_id).await?;
            allowed = usage_reach.grant().allows(ContainerPermission::ManageCards);
        }
        if !allowed {
            return Err(AppError::forbidden(USAGE_DENIED));
        }
        let removed = self
            .store()
            .detach_synced_block_usage(workspace_id, synced_block_id, block_id)
            .await?;
        if removed {
            self.notify_synced_block_changed(
                workspace_id,
                &target.source_container_id,
                synced_block_id,
                target.version,
                SyncedBlockChange::Updated,
            );
        }
        Ok(())
    }

    /// Deletes a synced block and notifies open tabs viewing it.
    ///
    /// # Errors
    ///
    /// Returns 404 if missing or unreadable; 403 if caller lacks `Edit` on `source_container_id`.
    pub(crate) async fn delete_synced_block(
        &self,
        workspace_id: &str,
        user_id: &str,
        synced_block_id: &str,
    ) -> Result<(), AppError> {
        let existing = self
            .store()
            .get_synced_block(workspace_id, synced_block_id)
            .await?
            .ok_or_else(|| AppError::not_found(WHAT))?;
        let reached = self.reach(user_id, &existing.source_container_id).await?;
        reached.require_through(ContainerPermission::ManageCards, DELETE_DENIED, WHAT)?;
        if let Some(source_container_id) = self
            .store()
            .delete_synced_block(workspace_id, synced_block_id)
            .await?
        {
            self.notify_synced_block_changed(
                workspace_id,
                &source_container_id,
                synced_block_id,
                existing.version,
                SyncedBlockChange::Deleted,
            );
        }
        Ok(())
    }

    async fn to_synced_block_view(
        &self,
        user_id: &str,
        stored: StoredSyncedBlock,
        access: EditAccess,
    ) -> Result<SyncedBlockView, AppError> {
        let usages = self.filter_readable_usages(user_id, stored.usages).await?;
        Ok(SyncedBlockView {
            id: stored.id,
            workspace_id: stored.workspace_id,
            source_container_id: stored.source_container_id,
            title: stored.title,
            can_edit: access == EditAccess::ReadWrite,
            version: stored.version,
            body_json: stored.body_json,
            body_markdown: stored.body_markdown,
            usages,
            created_by: stored.created_by,
            created_at: stored.created_at,
            updated_at: stored.updated_at,
        })
    }

    async fn filter_readable_usages(
        &self,
        user_id: &str,
        usages: Vec<SyncedBlockUsage>,
    ) -> Result<Vec<SyncedBlockUsage>, AppError> {
        let mut visibility: HashMap<String, bool> = HashMap::new();
        let mut visible = Vec::with_capacity(usages.len());
        for usage in usages {
            if usage.container_kind == ContainerKind::Diary {
                continue;
            }
            let readable = if let Some(&cached) = visibility.get(&usage.container_id) {
                cached
            } else {
                let allowed = self
                    .reach(user_id, &usage.container_id)
                    .await?
                    .grant()
                    .allows(ContainerPermission::View);
                visibility.insert(usage.container_id.clone(), allowed);
                allowed
            };
            if readable {
                visible.push(usage);
            }
        }
        Ok(visible)
    }

    fn notify_synced_block_changed(
        &self,
        workspace_id: &str,
        source_container_id: &str,
        synced_block_id: &str,
        version: i64,
        change: SyncedBlockChange,
    ) {
        let app = self.clone();
        let workspace_id = workspace_id.to_owned();
        let source_container_id = source_container_id.to_owned();
        let synced_block_id = synced_block_id.to_owned();
        self.spawn_background(async move {
            app.ws()
                .broadcast_synced_block_change(
                    &workspace_id,
                    &source_container_id,
                    &synced_block_id,
                    version,
                    change,
                )
                .await;
        });
    }
}

fn map_validation_error(error: SyncedBlockError) -> AppError {
    match error {
        SyncedBlockError::TitleTooLong => AppError::bad_request(error).with_field("title"),
        SyncedBlockError::NulInText => AppError::bad_request(error),
        SyncedBlockError::BodyTooLarge => AppError::bad_request(error)
            .with_field("bodyJson")
            .with_limit(u64::try_from(SYNCED_BLOCK_BODY_MAX_BYTES).unwrap_or(u64::MAX)),
        SyncedBlockError::NestedSyncedBlock => AppError::bad_request(error)
            .with_reason(Reason::NestedSyncedBlock)
            .with_field("bodyJson"),
        SyncedBlockError::MarkdownTooLong => {
            AppError::bad_request(error).with_field("bodyMarkdown")
        }
        SyncedBlockError::InvalidExpectedVersion => {
            AppError::bad_request(error).with_field("expectedVersion")
        }
    }
}
