//! The workspaces of an organization as its administrator lists, names, trashes, restores,
//! removes, joins and leaves them.

use fvoci_model::{AuditAction, OrgRole, OrgWorkspace, Workspace, WorkspaceRole};

use super::joinings::end_joining;
use super::{held_by_admin, lock_organization, membership, name_taken, org_role_of, role};
use crate::audit::{self, AuditEntry};
use crate::db::{Id, OptId, OrganizationHeld, Scope, Time};
use crate::error::StoreError;
use crate::trash::{self, Purged, Trashed};
use crate::{Store, joinings as role_joinings, workspaces};

/// What became of putting a workspace in the trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTrashing {
    /// It is in the trash.
    Done,
    /// The organization has no such workspace in use.
    NotFound,
    /// It is the organization's default workspace, which stays.
    Default,
}

/// What became of an administrator of the organization joining a workspace as its
/// administrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joining {
    /// They are its administrator now, as the organization's.
    Joined,
    /// They were its administrator already; nothing changed.
    Already,
    /// The organization has no such workspace in use.
    NotFound,
    /// The user administers the organization no longer.
    NoOrgAdmin,
}

impl Store {
    /// Every workspace of the handle's organization, in use or in the trash, the oldest
    /// first, with what `viewer_id` is in each.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn org_workspaces(&self, viewer_id: &str) -> Result<Vec<OrgWorkspace>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT w.id, w.name, w.deleted_at, \
                 CAST(CASE WHEN o.default_workspace_id = w.id THEN 1 ELSE 0 END AS BIGINT), \
                 (SELECT CAST(COUNT(*) AS BIGINT) FROM workspace_members AS m \
                 WHERE m.workspace_id = w.id), me.role, me.via_org_admin \
                 FROM workspaces AS w JOIN organizations AS o ON o.id = w.org_id \
                 LEFT JOIN workspace_members AS me ON me.workspace_id = w.id AND me.user_id = ",
            );
            sql.bind(Id(viewer_id))
                .push_bind(" WHERE w.org_id = ", scope.org()?)
                .push(" ORDER BY w.created_at, w.id");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| {
                    let my_role = row.text(5)?;
                    Ok(OrgWorkspace {
                        id: row.id(0)?,
                        name: row.text(1)?,
                        deleted_at: row.opt_time(2)?,
                        is_default: row.int(3)? == 1,
                        member_count: row.int(4)?,
                        role: if my_role.is_empty() {
                            None
                        } else {
                            Some(role(row, 5)?)
                        },
                        joined_as_org_admin: row.bool(6)?,
                    })
                })
                .collect()
        })
        .await
    }

    /// Stores a new workspace of the handle's organization, made by `actor_id`, and
    /// records it. Nobody is a member of it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] with [`Taken::WorkspaceName`](super::Taken::WorkspaceName)
    /// if a workspace in use of the organization has its name.
    pub async fn create_named_workspace(
        &self,
        workspace: &Workspace,
        actor_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            held_by_admin(scope, actor_id).await?;
            let org = scope.org()?;
            workspaces::insert_workspace(scope, workspace, org)
                .await
                .map_err(name_taken)?;
            let entry = AuditEntry::new("", actor_id, AuditAction::WorkspaceCreated, &workspace.id);
            audit::record_entry(scope, &entry).await
        })
        .await
    }

    /// Renames a workspace of the handle's organization that is in use, on behalf of
    /// `actor_id`, and records it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the organization has no such workspace in use, and
    /// [`StoreError::Conflict`] with [`Taken::WorkspaceName`](super::Taken::WorkspaceName) if
    /// another workspace in use has the name.
    pub async fn rename_workspace(
        &self,
        workspace_id: &str,
        name: &str,
        actor_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            held_by_admin(scope, actor_id).await?;
            let mut sql = scope.sql("UPDATE workspaces SET name = ");
            sql.changing_no_access()
                .bind(name)
                .push_bind(", modified_by = ", OptId(actor_id))
                .push_bind(", updated_at = ", Time(scope.now_millis()))
                .push_bind(" WHERE id = ", Id(workspace_id))
                .push_bind(" AND org_id = ", scope.org()?)
                .push(" AND deleted_at IS NULL");
            if scope.execute(sql).await.map_err(name_taken)? == 0 {
                return Err(StoreError::not_found("workspace"));
            }
            let entry = AuditEntry::new("", actor_id, AuditAction::WorkspaceRenamed, workspace_id);
            audit::record_entry(scope, &entry).await
        })
        .await
    }

    /// Puts a workspace of the handle's organization in the trash, on behalf of
    /// `actor_id`, and records it. Nothing in it changes: it is not there for anybody
    /// until it is brought back, and goes for good when it has been in the trash as
    /// long as a board is kept there ([`Store::purge_workspace`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn trash_workspace(
        &self,
        workspace_id: &str,
        actor_id: &str,
    ) -> Result<WorkspaceTrashing, StoreError> {
        self.transaction(async |scope| {
            let (org, _) = held_by_admin(scope, actor_id).await?;
            if org.default_workspace_id == workspace_id {
                return Ok(WorkspaceTrashing::Default);
            }
            let mut sql = scope.sql("UPDATE workspaces SET deleted_at = ");
            sql.bind(Time(scope.now_millis()))
                .push_bind(", modified_by = ", OptId(actor_id))
                .push_bind(" WHERE id = ", Id(workspace_id))
                .push_bind(" AND org_id = ", scope.org()?)
                .push(" AND deleted_at IS NULL")
                .push_bind(" AND is_system = ", false);
            if scope.execute(sql).await? == 0 {
                return Ok(WorkspaceTrashing::NotFound);
            }
            crate::api_tokens::forget_workspace(scope, workspace_id).await?;
            let entry = AuditEntry::new("", actor_id, AuditAction::WorkspaceDeleted, workspace_id);
            audit::record_entry(scope, &entry).await?;
            Ok(WorkspaceTrashing::Done)
        })
        .await
    }

    /// Brings a workspace of the handle's organization back from the trash, as it was,
    /// on behalf of `actor_id`, and records it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if no workspace of the organization by the identifier is in
    /// the trash, and [`StoreError::Conflict`] with
    /// [`Taken::WorkspaceName`](super::Taken::WorkspaceName) if a workspace in use has taken its
    /// name meanwhile.
    pub async fn restore_workspace(
        &self,
        workspace_id: &str,
        actor_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            held_by_admin(scope, actor_id).await?;
            // Restoration and purge serialize on the org row.
            let mut sql = scope.sql("UPDATE workspaces SET deleted_at = NULL");
            sql.push_bind(", modified_by = ", OptId(actor_id))
                .push_bind(", updated_at = ", Time(scope.now_millis()))
                .push_bind(" WHERE id = ", Id(workspace_id))
                .push_bind(" AND org_id = ", scope.org()?)
                .push(" AND deleted_at IS NOT NULL");
            if scope.execute(sql).await.map_err(name_taken)? == 0 {
                return Err(StoreError::not_found("workspace in the trash"));
            }
            crate::embeddings::upkeep::requeue_workspace_sources(scope, workspace_id).await?;
            let entry = AuditEntry::new("", actor_id, AuditAction::WorkspaceRestored, workspace_id);
            audit::record_entry(scope, &entry).await
        })
        .await
    }

    /// Removes for good a workspace of the handle's organization that was put in the
    /// trash before `deleted_before`, and everything in it: each of its boards goes into
    /// the trash as a board that is deleted does, and from there for good with every
    /// other board of it in the trash, as the boards of the trash go
    /// ([`Store::purge_trash`]): their files are doomed. Then its categories, its
    /// members and its audit log go with it. Nothing happens to a workspace that is not
    /// there, in use, or in the trash since `deleted_before` or later.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is removed then.
    pub async fn purge_workspace(
        &self,
        workspace_id: &str,
        deleted_before: i64,
    ) -> Result<Purged, StoreError> {
        self.purge_workspace_with(
            workspace_id,
            crate::entitlements::TrashCutoff::Before(deleted_before),
        )
        .await
    }

    /// Makes an administrator of the handle's organization an administrator of a
    /// workspace of it in use, as the organization's: one who was a member of it before
    /// keeps what they were, to be it again when they leave (`end_joining`). Records it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn join_workspace_as_org_admin(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<Joining, StoreError> {
        self.transaction(async |scope| {
            // One at a time with the changes of roles: who is made a member meanwhile
            // does not join after their joinings were taken back.
            lock_organization(scope).await?;
            if org_role_of(scope, user_id).await? != Some(OrgRole::Admin) {
                return Ok(Joining::NoOrgAdmin);
            }
            let mut sql = scope.sql("SELECT id FROM workspaces WHERE id = ");
            sql.bind(Id(workspace_id))
                .push_bind(" AND org_id = ", scope.org()?)
                .push(" AND deleted_at IS NULL")
                .push_bind(" AND is_system = ", false);
            if !scope.exists(sql).await? {
                return Ok(Joining::NotFound);
            }
            let membership = membership(scope, workspace_id, user_id).await?;
            if matches!(membership, Some((WorkspaceRole::Admin, _))) {
                return Ok(Joining::Already);
            }
            let held = role_joinings::held_roles(scope, workspace_id, user_id).await?;
            if let Some((prior, _)) = membership {
                let mut sql = scope.sql("UPDATE workspace_members SET role = ");
                sql.bind(WorkspaceRole::Admin.as_str())
                    .push_bind(", via_org_admin = ", true)
                    .push_bind(", prior_role = ", prior.as_str())
                    .push_bind(", prior_container_roles = ", held)
                    .push_bind(" WHERE workspace_id = ", Id(workspace_id))
                    .push_bind(" AND user_id = ", Id(user_id));
                scope.execute(sql).await?;
            } else {
                let mut sql = scope.sql(
                    "INSERT INTO workspace_members (workspace_id, user_id, role, \
                     via_org_admin, prior_container_roles, created_at) VALUES (",
                );
                sql.bind(Id(workspace_id))
                    .push_bind(", ", Id(user_id))
                    .push_bind(", ", WorkspaceRole::Admin.as_str())
                    .push_bind(", ", true)
                    .push_bind(", ", held)
                    .push_bind(", ", Time(scope.now_millis()))
                    .push(")");
                scope.execute(sql).await?;
            }
            let entry = AuditEntry::new(
                workspace_id,
                user_id,
                AuditAction::OrgAdminJoined,
                workspace_id,
            );
            audit::record_entry(scope, &entry).await?;
            Ok(Joining::Joined)
        })
        .await
    }

    /// Takes a user who joined a workspace of the handle's organization as the
    /// organization's administrator out of it, at their own asking (`end_joining`),
    /// and records it. Says whether they had joined it so.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn leave_workspace_as_org_admin(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            lock_organization(scope).await?;
            let Some((_, Some(joined))) = membership(scope, workspace_id, user_id).await? else {
                return Ok(false);
            };
            end_joining(scope, workspace_id, user_id, joined).await?;
            let entry = AuditEntry::new(
                workspace_id,
                user_id,
                AuditAction::OrgAdminLeft,
                workspace_id,
            );
            audit::record_entry(scope, &entry).await?;
            Ok(true)
        })
        .await
    }
}

/// Removes a workspace of the scope's organization for good, and everything in it, as
/// [`Store::purge_workspace`] says: each of its boards goes into the trash and from
/// there for good with those that were in it, their files doomed, and its categories,
/// its members and its audit log go with it.
pub(crate) async fn remove_workspace<'c>(
    scope: &mut Scope<'c>,
    _held: OrganizationHeld<'c>,
    workspace_id: &str,
) -> Result<Purged, StoreError> {
    let mut sql = scope.sql("SELECT id FROM containers WHERE workspace_id = ");
    sql.bind(Id(workspace_id)).push(" ORDER BY id");
    let containers: Vec<String> = scope.all(sql).await?;
    // Every board, then every block of them, before the first goes: each then holds
    // what it holds.
    for container_id in &containers {
        crate::containers::lock_container_for_deletion(scope, container_id).await?;
    }
    let ids: Vec<&str> = containers.iter().map(String::as_str).collect();
    trash::hold_blocks_of_containers(scope, &ids).await?;
    for container_id in &containers {
        trash::delete_container(scope, container_id, "").await?;
    }
    let purged = trash::remove_containers(scope, Trashed::OfWorkspace(workspace_id)).await?;
    for table in ["categories", "workspace_members"] {
        let mut sql = scope.sql(["DELETE FROM ", table, " WHERE workspace_id = "]);
        sql.bind(Id(workspace_id));
        scope.execute(sql).await?;
    }
    // Its audit log goes with it: the schema lets a record go once its workspace
    // is not there.
    let mut sql = scope.sql("DELETE FROM workspaces WHERE id = ");
    sql.bind(Id(workspace_id));
    scope.execute(sql).await?;
    Ok(purged)
}
