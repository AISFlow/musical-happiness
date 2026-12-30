//! Workspaces: which a user is a member of and the way into one, and what is told in
//! each of a user's. And the way into an organization: for its administrators, for a
//! member who asks to leave it, and for a sign-in through its provider.

mod member;
mod token_reach;

use fvoci_model::{
    ContainerKind, ContainerKinds, EntitlementMode, OrgKind, OrgRole, PublicContainers, Session,
    WorkspaceRole,
};
use fvoci_store::{Making, SessionTaken, Tenant, WorkspaceAccess};

use super::api_tokens::SSO_TOKEN_MAX_DAYS;
use super::{App, Asker, Device, sso};
use crate::auth::api_token::{self, Delegation};
use crate::auth::now_millis;
use crate::collab::AccessScope;
use crate::error::AppError;

/// Container kinds reachable by an API token (excludes diaries and trips; the MCP trip
/// tools enter apart, [`App::enter_workspace_for_trip_tools`]).
pub(crate) const AGENT_KINDS: ContainerKinds = ContainerKinds::BOARDS
    .union(ContainerKinds::WIKIS)
    .union(ContainerKinds::COURSES)
    .union(ContainerKinds::JOURNALS);

/// A workspace as a member of it enters it: the application behind the wall between
/// organizations, and what the user is in the workspace and in its organization.
#[derive(Debug, Clone)]
pub struct Entered {
    /// The application, reaching the rows of the workspace's organization and no
    /// other. It is not narrowed to the workspace: the organization's other
    /// workspaces are in its reach.
    pub app: App,
    /// What the user is in the workspace.
    pub role: WorkspaceRole,
    /// What the user is in the workspace's organization; `None` for somebody who is in
    /// the workspace without belonging to the organization, and for a user's own space.
    pub org_role: Option<OrgRole>,
    /// What the workspace's organization is: one that people work in together, or the
    /// user's own space.
    pub kind: OrgKind,
    /// Where the revisions of the store stood before the membership was read.
    pub read_after: fvoci_store::Fence,
}

impl App {
    /// The same server reaching the rows of the organization `org_id`, for an
    /// administrator of it; `None` for anybody else, and for an organization that is not
    /// there, not in use or the system's. And for a user's own space, its owner's too:
    /// nobody administers one (`Store::org_role_of_user`).
    ///
    /// # Errors
    ///
    /// Returns 401 with the reason `sso_required` for an administrator whose session
    /// does not open the organization (`sso::require_session_opens`), and the store's
    /// error if the membership or the provider cannot be read.
    pub async fn enter_org_as_admin(
        &self,
        session: &Session,
        org_id: &str,
    ) -> Result<Option<Self>, AppError> {
        let Ok(tenant) = Tenant::org(org_id) else {
            return Ok(None);
        };
        let actor = self.org_actor(&session.user_id, org_id).await?;
        if !actor.administers_the_organization() {
            return Ok(None);
        }
        let required = self
            .store()
            .required_provider_for(&session.user_id, org_id)
            .await?;
        let takes = SessionTaken::of_organization(required);
        sso::require_session_opens(session.into(), org_id, &takes)?;
        Ok(Some(self.scoped(tenant)))
    }

    /// The same server reaching the rows of the organization `org_id`, for a member of
    /// it who asks to leave it of any session; `None` for anybody else, and for an
    /// organization that is not there, not in use, the system's, or a user's own space
    /// (`Store::org_role_of_user`).
    ///
    /// # Errors
    ///
    /// Returns the store's error if the membership cannot be read.
    pub(super) async fn enter_org_as_member(
        &self,
        user_id: &str,
        org_id: &str,
    ) -> Result<Option<Self>, AppError> {
        let Ok(tenant) = Tenant::org(org_id) else {
            return Ok(None);
        };
        if self.org_actor(user_id, org_id).await?.org.is_none() {
            return Ok(None);
        }
        Ok(Some(self.scoped(tenant)))
    }

    /// The same server reaching the rows of the organization `org_id`, for a sign-in
    /// through its provider: the one a sign-in is started for, or the one a sign-in that
    /// comes back was started for. `None` for text that is no identifier.
    pub(crate) fn enter_org_for_sign_in(&self, org_id: &str) -> Option<Self> {
        Tenant::org(org_id).ok().map(|tenant| self.scoped(tenant))
    }

    /// The same server reaching the rows of the instance's own organization (the
    /// oldest), whose administrators follow who runs the server; `None` before the
    /// first sign-up.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the directory cannot be read.
    pub(crate) async fn instance_org(&self) -> Result<Option<Self>, AppError> {
        Ok(self
            .store()
            .instance_organization()
            .await?
            .and_then(|org_id| self.enter_org_for_sign_in(&org_id)))
    }
}

impl App {
    /// Who is let into the workspace `workspace_id`, as [`Self::enter_workspace_as`] asks
    /// it and before it counts anything: its organization's handle, the user's membership
    /// as the store has it, and where the store's revisions stood before it was read;
    /// `None` unless they are a member (and, for a token, unless the token reaches it).
    ///
    /// # Errors
    ///
    /// As [`Self::enter_workspace_as`], but for the counts of the organization's tokens.
    async fn admit_to_workspace(
        &self,
        asker: Asker<'_>,
        workspace_id: &str,
    ) -> Result<Option<(Self, WorkspaceAccess, fvoci_store::Fence)>, AppError> {
        let (access, read_after) = self
            .inner
            .request_wall
            .resolve_workspace(self.cached_reads(), asker.user_id, workspace_id)
            .await?;
        let Some(access) = access else {
            return Ok(None);
        };
        if let Some(delegation) = asker.delegation
            && !self
                .delegation_reaches((asker.user_id, delegation), workspace_id, &access)
                .await?
        {
            return Ok(None);
        }
        sso::require_session_opens(asker, &access.org_id, &access.takes)?;
        let app = self.in_organization(&access.org_id)?;
        Ok(Some((app, access, read_after)))
    }

    /// Whether a token reaches a workspace its owner is a member of, as `access` was
    /// read: one its owner works in (no guest), and that it names, asked of the
    /// workspace's organization; or the owner's own space, if it was given that.
    ///
    /// # Errors
    ///
    /// Returns 403 with the reason `api_tokens_disallowed` for a workspace it names of
    /// an organization that takes only sessions made through its provider and gives
    /// its workspaces to no token; 401 with the reason `token_expired_for_organization`
    /// in such an organization for a token made more than `SSO_TOKEN_MAX_DAYS` before;
    /// and the store's error.
    async fn delegation_reaches(
        &self,
        (owner_id, delegation): (&str, &Delegation),
        workspace_id: &str,
        access: &WorkspaceAccess,
    ) -> Result<bool, AppError> {
        if !access.works_there() {
            return Ok(false);
        }
        if access.kind == OrgKind::Personal {
            return Ok(delegation.allow_personal_space);
        }
        let org_app = self.in_organization(&access.org_id)?;
        let reach = self
            .inner
            .request_wall
            .api_token_reach(
                org_app.store(),
                self.cached_reads(),
                (owner_id, &delegation.token_id),
                workspace_id,
            )
            .await?;
        let Some(reach) = reach else {
            return Ok(false);
        };
        if matches!(access.takes, SessionTaken::Through(_)) {
            if !reach.allow_api_tokens {
                return Err(api_token::disallowed_by_organization());
            }
            // The token was made to last longer before the organization took only such
            // sessions, or reached none of its workspaces then.
            if delegation.ends_within(SSO_TOKEN_MAX_DAYS) <= now_millis() {
                return Err(api_token::past_its_days_there());
            }
        }
        Ok(true)
    }

    /// Refuses to give a token a workspace of `access`'s organization where it takes
    /// only sessions made through its provider and gives its workspaces to no token
    /// (`allowApiTokens`); an organization that takes any session gives them whatever.
    /// Returns whether it takes only such sessions.
    ///
    /// # Errors
    ///
    /// Returns 403 with the reason `api_tokens_disallowed`, and the store's error.
    pub(crate) async fn require_tokens_given(
        &self,
        access: &WorkspaceAccess,
    ) -> Result<bool, AppError> {
        if !matches!(access.takes, SessionTaken::Through(_)) {
            return Ok(false);
        }
        let organization = self
            .in_organization(&access.org_id)?
            .store()
            .organization()
            .await?;
        if organization.allow_api_tokens {
            Ok(true)
        } else {
            Err(api_token::disallowed_by_organization())
        }
    }

    /// The application as the holder of a read token reaches what it opens: behind the
    /// wall of its own organization, whichever the request came in for, and reaching
    /// its kind alone (boards for a board's token, wikis for a wiki's), which the
    /// routes of the link ask ([`App::kinds`]). `None` if the token opens nothing, or
    /// is empty.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the board's sharing cannot be read: that is no
    /// "no", and answered as one it would tell a reader with a good link that the link
    /// is dead.
    pub async fn enter_shared_container(
        &self,
        container_id: &str,
        read_token: &str,
    ) -> Result<Option<Self>, AppError> {
        if read_token.is_empty() {
            return Ok(None);
        }
        let shared = self
            .authenticator()
            .shared_by_read_token(container_id, read_token, self.cached_reads())
            .await?;
        shared
            .map(|shared| {
                Ok(self
                    .in_organization(&shared.org_id)?
                    .reaching(shared.kind.into()))
            })
            .transpose()
    }

    /// The application as whoever holds the address of an intake form reaches the form's
    /// board, with the form: behind the wall of its organization, whichever the request
    /// came in for, and reaching boards alone. `None` if the token opens no form that
    /// takes cards ([`fvoci_store::Store::open_board_form`]), and for every token while
    /// the server is configured without public links. The token is looked up each
    /// time: a form turned off or given a new token opens nothing from the next request.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the form cannot be looked up.
    pub async fn enter_board_form(
        &self,
        token: &str,
    ) -> Result<Option<(Self, super::OpenBoardForm)>, AppError> {
        if !self.config().allow_public_links {
            return Ok(None);
        }
        let Some(form) = self.store().open_board_form(token).await? else {
            return Ok(None);
        };
        let app = self
            .in_organization(&form.org_id)?
            .reaching(ContainerKinds::BOARDS);
        let form = super::OpenBoardForm {
            form_id: form.form_id,
            container_id: form.container_id,
        };
        Ok(Some((app, form)))
    }

    /// Tells, in each workspace the user is a member of in any organization, whoever
    /// follows it and sees the user that their name changed.
    pub(super) fn broadcast_person_change_in_background(&self, user_id: String) {
        let app = self.clone();
        self.spawn_background(async move {
            // Which of them a session opens is not asked: the name changed in all.
            let every = Making::with_password();
            let workspaces = match app.store().workspaces_of_user(&user_id, every).await {
                Ok(workspaces) => workspaces,
                Err(error) => {
                    tracing::error!(%error, user_id = %user_id, "reading the workspaces of a renamed user failed");
                    return;
                }
            };
            for workspace in workspaces {
                match app.in_organization(&workspace.org_id) {
                    Ok(s) => s.ws().broadcast_person_change(&workspace.id, &user_id).await,
                    Err(error) => tracing::error!(
                        %error,
                        user_id = %user_id,
                        org_id = %workspace.org_id,
                        "a renamed user's organization"
                    ),
                }
            }
        });
    }

    /// The application behind the wall of the organization the store named.
    pub(crate) fn in_organization(&self, org_id: &str) -> Result<Self, AppError> {
        // What the store answered is an identifier; one that is none is the server's
        // fault, not the request's.
        let tenant = Tenant::org(org_id).map_err(|error| {
            AppError::from(anyhow::Error::from(error))
                .context("the organization of a row as the store has it")
        })?;
        Ok(self.scoped(tenant))
    }

    /// [`App::kind_of_admitted`] asked behind the wall of `org_id`, the organization the
    /// store said an account just confirmed is of.
    ///
    /// # Errors
    ///
    /// Returns an internal error if `org_id` is no identifier.
    pub(super) async fn kind_of_admitted_in(
        &self,
        org_id: &str,
        container_id: Option<&str>,
    ) -> Result<Option<ContainerKind>, AppError> {
        Ok(self
            .in_organization(org_id)?
            .kind_of_admitted(container_id)
            .await)
    }

    /// [`App::welcome_member`] behind the wall of `org_id`, the organization the store
    /// said an account just confirmed came into as a member.
    pub(super) async fn welcome_member_in(
        &self,
        org_id: &str,
        user_id: &str,
        workspace_id: &str,
        device: &Device,
    ) {
        match self.in_organization(org_id) {
            Ok(within) => within.welcome_member(user_id, workspace_id, device).await,
            Err(error) => {
                tracing::warn!(user_id, %error, "a new member was not given their welcome board");
            }
        }
    }

    /// [`App::welcome_workspace`] behind the wall of `org_id`, for a newly founded
    /// shared organization workspace or personal space.
    pub(super) async fn welcome_workspace_in(
        &self,
        org_id: &str,
        user_id: &str,
        workspace_id: &str,
        org_kind: OrgKind,
        device: &Device,
    ) {
        match self.in_organization(org_id) {
            Ok(w) => {
                w.welcome_workspace(org_id, user_id, workspace_id, org_kind, device)
                    .await;
            }
            Err(error) => tracing::warn!(
                user_id,
                workspace_id,
                %error,
                "a workspace was not given its welcome board"
            ),
        }
    }

    /// Resolved trash retention days for `org_id` (server default when plans are off).
    pub(super) async fn trash_retention_in(&self, org_id: &str) -> Result<Option<u32>, AppError> {
        if self.store().entitlement_mode() == EntitlementMode::Off {
            return Ok(Some(self.config().trash_retention_days));
        }
        Ok(self
            .in_organization(org_id)?
            .entitlements()
            .await?
            .trash_retention_days)
    }

    /// Puts the connections of `session`, which gave its account the first password
    /// and has not shown it, out of the account's own space: the space takes a session
    /// that has shown the password from here on. What they follow of it ends and its
    /// rooms let them go; they stay open for what the session still opens, and for the
    /// space once the session gives the password (`App::confirm_session_password`).
    /// If the space cannot be read the connections are closed instead, and come back
    /// to be asked.
    pub(super) async fn shut_own_space_to(&self, session: &Session) {
        let shut = async {
            let workspaces = self
                .store()
                .workspaces_of_user(&session.user_id, session.into())
                .await?;
            for own in workspaces
                .iter()
                .filter(|workspace| workspace.kind == OrgKind::Personal)
            {
                let space = self.in_organization(&own.org_id)?;
                space
                    .ws()
                    .end_subscriptions_without_password(&own.id, &session.user_id);
                let scope = AccessScope::workspace(&own.id).of_user(&session.user_id);
                space.collab().recheck_access(&space, scope).await;
            }
            Ok::<(), AppError>(())
        };
        if let Err(error) = shut.await {
            tracing::warn!(%error, user_id = %session.user_id, "the own space was not shut to the session that set its password; its connections are closed");
            self.ws().close_session_unread(&session.id);
        }
    }
}

/// Whether one of `role` in a workspace reads its open containers besides those they
/// are on: who works there does, a guest does not.
pub(super) const fn public_containers_of(role: WorkspaceRole) -> PublicContainers {
    match role {
        WorkspaceRole::Guest => PublicContainers::Exclude,
        WorkspaceRole::Admin | WorkspaceRole::Member => PublicContainers::Include,
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::ContainerKinds;

    use super::AGENT_KINDS;

    /// An agent reaches boards, wikis and courses, and never a diary (personal-only)
    /// or a trip (session-only to protect paid geo proxy operations).
    #[test]
    fn an_agent_reaches_every_kind_of_container_but_a_diary() {
        assert!(AGENT_KINDS.intersection(ContainerKinds::DIARIES).is_empty());
        assert!(AGENT_KINDS.intersection(ContainerKinds::TRIPS).is_empty());
        let all = AGENT_KINDS
            .union(ContainerKinds::DIARIES)
            .union(ContainerKinds::TRIPS);
        assert_eq!(all, ContainerKinds::EVERY);
    }
}
