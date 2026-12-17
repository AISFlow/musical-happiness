//! Container membership reads, role updates, and member removal.

use fvoci_model::{ContainerMember, ContainerRole};

use super::MemberChange;
use super::write::lock_container;
use crate::Store;
use crate::db::{Id, Scope, Sql};
use crate::error::StoreError;
use crate::{members, subscriptions};

impl Store {
    /// Makes a user a member of a board with the `role` of `member`, or replaces the
    /// `role` of an existing membership, whatever that does to the board: for tests that
    /// need a membership the checked ways would not make. The server uses
    /// [`Store::add_member`], [`Store::join_container`] and [`Store::change_member`].
    ///
    /// The `synthetic` and `inherited_role` members of `member` are not stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    #[cfg(feature = "test-util")]
    pub async fn save_member(&self, member: &ContainerMember) -> Result<(), StoreError> {
        self.transaction(async |scope| save_member(scope, member).await)
            .await
    }

    /// Removes a user from a board and ends the user's subscriptions to the blocks of
    /// the board, also if that leaves the board without an administrator: for tests.
    /// The server uses [`Store::remove_member`]. Removing a user who is not a member
    /// succeeds and changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    #[cfg(feature = "test-util")]
    pub async fn delete_member(&self, container_id: &str, user_id: &str) -> Result<(), StoreError> {
        self.transaction(async |scope| delete_member(scope, container_id, user_id).await)
            .await
    }

    /// Removes a user from a board and ends the user's subscriptions to the blocks of
    /// the board, unless that would leave the board without an administrator. A guest of
    /// the workspace loses at once their stars on an open board they are let off, and on
    /// its cards: a guest reads such a board only as its member.
    ///
    /// The check and the removal are one step: of two administrators who leave at once,
    /// one is refused.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn remove_member(
        &self,
        container_id: &str,
        user_id: &str,
    ) -> Result<MemberChange, StoreError> {
        self.transaction(async |scope| {
            if !lock_container(scope, container_id).await? {
                return Ok(MemberChange::NotAMember);
            }
            let Some(current) = find_member(scope, container_id, user_id).await? else {
                return Ok(MemberChange::NotAMember);
            };
            if current.role == ContainerRole::Admin
                && members::is_only_admin(scope, container_id, user_id).await?
            {
                return Ok(MemberChange::LastAdmin);
            }
            delete_member(scope, container_id, user_id).await?;
            crate::category_containers::forget_removed_member(scope, container_id, user_id).await?;
            Ok(MemberChange::Done)
        })
        .await
    }

    /// Returns a user's membership of a board.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the user is not a member of the board.
    pub async fn get_member_for_container(
        &self,
        container_id: &str,
        user_id: &str,
    ) -> Result<ContainerMember, StoreError> {
        self.with_conn(async |scope| get_member_for_container(scope, container_id, user_id).await)
            .await
    }

    /// Returns the members of a board, by the identifier of the user: the users in the
    /// order their accounts were made in.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_members_for_container(
        &self,
        container_id: &str,
    ) -> Result<Vec<ContainerMember>, StoreError> {
        self.with_conn(async |scope| get_members_for_container(scope, container_id).await)
            .await
    }

    /// Returns a user's memberships, by the identifier of the board: the boards in the
    /// order they were made in. A membership of a board of a workspace the user is no
    /// member of any more is left out.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_members_for_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<ContainerMember>, StoreError> {
        self.with_conn(async |scope| {
            crate::container_team_access::get_members_for_user(scope, user_id).await
        })
        .await
    }
}

pub(crate) fn role_from_text(text: &str) -> Result<ContainerRole, StoreError> {
    text.parse().map_err(|_| StoreError::Corrupt {
        column: "role",
        reason: format!("unknown container member role {text:?}"),
    })
}

/// Starts the query for memberships.
pub(crate) fn select_members(scope: &Scope<'_>) -> Sql {
    scope.sql("SELECT bm.container_id, bm.user_id, bm.role FROM container_members AS bm")
}

pub(crate) async fn fetch_members(
    scope: &mut Scope<'_>,
    sql: Sql,
) -> Result<Vec<ContainerMember>, StoreError> {
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| {
            Ok(ContainerMember {
                container_id: row.id(0)?,
                user_id: row.id(1)?,
                role: role_from_text(&row.text(2)?)?,
                synthetic: false,
                inherited_role: None,
            })
        })
        .collect()
}

pub(crate) async fn find_member(
    scope: &mut Scope<'_>,
    container_id: &str,
    user_id: &str,
) -> Result<Option<ContainerMember>, StoreError> {
    let mut sql = select_members(scope);
    sql.push_bind(" WHERE bm.container_id = ", Id(container_id))
        .push_bind(" AND bm.user_id = ", Id(user_id));
    Ok(fetch_members(scope, sql).await?.into_iter().next())
}

async fn get_member_for_container(
    scope: &mut Scope<'_>,
    container_id: &str,
    user_id: &str,
) -> Result<ContainerMember, StoreError> {
    find_member(scope, container_id, user_id)
        .await?
        .ok_or_else(|| {
            StoreError::not_found(format_args!(
                "board member BoardID={container_id} UserID={user_id}"
            ))
        })
}

pub(crate) async fn get_members_for_container(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<Vec<ContainerMember>, StoreError> {
    let mut sql = select_members(scope);
    sql.push_bind(" WHERE bm.container_id = ", Id(container_id))
        .push(" ORDER BY bm.user_id");
    fetch_members(scope, sql).await
}

pub(crate) async fn save_member(
    scope: &mut Scope<'_>,
    member: &ContainerMember,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("INSERT INTO container_members (container_id, user_id, role) VALUES (");
    sql.bind(Id(&member.container_id))
        .push_bind(", ", Id(&member.user_id))
        .push_bind(", ", member.role.as_str())
        .push(") ON CONFLICT (container_id, user_id) DO UPDATE SET role = EXCLUDED.role");
    scope.execute(sql).await?;
    Ok(())
}

pub(crate) async fn delete_member(
    scope: &mut Scope<'_>,
    container_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM container_members WHERE container_id = ");
    sql.bind(Id(container_id))
        .push_bind(" AND user_id = ", Id(user_id));
    if scope.execute(sql).await? > 0
        && crate::container_team_access::role_for(scope, container_id, user_id)
            .await?
            .is_none()
    {
        // Whoever may no longer see the board is no longer told what changes on it.
        subscriptions::end_subscriptions_to_container(scope, container_id, user_id).await?;
        crate::trash::forget_watcher_of_container(scope, container_id, user_id).await?;
    }
    Ok(())
}
