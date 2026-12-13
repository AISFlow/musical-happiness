//! Atomic creation of a container (with an optional initial block such as a board's
//! first view) together with its initial direct members and team grants in one transaction.
//!
//! Lock acquisition follows strict global [`LockRank`] order:
//! `Organization (NoKeyUpdate) -> Workspace (NoKeyUpdate) -> Container (NoKeyUpdate)
//! -> Block (optional first view) -> WorkspaceMembers (Share, sorted ascending by user_id)`.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    Block, CheckedInitialMembers, CheckedInitialUser, Container, ContainerMember, ContainerRole,
    RefusalReason, Refusals, WorkspaceRole,
};

use crate::blocks::{self, BlockCreators};
use crate::db::{Id, Ids, LockRank, RowLock, Scope};
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::Telling;
use crate::webhook_outbox::Posting;
use crate::{Store, container_team_access, containers, org_admin, workspace_membership};

/// Result of atomically creating a container with initial direct users and teams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedWithMembers {
    /// Created direct memberships: the creator (admin) first, then initial direct users,
    /// each with any inherited role from initially granted teams populated.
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
    /// `admin`, [`InitialMembersError::Store`] (`StoreError::Refused`) naming every failing
    /// JSON Pointer when a user or team does not belong to the workspace, or any underlying
    /// database/validation error.
    pub async fn create_container_with_initial_members(
        &self,
        container: &mut Container,
        mut first_view: Option<&mut Block>,
        user_id: &str,
        initial: &CheckedInitialMembers,
    ) -> Result<CreatedWithMembers, InitialMembersError> {
        let outcome = self
            .transaction(async |scope| {
                create_in_tx(
                    scope,
                    container,
                    first_view.as_deref_mut(),
                    user_id,
                    initial,
                )
                .await
            })
            .await;
        match outcome {
            Ok(created) => Ok(created),
            Err(StoreError::GuestRoleLimit { index }) => {
                Err(InitialMembersError::GuestRoleLimit { index })
            }
            Err(error) => Err(InitialMembersError::Store(error)),
        }
    }
}

async fn create_in_tx(
    scope: &mut Scope<'_>,
    container: &mut Container,
    first_view: Option<&mut Block>,
    user_id: &str,
    initial: &CheckedInitialMembers,
) -> Result<CreatedWithMembers, StoreError> {
    // 1. Hold organization then workspace (`Organization -> Workspace`), serializing
    //    against concurrent workspace/team deletion and membership changes.
    org_admin::hold_organization_row(scope).await?;
    if !workspace_membership::hold_workspace(scope, &container.workspace_id).await? {
        return Err(StoreError::not_found("workspace"));
    }

    // 2. Insert the new container, then lock its row (`Container`, `NoKeyUpdate`).
    containers::insert_container(scope, container, user_id).await?;
    containers::lock_container(scope, &container.id).await?;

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

    // 4. Batch-hold and verify creator + all initial direct users under `WorkspaceMembers`
    //    in ascending `user_id` order (`ORDER BY wm.user_id FOR SHARE OF wm`).
    verify_workspace_users(
        scope,
        &container.workspace_id,
        &container.created_by,
        &initial.users,
    )
    .await?;

    // 5. Batch-insert creator (admin) and initial direct user grants.
    let mut members = Vec::with_capacity(1 + initial.users.len());
    members.push(ContainerMember::new(
        &container.id,
        &container.created_by,
        ContainerRole::Admin,
    ));
    for entry in &initial.users {
        members.push(ContainerMember::new(
            &container.id,
            &entry.user_id,
            entry.role,
        ));
    }
    insert_direct_members(scope, &members).await?;

    // 6. Batch-verify and write initial workspace team grants (`Organization` + `Workspace`
    //    are held, preventing concurrent team deletion), then populate inherited roles on
    //    `members` and collect team-only member IDs in one query.
    let team_member_ids = insert_initial_teams(scope, container, initial, &mut members).await?;

    Ok(CreatedWithMembers {
        members,
        team_member_ids,
    })
}

/// Returns the deduplicated creator + initial user IDs sorted strictly ascending so row
/// locks under [`LockRank::WorkspaceMembers`] are always taken in deterministic order.
fn sorted_user_ids_to_hold<'a>(
    creator_id: &'a str,
    users: &'a [CheckedInitialUser],
) -> Vec<&'a str> {
    let mut ids: Vec<&'a str> = Vec::with_capacity(1 + users.len());
    ids.push(creator_id);
    ids.extend(users.iter().map(|entry| entry.user_id.as_str()));
    ids.sort_unstable();
    ids.dedup();
    ids
}

async fn verify_workspace_users(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    creator_id: &str,
    users: &[CheckedInitialUser],
) -> Result<(), StoreError> {
    let sorted_ids = sorted_user_ids_to_hold(creator_id, users);
    let lock_keys: Vec<String> = sorted_ids
        .iter()
        .map(|uid| format!("{workspace_id}:{uid}"))
        .collect();
    let org = scope.org()?;
    let mut sql = scope.sql(
        "SELECT wm.user_id, wm.role \
         FROM workspace_members AS wm \
         JOIN workspaces AS w ON w.id = wm.workspace_id \
         JOIN users AS u ON u.id = wm.user_id \
         WHERE wm.workspace_id = ",
    );
    sql.bind(Id(workspace_id))
        .push_bind(" AND wm.user_id = ANY(", Ids(&sorted_ids))
        .push_bind(") AND w.org_id = ", org)
        .push(" AND w.deleted_at IS NULL AND u.deleted_at IS NULL ORDER BY wm.user_id");
    sql.push_lock(scope.rows_lock(
        LockRank::WorkspaceMembers,
        lock_keys.iter().map(String::as_str),
        RowLock::Share.of("wm"),
    ));
    let mut found: HashMap<String, WorkspaceRole> = HashMap::with_capacity(sorted_ids.len());
    for row in scope.fetch_all(sql).await? {
        found.insert(row.id(0)?, workspace_membership::role_from(&row.text(1)?)?);
    }

    match found.get(creator_id) {
        Some(role) if *role != WorkspaceRole::Guest => {}
        _ => return Err(StoreError::not_found("workspace")),
    }

    let mut refused = Refusals::new();
    let mut guest_admin: Option<usize> = None;
    for entry in users {
        match found.get(&entry.user_id) {
            None => refused.refuse_at(
                format!("/members/users/{}/userId", entry.index),
                RefusalReason::Invalid,
                "no such user",
            ),
            Some(&WorkspaceRole::Guest) if entry.role == ContainerRole::Admin => {
                guest_admin.get_or_insert(entry.index);
            }
            Some(_) => {}
        }
    }
    refused.into_result()?;
    if let Some(index) = guest_admin {
        return Err(StoreError::GuestRoleLimit { index });
    }
    Ok(())
}

async fn insert_direct_members(
    scope: &mut Scope<'_>,
    members: &[ContainerMember],
) -> Result<(), StoreError> {
    if members.is_empty() {
        return Ok(());
    }
    let mut sql = scope.sql("INSERT INTO container_members (container_id, user_id, role) VALUES ");
    for (idx, member) in members.iter().enumerate() {
        if idx > 0 {
            sql.push(", ");
        }
        sql.push_bind("(", Id(&member.container_id))
            .push_bind(", ", Id(&member.user_id))
            .push_bind(", ", member.role.as_str())
            .push(")");
    }
    scope.execute(sql).await?;
    Ok(())
}

async fn insert_initial_teams(
    scope: &mut Scope<'_>,
    container: &Container,
    initial: &CheckedInitialMembers,
    members: &mut [ContainerMember],
) -> Result<Vec<String>, StoreError> {
    if initial.teams.is_empty() {
        return Ok(Vec::new());
    }
    let org = scope.org()?;
    let team_ids: Vec<&str> = initial
        .teams
        .iter()
        .map(|entry| entry.team_id.as_str())
        .collect();
    let mut check_sql = scope.sql("SELECT id FROM teams WHERE id = ANY(");
    check_sql
        .bind(Ids(&team_ids))
        .push_bind(") AND workspace_id = ", Id(&container.workspace_id))
        .push_bind(" AND org_id = ", org.clone());
    let existing: HashSet<String> = scope
        .fetch_all(check_sql)
        .await?
        .iter()
        .map(|row| row.id(0))
        .collect::<Result<_, _>>()?;

    let mut refused = Refusals::new();
    for entry in &initial.teams {
        if !existing.contains(&entry.team_id) {
            refused.refuse_at(
                format!("/members/teams/{}/teamId", entry.index),
                RefusalReason::Invalid,
                "no such team",
            );
        }
    }
    refused.into_result()?;

    let mut insert_sql = scope.sql(
        "INSERT INTO container_teams (container_id, team_id, workspace_id, org_id, role) VALUES ",
    );
    for (idx, entry) in initial.teams.iter().enumerate() {
        if idx > 0 {
            insert_sql.push(", ");
        }
        insert_sql
            .push_bind("(", Id(&container.id))
            .push_bind(", ", Id(&entry.team_id))
            .push_bind(", ", Id(&container.workspace_id))
            .push_bind(", ", org.clone())
            .push_bind(", ", entry.role.as_str())
            .push(")");
    }
    scope.execute(insert_sql).await?;

    container_team_access::attach_inherited_and_team_only(scope, &container.id, members).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorted_user_ids_to_hold_is_strictly_ascending_and_deduplicated() {
        let users = vec![
            CheckedInitialUser {
                index: 0,
                user_id: "01930000-0000-7000-8000-00000000000c".to_owned(),
                role: ContainerRole::Editor,
            },
            CheckedInitialUser {
                index: 1,
                user_id: "01930000-0000-7000-8000-00000000000a".to_owned(),
                role: ContainerRole::Viewer,
            },
        ];
        let ordered = sorted_user_ids_to_hold("01930000-0000-7000-8000-00000000000b", &users);
        assert_eq!(
            ordered,
            [
                "01930000-0000-7000-8000-00000000000a",
                "01930000-0000-7000-8000-00000000000b",
                "01930000-0000-7000-8000-00000000000c",
            ],
            "lock keys must be sorted strictly ascending"
        );
    }
}
