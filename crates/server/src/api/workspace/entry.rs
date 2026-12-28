//! The ways into a workspace for a caller who is known already, without an extractor:
//! the one every route takes, and the one of the MCP server's trip tools.

use fvoci_model::ContainerKinds;

use super::{InWorkspace, workspace_not_found};
use crate::app::{App, Caller, Entered};
use crate::error::AppError;
use crate::permissions::Actor;

impl InWorkspace {
    /// The workspace for the caller, as the extractor finds it: for a route that looks
    /// at something of the request (its body, its query) before it asks whether the
    /// workspace is there.
    ///
    /// # Errors
    ///
    /// Returns 404 unless the user is a member of the workspace (and, for a token, one
    /// it reaches), and the errors of `App::enter_workspace_as`.
    pub(crate) async fn enter_as(
        app: &App,
        caller: Caller,
        workspace_id: String,
    ) -> Result<Self, AppError> {
        let entered = app
            .enter_workspace_as(caller.asker(), &workspace_id)
            .await?
            .ok_or_else(workspace_not_found)?;
        // What a route under a workspace is about is a board's, unless its extractor
        // says otherwise (`InWiki`, `InContainer`).
        Ok(Self::of(entered, caller, workspace_id).reaching(ContainerKinds::BOARDS))
    }

    /// The workspace for a trip tool of the MCP server, reaching its trips and nothing
    /// else: the one door by which a personal API token reaches a trip. No route takes
    /// it, as those of a trip may ask the map service (`App::enter_workspace_for_trip_tools`).
    ///
    /// # Errors
    ///
    /// Returns 404 unless the caller is a token that reaches the workspace, and the
    /// errors of `App::enter_workspace_as`.
    pub(crate) async fn enter_for_trip_tools(
        app: &App,
        caller: Caller,
        workspace_id: String,
    ) -> Result<Self, AppError> {
        let entered = app
            .enter_workspace_for_trip_tools(caller.asker(), &workspace_id)
            .await?
            .ok_or_else(workspace_not_found)?;
        Ok(Self::of(entered, caller, workspace_id).reaching(ContainerKinds::TRIPS))
    }

    /// The workspace for a tool of the MCP server that tells of its trips beside the rest,
    /// let in once: as [`InWorkspace::enter_as`] enters it, and as
    /// [`InWorkspace::enter_for_trip_tools`] does.
    ///
    /// # Errors
    ///
    /// As [`InWorkspace::enter_for_trip_tools`].
    pub(crate) async fn enter_with_trips(
        app: &App,
        caller: Caller,
        workspace_id: String,
    ) -> Result<(Self, Self), AppError> {
        let (entered, trips) = app
            .enter_workspace_and_its_trips(caller.asker(), &workspace_id)
            .await?
            .ok_or_else(workspace_not_found)?;
        Ok((
            Self::of(entered, caller.clone(), workspace_id.clone())
                .reaching(ContainerKinds::BOARDS),
            Self::of(trips, caller, workspace_id).reaching(ContainerKinds::TRIPS),
        ))
    }

    /// The workspace `entered` for `caller`, its handle narrowed to that workspace.
    fn of(entered: Entered, caller: Caller, workspace_id: String) -> Self {
        let Entered {
            app,
            role,
            org_role,
            kind,
            read_after,
        } = entered;
        app.note_organization();
        let actor = Actor {
            org: org_role,
            workspace: Some(role),
        };
        Self {
            app: app.in_workspace_with_actor(&workspace_id, &caller.user_id, (actor, read_after)),
            caller,
            workspace_id,
            role,
            org_role,
            kind,
        }
    }
}
