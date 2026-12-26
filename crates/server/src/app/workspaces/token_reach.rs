//! How much of a workspace a personal API token reaches once it is let in.
//!
//! A token reaches the kinds of [`AGENT_KINDS`](super::AGENT_KINDS) wherever it asks,
//! which trips are not: the routes of a trip send to a map service the operator pays
//! for. The trip tools of the MCP server send nothing there, and enter by a door of
//! their own ([`App::enter_workspace_for_trip_tools`]) that reaches trips alone. No
//! door reaches a diary.

use std::time::Instant;

use fvoci_model::ContainerKinds;

use super::Entered;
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
        let Some((access, read_after)) = self.admit_to_workspace(asker, workspace_id).await? else {
            return Ok(None);
        };
        let mut app = self.in_organization(&access.org_id)?;
        if let Some(delegation) = asker.delegation {
            self.authenticator()
                .token_limits()
                .admit_organization(&access.org_id, Instant::now())?;
            app = app.capped_to(agent_kinds).writing_for(delegation);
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
}
