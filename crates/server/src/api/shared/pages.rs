//! The pages of a shared wiki and the units of a shared course: the tree of each, and one of
//! them with its body.

use axum::extract::Path;
use fvoci_model::{ContainerKind, Page, PageNode, PersonProperties, Unit, UnitNode};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::params::{ContainerId, PageId, SharedReadToken, UnitId};
use super::super::contract::tag;
use super::super::query::QueryParams;
use super::super::{ApiResult, json_response};
use super::{InSharedContainer, SharedTokenQuery};
use crate::App;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_shared_page_tree))
        .routes(routes!(handle_get_shared_page))
        .routes(routes!(handle_get_shared_unit_tree))
        .routes(routes!(handle_get_shared_unit))
}

/// The pages of a shared wiki
///
/// What `getPageTree` gives of the wiki, read with its read token as `getSharedContainer`
/// is: every page without its body, naming nobody. By `order` as strings compare by
/// code unit, then by `id`. A board's or a course's token reads no pages (404).
#[utoipa::path(
    get,
    path = "/shared/{containerId}/pages",
    operation_id = "getSharedPageTree",
    tag = tag::PUBLIC_LINKS,
    params(ContainerId, SharedReadToken),
    security(()),
    responses((status = 200, description = "The pages.", body = Vec<PageNode>)),
)]
async fn handle_get_shared_page_tree(
    shared: InSharedContainer,
    QueryParams(_): QueryParams<SharedTokenQuery>,
) -> ApiResult {
    shared.require_kind(ContainerKind::Wiki)?;
    Ok(json_response(
        &shared.app.page_tree(&shared.container_id).await?,
    ))
}

/// A page of a shared wiki
///
/// What `getPage` gives of a page of the wiki, read with its read token as
/// `getSharedContainer` is. No page names a user: `createdBy` and `modifiedBy` are empty,
/// and so is the `userId` of every mention in its body. A reference in the body keeps
/// its `id` if it names a page of this wiki, and has an empty one for anything else: of
/// what is elsewhere in the workspace nothing is told, nor whether there is anything.
/// Its comments and its versions are not read by the link. A page of another wiki, one
/// in the trash, and a board's or a course's token are 404.
#[utoipa::path(
    get,
    path = "/shared/{containerId}/pages/{pageId}",
    operation_id = "getSharedPage",
    tag = tag::PUBLIC_LINKS,
    params(ContainerId, PageId, SharedReadToken),
    security(()),
    responses((status = 200, description = "The page.", body = Page)),
)]
async fn handle_get_shared_page(
    shared: InSharedContainer,
    Path((_, page_id)): Path<(String, String)>,
    QueryParams(_): QueryParams<SharedTokenQuery>,
) -> ApiResult {
    shared.require_kind(ContainerKind::Wiki)?;
    let mut page = shared.app.page_of(&shared.container_id, &page_id).await?;
    let shown = shared
        .app
        .pages_named_on(&shared.container_id, page.body.as_ref())
        .await?;
    // A wiki has no properties of people: the writers and the mentions are what name one.
    page.hide_people(&PersonProperties::default());
    page.clear_references_but(&shown);
    Ok(json_response(&Page::from(page)))
}

/// The chapters and units of a shared course
///
/// What `getUnitTree` gives of the course, read with its read token as
/// `getSharedContainer` is: every chapter and unit without its body, naming nobody. By
/// `order` as strings compare by code unit, then by `id`. A board's or a wiki's token
/// reads no units (404).
#[utoipa::path(
    get,
    path = "/shared/{containerId}/units",
    operation_id = "getSharedUnitTree",
    tag = tag::PUBLIC_LINKS,
    params(ContainerId, SharedReadToken),
    security(()),
    responses((status = 200, description = "The chapters and units.", body = Vec<UnitNode>)),
)]
async fn handle_get_shared_unit_tree(
    shared: InSharedContainer,
    QueryParams(_): QueryParams<SharedTokenQuery>,
) -> ApiResult {
    shared.require_kind(ContainerKind::Course)?;
    Ok(json_response(
        &shared.app.unit_tree(&shared.container_id).await?,
    ))
}

/// A unit of a shared course
///
/// What `getUnit` gives of a unit of the course, read with its read token as
/// `getSharedContainer` is. No unit names a user: `createdBy` and `modifiedBy` are
/// empty, and so is the `userId` of every mention in its body. A reference in the body
/// keeps its `id` if it names a unit of this course, and has an empty one for anything
/// else: of what is elsewhere in the workspace nothing is told, nor whether there is
/// anything. Its comments and its versions are not read by the link. A chapter, a unit
/// of another course, one in the trash, and a board's or wiki's token are 404.
#[utoipa::path(
    get,
    path = "/shared/{containerId}/units/{unitId}",
    operation_id = "getSharedUnit",
    tag = tag::PUBLIC_LINKS,
    params(ContainerId, UnitId, SharedReadToken),
    security(()),
    responses((status = 200, description = "The unit.", body = Unit)),
)]
async fn handle_get_shared_unit(
    shared: InSharedContainer,
    Path((_, unit_id)): Path<(String, String)>,
    QueryParams(_): QueryParams<SharedTokenQuery>,
) -> ApiResult {
    shared.require_kind(ContainerKind::Course)?;
    let mut unit = shared
        .app
        .content_unit_of(&shared.container_id, &unit_id)
        .await?;
    let shown = shared
        .app
        .units_named_on(&shared.container_id, unit.body.as_ref())
        .await?;
    // A course has no properties of people: the writers and the mentions are what name one.
    unit.hide_people(&PersonProperties::default());
    unit.clear_references_but(&shown);
    Ok(json_response(&Unit::from(unit)))
}
