//! Atomic creation of a container (with an optional initial block such as a board's
//! first view) together with its initial direct members and team grants in one transaction.
//!
//! Lock acquisition follows strict global [`LockRank`] order:
//! `Organization (NoKeyUpdate) -> Workspace (NoKeyUpdate) -> Container (Update)
//! -> Block (optional first view) -> WorkspaceMembers (Share, sorted by user_id)`.

use std::collections::BTreeSet;

use fvoci_model::container::{CheckedInitialMembers, CheckedInitialUser};
use fvoci_model::{
    Block, Container, ContainerMember, ContainerRole, RefusalReason, Refusals, WorkspaceRole,
};

use crate::blocks::{self, BlockCreators};
use crate::db::{Id, LockRank, RowLock, Scope};
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::Telling;
use crate::webhook_outbox::Posting;
use crate::{Store, container_teams, containers, org_admin, teams, workspace_membership};

/// Result of atomically creating a container with initial direct users and teams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedWithMembers {
    /// Created direct memberships: the creator (admin) first, then initial direct users.
    pub members: Vec<ContainerMember>,
    /// Current non-guest user IDs belonging to any initially granted team (excluding
    /// users who also received a direct membership).
    pub team_member_ids: Vec<String>,
}

/// Failure when validating initial member grants during container creation.
#[derive(Debug, thiserror::Error)]
pub enum InitialMembersError {
    /// A requested workspace guest was assigned `admin`, which guests cannot hold.
    #[error("a guest of the workspace is given no role above editor")]
    GuestRoleLimit {
        /// Zero-based index in `members.users`.
        index: usize,
    },
    /// Underlying store failure (including `StoreError::Refused` for unknown, deleted,
    /// cross-workspace, or cross-organization user/team IDs).
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl Store {
    /// Creates `container` (and optional `first_view` block), makes `user_id` its admin,
    /// and writes every initial direct user and team grant from `initial` in one single
    /// database transaction.
    ///
    /// Every initial user must be an active member of `container.workspace_id` in this
    /// organization (and workspace guests cannot be given `admin`), and every initial team
    /// must belong to `container.workspace_id` in this organization. Any invalid, cross-org,
    /// or unauthorized entry rolls back the entire transaction so no half-shared container
    /// is ever persisted.
    ///
    /// # Errors
    ///
    /// Returns [`InitialMembersError::GuestRoleLimit`] if a workspace guest is given
    /// `admin`, [`InitialMembersError::Store`] (`StoreError::Refused`) naming the failing
    /// JSON Pointer when a user or team does not belong to the workspace, or any underlying
    /// database/validation error.
    pub async fn create_container_with_initial_members(
        &self,
        container: &mut Container,
        mut first_view: Option<&mut Block>,
        user_id: &str,
        initial: &CheckedInitialMembers,
    ) -> Result<CreatedWithMembers, InitialMembersError> {
        let mut guest_limit: Option<usize> = None;
        let outcome = self
            .transaction(async |scope| {
                create_in_tx(
                    scope,
                    container,
                    first_view.as_deref_mut(),
                    user_id,
                    initial,
                    &mut guest_limit,
                )
                .await
            })
            .await;
        match outcome {
            Ok(created) => Ok(created),
            Err(error) => match guest_limit {
                Some(index) => Err(InitialMembersError::GuestRoleLimit { index }),
                None => Err(InitialMembersError::Store(error)),
            },
        }
    }
}

async fn create_in_tx(
    scope: &mut Scope<'_>,
    container: &mut Container,
    first_view: Option<&mut Block>,
    user_id: &str,
    initial: &CheckedInitialMembers,
    guest_limit: &mut Option<usize>,
) -> Result<CreatedWithMembers, StoreError> {
    // 1. Hold organization then workspace (`Organization -> Workspace`), serializing
    //    against concurrent workspace/team deletion and membership changes.
    org_admin::hold_organization_row(scope).await?;
    if !workspace_membership::hold_workspace(scope, &container.workspace_id).await? {
        return Err(StoreError::not_found("workspace"));
    }

    // 2. Insert and lock the new container (`Container`; `insert_container` takes the lock).
    containers::insert_container(scope, container, user_id).await?;

    // 3. Insert the optional first view block (`Block`) before taking `WorkspaceMembers`.
    if let Some(view) = first_view {
        blocks::store_blocks(
            scope,
            std::slice::from_mut(view),
            user_id,
            (NewBodyFiles::Recorded, Telling::Nobody),
            Posting::WithTheirBoard,
            BlockCreators::Caller,
        )
        .await?;
    }

    // 4. Hold and verify creator + all initial direct users under `WorkspaceMembers`
    //    in ascending `user_id` order to prevent lock-order inversions.
    verify_workspace_users(
        scope,
        &container.workspace_id,
        &container.created_by,
        &initial.users,
        guest_limit,
    )
    .await?;

    // 5. Write creator (admin) and initial direct user grants.
    let mut members = Vec::with_capacity(1 + initial.users.len());
    let creator = ContainerMember::new(&container.id, &container.created_by, ContainerRole::Admin);
    containers::save_member(scope, &creator).await?;
    members.push(creator);
    for entry in &initial.users {
        let member = ContainerMember::new(&container.id, &entry.user_id, entry.role);
        containers::save_member(scope, &member).await?;
        members.push(member);
    }

    // 6. Verify and write initial workspace team grants (`Organization` + `Workspace`
    //    are held, preventing concurrent team deletion in this workspace).
    let team_member_ids = insert_initial_teams(scope, container, initial, &members).await?;

    Ok(CreatedWithMembers {
        members,
        team_member_ids,
    })
}

async fn verify_workspace_users(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    creator_id: &str,
    users: &[CheckedInitialUser],
    guest_limit: &mut Option<usize>,
) -> Result<(), StoreError> {
    // Pair every user ID to hold with `None` for creator or `Some((index, role))` for initial users.
    let mut to_hold: Vec<(&str, Option<(usize, ContainerRole)>)> =
        Vec::with_capacity(1 + users.len());
    to_hold.push((creator_id, None));
    for entry in users {
        to_hold.push((entry.user_id.as_str(), Some((entry.index, entry.role))));
    }
    to_hold.sort_unstable_by(|a, b| a.0.cmp(b.0));

    let org = scope.org()?;
    for (uid, requested) in to_hold {
        let mut sql = scope.sql(
            "SELECT wm.role \
             FROM workspace_members AS wm \
             JOIN workspaces AS w ON w.id = wm.workspace_id \
             JOIN users AS u ON u.id = wm.user_id \
             WHERE wm.workspace_id = ",
        );
        sql.bind(Id(workspace_id))
            .push_bind(" AND wm.user_id = ", Id(uid))
            .push_bind(" AND w.org_id = ", org.clone())
            .push(" AND w.deleted_at IS NULL AND u.deleted_at IS NULL");
        sql.push_lock(scope.row_lock(
            LockRank::WorkspaceMembers,
            &format!("{workspace_id}:{uid}"),
            RowLock::Share.of("wm"),
        ));
        let row = scope.fetch_optional(sql).await?;
        match (requested, row) {
            (None, Some(row)) if row.text(0)? != WorkspaceRole::Guest.as_str() => {}
            (None, _) => return Err(StoreError::not_found("workspace")),
            (Some((index, _)), None) => {
                let mut refused = Refusals::new();
                refused.refuse_at(
                    format!("/members/users/{index}/userId"),
                    RefusalReason::Invalid,
                    "no such user",
                );
                return Err(StoreError::Refused(refused));
            }
            (Some((index, role)), Some(row)) => {
                let ws_role = workspace_membership::role_from(&row.text(0)?)?;
                if ws_role == WorkspaceRole::Guest && role == ContainerRole::Admin {
                    *guest_limit = Some(index);
                    // Trigger transaction rollback; caller reads `guest_limit`.
                    return Err(StoreError::NoRows);
                }
            }
        }
    }
    Ok(())
}

async fn insert_initial_teams(
    scope: &mut Scope<'_>,
    container: &Container,
    initial: &CheckedInitialMembers,
    direct_members: &[ContainerMember],
) -> Result<Vec<String>, StoreError> {
    if initial.teams.is_empty() {
        return Ok(Vec::new());
    }
    let org = scope.org()?;
    let direct_ids: BTreeSet<&str> = direct_members
        .iter()
        .map(|member| member.user_id.as_str())
        .collect();
    let mut team_users = BTreeSet::new();
    for entry in &initial.teams {
        match teams::require_team(scope, &container.workspace_id, &entry.team_id).await {
            Ok(()) => {}
            Err(error) if error.is_not_found() => {
                let mut refused = Refusals::new();
                refused.refuse_at(
                    format!("/members/teams/{}/teamId", entry.index),
                    RefusalReason::Invalid,
                    "no such team",
                );
                return Err(StoreError::Refused(refused));
            }
            Err(error) => return Err(error),
        }
        let mut sql = scope.sql(
            "INSERT INTO container_teams (container_id, team_id, workspace_id, org_id, role) \
             VALUES (",
        );
        sql.bind(Id(&container.id))
            .push_bind(", ", Id(&entry.team_id))
            .push_bind(", ", Id(&container.workspace_id))
            .push_bind(", ", org.clone())
            .push_bind(", ", entry.role.as_str())
            .push(
                ") ON CONFLICT (container_id, team_id, org_id) DO UPDATE SET role = EXCLUDED.role",
            );
        scope.execute(sql).await?;
        for uid in container_teams::people(scope, &entry.team_id).await? {
            if !direct_ids.contains(uid.as_str()) {
                team_users.insert(uid);
            }
        }
    }
    Ok(team_users.into_iter().collect())
}
