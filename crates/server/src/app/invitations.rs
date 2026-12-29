//! Invitations: making the link that lets somebody into a workspace, and letting in
//! whoever comes with one.
//!
//! The token of a link is made here, told once to who makes the link, and kept as its
//! digest. A link lets somebody in while it is live (`fvoci_store::Store::live_invitation`)
//! and while who made it may still invite: that is asked anew every time the link is
//! used, of the facts every other check reads (`App::actor`), and an acceptance is
//! stored only if the maker is still what was found then, where it is written
//! (`fvoci_store::Inviter`).

mod accepting;
mod mail;

use std::net::IpAddr;

use fvoci_model::User;
use fvoci_model::{
    ContainerMember, ContainerRole, GUEST_INVITATION_USES, GuestInvitationsChange,
    INVITATION_LIFETIME_MILLIS, Invitation, InvitationPreview, Workspace, WorkspaceRole,
};
use fvoci_store::{Inviter, InviterOfContainer, MailedTo, NewLink, Standing};

use super::{App, ContainerAccess};
use crate::auth::now_millis;
use crate::auth::secret::{new_secret, token_digest};
use crate::error::{AppError, OrMissing};
use crate::permissions::{self, Actor, ContainerScope, WorkspacePermission};

pub use accepting::{Accepting, Admission};

/// How often an acceptance is tried against a maker of the link who is changed
/// meanwhile.
pub(super) const ATTEMPTS: usize = 3;

/// The target of this module's log events. An event written in a module below names it,
/// and so is logged under this module, as one written here is.
const LOG_TARGET: &str = module_path!();

/// What the maker of a link was found to be when their link was found to let somebody
/// in: what the acceptance holds them to (`fvoci_store::Inviter`).
#[derive(Debug)]
pub(super) struct Maker {
    workspace_role: Option<WorkspaceRole>,
    /// Their membership of the board of a guest's link.
    member: Option<ContainerMember>,
    team_role: Option<fvoci_model::ContainerRole>,
    of_container: InviterOfContainer,
}

impl Maker {
    /// What the acceptance holds the maker `user_id` to.
    pub(super) fn inviter<'a>(&'a self, user_id: &'a str) -> Inviter<'a> {
        Inviter {
            standing: Standing {
                user_id,
                workspace_role: self.workspace_role,
                member: self.member.as_ref(),
                team_role: self.team_role,
            },
            of_container: self.of_container,
        }
    }
}

/// What a new link is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inviting<'a> {
    /// Members of the workspace: the link is used as often as it is until it ends.
    Members,
    /// A guest of one board of the workspace, in a role on it: the link is used once.
    Guest {
        /// The board.
        container_id: &'a str,
        /// The guest's role on the board.
        role: ContainerRole,
    },
}

impl App {
    /// Makes a link that lets whoever accepts it into the workspace, for seven days,
    /// and returns it with its token: the one time the token is told. The handle is
    /// the one the user entered the workspace with, and the caller has asked whether
    /// they may invite so.
    ///
    /// # Errors
    ///
    /// Returns a 404 if the workspace is not in use or has no such board to invite a
    /// guest to, and the store's error if the link cannot be stored.
    pub async fn invite(
        &self,
        workspace_id: &str,
        created_by: &str,
        inviting: Inviting<'_>,
    ) -> Result<Invitation, AppError> {
        self.store_link(workspace_id, created_by, inviting, None, None)
            .await
    }

    /// Stores a new link that ends at `expires_at`, or seven days after it is made for
    /// `None`, `mailed` for one recipient of a link if it is, and returns it with its
    /// token. The clock is read once: a link's lifetime is the same to the millisecond
    /// whenever it is made.
    async fn store_link(
        &self,
        workspace_id: &str,
        created_by: &str,
        inviting: Inviting<'_>,
        expires_at: Option<i64>,
        mailed: Option<MailedTo<'_>>,
    ) -> Result<Invitation, AppError> {
        let now = now_millis();
        let expires_at =
            expires_at.unwrap_or_else(|| now.saturating_add(INVITATION_LIFETIME_MILLIS));
        let token = new_secret();
        let (guest_of, max_uses) = match inviting {
            Inviting::Members => (None, None),
            Inviting::Guest { container_id, role } => {
                (Some((container_id, role)), Some(GUEST_INVITATION_USES))
            }
        };
        let link = NewLink {
            workspace_id,
            guest_of,
            token_hash: &token_digest(&token),
            created_by,
            now,
            expires_at,
            max_uses,
            mailed,
        };
        let mut invitation = match self.store().create_invitation(&link).await {
            Ok(invitation) => invitation,
            Err(error) if error.is_not_found() => {
                return Err(AppError::not_found(match inviting {
                    Inviting::Members => "workspace",
                    Inviting::Guest { .. } => "board",
                }));
            }
            Err(error) => {
                return Err(AppError::from(error).context("unable to store an invitation"));
            }
        };
        tracing::info!(
            invitation_id = %invitation.id,
            workspace_id,
            container_id = invitation.container_id.as_deref().unwrap_or_default(),
            user_id = created_by,
            role = invitation.role.as_str(),
            "a link was made"
        );
        invitation.token = Some(token);
        Ok(invitation)
    }

    /// The links into the workspace that the user sees (the live ones, and a used one
    /// while an unused child of it is out): all of them for who invites its members,
    /// their own for anybody else. The newest first, and none
    /// with its token.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the links cannot be read.
    pub async fn invitations(
        &self,
        workspace_id: &str,
        user_id: &str,
        actor: Actor,
    ) -> Result<Vec<Invitation>, AppError> {
        let own = (!sees_every_link(actor)).then_some(user_id);
        Ok(self
            .store()
            .live_invitations(workspace_id, own, now_millis())
            .await?)
    }

    /// Revokes a link into the workspace that is neither revoked nor ended, used or
    /// not, with its children nobody used: any of them for who invites its members, one
    /// of their own for anybody else. The link lets nobody in from then on.
    ///
    /// # Errors
    ///
    /// Returns one and the same 404 if there is no such live link, or it is not the
    /// user's to revoke.
    pub async fn revoke_invitation(
        &self,
        workspace_id: &str,
        invitation_id: &str,
        user_id: &str,
        actor: Actor,
    ) -> Result<(), AppError> {
        let own = (!sees_every_link(actor)).then_some(user_id);
        let revoked = fvoci_model::is_id(invitation_id)
            && self
                .store()
                .revoke_invitation(workspace_id, invitation_id, own, now_millis())
                .await?;
        if !revoked {
            return Err(AppError::not_found("invitation"));
        }
        tracing::info!(invitation_id, workspace_id, user_id, "a link was revoked");
        Ok(())
    }

    /// Turns the invitations of guests to the boards of the workspace on or off, on
    /// behalf of the user, and returns the workspace. Turned off, the links that invite
    /// guests are revoked with it, and stay so when it is turned on again; who is a
    /// guest already stays one. The caller has asked whether the user may.
    ///
    /// # Errors
    ///
    /// Returns a 404 if the workspace is not in use.
    pub async fn set_guest_invitations(
        &self,
        workspace_id: &str,
        change: GuestInvitationsChange,
        user_id: &str,
    ) -> Result<Workspace, AppError> {
        let workspace = self
            .store()
            .set_guest_invitations(workspace_id, change, user_id)
            .await
            .or_missing("workspace")?;
        tracing::info!(
            workspace_id,
            user_id,
            enabled = change.enabled,
            "the invitations of guests were switched"
        );
        Ok(workspace)
    }

    /// What the user is to a board of the workspace, and whether they invite guests to
    /// it (`permissions::invites_guests`): what making a link for a guest takes, and
    /// what such a link needs of its maker for as long as it is to let anybody in.
    /// `None` for no such board in the workspace.
    ///
    /// # Errors
    ///
    /// Returns the store's error if a fact cannot be read.
    pub async fn guest_inviter(
        &self,
        user_id: &str,
        workspace_id: &str,
        container_id: &str,
    ) -> Result<Option<(ContainerAccess, bool)>, AppError> {
        let Some(access) = self.container_access(user_id, container_id).await? else {
            return Ok(None);
        };
        if access.container.workspace_id != workspace_id {
            return Ok(None);
        }
        let Some(workspace) = self.store().get_workspace(workspace_id).await.found()? else {
            return Ok(None);
        };
        let invites = permissions::invites_guests(
            access.grant,
            ContainerScope::of(&access.container),
            &workspace,
        );
        Ok(Some((access, invites)))
    }

    /// The live link `token` is of, with the application behind the wall of the
    /// link's organization; `None` if the token is of no link that lets anybody in:
    /// no link at all, one that ended, was used up or revoked, or one whose maker may
    /// no longer invite. A link that only the registration of the browser of
    /// `replacing` (the digest of its marker) uses up lets that browser in still: what
    /// it does next replaces the registration.
    async fn usable_invitation(
        &self,
        token: &str,
        replacing: Option<&str>,
    ) -> Result<Option<(Self, Invitation, Maker)>, AppError> {
        let token_hash = token_digest(token);
        let now = now_millis();
        let Some(org_id) = self
            .store()
            .org_of_live_invitation(&token_hash, now, replacing)
            .await?
        else {
            return Ok(None);
        };
        let Some(app) = self.enter_org_for_sign_in(&org_id) else {
            return Err(AppError::internal(
                "the organization of an invitation as the store has it is no identifier",
            ));
        };
        let live = app.store().live_invitation(&token_hash, now, replacing);
        let Some(invitation) = live.await? else {
            return Ok(None);
        };
        let Some(maker) = app.inviter_who_may_still_invite(&invitation).await? else {
            return Ok(None);
        };
        Ok(Some((app, invitation, maker)))
    }

    /// Who made the link, as they are now, if they may make it now: a link outlives
    /// nothing that its maker lost. A link for members is a workspace administrator's;
    /// one for a guest is of who adds members to its board, while the workspace invites
    /// guests.
    async fn inviter_who_may_still_invite(
        &self,
        invitation: &Invitation,
    ) -> Result<Option<Maker>, AppError> {
        let (maker, workspace_id) = (&invitation.created_by, &invitation.workspace_id);
        match (invitation.role, &invitation.container_id) {
            (WorkspaceRole::Member, _) => {
                let actor = self.actor(maker, workspace_id).await?;
                let invites =
                    permissions::allows_in_workspace(actor, WorkspacePermission::InviteMembers);
                Ok(invites.then_some(Maker {
                    workspace_role: actor.workspace,
                    member: None,
                    team_role: None,
                    of_container: InviterOfContainer::Member,
                }))
            }
            (WorkspaceRole::Guest, Some(container_id)) => Ok(self
                .guest_inviter(maker, workspace_id, container_id)
                .await?
                .filter(|(_, invites)| *invites)
                .map(|(access, _)| Maker {
                    workspace_role: access.actor.workspace,
                    // A manager who does not read the board puts nobody on it off the
                    // record, by a link as little as by adding them.
                    of_container: if access.grant.manages_only() {
                        InviterOfContainer::ManagerOnly
                    } else {
                        InviterOfContainer::Member
                    },
                    member: access.member,
                    team_role: access.team_role,
                })),
            (WorkspaceRole::Guest, None) | (WorkspaceRole::Admin, _) => Ok(None),
        }
    }

    /// What the link `token` is of shows to whoever holds it, signed in or not: the name
    /// of the workspace it leads into and of who made it, for a guest the title of the
    /// board, and nothing else of any of them.
    ///
    /// `address` is where the request comes from: a look at a link is counted against
    /// it as an acceptance is, so that tokens are not tried without end. `browser` is
    /// the secret of the browser's cookie of a registration that waits, if it has one:
    /// a link that only that registration uses up is shown to it still, to register
    /// by again.
    ///
    /// # Errors
    ///
    /// Returns the 404 of [`App::accept_invitation`] for a token that lets nobody in,
    /// whatever is wrong with it, and a 429 for too many attempts from the address.
    pub async fn preview_invitation(
        &self,
        token: &str,
        browser: Option<&str>,
        address: Option<IpAddr>,
    ) -> Result<InvitationPreview, AppError> {
        let _attempt = self.admit_registration(address)?;
        let replacing = self.replaced_by(browser);
        let usable = self.usable_invitation(token, replacing.as_deref());
        let Some((app, invitation, _)) = usable.await? else {
            return Err(AppError::invitation_unavailable());
        };
        let workspace = app.workspace(&invitation.workspace_id).await?;
        let inviter = app.user(&invitation.created_by).await?;
        // Whom the link would refuse, as accepting asks it of a session that was made
        // otherwise: told before, to whoever holds a link that lets in, so that they
        // are not led to a form that cannot work.
        let sso_organization = app.sso_organization().await?;
        let container = match &invitation.container_id {
            Some(container_id) => match app.store().get_container(container_id).await {
                Ok(container) => Some(container),
                // Gone since the link was read: with it the link.
                Err(error) if error.is_not_found() => {
                    return Err(AppError::invitation_unavailable());
                }
                Err(error) => return Err(error.into()),
            },
            None => None,
        };
        Ok(InvitationPreview {
            workspace_name: workspace.title,
            inviter_name: name_shown(inviter),
            container_kind: container.as_ref().map(|container| container.kind),
            container_title: container.map(|container| container.title),
            sso_required: sso_organization.is_some(),
            organization_id: sso_organization,
        })
    }

    /// The maker of the link `invitation_id` of this application's organization, as
    /// they are now, if the link is there and they may still make it: what a
    /// registration made by the link is confirmed against.
    pub(super) async fn maker_of_link(
        &self,
        invitation_id: &str,
    ) -> Result<Option<(Invitation, Maker)>, AppError> {
        let Some(invitation) = self.store().invitation_by_id(invitation_id).await? else {
            return Ok(None);
        };
        Ok(self
            .inviter_who_may_still_invite(&invitation)
            .await?
            .map(|maker| (invitation, maker)))
    }
}

/// The name somebody is shown by in an invitation: the one they have set, or else their
/// handle.
fn name_shown(user: User) -> String {
    if user.display_name.is_empty() {
        user.username
    } else {
        user.display_name
    }
}

/// Whether `invitation` was mailed to the address `email`, which its mailbox proves: a
/// link made for one recipient of a mailed guest link.
fn mailed_to(invitation: &Invitation, email: &str) -> bool {
    // Addresses are ASCII (`fvoci_model::is_email_valid`), and folded as `lower()` folds.
    invitation
        .recipient
        .as_deref()
        .is_some_and(|recipient| recipient.eq_ignore_ascii_case(email))
}

/// Whether the user sees and revokes every link into a workspace, and not their own
/// alone: who invites its members.
const fn sees_every_link(actor: Actor) -> bool {
    permissions::allows_in_workspace(actor, WorkspacePermission::InviteMembers)
}
