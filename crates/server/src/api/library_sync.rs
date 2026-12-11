//! Zotero library incremental metadata and PDF annotation sync endpoints, workspace
//! annotation reads, and least-privilege card-picker search for `library_sync` device tokens.
//! The plugin itself is downloaded beside the API ([`zotero_downloads`]).

pub(crate) mod zotero_downloads;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::middleware::from_fn_with_state;
use fvoci_model::dav::DavTokenScope;
use fvoci_model::dav::library_item::{ZoteroItemKey, ZoteroLibraryId};
use fvoci_model::dav::library_sync::{
    LIBRARY_SYNC_LIST_DEFAULT_LIMIT, LIBRARY_SYNC_LIST_MAX_LIMIT, LibraryAnnotationsPage,
    LibrarySyncBatch, LibrarySyncCardsResponse, LibrarySyncCursor, LibrarySyncResult,
    LibrarySyncWorkspacesResponse, OwnerAnnotationCursor, SyncedLibraryItemCursor,
    SyncedLibraryItemsPage, WorkspaceAnnotationCursor,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{
    ContentText, LibraryIdParam, LibraryItemKeyParam, LibrarySyncAfter, LibrarySyncCardsLimit,
    LibrarySyncListLimit, LibrarySyncWorkspaceId, OptionalLibraryIdParam, WorkerWorkspaceId,
};
use super::contract::tag;
use super::limits::{BodyLimit, SessionBodyLimit, limit_session_request_body};
use super::query::{QueryParams, int_param};
use super::workspace::InWorkspace;
use super::{ApiResult, decode_object, json_response};
use crate::app::App;
use crate::app::dav::VerifiedDavToken;
use crate::app::dav::library_sync::{
    LIBRARY_SYNC_CARDS_DEFAULT_LIMIT, LIBRARY_SYNC_CARDS_MAX_LIMIT,
};
use crate::client_address::ClientAddress;
use crate::error::AppError;
use crate::http_credentials::bearer_token;

/// Maximum JSON request body accepted by `POST /api/v1/library/sync` (4 MiB).
const BODY_LIMIT: BodyLimit = BodyLimit(4 * 1024 * 1024);

/// Routes authenticated exclusively by a `fvoci_dav_…` device token carrying the
/// `library_sync` scope (`Authorization: Bearer fvoci_dav_…`; browser cookies are never read),
/// their bodies bounded by [`bounded`].
pub(super) fn device_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_cursor))
        .routes(routes!(handle_list_workspaces))
        .routes(routes!(handle_sync_batch))
        .routes(routes!(handle_list_synced_items))
        .routes(routes!(handle_list_my_annotations))
        .routes(routes!(handle_search_sync_cards))
}

/// The device routes behind the bound of the JSON routes, `json`, with their own limit
/// ([`BODY_LIMIT`]): a body that passes 64 KiB takes a permit of the token's user as it
/// does, as one of a session would, and keeps its pace (`large_bodies`).
pub(super) fn bounded(routes: OpenApiRouter<App>, json: &SessionBodyLimit) -> Router<App> {
    let limit = SessionBodyLimit {
        limit: BODY_LIMIT,
        ..json.clone()
    };
    Router::from(routes).layer(from_fn_with_state(limit, limit_session_request_body))
}

/// Session-authenticated workspace library annotation routes behind `InWorkspace`.
pub(super) fn workspace_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_list_workspace_annotations))
}

/// Extractor authenticating `Authorization: Bearer fvoci_dav_…` with
/// [`DavTokenScope::LibrarySync`] via 25A's [`App::verify_dav_token`].
#[derive(Debug)]
struct LibrarySyncToken(VerifiedDavToken);

impl FromRequestParts<App> for LibrarySyncToken {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Self::Rejection> {
        let Some(raw) = bearer_token(&parts.headers) else {
            return Err(AppError::unauthorized(
                "a library_sync device token is required",
            ));
        };
        let address = parts
            .extensions
            .get::<ClientAddress>()
            .and_then(|ClientAddress(ip)| *ip);
        let verified = app
            .verify_dav_token(raw, DavTokenScope::LibrarySync, address)
            .await?;
        Ok(Self(verified))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct LibraryQuery {
    library_id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct LibraryItemsQuery {
    library_id: String,
    limit: String,
    after: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct OwnerAnnotationsQuery {
    library_id: String,
    item_key: String,
    limit: String,
    after: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct WorkspaceAnnotationsQuery {
    library_id: String,
    item_key: String,
    limit: String,
    after: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct SyncCardSearchQuery {
    q: String,
    limit: String,
}

fn parse_required_library_id(raw: &str) -> Result<ZoteroLibraryId, AppError> {
    raw.trim()
        .parse::<ZoteroLibraryId>()
        .map_err(|err| AppError::bad_request(err).with_parameter("libraryId"))
}

fn parse_optional_library_id(raw: &str) -> Result<Option<ZoteroLibraryId>, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    parse_required_library_id(trimmed).map(Some)
}

fn parse_optional_item_key(raw: &str) -> Result<Option<ZoteroItemKey>, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    ZoteroItemKey::parse(trimmed)
        .map(Some)
        .map_err(|err| AppError::bad_request(err).with_parameter("itemKey"))
}

fn parse_list_limit(raw: &str) -> Result<u32, AppError> {
    let parsed = int_param(raw, "limit", i64::from(LIBRARY_SYNC_LIST_DEFAULT_LIMIT))?;
    if !(1..=i64::from(LIBRARY_SYNC_LIST_MAX_LIMIT)).contains(&parsed) {
        return Err(AppError::bad_request(format!(
            "limit must be between 1 and {LIBRARY_SYNC_LIST_MAX_LIMIT}"
        ))
        .with_parameter("limit"));
    }
    Ok(u32::try_from(parsed).unwrap_or(LIBRARY_SYNC_LIST_DEFAULT_LIMIT))
}

fn parse_optional_cursor<T>(
    raw: &str,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Result<Option<T>, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    parse(trimmed)
        .map(Some)
        .ok_or_else(|| AppError::bad_request("invalid pagination cursor").with_parameter("after"))
}

/// Get incremental Zotero library sync cursor
///
/// Returns the monotonic Zotero version cursor stored for `libraryId`. Authenticated solely
/// with an unpinned revocable WebDAV device token carrying the `library_sync` scope (403 for
/// workspace-pinned tokens).
#[utoipa::path(
    get,
    path = "/library/sync/cursor",
    operation_id = "getLibrarySyncCursor",
    tag = tag::API_TOKENS,
    params(LibraryIdParam),
    responses((status = 200, description = "Current sync cursor.", body = LibrarySyncCursor)),
)]
async fn handle_get_cursor(
    State(app): State<App>,
    LibrarySyncToken(verified): LibrarySyncToken,
    QueryParams(query): QueryParams<LibraryQuery>,
) -> ApiResult {
    let library_id = parse_required_library_id(&query.library_id)?;
    let cursor = app.get_library_sync_cursor(&verified, library_id).await?;
    Ok(json_response(&cursor))
}

/// List workspaces reachable by a library-sync device token
///
/// Returns the non-guest workspaces inside the token's organization that the token owner may
/// target (filtered to the pinned workspace if the token is workspace-restricted): at most
/// 200 of them, the newest first, so that one just made is among them.
#[utoipa::path(
    get,
    path = "/library/sync/workspaces",
    operation_id = "listLibrarySyncWorkspaces",
    tag = tag::API_TOKENS,
    responses((status = 200, description = "Accessible workspaces.", body = LibrarySyncWorkspacesResponse)),
)]
async fn handle_list_workspaces(
    State(app): State<App>,
    LibrarySyncToken(verified): LibrarySyncToken,
) -> ApiResult {
    let list = app.list_library_sync_workspaces(&verified).await?;
    Ok(json_response(&list))
}

/// Sync a bounded batch of Zotero bibliographic metadata and PDF annotations
///
/// Atomically applies deletes, up to 100 bibliographic items, and up to 500 PDF highlights in
/// one transaction, advances the server cursor only when `cursorVersion` is supplied, and
/// resolves matching `<KEY>.zip` WebDAV nodes when already uploaded. Refuses workspace-pinned
/// device tokens (403).
#[utoipa::path(
    post,
    path = "/library/sync",
    operation_id = "syncLibraryBatch",
    tag = tag::API_TOKENS,
    request_body = LibrarySyncBatch,
    responses((status = 200, description = "Batch sync summary.", body = LibrarySyncResult)),
)]
async fn handle_sync_batch(
    State(app): State<App>,
    LibrarySyncToken(verified): LibrarySyncToken,
    body: Bytes,
) -> ApiResult {
    let batch: LibrarySyncBatch = decode_object(&body)?;
    let result = app.sync_library_batch(&verified, batch).await?;
    Ok(json_response(&result))
}

/// List the caller's synced Zotero bibliographic items
///
/// Returns a bounded page of bibliographic items and companion sync metadata (attachment
/// keys, collections, tags, item versions) owned by the token holder in `libraryId`, ordered
/// by `updatedAt` descending, then `itemKey`. Refuses workspace-pinned device tokens (403).
#[utoipa::path(
    get,
    path = "/library/sync/items",
    operation_id = "listSyncedLibraryItems",
    tag = tag::API_TOKENS,
    params(LibraryIdParam, LibrarySyncListLimit, LibrarySyncAfter),
    responses((status = 200, description = "A page of synced library items.", body = SyncedLibraryItemsPage)),
)]
async fn handle_list_synced_items(
    State(app): State<App>,
    LibrarySyncToken(verified): LibrarySyncToken,
    QueryParams(query): QueryParams<LibraryItemsQuery>,
) -> ApiResult {
    let library_id = parse_required_library_id(&query.library_id)?;
    let limit = parse_list_limit(&query.limit)?;
    let after = parse_optional_cursor(&query.after, SyncedLibraryItemCursor::parse)?;
    let page = app
        .list_synced_library_items(&verified, library_id, limit, after.as_ref())
        .await?;
    Ok(json_response(&page))
}

/// List the caller's synced PDF annotations
///
/// Returns a bounded page of owner-private PDF highlights and annotations owned by the device
/// token holder in `libraryId`, optionally filtered to one parent `itemKey`, ordered by
/// `itemKey`, `sortIndex` (nulls last), then `annotationKey`. Refuses workspace-pinned device
/// tokens (403).
#[utoipa::path(
    get,
    path = "/library/sync/annotations",
    operation_id = "listMyLibraryAnnotations",
    tag = tag::API_TOKENS,
    params(LibraryIdParam, LibraryItemKeyParam, LibrarySyncListLimit, LibrarySyncAfter),
    responses((status = 200, description = "A page of owner PDF annotations.", body = LibraryAnnotationsPage)),
)]
async fn handle_list_my_annotations(
    State(app): State<App>,
    LibrarySyncToken(verified): LibrarySyncToken,
    QueryParams(query): QueryParams<OwnerAnnotationsQuery>,
) -> ApiResult {
    let library_id = parse_required_library_id(&query.library_id)?;
    let item_key = parse_optional_item_key(&query.item_key)?;
    let limit = parse_list_limit(&query.limit)?;
    let after = parse_optional_cursor(&query.after, OwnerAnnotationCursor::parse)?;
    let page = app
        .list_owner_library_annotations(
            &verified,
            library_id,
            item_key.as_ref(),
            limit,
            after.as_ref(),
        )
        .await?;
    Ok(json_response(&page))
}

/// Search readable workspace cards for the Zotero citation picker
///
/// Authenticated exclusively by a `library_sync` device token. Enforces token workspace
/// pinning, non-guest workspace membership, board-only container capping, and per-board card
/// read permissions, returning at most 25 minimal `{ id, title, boardId, boardTitle }` entries.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/sync/cards",
    operation_id = "searchLibrarySyncCards",
    tag = tag::API_TOKENS,
    params(LibrarySyncWorkspaceId, ContentText, LibrarySyncCardsLimit),
    responses((status = 200, description = "Matching readable cards.", body = LibrarySyncCardsResponse)),
)]
async fn handle_search_sync_cards(
    State(app): State<App>,
    LibrarySyncToken(verified): LibrarySyncToken,
    Path(workspace_id): Path<String>,
    QueryParams(query): QueryParams<SyncCardSearchQuery>,
) -> ApiResult {
    let default_limit = i64::try_from(LIBRARY_SYNC_CARDS_DEFAULT_LIMIT).unwrap_or(20);
    let raw_limit = int_param(&query.limit, "limit", default_limit)?;
    let max_limit = i64::try_from(LIBRARY_SYNC_CARDS_MAX_LIMIT).unwrap_or(25);
    if !(1..=max_limit).contains(&raw_limit) {
        return Err(AppError::bad_request(format!(
            "limit must be between 1 and {LIBRARY_SYNC_CARDS_MAX_LIMIT}"
        ))
        .with_parameter("limit"));
    }
    let limit = usize::try_from(raw_limit).unwrap_or(LIBRARY_SYNC_CARDS_DEFAULT_LIMIT);
    let hits = app
        .search_library_sync_cards(&verified, &workspace_id, &query.q, limit)
        .await?;
    Ok(json_response(&hits))
}

/// List PDF annotations visible in a workspace
///
/// Annotations are owner-private by default and follow their parent library item's
/// visibility: members see their own private items' annotations and items explicitly shared
/// with `workspaceId`; workspace guests are refused. Returns a bounded page ordered by
/// `itemKey`, `sortIndex` (nulls last), `annotationKey`, `libraryId`, and `ownerId`.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/annotations",
    operation_id = "listWorkspaceLibraryAnnotations",
    tag = tag::WORKSPACES,
    params(
        WorkerWorkspaceId,
        OptionalLibraryIdParam,
        LibraryItemKeyParam,
        LibrarySyncListLimit,
        LibrarySyncAfter
    ),
    responses((status = 200, description = "A page of visible PDF annotations.", body = LibraryAnnotationsPage)),
)]
async fn handle_list_workspace_annotations(
    ws: InWorkspace,
    QueryParams(query): QueryParams<WorkspaceAnnotationsQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let library_id = parse_optional_library_id(&query.library_id)?;
    let item_key = parse_optional_item_key(&query.item_key)?;
    let limit = parse_list_limit(&query.limit)?;
    let after = parse_optional_cursor(&query.after, WorkspaceAnnotationCursor::parse)?;
    let page = ws
        .app
        .list_workspace_library_annotations(
            &ws.caller.user_id,
            &ws.workspace_id,
            library_id,
            item_key.as_ref(),
            limit,
            after.as_ref(),
        )
        .await?;
    Ok(json_response(&page))
}
