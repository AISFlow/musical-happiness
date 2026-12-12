//! Ending and inspecting workspace memberships entered via organization-admin joining.

use fvoci_model::{AuditAction, WorkspaceRole};

use super::role;
use crate::audit::{self, AuditActor, AuditEntry};
use crate::db::{Id, Scope};
use crate::error::StoreError;
use crate::joinings;

/// How a user who joined a workspace as the organization's administrator was in it
/// before: as what, if a member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Joined {
    pub(super) prior: Option<WorkspaceRole>,
    /// Their roles on the workspace's boards then (`joinings::held_roles`).
    pub(super) held: Vec<joinings::HeldRole>,
}

/// What the user is in the workspace and, if they joined it as the organization's
/// administrator, how they were in it before.
pub(crate) async fn membership(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<Option<(WorkspaceRole, Option<Joined>)>, StoreError> {
    let mut sql = scope.sql(
        "SELECT role, via_org_admin, prior_role, prior_container_roles FROM workspace_members \
         WHERE org_id = ",
    );
    sql.bind(scope.org()?)
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let joined = if row.bool(1)? {
        let prior = row.text(2)?;
        Some(Joined {
            prior: if prior.is_empty() {
                None
            } else {
                Some(role(&row, 2)?)
            },
            held: row
                .opt_json_as(3, "workspace_members.prior_container_roles")?
                .unwrap_or_default(),
        })
    } else {
        None
    };
    Ok(Some((role(&row, 0)?, joined)))
}

/// Takes back from the user every joining of a workspace of the handle's organization
/// as the organization's administrator, in use or in the trash, on behalf of
/// `actor`, recording each in its workspace. Returns the workspaces of the joinings, by
/// identifier.
pub(crate) async fn revoke_joinings(
    scope: &mut Scope<'_>,
    user_id: &str,
    actor: &AuditActor,
) -> Result<Vec<String>, StoreError> {
    end_joinings(scope, user_id, |workspace_id| {
        AuditEntry::by(
            actor,
            workspace_id,
            AuditAction::OrgAdminRevoked,
            workspace_id,
        )
        .with_subject(user_id)
    })
    .await
}

/// Ends every joining of a workspace of the handle's organization the user made as its
/// administrator, at their own asking, as they leave the organization: each recorded in
/// its workspace as leaving it (`leave_workspace_as_org_admin`) is. Returns the
/// workspaces, by identifier: one they were no member of before is not theirs any more.
pub(crate) async fn leave_joinings(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<Vec<String>, StoreError> {
    end_joinings(scope, user_id, |workspace_id| {
        AuditEntry::new(
            workspace_id,
            user_id,
            AuditAction::OrgAdminLeft,
            workspace_id,
        )
    })
    .await
}

/// Ends every joining of the user's of a workspace of the handle's organization, in
/// use or in the trash, and records each in its workspace as `record` has it. Returns
/// the workspaces of the joinings, by identifier.
async fn end_joinings(
    scope: &mut Scope<'_>,
    user_id: &str,
    record: impl Fn(&str) -> AuditEntry,
) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql(
        "SELECT wm.workspace_id, wm.prior_role, wm.prior_container_roles \
         FROM workspace_members AS wm \
         JOIN workspaces AS w ON w.org_id = wm.org_id AND w.id = wm.workspace_id \
         WHERE wm.org_id = ",
    );
    sql.bind(scope.org()?)
        .push_bind(" AND wm.user_id = ", Id(user_id))
        .push_bind(" AND wm.via_org_admin = ", true)
        .push(" ORDER BY wm.workspace_id");
    let rows = scope.fetch_all(sql).await?;
    let mut ended = Vec::with_capacity(rows.len());
    for row in &rows {
        let workspace_id = row.id(0)?;
        let prior = row.text(1)?;
        let joined = Joined {
            prior: if prior.is_empty() {
                None
            } else {
                Some(role(row, 1)?)
            },
            held: row
                .opt_json_as(2, "workspace_members.prior_container_roles")?
                .unwrap_or_default(),
        };
        end_joining(scope, &workspace_id, user_id, joined).await?;
        audit::record_entry(scope, &record(&workspace_id)).await?;
        ended.push(workspace_id);
    }
    Ok(ended)
}

/// Ends a joining of a workspace as the organization's administrator: the user is
/// what they were in it before, or no member if they were none, and has the roles on
/// its boards they had when they joined, and no other (`joinings::give_back_roles`).
pub(super) async fn end_joining(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    joined: Joined,
) -> Result<(), StoreError> {
    joinings::give_back_roles(scope, workspace_id, user_id, joined.held).await?;
    if joined.prior.is_none() || joined.prior == Some(WorkspaceRole::Guest) {
        crate::container_team_membership::remove_workspace_teams(scope, workspace_id, user_id)
            .await?;
        crate::api_tokens::forget_workspace_of_user(scope, workspace_id, user_id).await?;
    }
    let mut sql = match joined.prior {
        Some(prior) => {
            let mut sql = scope.sql("UPDATE workspace_members SET role = ");
            sql.bind(prior.as_str())
                .push_bind(", via_org_admin = ", false)
                .push(", prior_role = NULL, prior_container_roles = NULL");
            sql
        }
        None => scope.sql("DELETE FROM workspace_members"),
    };
    sql.push_bind(" WHERE workspace_id = ", Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id));
    scope.execute(sql).await?;
    if joined.prior.is_none() {
        crate::favorites::forget_user_in_workspace(scope, workspace_id, user_id).await?;
        crate::unit_progress::forget_user_in_workspace(scope, workspace_id, user_id).await?;
        crate::course_exams::forget_user_in_workspace(scope, workspace_id, user_id).await?;
        crate::unit_reviews::forget_user_in_workspace(scope, workspace_id, user_id).await?;
    } else {
        crate::unit_progress::forget_user_in_workspace_unjoined(scope, workspace_id, user_id)
            .await?;
        crate::course_exams::forget_user_in_workspace_unjoined(scope, workspace_id, user_id)
            .await?;
        crate::unit_reviews::forget_user_in_workspace_unjoined(scope, workspace_id, user_id)
            .await?;
        // A guest again: their stars on the open boards they are not invited to go, as
        // becoming one takes them. One who works there still reads those boards.
        if joined.prior == Some(WorkspaceRole::Guest) {
            crate::favorites::forget_user_in_workspace_unjoined(scope, workspace_id, user_id)
                .await?;
        }
    }
    Ok(())
}
