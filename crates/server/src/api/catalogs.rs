//! The taste and place catalogs of a workspace, under `/w/{workspaceId}/catalogs`: the
//! collections, their entries ([`entries`]), the entries' cover photos ([`cover`]), and
//! the recap of a year, and saved places imported at once ([`places`]).
//!
//! Every route is for a session of a member who works in the workspace: a guest, and a
//! token, are answered as for a workspace that is not there (404), before any body is
//! read. Nothing here is sent anywhere: a place is read offline from a pasted map link,
//! and no webhook, AI or map service hears of a catalog.

mod cover;
mod entries;
mod places;

use axum::body::Bytes;
use axum::extract::{FromRequestParts, Path};
use axum::http::request::Parts;
use fvoci_model::catalog::{
    Catalog, CatalogRecap, CreateCatalog, ParseCatalogLocation, PatchCatalog, clean_url_label,
    parse_year,
};
use fvoci_model::{RefusalReason, Refusals, TripParsedLocation, is_id, parse_location_text};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{CatalogFilterId, CatalogId, CatalogYear, WorkerWorkspaceId};
use super::contract::tag;
use super::query::QueryParams;
use super::workspace::InWorkspace;
use super::{ApiResult, created, decode_object, json_response, no_content};
use crate::app::App;
use crate::auth::now_millis;
use crate::error::AppError;

/// The catalog a route is about is not there for the caller.
const CATALOG: &str = "catalog";

/// The routes that take JSON.
pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_catalogs, handle_create_catalog))
        .routes(routes!(
            handle_get_catalog,
            handle_update_catalog,
            handle_delete_catalog
        ))
        .routes(routes!(handle_get_catalog_recap))
        .routes(routes!(handle_get_workspace_catalog_recap))
        .routes(routes!(handle_parse_catalog_location))
        .merge(entries::routes())
        .merge(cover::read_routes())
}

/// The routes that take a photo, outside the limit of a JSON body.
pub(super) fn upload_routes() -> OpenApiRouter<App> {
    cover::upload_routes().merge(places::upload_routes())
}

/// The workspace for a member who works in it: a guest is rejected (404) during
/// request-parts extraction, before any request body is buffered.
pub(super) struct InWorkerWorkspace(pub(super) InWorkspace);

impl FromRequestParts<App> for InWorkerWorkspace {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
        let ws = InWorkspace::from_request_parts(parts, app).await?;
        Ok(Self(ws.require_no_guest()?))
    }
}

/// A path identifier that names nothing is answered as one of nothing.
pub(super) fn checked_id(id: &str, what: &str) -> Result<(), AppError> {
    if is_id(id) {
        Ok(())
    } else {
        Err(AppError::not_found(what))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RecapQuery {
    year: String,
    catalog_id: String,
}

/// The year a recap asks for, or all time.
fn recap_year(text: &str) -> Result<Option<i32>, AppError> {
    if text.is_empty() {
        return Ok(None);
    }
    parse_year(text).map(Some).ok_or_else(|| {
        AppError::bad_request("year must be a year, YYYY, from 1900").with_parameter("year")
    })
}

/// List the catalogs of a workspace
///
/// The catalogs of the workspace by `sortOrder`, then the oldest first, each with how
/// many entries it has and how many of them are on the map.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/catalogs",
    operation_id = "listCatalogs",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId),
    responses((status = 200, description = "The catalogs of the workspace.", body = Vec<Catalog>)),
)]
async fn handle_list_catalogs(InWorkerWorkspace(ws): InWorkerWorkspace) -> ApiResult {
    let catalogs = ws.app.list_catalogs(&ws.workspace_id).await?;
    Ok(json_response(&catalogs))
}

/// Make a catalog
///
/// Makes a catalog in the workspace, last in its order: a title (1 to 100 characters), a
/// category (`dining`, `cafe_drink`, `book`, `film`, `exhibition` or `other`), an icon
/// (an emoji, at most 16 characters) and a description (at most 1,000). A workspace has
/// at most 50 catalogs: one more is refused (400 at `title`).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/catalogs",
    operation_id = "createCatalog",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId),
    request_body = CreateCatalog,
    responses((status = 201, description = "The catalog made.", body = Catalog)),
)]
async fn handle_create_catalog(InWorkerWorkspace(ws): InWorkerWorkspace, body: Bytes) -> ApiResult {
    let request: CreateCatalog = decode_object(&body)?;
    let new = request.check()?;
    let catalog = ws
        .app
        .create_catalog(&ws.workspace_id, &ws.caller.user_id, &new, now_millis())
        .await?;
    Ok(created(&catalog))
}

/// Read a catalog
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/catalogs/{catalogId}",
    operation_id = "getCatalog",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId),
    responses((status = 200, description = "The catalog.", body = Catalog)),
)]
async fn handle_get_catalog(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id)): Path<(String, String)>,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    let catalog = ws.app.catalog(&ws.workspace_id, &catalog_id).await?;
    Ok(json_response(&catalog))
}

/// Change a catalog
///
/// Changes what the body names of a catalog: its title, category, icon, description and
/// place in the order (`sortOrder`). Any member who works in the workspace may.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/catalogs/{catalogId}",
    operation_id = "updateCatalog",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId),
    request_body = PatchCatalog,
    responses((status = 200, description = "The catalog as changed.", body = Catalog)),
)]
async fn handle_update_catalog(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    let patch: PatchCatalog = decode_object(&body)?;
    let change = patch.check()?;
    let catalog = ws
        .app
        .update_catalog(
            &ws.workspace_id,
            &catalog_id,
            &ws.caller.user_id,
            &change,
            now_millis(),
        )
        .await?;
    Ok(json_response(&catalog))
}

/// Delete a catalog
///
/// Deletes a catalog and every entry of it, for good; their cover photos are given back
/// to the organization's storage. Its maker or an administrator of the workspace may; for
/// anybody else the catalog is not there (404).
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/catalogs/{catalogId}",
    operation_id = "deleteCatalog",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId),
    responses((status = 204, description = "The catalog was deleted.")),
)]
async fn handle_delete_catalog(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id)): Path<(String, String)>,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    ws.app
        .delete_catalog(&ws.workspace_id, &catalog_id, &ws.caller.user_id)
        .await?;
    Ok(no_content())
}

/// Recap a catalog
///
/// What a catalog holds for a year (`year`) or for all time, counted by the server: how
/// many entries, on the map, rated and with a photo; the mean rating and how many have
/// each; the five best rated; the countries and regions most are in; and how many fall in
/// each month.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/catalogs/{catalogId}/recap",
    operation_id = "getCatalogRecap",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId, CatalogYear),
    responses((status = 200, description = "The recap.", body = CatalogRecap)),
)]
async fn handle_get_catalog_recap(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<RecapQuery>,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    if !query.catalog_id.is_empty() {
        return Err(AppError::bad_request("the catalog is the path's").with_parameter("catalogId"));
    }
    let year = recap_year(&query.year)?;
    let recap = ws
        .app
        .catalog_recap(&ws.workspace_id, Some(&catalog_id), year)
        .await?;
    Ok(json_response(&recap))
}

/// Recap every catalog of a workspace
///
/// The recap of `getCatalogRecap` for the entries of every catalog of the workspace
/// together, or of the one `catalogId` names.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/catalog-recap",
    operation_id = "getWorkspaceCatalogRecap",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogYear, CatalogFilterId),
    responses((status = 200, description = "The recap.", body = CatalogRecap)),
)]
async fn handle_get_workspace_catalog_recap(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    QueryParams(query): QueryParams<RecapQuery>,
) -> ApiResult {
    let year = recap_year(&query.year)?;
    let catalog_id = (!query.catalog_id.is_empty()).then_some(query.catalog_id.as_str());
    if let Some(catalog_id) = catalog_id {
        checked_id(catalog_id, CATALOG)?;
    }
    let recap = ws
        .app
        .catalog_recap(&ws.workspace_id, catalog_id, year)
        .await?;
    Ok(json_response(&recap))
}

/// Read a place from a map link or coordinates (offline)
///
/// Reads `(lat, lng)` and a label from a Google Maps or Apple Maps link, decimal
/// coordinates, or degrees, minutes and seconds, without asking any map service: a short
/// link that only a redirect would resolve names no place (400 at `text`).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/catalog-location/parse",
    operation_id = "parseCatalogLocation",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId),
    request_body = ParseCatalogLocation,
    responses((status = 200, description = "The place read.", body = TripParsedLocation)),
)]
async fn handle_parse_catalog_location(
    InWorkerWorkspace(_ws): InWorkerWorkspace,
    body: Bytes,
) -> ApiResult {
    let request: ParseCatalogLocation = decode_object(&body)?;
    let text = request.check()?;
    let mut parsed = parse_location_text(text).ok_or_else(|| {
        let mut refused = Refusals::new();
        refused.refuse(
            "text",
            RefusalReason::InvalidFormat,
            "names no place: paste a Google or Apple Maps link, or coordinates",
        );
        AppError::from(refused)
    })?;
    parsed.label = parsed.label.as_deref().and_then(clean_url_label);
    Ok(json_response(&parsed))
}
