//! How much of a workspace a personal API token reaches once it is let in.
//!
//! A token reaches the kinds of [`AGENT_KINDS`](super::AGENT_KINDS) wherever it asks,
//! which trips are not: the routes of a trip send to a map service the operator pays
//! for. The trip tools of the MCP server send nothing there, and enter by a door of
//! their own ([`App::enter_workspace_for_trip_tools`]) that reaches trips alone, or,
//! where one tool tells of both, by one that opens on the two apart
//! ([`App::enter_workspace_and_its_trips`]). No door reaches a diary.

use std::time::Instant;

use fvoci_model::ContainerKinds;

use super::{AGENT_KINDS, Entered};
use crate::app::{App, Asker};
use crate::error::AppError;

impl App {
    /// As [`App::enter_workspace_as`], a token reaching the containers of
    /// `agent_kinds` and no other, however its handle is narrowed or scoped after.
    ///
    /// # Errors
    ///
    /// As [`App::enter_workspace_as`].
    pub(super) async fn enter_workspace_capped(
        &self,
        asker: Asker<'_>,
        workspace_id: &str,
        agent_kinds: ContainerKinds,
    ) -> Result<Option<Entered>, AppError> {
        let entered = self.enter_workspace_counted(asker, workspace_id).await?;
        Ok(entered.map(|entered| entered.capped_for(asker, agent_kinds)))
    }

    /// The workspace for `asker`, counted with the requests of the organization's other
    /// tokens if it is one, and not capped yet: for a door that caps it before it gives
    /// it on.
    async fn enter_workspace_counted(
        &self,
        asker: Asker<'_>,
        workspace_id: &str,
    ) -> Result<Option<Entered>, AppError> {
        let Some((app, access, read_after)) = self.admit_to_workspace(asker, workspace_id).await?
        else {
            return Ok(None);
        };
        if asker.delegation.is_some() {
            self.authenticator()
                .token_limits()
                .admit_organization(&access.org_id, Instant::now())?;
        }
        Ok(Some(Entered {
            app,
            role: access.workspace_role,
            org_role: access.org_role,
            kind: access.kind,
            read_after,
        }))
    }

    /// The workspace for a trip tool of the MCP server: a token let in as
    /// [`App::enter_workspace_as`] lets it in, and counted with the others, reaching
    /// trips and nothing else. For a token alone: `None` for a session, whose trips are
    /// behind the routes.
    ///
    /// # Errors
    ///
    /// As [`App::enter_workspace_as`].
    pub(crate) async fn enter_workspace_for_trip_tools(
        &self,
        asker: Asker<'_>,
        workspace_id: &str,
    ) -> Result<Option<Entered>, AppError> {
        if asker.delegation.is_none() {
            return Ok(None);
        }
        self.enter_workspace_capped(asker, workspace_id, ContainerKinds::TRIPS)
            .await
    }

    /// The workspace for a tool of the MCP server that tells of its trips beside the
    /// rest, one request let in once and counted once: as [`App::enter_workspace_as`]
    /// gives it, and as [`App::enter_workspace_for_trip_tools`] does. Neither of the two
    /// reaches what the other is for.
    ///
    /// # Errors
    ///
    /// As [`App::enter_workspace_as`].
    pub(crate) async fn enter_workspace_and_its_trips(
        &self,
        asker: Asker<'_>,
        workspace_id: &str,
    ) -> Result<Option<(Entered, Entered)>, AppError> {
        if asker.delegation.is_none() {
            return Ok(None);
        }
        let entered = self.enter_workspace_counted(asker, workspace_id).await?;
        Ok(entered.map(|entered| {
            let trips = entered.clone().capped_for(asker, ContainerKinds::TRIPS);
            (entered.capped_for(asker, AGENT_KINDS), trips)
        }))
    }
}

impl Entered {
    /// The same for `asker`: for a token, reaching the containers of `agent_kinds` and no
    /// other, and writing as its agent.
    fn capped_for(mut self, asker: Asker<'_>, agent_kinds: ContainerKinds) -> Self {
        if let Some(delegation) = asker.delegation {
            self.app = self.app.capped_to(agent_kinds).writing_for(delegation);
        }
        self
    }
}
