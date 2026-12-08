//! The entries of the catalogs of a workspace: listed a page at a time with their
//! filters, recorded, read, changed and deleted.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::catalog::{
    CatalogEntry, CatalogEntryCursor, CatalogEntryFilter, CatalogEntryPage, CreateCatalogEntry,
    DEFAULT_ENTRY_PAGE, MAX_ENTRY_PAGE, PatchCatalogEntry, filter_tag, parse_min_rating,
    parse_year, search_words,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::{CATALOG, InWorkerWorkspace, checked_id};
use crate::api::contract::params::{
    CatalogCursor, CatalogEntryId, CatalogFilterId, CatalogHasLocation, CatalogId, CatalogLimit,
    CatalogMinRating, CatalogSearch, CatalogTag, CatalogYear, WorkerWorkspaceId,
};
use crate::api::contract::tag;
use crate::api::query::QueryParams;
use crate::api::{ApiResult, created, decode_object, json_response, no_content};
use crate::app::App;
use crate::auth::now_millis;
use crate::error::AppError;

/// The entry a route is about is not there for the caller.
pub(super) const ENTRY: &str = "catalog entry";

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_list_catalog_entries,
            handle_create_catalog_entry
        ))
        .routes(routes!(
            handle_get_catalog_entry,
            handle_update_catalog_entry,
            handle_delete_catalog_entry
        ))
        .routes(routes!(handle_list_workspace_catalog_entries))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ListQuery {
    catalog_id: String,
    min_rating: String,
    tag: String,
    year: String,
    has_location: String,
    q: String,
    cursor: String,
    limit: String,
}

/// A query parameter, `None` where it is empty.
fn optional(text: &str) -> Option<&str> {
    (!text.is_empty()).then_some(text)
}

/// Result of parsing a list query: either a store filter, or an impossible tag filter
/// (such as `#` or whitespace) that matches zero entries without querying PostgreSQL.
enum ParsedFilter {
    Query(CatalogEntryFilter),
    Empty { catalog_id: Option<String> },
}

/// The filter a list asks for, each parameter checked.
fn filter_of(query: &ListQuery) -> Result<ParsedFilter, AppError> {
    let bad = |message: &str, parameter: &str| {
        AppError::bad_request(message.to_owned()).with_parameter(parameter)
    };
    let min_rating_half = optional(&query.min_rating)
        .map(|text| {
            parse_min_rating(text)
                .ok_or_else(|| bad("minRating is 0.5 to 5 in halves", "minRating"))
        })
        .transpose()?;
    let year = optional(&query.year)
        .map(|text| parse_year(text).ok_or_else(|| bad("year must be a year, YYYY", "year")))
        .transpose()?;
    let has_location = match query.has_location.as_str() {
        "" => None,
        "true" => Some(true),
        "false" => Some(false),
        _ => return Err(bad("hasLocation must be true or false", "hasLocation")),
    };
    let after = optional(&query.cursor)
        .map(|text| {
            text.parse::<CatalogEntryCursor>()
                .map_err(|_| bad("cursor is not one a page gave", "cursor"))
        })
        .transpose()?;
    let limit = match optional(&query.limit) {
        None => DEFAULT_ENTRY_PAGE,
        Some(text) => text
            .parse::<u32>()
            .ok()
            .filter(|limit| (1..=MAX_ENTRY_PAGE).contains(limit))
            .ok_or_else(|| bad("limit must be 1 to 500", "limit"))?,
    };
    let catalog_id = optional(&query.catalog_id).map(str::to_owned);
    let tag = match optional(&query.tag) {
        None => None,
        Some(text) if text.chars().any(char::is_control) => {
            return Err(bad("tag must not hold control characters", "tag"));
        }
        Some(text) => match filter_tag(text) {
            Some(tag) => Some(tag),
            None => return Ok(ParsedFilter::Empty { catalog_id }),
        },
    };
    Ok(ParsedFilter::Query(CatalogEntryFilter {
        catalog_id,
        min_rating_half,
        tag,
        year,
        has_location,
        words: search_words(&query.q),
        after,
        limit,
    }))
}

/// List the entries of a catalog
///
/// A page of the entries of the catalog, the newest day first (an entry without a day
/// after those with one, the newest recorded first), narrowed by every filter given: the
/// lowest rating, a tag, a year, whether on the map, and words (`q`) each in the title,
/// subtitle, one-line review, place name or region. `nextCursor` asks for the next page.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/catalogs/{catalogId}/entries",
    operation_id = "listCatalogEntries",
    tag = tag::CATALOGS,
    params(
        WorkerWorkspaceId,
        CatalogId,
        CatalogMinRating,
        CatalogTag,
        CatalogYear,
        CatalogHasLocation,
        CatalogSearch,
        CatalogCursor,
        CatalogLimit,
    ),
    responses((status = 200, description = "A page of the catalog's entries.", body = CatalogEntryPage)),
)]
async fn handle_list_catalog_entries(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<ListQuery>,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    if !query.catalog_id.is_empty() {
        return Err(AppError::bad_request("the catalog is the path's").with_parameter("catalogId"));
    }
    let parsed = filter_of(&query)?;
    // A catalog that is not there is 404, and not an empty page.
    ws.app.catalog(&ws.workspace_id, &catalog_id).await?;
    let page = match parsed {
        ParsedFilter::Empty { .. } => CatalogEntryPage {
            entries: Vec::new(),
            next_cursor: None,
        },
        ParsedFilter::Query(mut filter) => {
            filter.catalog_id = Some(catalog_id);
            ws.app.catalog_entries(&ws.workspace_id, &filter).await?
        }
    };
    Ok(json_response(&page))
}

/// List the entries of every catalog of a workspace
///
/// A page of the entries of every catalog of the workspace together, or of the one
/// `catalogId` names, as `listCatalogEntries` lists them: what the map of every place
/// and a search of the catalogs read.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/catalog-entries",
    operation_id = "listWorkspaceCatalogEntries",
    tag = tag::CATALOGS,
    params(
        WorkerWorkspaceId,
        CatalogFilterId,
        CatalogMinRating,
        CatalogTag,
        CatalogYear,
        CatalogHasLocation,
        CatalogSearch,
        CatalogCursor,
        CatalogLimit,
    ),
    responses((status = 200, description = "A page of the workspace's entries.", body = CatalogEntryPage)),
)]
async fn handle_list_workspace_catalog_entries(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    QueryParams(query): QueryParams<ListQuery>,
) -> ApiResult {
    let page = match filter_of(&query)? {
        ParsedFilter::Empty { catalog_id } => {
            if let Some(catalog_id) = &catalog_id {
                checked_id(catalog_id, CATALOG)?;
            }
            CatalogEntryPage {
                entries: Vec::new(),
                next_cursor: None,
            }
        }
        ParsedFilter::Query(filter) => {
            if let Some(catalog_id) = &filter.catalog_id {
                checked_id(catalog_id, CATALOG)?;
            }
            ws.app.catalog_entries(&ws.workspace_id, &filter).await?
        }
    };
    Ok(json_response(&page))
}

/// Record an entry in a catalog
///
/// Records an entry: a title (1 to 200 characters), and as the body gives them a
/// subtitle, a rating in half stars (`1` to `10`), a one-line review (at most 300
/// characters), notes (at most 10,000), the day it was experienced (`YYYY-MM-DD`), tags
/// (at most 10), and its place: `lat` and `lng`, or `locationText` (a Google or Apple
/// Maps link or coordinates, read offline), or else the coordinates of `mapsUrl`. A
/// catalog has at most 10,000 entries.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/catalogs/{catalogId}/entries",
    operation_id = "createCatalogEntry",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId),
    request_body = CreateCatalogEntry,
    responses((status = 201, description = "The entry recorded.", body = CatalogEntry)),
)]
async fn handle_create_catalog_entry(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    let request: CreateCatalogEntry = decode_object(&body)?;
    let draft = request.check()?;
    let entry = ws
        .app
        .create_catalog_entry(
            &ws.workspace_id,
            &catalog_id,
            &ws.caller.user_id,
            &draft,
            now_millis(),
        )
        .await?;
    Ok(created(&entry))
}

/// Read an entry of a catalog
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/catalogs/{catalogId}/entries/{entryId}",
    operation_id = "getCatalogEntry",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId, CatalogEntryId),
    responses((status = 200, description = "The entry.", body = CatalogEntry)),
)]
async fn handle_get_catalog_entry(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id, entry_id)): Path<(String, String, String)>,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    checked_id(&entry_id, ENTRY)?;
    let entry = ws
        .app
        .catalog_entry(&ws.workspace_id, &catalog_id, &entry_id)
        .await?;
    Ok(json_response(&entry))
}

/// Change an entry of a catalog
///
/// Changes what the body names of an entry; `null` takes a rating away, and `lat` and
/// `lng` both `null`, or `locationText` empty, take the place off the map. A new
/// `mapsUrl` with nothing else of the place moves it to the link's coordinates, where the
/// link has some. Any member who works in the workspace may.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/catalogs/{catalogId}/entries/{entryId}",
    operation_id = "updateCatalogEntry",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId, CatalogEntryId),
    request_body = PatchCatalogEntry,
    responses((status = 200, description = "The entry as changed.", body = CatalogEntry)),
)]
async fn handle_update_catalog_entry(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id, entry_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    checked_id(&entry_id, ENTRY)?;
    let patch: PatchCatalogEntry = decode_object(&body)?;
    let change = patch.check()?;
    let entry = ws
        .app
        .update_catalog_entry(
            &ws.workspace_id,
            &catalog_id,
            &entry_id,
            &ws.caller.user_id,
            &change,
            now_millis(),
        )
        .await?;
    Ok(json_response(&entry))
}

/// Delete an entry of a catalog
///
/// Deletes an entry for good, and gives its cover photo back to the organization's
/// storage. Who recorded it or an administrator of the workspace may; for anybody else
/// the entry is not there (404).
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/catalogs/{catalogId}/entries/{entryId}",
    operation_id = "deleteCatalogEntry",
    tag = tag::CATALOGS,
    params(WorkerWorkspaceId, CatalogId, CatalogEntryId),
    responses((status = 204, description = "The entry was deleted.")),
)]
async fn handle_delete_catalog_entry(
    InWorkerWorkspace(ws): InWorkerWorkspace,
    Path((_, catalog_id, entry_id)): Path<(String, String, String)>,
) -> ApiResult {
    checked_id(&catalog_id, CATALOG)?;
    checked_id(&entry_id, ENTRY)?;
    ws.app
        .delete_catalog_entry(&ws.workspace_id, &catalog_id, &entry_id, &ws.caller.user_id)
        .await?;
    Ok(no_content())
}
