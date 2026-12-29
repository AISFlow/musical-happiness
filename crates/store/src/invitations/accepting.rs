//! Accepting an invitation: who accepts and for whom the link was made, what comes of it,
//! and how the one who accepts is let into the workspace, as a member or as a guest.

use fvoci_model::{AuditAction, ContainerMember, Invitation, OrgRole, User, WorkspaceRole};

use super::hold_live_link;
use crate::account_origin::Origin;
use crate::accounts::{self, Which};
use crate::audit::{self, AuditEntry};
use crate::containers::{find_member, save_member};
use crate::db::{Id, Scope};
use crate::error::{StoreError, Taken};
use crate::link_locks::{self};
use crate::trash::{self, TrashedRoles};
use crate::{Standing, Store, signups};
use fvoci_model::InstanceRole;

/// Who accepts a link.
#[derive(Debug)]
pub enum Acceptor<'a> {
    /// The account with this identifier.
    Account(&'a str),
    /// A new account, stored with the acceptance and updated to what was stored.
    NewAccount {
        /// The account.
        user: &'a mut User,
        /// A handle not to give it if it chose none (its password; see
        /// `handles::settle`).
        skip_handle: Option<&'a str>,
    },
    /// A new account, made from the browser of a registration that waits for its
    /// address, which it replaces.
    Replacing {
        /// The account, stored with the acceptance and updated to what was stored.
        user: &'a mut User,
        /// A handle not to give it if it chose none, as of [`Acceptor::NewAccount`].
        skip_handle: Option<&'a str>,
        /// The digest of the marker of the browser's registration: removed with the
        /// acceptance, its name and address free for the account and its use of a
        /// link given back, of this link too.
        browser: &'a str,
    },
}

/// Who made a link, as the server found them when it found that their link lets
/// somebody in still. The acceptance is stored only if they are that when it is
/// written.
#[derive(Debug, Clone, Copy)]
pub struct Inviter<'a> {
    /// Their role in the link's workspace and, for a guest's link, their membership of
    /// its board.
    pub standing: Standing<'a>,
    /// What they are to the board of a guest's link.
    pub of_container: InviterOfContainer,
}

/// What the maker of a guest's link is to its board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InviterOfContainer {
    /// On it, or the link is for members and has no board.
    Member,
    /// An administrator of the workspace who manages the board and does not read it:
    /// whom their link puts on the board is recorded in the audit log, as whom they
    /// add to it themselves is.
    ManagerOnly,
}

/// What became of the acceptance of a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Acceptance {
    /// Somebody was let in.
    Accepted(Accepted),
    /// There is no such live link: nothing was stored.
    Unavailable,
    /// The maker of the link is not what [`Inviter`] says: nothing was stored. Whether
    /// the link lets anybody in still is to be asked again.
    InviterChanged,
}

impl Acceptance {
    /// Where somebody was let in, if anybody was.
    #[must_use]
    pub fn accepted(self) -> Option<Accepted> {
        match self {
            Self::Accepted(accepted) => Some(accepted),
            Self::Unavailable | Self::InviterChanged => None,
        }
    }
}

/// Where an accepted link let somebody in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    /// The account that was let in.
    pub user_id: String,
    /// The workspace the link let them into.
    pub workspace_id: String,
    /// For a guest's link: the board.
    pub container_id: Option<String>,
    /// Whether the acceptance changed anything, and so counts as a use of the link:
    /// not if the account had already all the link gives.
    pub used: bool,
}

impl Store {
    /// Lets `acceptor` in by the live link of the handle's organization whose token
    /// has the digest `token_hash`, in one transaction, and counts the use; nothing is
    /// stored if there is no such link at `now`. Acceptances at once of one link wait
    /// for each other, so that it is used no more often than it may be.
    ///
    /// The maker of the link is looked at again once the link is held, after whatever
    /// this waited for: if they are not what `inviter` says (taken out of the workspace
    /// meanwhile, say), nothing is stored. Their membership of the workspace is held
    /// from then to the end, so that who takes them out waits for this.
    ///
    /// - A member's link makes the account a member of the organization and of the
    ///   workspace: who was a guest of the workspace becomes a member, and who works
    ///   there stays what they are.
    /// - A guest's link makes the account a member of its board, in its role: who was
    ///   no member of the workspace becomes a guest of it, and holds no other role on
    ///   its boards, those in the trash too; who was one stays what they are in it, and
    ///   keeps a higher role they have on the board. It lets nobody in while its
    ///   workspace invites no guests, or once its board is gone.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] if a new account's name or email address is
    /// taken, or ([`Taken::LinkUse`]) the link was used as often as it may be after
    /// all; [`StoreError::NoOrganization`] if the handle names none; and
    /// [`StoreError::Database`] if a statement fails, as it does for an account that
    /// does not exist. Nothing is stored then.
    pub async fn accept_invitation(
        &self,
        token_hash: &str,
        acceptor: Acceptor<'_>,
        now: i64,
        inviter: Inviter<'_>,
    ) -> Result<Acceptance, StoreError> {
        self.transaction(async |scope| {
            // The link of what is replaced may be another than this one.
            let replacing = match &acceptor {
                Acceptor::Replacing { browser, .. } => {
                    Some((*browser, link_locks::take_turn(scope).await?))
                }
                Acceptor::Account(_) | Acceptor::NewAccount { .. } => None,
            };
            let held = hold_live_link(scope, token_hash, now, inviter.standing, replacing);
            let link = match held.await? {
                Ok(link) => link,
                Err(refused) => return Ok(refused),
            };
            let user_id = match acceptor {
                Acceptor::Account(user_id) => user_id.to_owned(),
                Acceptor::NewAccount { user, skip_handle } => {
                    let origin = Origin::of_link(&link, &user.email);
                    accounts::insert_account_from(
                        scope,
                        user,
                        InstanceRole::User,
                        origin,
                        skip_handle,
                    )
                    .await?;
                    user.id.clone()
                }
                Acceptor::Replacing {
                    user, skip_handle, ..
                } => {
                    if let Some((browser, turn)) = replacing {
                        signups::discard_of_browser(scope, browser, turn).await?;
                    }
                    let origin = Origin::of_link(&link, &user.email);
                    accounts::insert_account_from(
                        scope,
                        user,
                        InstanceRole::User,
                        origin,
                        skip_handle,
                    )
                    .await?;
                    user.id.clone()
                }
            };
            let used = let_in(scope, &link, &user_id, inviter.of_container).await?;
            if used {
                take_use(scope, &link.id).await?;
            }
            Ok(Acceptance::Accepted(Accepted {
                user_id,
                workspace_id: link.workspace_id,
                container_id: link.container_id,
                used,
            }))
        })
        .await
    }
}

/// Lets the user `user_id` in by `link`, as [`Store::accept_invitation`] says, its
/// maker being `of_container` to a guest's board; says whether anything changed, which
/// counts as a use of the link.
pub(crate) async fn let_in(
    scope: &mut Scope<'_>,
    link: &Invitation,
    user_id: &str,
    of_container: InviterOfContainer,
) -> Result<bool, StoreError> {
    // What the link gives is said by its role: a row whose board does not go
    // with its role is broken, and lets nobody in as anything.
    match (link.role, &link.container_id, link.container_role) {
        (WorkspaceRole::Member, None, None) => {
            let_in_as_member(scope, &link.workspace_id, user_id).await
        }
        (WorkspaceRole::Guest, Some(container_id), Some(container_role)) => {
            let guest = ContainerMember::new(container_id, user_id, container_role);
            let let_in = let_in_as_guest(scope, &link.workspace_id, guest).await?;
            // Whom a manager who does not read the board puts on it is on the
            // record, by a link as by adding them.
            if let_in.onto_container && of_container == InviterOfContainer::ManagerOnly {
                let entry = AuditEntry::new(
                    &link.workspace_id,
                    &link.created_by,
                    AuditAction::AddedToContainer,
                    container_id,
                )
                .with_subject(user_id);
                audit::record_entry(scope, &entry).await?;
            }
            Ok(let_in.changed)
        }
        _ => Err(StoreError::Corrupt {
            column: "role",
            reason: "an invitation is for members, or for a guest of a board".to_owned(),
        }),
    }
}

/// Counts `uses` more uses of the link `link_id` of the scope's organization, or gives
/// some back where `uses` is negative (never below none).
pub(crate) async fn count_uses(
    scope: &mut Scope<'_>,
    link_id: &str,
    uses: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE invitations SET uses = uses + ");
    sql.bind(uses)
        .push_bind(" WHERE id = ", Id(link_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push_bind(" AND uses + ", uses)
        .push(" >= 0");
    scope.execute(sql).await?;
    Ok(())
}

/// Counts one more use of the held link `link_id` of the scope's organization, if it
/// may be used once more. A link is held live before this, which decides for every
/// link the server makes; this is what stands behind that where a link was found live
/// only by a registration that the acceptance replaces.
///
/// # Errors
///
/// Returns [`StoreError::Conflict`] with [`Taken::LinkUse`] if the link was used as
/// often as it may be.
pub(crate) async fn take_use(scope: &mut Scope<'_>, link_id: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE invitations SET uses = uses + 1 WHERE id = ");
    sql.bind(Id(link_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push(" AND (max_uses IS NULL OR uses < max_uses)");
    if scope.execute(sql).await? == 0 {
        return Err(StoreError::Conflict(Taken::LinkUse));
    }
    Ok(())
}

/// Makes the user a member of the scope's organization and of the workspace; says
/// whether anything changed. A guest of the workspace becomes a member of it.
async fn let_in_as_member(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<bool, StoreError> {
    let joined_org = accounts::join_organization(scope, user_id, OrgRole::Member).await?;
    let joined = accounts::join_workspace(
        scope,
        Which::Workspace(workspace_id),
        user_id,
        WorkspaceRole::Member,
    )
    .await?;
    if joined {
        // Who comes into the workspace anew starts anew: a role that was stored for
        // them on a board of it while they were being taken out is not theirs again.
        forget_container_roles(scope, workspace_id, user_id).await?;
    }
    let mut sql = scope.sql("UPDATE workspace_members SET role = ");
    sql.bind(WorkspaceRole::Member.as_str())
        .push_bind(" WHERE workspace_id = ", Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_bind(" AND role = ", WorkspaceRole::Guest.as_str());
    let raised = scope.execute(sql).await? > 0;
    Ok(joined_org || joined || raised)
}

/// What letting a guest in changed.
struct GuestLetIn {
    /// Whether anything changed: the acceptance counts as a use of the link then.
    changed: bool,
    /// Whether the user was given a role on the board they did not have.
    onto_container: bool,
}

/// Makes the user of `invited` a member of its board, in its role or the higher one
/// they have there, and a guest of the workspace if they are no member of it; says
/// what changed.
async fn let_in_as_guest(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    invited: ContainerMember,
) -> Result<GuestLetIn, StoreError> {
    let user_id = &invited.user_id;
    // Who comes into the workspace as a guest is on the board of the link and on no
    // other: a role left on a board of it from an earlier time there opens nothing
    // while they are outside, and is not to open anything again by this.
    let mut sql = scope.sql("SELECT 1 FROM workspace_members WHERE workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id));
    if !scope.exists(sql).await? {
        forget_container_roles(scope, workspace_id, user_id).await?;
    }
    let joined = accounts::join_workspace(
        scope,
        Which::Workspace(workspace_id),
        user_id,
        WorkspaceRole::Guest,
    )
    .await?;
    let held = find_member(scope, &invited.container_id, user_id)
        .await?
        .map(|member| member.role);
    if held >= Some(invited.role) {
        return Ok(GuestLetIn {
            changed: joined,
            onto_container: false,
        });
    }
    save_member(scope, &invited).await?;
    Ok(GuestLetIn {
        changed: true,
        onto_container: true,
    })
}

/// Takes from a user who is no member of the workspace the roles left on its boards,
/// and those its boards in the trash would come back with.
async fn forget_container_roles(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM container_members WHERE user_id = ");
    sql.bind(Id(user_id))
        .push_bind(
            " AND container_id IN (SELECT id FROM containers WHERE workspace_id = ",
            Id(workspace_id),
        )
        .push(")");
    scope.execute(sql).await?;
    trash::change_member_of_deleted_containers(scope, workspace_id, user_id, TrashedRoles::Forget)
        .await
}
