//! The courses of a workspace: listed, and a new one made.

use axum::body::Bytes;
use fvoci_model::{Container, ContainerKind, ContainerVisibility, MinimumRole};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::params::MemberWorkspaceId;
use super::super::contract::tag;
use super::super::workspace::InCourse;
use super::super::{ApiResult, created, decode_object, json_response};
use super::super::{Delegated, Read};
use crate::App;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_get_courses, handle_create_course))
}

fn default_course_minimum_role() -> MinimumRole {
    MinimumRole::Commenter
}

/// A course to make.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewCourse {
    /// Whether the course is `open`, for whoever works in the workspace to read and
    /// search without joining, and to join to enroll, or `private`, for whom it is
    /// shared with.
    visibility: ContainerVisibility,
    /// The role a user gets who joins the course. Left out, `commenter`.
    #[serde(default = "default_course_minimum_role")]
    minimum_role: MinimumRole,
    /// The course's title. Left out, empty.
    #[serde(default)]
    #[schema(max_length = 255)]
    title: String,
    /// The course's description. Left out, empty.
    #[serde(default)]
    #[schema(max_length = 2000)]
    description: String,
    /// The course's icon, usually one emoji. Left out, none.
    #[serde(default)]
    icon: String,
}

/// The courses of a workspace
///
/// The courses of the workspace that the user is a member of, and the workspace's open
/// courses; a guest of the workspace gets only the former, an administrator every course
/// of the workspace (the units of a private course they are no member of stay 404 to
/// them). Each is a container of the `kind` `course`. Oldest first. 404 unless the user
/// is a member of the workspace.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/courses",
    operation_id = "getCourses",
    tag = tag::COURSES,
    params(MemberWorkspaceId),
    responses((status = 200, description = "The courses.", body = Vec<Container>)),
)]
async fn handle_get_courses(Delegated(InCourse(ws), ..): Delegated<Read, InCourse>) -> ApiResult {
    let courses = ws
        .app
        .workspace_containers(&ws.caller.user_id, &ws.workspace_id, ws.role)
        .await?;
    Ok(json_response(&courses))
}

/// Make a course
///
/// The user becomes the course's admin, and the course is filed under the user's default
/// category, as a board is. Whoever works in the workspace makes courses in it; a guest
/// is refused (403). A member the request does not know is 400.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/courses",
    operation_id = "createCourse",
    tag = tag::COURSES,
    params(MemberWorkspaceId),
    request_body = NewCourse,
    responses((status = 201, description = "The course that was made.", body = Container)),
)]
async fn handle_create_course(InCourse(ws): InCourse, body: Bytes) -> ApiResult {
    ws.require_container_maker("access denied to create course")?;
    let NewCourse {
        visibility,
        minimum_role,
        title,
        description,
        icon,
    } = decode_object(&body)?;
    let course = Container {
        workspace_id: ws.workspace_id.clone(),
        visibility,
        kind: ContainerKind::Course,
        minimum_role,
        title,
        description,
        icon,
        ..Container::default()
    };
    let course = ws
        .app
        .create_container_with_admin(course, &ws.caller.user_id)
        .await?;
    Ok(created(&course))
}
