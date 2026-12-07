//! Listing the template boards of a workspace.

use axum::body::Bytes;
use axum::http::HeaderMap;
use fvoci_model::starter_template::{CreateStarterTemplateRequest, StarterTemplateCreated};
use fvoci_model::{Container, ContainerKinds, ContainerVisibility, Problem};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::body::decode_object;
use super::contract::params::{AcceptLanguage, WorkspaceId};
use super::contract::tag;

use super::workspace::InWorkspace;
use super::{ApiResult, accept_language, created, json_response};
use crate::app::{App, as_managed};

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_templates))
        .routes(routes!(handle_create_starter_template))
}

/// The templates of a workspace
///
/// The workspace's template boards the user may see, then the built-in templates, which
/// every workspace is offered. Each of the two oldest first.
///
/// The built-in templates are written in several languages (`templateLanguage` among a
/// board's `properties`), and those of one are listed: the language of the user's
/// settings; where that is left to the device, or is one the templates are not written
/// in, the one `Accept-Language` prefers; failing both, English.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/templates",
    operation_id = "getTemplates",
    tag = tag::CONTAINERS,
    params(WorkspaceId, AcceptLanguage),
    responses((status = 200, description = "The templates.", body = Vec<Container>)),
)]
async fn handle_get_templates(ws: InWorkspace, headers: HeaderMap) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let app = &ws
        .app
        .clone()
        .reaching(ContainerKinds::BOARDS.union(ContainerKinds::COURSES));
    let (user_id, workspace_id) = (ws.caller.user_id.as_str(), &ws.workspace_id);
    let containers = app
        .template_boards(workspace_id, user_id, ws.role, accept_language(&headers))
        .await?;
    let mut results: Vec<Container> = Vec::with_capacity(containers.len());
    for container in containers {
        // Whole to who reads it; to the workspace's administrators who only manage it,
        // its name, as getContainer gives it (`as_managed`).
        let grant = app.container_grant(user_id, &container.id).await?;
        if grant.reads() {
            results.push(container);
        } else if grant.manages_only() {
            results.push(as_managed(container));
        }
    }
    tracing::debug!(
        workspace_id,
        containers_count = results.len(),
        "GetTemplates"
    );
    Ok(json_response(&results))
}

/// Create an atomic 1-click starter template kit (`EDU`, `IRB`, `TEAM`)
///
/// Materializes a multi-container workspace starter kit (`edu_lab_seminar`,
/// `irb_recruitment`, or `team_project`) in a single atomic transaction, localized to the
/// caller's language (`ko`/`en`). `irb_recruitment` includes a non-PII screening board and
/// preconfigured immutable-consent intake form (`board_form_consents` + `409 consent_changed`)
/// and requires a shared organization workspace.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/starter-templates",
    operation_id = "createStarterTemplate",
    tag = tag::CONTAINERS,
    params(WorkspaceId, AcceptLanguage),
    request_body = CreateStarterTemplateRequest,
    responses(
        (status = 201, description = "The created starter template containers and optional intake form.", body = StarterTemplateCreated),
        (status = 403, description = "IRB starter template requested inside a personal space.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn handle_create_starter_template(
    ws: InWorkspace,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let request: CreateStarterTemplateRequest = decode_object(&body)?;
    let visibility = request.visibility.unwrap_or(ContainerVisibility::Private);
    let app = ws
        .app
        .clone()
        .reaching(ContainerKinds::BOARDS.union(ContainerKinds::WIKIS));
    let result = app
        .create_starter_template(
            &ws.workspace_id,
            ws.kind,
            &ws.caller.user_id,
            request.preset,
            visibility,
            accept_language(&headers),
        )
        .await?;
    Ok(created(&result))
}
