//! A member's way into a workspace and what is read of workspaces. None of these names
//! an organization for a handle: who is let in, and as which organization, is the
//! parent's to say (`App::admit_to_workspace`, `App::in_organization`).

use std::collections::HashSet;

use fvoci_model::{Container, Session, UserWorkspace, Workspace, WorkspaceRole};

use super::super::{App, Asker, as_managed};
use super::{AGENT_KINDS, Entered, public_containers_of};
use crate::error::{AppError, OrMissing, Reason};

impl App {
    /// Lets a member into a workspace; `None` unless the session's user is a member of
    /// it, whether it exists or not.
    ///
    /// # Errors
    ///
    /// Returns 401 for a member whose session does not open the workspace: with the
    /// reason `sso_required` where its organization takes only sessions made through
    /// its provider, and `password_sign_in_required` for the user's own space, of an
    /// account that has a password, asked of a session made through a provider that
    /// has not confirmed the password (`sso::require_session_opens`); and the
    /// store's error if the membership cannot be read: that is no "not a member".
    pub async fn enter_workspace(
        &self,
        session: &Session,
        workspace_id: &str,
    ) -> Result<Option<Entered>, AppError> {
        self.enter_workspace_as(session.into(), workspace_id).await
    }

    /// As [`Self::enter_workspace`], for who is known by their user and the provider
    /// their session was made through: a request by its session, a websocket
    /// connection by what it kept of the session its handshake came with, an agent by
    /// a personal API token ([`Asker::delegation`]).
    ///
    /// A token is let in only where its owner works (a member, no guest) and that it
    /// names: a workspace of an organization it was given, or the owner's own space if
    /// it was given that. It is asked as the session that made it would be; and of an
    /// organization that takes only sessions made through its provider, whether that
    /// organization gives its workspaces to tokens. What it is let into reaches no
    /// diary ([`App::capped_to`]), and its requests there are counted with those of the
    /// organization's other tokens.
    ///
    /// # Errors
    ///
    /// As [`Self::enter_workspace`]; for a token, 403 with the reason
    /// `api_tokens_disallowed` where its organization gives its workspaces to none, and
    /// 429 with the reason `token_rate_limited` where the organization's tokens sent as
    /// many requests as they may this minute.
    pub async fn enter_workspace_as(
        &self,
        asker: Asker<'_>,
        workspace_id: &str,
    ) -> Result<Option<Entered>, AppError> {
        self.enter_workspace_capped(asker, workspace_id, AGENT_KINDS)
            .await
    }

    /// The workspaces the user of `asker` is a member of that it is let into, in the
    /// order of [`Store::workspaces_of_user`]: for a token, those it names and its
    /// owner still works in (and the owner's own space if it was given that), of the
    /// organizations that give their workspaces to tokens; for a session, those it
    /// opens. A workspace it is not let into is left out without a word of why, as a
    /// workspace that is not there; nothing is counted against the limits of tokens.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    ///
    /// [`Store::workspaces_of_user`]: fvoci_store::Store::workspaces_of_user
    pub async fn workspaces_let_in(
        &self,
        asker: Asker<'_>,
    ) -> Result<Vec<UserWorkspace>, AppError> {
        let workspaces = self.apply_workspace_retention(
            self.store()
                .workspaces_of_user(asker.user_id, asker.making)
                .await?,
        );
        let mut let_in = Vec::with_capacity(workspaces.len());
        for workspace in workspaces {
            match self.admit_to_workspace(asker, &workspace.id).await {
                Ok(Some(_)) => let_in.push(workspace),
                Ok(None) => {}
                Err(e) if is_session_refusal(&e) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(let_in)
    }

    /// [`Self::enter_workspace_as`], mapping session-gated refusals (`sso_required` and
    /// `password_sign_in_required`) to `Ok(None)` while propagating real store failures.
    pub(crate) async fn enter_workspace_quietly(
        &self,
        asker: Asker<'_>,
        workspace_id: &str,
    ) -> Result<Option<Entered>, AppError> {
        match self.enter_workspace_as(asker, workspace_id).await {
            Err(error)
                if matches!(
                    error.reason(),
                    Some(Reason::SsoRequired | Reason::PasswordSignInRequired)
                ) =>
            {
                Ok(None)
            }
            other => other,
        }
    }

    /// Whether the user works in the workspace: a member of the workspace who is no guest.
    /// This is what the routes that name a workspace in their body or query, and not under
    /// `/w/{workspaceId}`, ask before anything else; for anybody else the workspace is not
    /// there. The routes under a workspace ask it of their path (`InWorkspace::require_no_guest`).
    ///
    /// A guest of a workspace is on the boards they were invited to and reaches those
    /// by their board; what a member of the workspace may do (see its boards, make one,
    /// join an open one) a guest may not, until the roles of a workspace say more
    /// (`WorkspaceAccess::works_there`).
    ///
    /// # Errors
    ///
    /// Returns the store's error if the membership cannot be read: that is no "no".
    pub async fn works_in_workspace(
        &self,
        user_id: &str,
        workspace_id: &str,
    ) -> Result<bool, AppError> {
        Ok(self.actor(user_id, workspace_id).await?.works_there())
    }

    /// The workspaces the session's user is a member of, in every organization: oldest
    /// first. Closed workspaces list `sso_required` or `password_required`.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn workspaces_of_user(
        &self,
        session: &Session,
    ) -> Result<Vec<UserWorkspace>, AppError> {
        let workspaces = self
            .store()
            .workspaces_of_user(&session.user_id, session.into())
            .await?;
        Ok(self.apply_workspace_retention(workspaces))
    }

    /// The boards of a workspace as the user lists them, of the kinds the handle reaches
    /// ([`App::reaching`]): an administrator of the workspace every one of it, those they
    /// do not read without their description and properties ([`as_managed`]); whoever
    /// else those they are a member of and the open ones
    /// ([`App::readable_workspace_containers`]). Templates are left out. Oldest first.
    ///
    /// The handle is the one a member entered the workspace with
    /// ([`App::enter_workspace`]).
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn workspace_containers(
        &self,
        user_id: &str,
        workspace_id: &str,
        role: WorkspaceRole,
    ) -> Result<Vec<Container>, AppError> {
        let readable = self
            .readable_workspace_containers(user_id, workspace_id, role)
            .await?;
        if role != WorkspaceRole::Admin {
            return Ok(readable);
        }
        // What the administrator does not read is listed as who only manages it sees it.
        let read: HashSet<String> = readable.into_iter().map(|container| container.id).collect();
        let every = self
            .store()
            .get_containers_of_workspace(workspace_id, self.kinds())
            .await?;
        Ok(every
            .into_iter()
            .map(|c| {
                if read.contains(&c.id) {
                    c
                } else {
                    as_managed(c)
                }
            })
            .collect())
    }

    /// The boards of a workspace that the user is a member of and, unless the user is a
    /// guest of the workspace, its open boards, of the kinds the handle reaches: what an
    /// archive of the workspace holds for the user. Templates are left out. Oldest first.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn readable_workspace_containers(
        &self,
        user_id: &str,
        workspace_id: &str,
        role: WorkspaceRole,
    ) -> Result<Vec<Container>, AppError> {
        self.containers_for_user_and_workspace(user_id, workspace_id, public_containers_of(role))
            .await
    }

    /// Returns the workspace with the given identifier.
    ///
    /// # Errors
    ///
    /// Returns a 404 if there is no such workspace, and the store's error if the query fails.
    pub async fn workspace(&self, workspace_id: &str) -> Result<Workspace, AppError> {
        self.store()
            .get_workspace(workspace_id)
            .await
            .or_missing("workspace")
    }

    /// Returns every workspace, oldest first.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn workspaces(&self) -> Result<Vec<Workspace>, AppError> {
        Ok(self.store().get_workspaces().await?)
    }
}

/// Whether `error` is a per-workspace session/token admission refusal.
fn is_session_refusal(error: &AppError) -> bool {
    matches!(
        error.reason(),
        Some(Reason::SsoRequired | Reason::PasswordSignInRequired | Reason::ApiTokensDisallowed)
    )
}
