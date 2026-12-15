//! Row-locking, administrator-existence, and sole-admin board handover helpers for
//! [`super`] workspace membership transactions.

use std::collections::BTreeSet;

use fvoci_model::{ContainerMember, ContainerRole, WorkspaceRole};

use super::role_from;
use crate::audit::{self, AuditEntry};
use crate::containers::{find_member, lock_container, save_member};
use crate::db::{Id, LockRank, RowLock, Scope};
use crate::error::StoreError;
use crate::members;

/// Whether a workspace in use of the scope's organization has the identifier: read and
/// not held, for a write that refuses one of another organization, or gone, as not
/// there before it writes anything.
pub(crate) async fn is_workspace_here(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT id FROM workspaces WHERE id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push(" AND deleted_at IS NULL");
    scope.exists(sql).await
}

/// Holds a workspace in use of the scope's organization against other changes of who
/// is in it; says whether there is such a workspace. The lock leaves alone whoever
/// stores a row that refers to the workspace (a board, a membership, a record of the
/// audit log), as the lock of a board does for the board.
pub(crate) async fn hold_workspace(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT id FROM workspaces WHERE id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push(" AND deleted_at IS NULL");
    sql.push_lock(scope.row_lock(LockRank::Workspace, workspace_id, RowLock::NoKeyUpdate));
    scope.exists(sql).await
}

/// Holds every board of the workspace the user has a role on, in the order of their
/// identifiers, and returns those that are there: one that went to the trash while
/// this waited is none of them.
pub(crate) async fn hold_containers_of(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql(
        "SELECT bm.container_id FROM container_members AS bm JOIN containers AS b ON b.id = bm.container_id \
         WHERE b.workspace_id = ",
    );
    sql.bind(Id(workspace_id))
        .push_bind(" AND bm.user_id = ", Id(user_id));
    let mut found = BTreeSet::new();
    for row in scope.fetch_all(sql).await? {
        found.insert(row.id(0)?);
    }
    let mut held = Vec::with_capacity(found.len());
    for container_id in found {
        if lock_container(scope, &container_id).await? {
            held.push(container_id);
        }
    }
    Ok(held)
}

/// Whether every board of the workspace the user has a role on is among `held`: read
/// once their membership is held too, it tells of a board they made, or were put on,
/// while the locks were waited for.
pub(super) async fn holds_every_container_of(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    held: &[String],
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "SELECT bm.container_id FROM container_members AS bm JOIN containers AS b ON b.id = bm.container_id \
         WHERE b.workspace_id = ",
    );
    sql.bind(Id(workspace_id))
        .push_bind(" AND bm.user_id = ", Id(user_id));
    for row in scope.fetch_all(sql).await? {
        if !held.contains(&row.id(0)?) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What the user is in the workspace, held against whoever counts them among the
/// admins of a board until this transaction ends; `None` for who is no member.
pub(crate) async fn held_role(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<Option<WorkspaceRole>, StoreError> {
    let mut sql = scope.sql("SELECT role FROM workspace_members WHERE workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id));
    sql.push_lock(scope.row_lock(
        LockRank::WorkspaceMembers,
        &format!("{workspace_id}:{user_id}"),
        RowLock::Update,
    ));
    match scope.fetch_optional(sql).await? {
        Some(row) => role_from(&row.text(0)?).map(Some),
        None => Ok(None),
    }
}

/// Whether no other active, unsuspended member of the workspace than the user administers it.
pub(crate) async fn is_only_administrator(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "SELECT 1 FROM workspace_members AS wm \
         JOIN users AS u ON u.id = wm.user_id \
         WHERE wm.workspace_id = ",
    );
    sql.bind(Id(workspace_id))
        .push_bind(" AND wm.user_id <> ", Id(user_id))
        .push_bind(" AND wm.role = ", WorkspaceRole::Admin.as_str())
        .push(" AND u.deleted_at IS NULL AND u.processing_suspended_at IS NULL LIMIT 1");
    Ok(!scope.exists(sql).await?)
}

/// Makes `by` the admin of each of `containers`, which are held, that `user_id` is the only
/// admin of, before `user_id` stops being one, and returns those boards. A board `by`
/// had no role on is recorded as taken.
pub(super) async fn hand_over(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    containers: &[String],
    user_id: &str,
    by: &str,
) -> Result<Vec<String>, StoreError> {
    let mut taken_over = Vec::new();
    for container_id in containers {
        let administers = find_member(scope, container_id, user_id)
            .await?
            .is_some_and(|member| member.role == ContainerRole::Admin);
        if !administers || !members::is_only_admin(scope, container_id, user_id).await? {
            continue;
        }
        let had_a_role = find_member(scope, container_id, by).await?.is_some();
        let admin = ContainerMember::new(container_id, by, ContainerRole::Admin);
        save_member(scope, &admin).await?;
        if !had_a_role {
            let entry = AuditEntry::new(
                workspace_id,
                by,
                fvoci_model::AuditAction::SelfAddedToContainer,
                container_id,
            );
            audit::record_entry(scope, &entry).await?;
        }
        taken_over.push(container_id.clone());
    }
    Ok(taken_over)
}
