//! How a tool enters a workspace for the token that calls it: as the routes do, or, for
//! a trip tool, by the door that reaches trips alone.

use std::sync::OnceLock;

use fvoci_model::{ApiTokenScope, ContainerKinds, OrgKind};

use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::error::AppError;

tokio::task_local! {
    /// Captures the shared-organization [`App`] entered during an active MCP `tools/call`
    /// so daily MCP activity is recorded only after the tool call succeeds (`Ok`) and
    /// never for personal spaces or failed calls.
    pub(super) static ENTERED_SHARED_ORG: OnceLock<App>;
}

/// The workspace `workspace_id` for `caller`, as `Delegated<N, W>` enters it for a
/// request: refused to a token whose scope does not cover `needs`, then entered as any
/// route under `/w/{workspaceId}` enters it (who is let in, and what a token reaches
/// of it, asked of `App::enter_workspace_as`), reaching the containers of `kinds`,
/// never more than the caller may (a token no diary).
///
/// Records the shared-organization [`App`] on the active MCP call scope when the entered
/// workspace belongs to an [`OrgKind::Shared`] organization so [`call`](super::call) marks daily MCP
/// activity after the tool succeeds. Personal spaces are never recorded.
///
/// # Errors
///
/// Returns 403 with the reason `token_scope_insufficient`, 404 unless the caller is a
/// member of the workspace that a token reaches, and the errors of
/// `App::enter_workspace_as`.
pub(in crate::api::mcp) async fn enter(
    app: &App,
    caller: &Caller,
    workspace_id: &str,
    needs: ApiTokenScope,
    kinds: ContainerKinds,
) -> Result<InWorkspace, AppError> {
    caller.require_scope(needs)?;
    let ws = InWorkspace::enter_as(app, caller.clone(), workspace_id.to_owned())
        .await?
        .reaching(kinds);
    note_shared(&ws);
    Ok(ws)
}

/// As [`enter`], for a trip tool: the workspace reaching its trips and nothing else,
/// which no token reaches in any other way (`InWorkspace::enter_for_trip_tools`).
///
/// # Errors
///
/// As [`enter`].
pub(in crate::api::mcp) async fn enter_trips(
    app: &App,
    caller: &Caller,
    workspace_id: &str,
    needs: ApiTokenScope,
) -> Result<InWorkspace, AppError> {
    caller.require_scope(needs)?;
    let ws =
        InWorkspace::enter_for_trip_tools(app, caller.clone(), workspace_id.to_owned()).await?;
    note_shared(&ws);
    Ok(ws)
}

/// As [`enter`] with `kinds`, and beside it as [`enter_trips`], for a tool that tells of
/// both: the two of one request, which is counted once (`InWorkspace::enter_with_trips`).
///
/// # Errors
///
/// As [`enter`].
pub(in crate::api::mcp) async fn enter_with_trips(
    app: &App,
    caller: &Caller,
    workspace_id: &str,
    needs: ApiTokenScope,
    kinds: ContainerKinds,
) -> Result<(InWorkspace, InWorkspace), AppError> {
    caller.require_scope(needs)?;
    let (ws, trips) =
        InWorkspace::enter_with_trips(app, caller.clone(), workspace_id.to_owned()).await?;
    let ws = ws.reaching(kinds);
    note_shared(&ws);
    Ok((ws, trips))
}

/// Keeps the application of `ws` for [`call`](super::call) where people work in it
/// together.
fn note_shared(ws: &InWorkspace) {
    if ws.kind == OrgKind::Shared
        && let Err(error) = ENTERED_SHARED_ORG.try_with(|slot| {
            slot.get_or_init(|| ws.app.clone());
        })
    {
        tracing::debug!(%error, "MCP workspace entered outside a tool call scope");
    }
}
