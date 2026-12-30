//! The target of a time entry, found behind the wall of its organization: a workspace, a
//! container or a block that the caller may read, or the caller's own space.

use fvoci_model::{
    BlockType, ContainerKind, Session, TimeEntryKind, TimeTargetKind, WorkspaceRole,
};
use fvoci_store::NewStoredTimeEntry;

use super::super::App;
use crate::error::{AppError, OrMissing};

/// Verified target resolved behind its organization's wall.
pub(super) struct ResolvedTarget {
    pub(super) org_id: String,
    pub(super) workspace_id: Option<String>,
    pub(super) container_id: Option<String>,
    pub(super) block_id: Option<String>,
    pub(super) target_kind: Option<TimeTargetKind>,
    pub(super) target_title: Option<String>,
    /// Organization-scoped handle used by [`App::create_time_entry`] so manual inserts run
    /// directly under the target organization's RLS tenant (`start_time_entry` uses `org_id`
    /// with the cross-organization atomic switch helper instead).
    pub(super) org_app: App,
}

impl ResolvedTarget {
    /// An entry of `kind` on the target, with `note`, as the store takes it.
    pub(super) fn entry<'a>(
        &'a self,
        kind: TimeEntryKind,
        note: &'a str,
    ) -> NewStoredTimeEntry<'a> {
        NewStoredTimeEntry {
            workspace_id: self.workspace_id.as_deref(),
            container_id: self.container_id.as_deref(),
            block_id: self.block_id.as_deref(),
            target_kind: self.target_kind,
            target_title: self.target_title.as_deref(),
            kind,
            note,
        }
    }
}

impl App {
    /// Resolves and authorizes an optional `(workspace_id, container_id, block_id)` target.
    pub(super) async fn resolve_time_target(
        &self,
        session: &Session,
        workspace_id: Option<&str>,
        container_id: Option<&str>,
        block_id: Option<&str>,
    ) -> Result<ResolvedTarget, AppError> {
        if workspace_id.is_none() && container_id.is_none() && block_id.is_none() {
            return self.resolve_own_space_target(session).await;
        }
        let ws_id = match workspace_id {
            Some(ws) => ws.to_owned(),
            None => self
                .store()
                .workspace_of_time_target(&session.user_id, container_id, block_id)
                .await?
                .ok_or_else(|| AppError::not_found("target"))?,
        };
        let entered = self
            .enter_workspace(session, &ws_id)
            .await?
            .ok_or_else(|| AppError::not_found("target"))?;
        let org_id = entered
            .app
            .store()
            .tenant()
            .org_id()
            .ok_or_else(|| AppError::internal("workspace handle stands in no organization"))?;
        let ws_app = entered.app.in_workspace(&ws_id);
        if let Some(bid) = block_id {
            return resolve_block_target(
                ws_app,
                entered.app,
                org_id,
                ws_id,
                &session.user_id,
                container_id,
                bid,
            )
            .await;
        }
        if let Some(cid) = container_id {
            return resolve_container_target(
                ws_app,
                entered.app,
                org_id,
                ws_id,
                &session.user_id,
                cid,
            )
            .await;
        }
        if entered.role == WorkspaceRole::Guest {
            return Err(AppError::not_found("target"));
        }
        Ok(ResolvedTarget {
            org_id,
            workspace_id: Some(ws_id),
            container_id: None,
            block_id: None,
            target_kind: None,
            target_title: None,
            org_app: entered.app,
        })
    }

    async fn resolve_own_space_target(
        &self,
        session: &Session,
    ) -> Result<ResolvedTarget, AppError> {
        let own_ws = self
            .store()
            .own_space_workspace_of(&session.user_id)
            .await?
            .ok_or_else(|| AppError::not_found("target"))?;
        let entered = self
            .enter_workspace(session, &own_ws)
            .await?
            .ok_or_else(|| AppError::not_found("target"))?;
        let org_id = entered
            .app
            .store()
            .tenant()
            .org_id()
            .ok_or_else(|| AppError::internal("own space handle stands in no organization"))?;
        Ok(ResolvedTarget {
            org_id,
            workspace_id: None,
            container_id: None,
            block_id: None,
            target_kind: None,
            target_title: None,
            org_app: entered.app,
        })
    }
}

pub(super) async fn resolve_block_target(
    ws_app: App,
    org_app: App,
    org_id: String,
    workspace_id: String,
    user_id: &str,
    container_id: Option<&str>,
    block_id: &str,
) -> Result<ResolvedTarget, AppError> {
    let block = ws_app.block(block_id).await.or_missing("target")?;
    if container_id.is_some_and(|cid| block.container_id != cid) {
        return Err(AppError::not_found("target"));
    }
    let (target_kind, expected_kind) = match block.block_type {
        BlockType::Card if !block.is_template() => (TimeTargetKind::Card, ContainerKind::Board),
        BlockType::Unit => (TimeTargetKind::Unit, ContainerKind::Course),
        _ => return Err(AppError::not_found("target")),
    };
    let Some(access) = ws_app
        .container_access(user_id, &block.container_id)
        .await?
    else {
        return Err(AppError::not_found("target"));
    };
    if access.container.kind != expected_kind
        || access.container.is_template
        || access.container.is_builtin
        || !access.grant.reads()
    {
        return Err(AppError::not_found("target"));
    }
    Ok(ResolvedTarget {
        org_id,
        workspace_id: Some(workspace_id),
        container_id: Some(block.container_id),
        block_id: Some(block.id),
        target_kind: Some(target_kind),
        target_title: Some(block.title),
        org_app,
    })
}

pub(super) async fn resolve_container_target(
    ws_app: App,
    org_app: App,
    org_id: String,
    workspace_id: String,
    user_id: &str,
    container_id: &str,
) -> Result<ResolvedTarget, AppError> {
    let Some(access) = ws_app.container_access(user_id, container_id).await? else {
        return Err(AppError::not_found("target"));
    };
    let target_kind = match access.container.kind {
        ContainerKind::Board => TimeTargetKind::Board,
        ContainerKind::Course => TimeTargetKind::Course,
        _ => return Err(AppError::not_found("target")),
    };
    if access.container.is_template || access.container.is_builtin || !access.grant.reads() {
        return Err(AppError::not_found("target"));
    }
    Ok(ResolvedTarget {
        org_id,
        workspace_id: Some(workspace_id),
        container_id: Some(access.container.id),
        block_id: None,
        target_kind: Some(target_kind),
        target_title: Some(access.container.title),
        org_app,
    })
}
