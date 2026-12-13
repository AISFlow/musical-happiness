//! Making a user a member of a board, and recording it where that is to be accounted for.

mod initial_members;
pub use initial_members::{CreatedWithMembers, InitialMembersError};

use fvoci_model::{ContainerMember, ContainerRole, WorkspaceRole};

use crate::Store;
use crate::audit::{self, AuditEntry};
use crate::containers::{
    Joined, fetch_members, find_member, get_container, hold_container, lock_container, save_member,
    select_members,
};
use crate::db::{Id, Scope};
use crate::error::StoreError;
use crate::{container_team_access, members, org_admin};

/// Result of adding a direct membership to a board ([`Store::add_member`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberAdded {
    /// A new membership was stored (returned with any active team `inherited_role`).
    New(ContainerMember),
    /// The user was already a direct member (returned as stored, with any `inherited_role`).
    Existing(ContainerMember),
}

/// Result of updating a direct membership's role ([`Store::change_member`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberUpdated {
    /// The role was updated (returned with any active team `inherited_role`).
    Done(ContainerMember),
    /// The user is no member of the board; nothing changed.
    NotAMember,
    /// The user is the board's only administrator; nothing changed.
    LastAdmin,
}

impl MemberUpdated {
    /// Summarizes the update outcome as a [`crate::MemberChange`].
    #[must_use]
    pub const fn as_change(&self) -> crate::MemberChange {
        match self {
            Self::Done(_) => crate::MemberChange::Done,
            Self::NotAMember => crate::MemberChange::NotAMember,
            Self::LastAdmin => crate::MemberChange::LastAdmin,
        }
    }
}

/// What the user who asks for a change of a board's members was, as the check of their
/// permission found them: their role in the board's workspace and their membership of
/// the board. The change is made only if they still are that when it is written.
#[derive(Debug, Clone, Copy)]
pub struct Standing<'a> {
    /// Who asks.
    pub user_id: &'a str,
    /// Their role in the board's workspace; `None` if they were no member of it.
    pub workspace_role: Option<WorkspaceRole>,
    /// Their membership of the board; `None` if they were no member of it.
    pub member: Option<&'a ContainerMember>,
    /// Their highest inherited board role when authorization was checked.
    pub team_role: Option<ContainerRole>,
}

impl Store {
    /// Makes a user a member of a board as [`Store::add_member`] does, on the word of
    /// who asked: only if they are still what `asked` says, read with the organization
    /// held, as taking back a joining holds it (`joinings::give_back_roles`). One whose
    /// role went meanwhile gives none, and the board is not there for them.
    ///
    /// # Errors
    ///
    /// As [`Store::add_member`], and [`StoreError::NotFound`] (the board) if who asked
    /// is not what they were.
    pub async fn add_member_asked(
        &self,
        member: &ContainerMember,
        asked: Standing<'_>,
    ) -> Result<MemberAdded, StoreError> {
        self.transaction(async |scope| {
            standing_holds(scope, &member.container_id, asked).await?;
            add_member(scope, member).await
        })
        .await
    }

    /// Replaces the roles of a membership as [`Store::change_member`] does, on the word
    /// of who asked, as [`Store::add_member_asked`] takes it.
    ///
    /// # Errors
    ///
    /// As [`Store::change_member`], and [`StoreError::NotFound`] (the board) if who
    /// asked is not what they were.
    pub async fn change_member_asked(
        &self,
        member: &ContainerMember,
        asked: Standing<'_>,
    ) -> Result<MemberUpdated, StoreError> {
        self.transaction(async |scope| {
            standing_holds(scope, &member.container_id, asked).await?;
            change_member(scope, member).await
        })
        .await
    }

    /// Returns the members of a board who are members of its workspace now, by the
    /// identifier of the user: who left it keeps a membership that opens nothing, and
    /// is not listed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_present_members_for_container(
        &self,
        container_id: &str,
    ) -> Result<Vec<ContainerMember>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = select_members(scope);
            sql.push(
                " JOIN containers AS b ON b.id = bm.container_id JOIN workspace_members AS wm \
                 ON wm.workspace_id = b.workspace_id AND wm.user_id = bm.user_id \
                 JOIN workspaces AS w ON w.id = b.workspace_id \
                 JOIN organizations AS o ON o.id = w.org_id",
            )
            .push_bind(" WHERE bm.container_id = ", Id(container_id))
            .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
            .push(&scope.same_organization(&[("bm", "b"), ("wm", "b"), ("w", "b")]))
            .push(" ORDER BY bm.user_id");
            fetch_members(scope, sql).await
        })
        .await
    }

    /// Replaces the `role` of a membership, unless that would leave the board
    /// without an administrator.
    ///
    /// The check and the write are one step: of two administrators who give up the role
    /// at once, one is refused.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn change_member(
        &self,
        member: &ContainerMember,
    ) -> Result<MemberUpdated, StoreError> {
        self.transaction(async |scope| change_member(scope, member).await)
            .await
    }

    /// Replaces the `role` of a membership as [`Store::change_member`] does and, if
    /// it is changed, records `entry` with it, in one step.
    ///
    /// # Errors
    ///
    /// As [`Store::change_member`], and [`StoreError::Database`] if the record cannot be
    /// written; the membership is not changed then.
    pub async fn change_member_recorded(
        &self,
        member: &ContainerMember,
        entry: &AuditEntry,
    ) -> Result<MemberUpdated, StoreError> {
        self.transaction(async |scope| {
            manager_still(scope, entry).await?;
            let change = change_member(scope, member).await?;
            if matches!(change, MemberUpdated::Done(_)) {
                audit::record_entry(scope, entry).await?;
            }
            Ok(change)
        })
        .await
    }

    /// Makes a user a member of a board unless they are one already, returning
    /// [`MemberAdded::New`] if stored or [`MemberAdded::Existing`] with the membership as
    /// it stands, always with any active team `inherited_role` populated. Two requests
    /// that add the same user at once end in one membership, the one that was stored first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board or the user does not exist, and
    /// [`StoreError::InvalidId`] if the user's identifier is not one. Text that is no
    /// identifier names no board, as an identifier does that nothing has.
    pub async fn add_member(&self, member: &ContainerMember) -> Result<MemberAdded, StoreError> {
        self.transaction(async |scope| add_member(scope, member).await)
            .await
    }

    /// Makes a user a member of a board as [`Store::add_member`] does and, if the
    /// membership is new, records `entry` with it, in one step: nothing is recorded of a
    /// membership that was there, and no membership is made without its record.
    ///
    /// # Errors
    ///
    /// As [`Store::add_member`], and [`StoreError::Database`] if the record cannot be
    /// written; the membership is not made then.
    pub async fn add_member_recorded(
        &self,
        member: &ContainerMember,
        entry: &AuditEntry,
    ) -> Result<MemberAdded, StoreError> {
        self.transaction(async |scope| {
            manager_still(scope, entry).await?;
            let outcome = add_member(scope, member).await?;
            if matches!(outcome, MemberAdded::New(_)) {
                audit::record_entry(scope, entry).await?;
            }
            Ok(outcome)
        })
        .await
    }

    /// Makes a user a member of a board with the board's minimum role, as joining does,
    /// with any active team `inherited_role` populated in the same transaction.
    ///
    /// A user who is no member becomes one with that role. A member whose role is below
    /// it is raised to it. A member with that role or a higher one stays as they are:
    /// joining never lowers anybody.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such board or no such user.
    pub async fn join_container(
        &self,
        container_id: &str,
        user_id: &str,
    ) -> Result<Joined, StoreError> {
        self.transaction(async |scope| {
            // Nobody joins a board the handle reads and may not change (a built-in template).
            hold_container(scope, container_id).await?;
            let container = get_container(scope, container_id).await?;
            let minimum = ContainerRole::from(container.minimum_role);
            let mut with_minimum = ContainerMember::new(container_id, user_id, minimum);
            match find_member(scope, container_id, user_id).await? {
                None => {
                    save_member(scope, &with_minimum)
                        .await
                        .map_err(|error| error.missing_reference("user"))?;
                    container_team_access::attach_inherited(scope, container_id, &mut with_minimum)
                        .await?;
                    Ok(Joined::New(with_minimum))
                }
                Some(member) if member.role < minimum => {
                    save_member(scope, &with_minimum).await?;
                    container_team_access::attach_inherited(scope, container_id, &mut with_minimum)
                        .await?;
                    Ok(Joined::Raised(with_minimum))
                }
                Some(mut member) => {
                    container_team_access::attach_inherited(scope, container_id, &mut member)
                        .await?;
                    Ok(Joined::Already(member))
                }
            }
        })
        .await
    }
}

pub(crate) async fn add_member(
    scope: &mut Scope<'_>,
    member: &ContainerMember,
) -> Result<MemberAdded, StoreError> {
    // Held so that "there was one already" is still true when it is answered:
    // without the lock a removal in between would make this say "new" of a
    // membership that does not exist.
    hold_container(scope, &member.container_id).await?;
    let mut sql = scope.sql("INSERT INTO container_members (container_id, user_id, role) VALUES (");
    sql.bind(Id(&member.container_id))
        .push_bind(", ", Id(&member.user_id))
        .push_bind(", ", member.role.as_str())
        .push(") ON CONFLICT (container_id, user_id) DO NOTHING");
    let added = scope
        .execute(sql)
        .await
        .map_err(|error| error.missing_reference("user"))?;
    if added > 0 {
        let mut stored = member.clone();
        container_team_access::attach_inherited(scope, &member.container_id, &mut stored).await?;
        return Ok(MemberAdded::New(stored));
    }
    let mut existing = find_member(scope, &member.container_id, &member.user_id)
        .await?
        .ok_or_else(|| StoreError::not_found("member"))?;
    container_team_access::attach_inherited(scope, &member.container_id, &mut existing).await?;
    Ok(MemberAdded::Existing(existing))
}

async fn change_member(
    scope: &mut Scope<'_>,
    member: &ContainerMember,
) -> Result<MemberUpdated, StoreError> {
    if !lock_container(scope, &member.container_id).await? {
        return Ok(MemberUpdated::NotAMember);
    }
    let Some(current) = find_member(scope, &member.container_id, &member.user_id).await? else {
        return Ok(MemberUpdated::NotAMember);
    };
    if current.role == ContainerRole::Admin
        && member.role != ContainerRole::Admin
        && members::is_only_admin(scope, &member.container_id, &member.user_id).await?
    {
        return Ok(MemberUpdated::LastAdmin);
    }
    save_member(scope, member).await?;
    let mut stored = member.clone();
    container_team_access::attach_inherited(scope, &member.container_id, &mut stored).await?;
    Ok(MemberUpdated::Done(stored))
}

/// Whether who gives the role `entry` records still administers the board's workspace,
/// in the transaction that gives it: one whose administration ended meanwhile (an
/// organization's administrator whose joining was taken back) gives none, and the board
/// is not there for them.
async fn manager_still(scope: &mut Scope<'_>, entry: &AuditEntry) -> Result<(), StoreError> {
    if org_admin::still_workspace_admin(
        scope,
        &entry.workspace_id,
        entry.actor.person_id().unwrap_or_default(),
    )
    .await?
    {
        Ok(())
    } else {
        Err(StoreError::not_found("board"))
    }
}

/// Whether who asks is still what their request was let in as: the same role in the
/// board's workspace, which is in use, and the same membership of the board, read with
/// the organization's row held and then the board's, so that a removal of the asker
/// under way is waited for and seen.
pub(crate) async fn standing_holds(
    scope: &mut Scope<'_>,
    container_id: &str,
    asked: Standing<'_>,
) -> Result<(), StoreError> {
    org_admin::hold_organization_row(scope).await?;
    if !lock_container(scope, container_id).await? {
        return Err(StoreError::not_found("board"));
    }
    let mut sql = scope.sql(
        "SELECT b.workspace_id FROM containers AS b JOIN workspaces AS w ON w.id = b.workspace_id \
         WHERE w.deleted_at IS NULL AND b.id = ",
    );
    sql.bind(Id(container_id));
    let workspace_id: String = scope.one(sql, "board").await?;
    let now_role = org_admin::membership(scope, &workspace_id, asked.user_id)
        .await?
        .map(|(role, _)| role);
    let now_member = find_member(scope, container_id, asked.user_id).await?;
    let team_role =
        crate::container_team_access::role_for(scope, container_id, asked.user_id).await?;
    if now_role == asked.workspace_role
        && now_member.as_ref().map(|member| member.role) == asked.member.map(|member| member.role)
        && team_role == asked.team_role
    {
        Ok(())
    } else {
        Err(StoreError::not_found("board"))
    }
}
