//! Google Maps' saved places brought into a catalog at once, read offline: no map
//! service hears of them, in a personal space as in a shared one.

use axum::extract::Multipart;
use axum::extract::multipart::MultipartRejection;
use axum::http::HeaderMap;
use fvoci_model::catalog::CatalogCategory;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::params::WorkerWorkspaceId;
use super::super::contract::tag;
use super::super::migrations::import_form::{self, body_limit, refuse_unread};
use super::super::{ApiResult, json_response};
use super::{CATALOG, InWorkerWorkspace, checked_id};
use crate::app::App;
use crate::app::import::coldstart::{CatalogPlacesImported, PLACES_MAX_BYTES};
use crate::error::AppError;

/// The text part naming the catalog the places go to.
const CATALOG_PART: &str = "catalogId";
/// The text part naming what a new catalog collects.
const CATEGORY_PART: &str = "category";

/// The route that takes a file of places, within its own limit.
pub(super) fn upload_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_import_catalog_places))
        .layer(body_limit(PLACES_MAX_BYTES))
}

/// The form of an import of saved places.
#[derive(Debug, ToSchema)]
#[schema(rename_all = "camelCase")]
#[expect(dead_code, reason = "describes the multipart upload body in OpenAPI")]
pub(crate) struct ImportCatalogPlacesForm {
    /// The Takeout file: `Saved Places.json` (`GeoJSON`) or a saved list's CSV.
    #[schema(value_type = String, format = Binary)]
    file: Vec<u8>,
    /// The catalog the places go to; without it, the workspace's catalog titled as the
    /// file (its name without `.json` or `.csv`), or a new one.
    #[schema(nullable = false)]
    catalog_id: Option<String>,
    /// What a new catalog collects (`other` unless given).
    #[schema(nullable = false)]
    category: Option<CatalogCategory>,
}

/// Import saved places from Google Maps
///
/// Records the places of a Google Takeout file (at most 16 MiB and 5,000 places) as
/// entries of a catalog: `Saved Places.json`, a `GeoJSON` `FeatureCollection` whose points
/// are `[lng, lat]`, or a saved list's CSV (`Title,Note,URL,Tags,Comment`), whose places
/// are read from their Google Maps links offline, as `parseCatalogLocation` reads them.
/// A place the catalog has already (the same title within about a meter) is counted in
/// `existing`, and one past the catalog's 10,000 entries in `overLimit`; one that is no
/// entry is skipped and said in `warnings`. Nothing is asked of any map service. A file
/// nested deeper than 32, or that is neither, is 422. A user runs one import at a time.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/catalogs/import-places",
    operation_id = "importCatalogPlaces",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId),
    request_body(content = ImportCatalogPlacesForm, content_type = "multipart/form-data"),
    responses((status = 200, description = "What the import did.", body = CatalogPlacesImported)),
)]
async fn handle_import_catalog_places(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    headers: HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> ApiResult {
    // The user's place is claimed before the file is read; one of the server's, once
    // it is here.
    let claim = match ws.app.claim_import(&ws.caller.user_id) {
        Ok(claim) => claim,
        Err(refused) => return Err(refuse_unread(&headers, multipart, refused).await),
    };
    let parts = [CATALOG_PART, CATEGORY_PART];
    let form = import_form::read(&headers, multipart, PLACES_MAX_BYTES, &parts).await?;
    let catalog_id = form
        .text(CATALOG_PART)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    if let Some(catalog_id) = &catalog_id {
        checked_id(catalog_id, CATALOG)?;
    }
    let category = match form.text(CATEGORY_PART).map(str::trim) {
        None | Some("") => CatalogCategory::Other,
        Some(text) => text.parse().map_err(|_| {
            AppError::bad_request("category must be a catalog's category")
                .with_parameter(CATEGORY_PART)
        })?,
    };
    let imported = ws
        .app
        .import_catalog_places(
            (&ws.workspace_id, &ws.caller.user_id),
            (&form.file_name, form.bytes),
            (catalog_id, category),
            claim,
        )
        .await?;
    Ok(json_response(&imported))
}
