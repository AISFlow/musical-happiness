//! Wave 25B Paper RAG HTTP endpoints under `/w/{workspaceId}/library/...` plus card and
//! wiki citation routes under `/w/{workspaceId}/containers/{containerId}/blocks/{blockId}/citations`.
//!
//! All routes use [`InLinked`] (`ContainerKinds::LINKED`: boards, wikis, courses; never
//! diaries) so session/API-token authentication, workspace membership, SSO, and personal-
//! space password confirmation are uniformly enforced.

mod auth;
mod citations;
mod cite;
mod similar;

use axum::body::{Body, Bytes};
use axum::extract::Path;
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse as _;
use fvoci_model::CleanFilename;
use fvoci_model::paper::{
    BatchVisibilityRequest, BatchVisibilityResponse, BibliographyFormat,
    ImportBibliographyResponse, IngestIdentifierRequest, IngestIdentifierResponse,
    LibraryItemDetailView, LibraryItemListResponse, PAPER_SEARCH_DEFAULT_LIMIT,
    PAPER_SEARCH_MAX_LIMIT, PAPER_SEARCH_MAX_QUERY_CHARS, PageRange, PaperBacklinksResponse,
    PaperPagesResponse, PaperSearchResponse, PaperVisibilityKind,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use self::auth::{optional_uuid, parse_scope, reader_of};
use super::contract::params::{
    LibraryDavNodeIdPath, LibraryDavNodeIdQuery, LibraryFormatParam, LibraryFromPage,
    LibraryItemKeyPath, LibraryItemKeyQuery, LibraryLimitParam, LibraryOffsetParam,
    LibraryOwnerIdParam, LibraryQueryParam, LibraryScopeParam, LibrarySearchLimitParam,
    LibraryToPage, LibraryVisibilityParam, MemberWorkspaceId, ZoteroLibraryIdParam,
};
use super::contract::tag;
use super::disposition::{Disposition, content_disposition};
use super::limits::read_bounded_body;
use super::query::{QueryParams, non_empty_opt};
use super::workspace::InLinked;
use super::{ApiResult, decode_object, json_response};
use crate::app::{App, LibraryItemLocator};
use crate::error::AppError;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_library_items))
        .routes(routes!(handle_get_library_item_detail))
        .routes(routes!(handle_batch_update_library_visibility))
        .routes(routes!(handle_search_library_papers))
        .routes(routes!(handle_read_library_pages))
        .routes(routes!(handle_download_library_file))
        .routes(routes!(handle_ingest_paper_identifier))
        .routes(routes!(handle_list_paper_backlinks))
        .merge(citations::routes())
        .merge(super::library_sync::workspace_routes())
        .merge(cite::routes())
        .merge(similar::routes())
}

pub(super) fn upload_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_import_bibliography))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ListLibraryQuery {
    scope: String,
    limit: String,
    offset: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ItemDetailQuery {
    owner_id: String,
    library_id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct SearchLibraryQuery {
    q: String,
    scope: String,
    limit: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ReadPagesQuery {
    item_key: String,
    owner_id: String,
    library_id: String,
    dav_node_id: String,
    from_page: String,
    to_page: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct BacklinksQuery {
    item_key: String,
    owner_id: String,
    library_id: String,
    dav_node_id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ImportBibQuery {
    format: String,
    visibility: String,
}

/// List visible library items
///
/// Lists the caller's own library items and items explicitly shared with the workspace
/// (`scope`: `all`, `mine`, or `shared`), including extraction state and caller-readable
/// Lab Citation Backlink counts.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/items",
    operation_id = "listLibraryItems",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, LibraryScopeParam, LibraryLimitParam, LibraryOffsetParam),
    responses((status = 200, description = "Visible library items.", body = LibraryItemListResponse)),
)]
async fn handle_list_library_items(
    InLinked(ws): InLinked,
    QueryParams(query): QueryParams<ListLibraryQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let scope = parse_scope(&query.scope)?;
    let limit = if query.limit.is_empty() {
        50
    } else {
        query
            .limit
            .parse::<i64>()
            .ok()
            .filter(|n| (1..=200).contains(n))
            .ok_or_else(|| {
                AppError::bad_request("limit must be between 1 and 200").with_parameter("limit")
            })?
    };
    let offset = if query.offset.is_empty() {
        0
    } else {
        query
            .offset
            .parse::<i64>()
            .ok()
            .filter(|n| *n >= 0)
            .ok_or_else(|| {
                AppError::bad_request("offset must be a non-negative integer")
                    .with_parameter("offset")
            })?
    };
    let res = ws
        .app
        .list_library_items(reader_of(&ws), scope, limit, offset)
        .await?;
    Ok(json_response(&res))
}

/// Read one visible library item and its Lab Citation Backlinks
///
/// Returns bibliographic metadata, extraction state, and every board card or wiki page
/// citing this paper that the caller is permitted to read.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/items/{itemKey}",
    operation_id = "getLibraryItemDetail",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, LibraryItemKeyPath, LibraryOwnerIdParam, ZoteroLibraryIdParam),
    responses((status = 200, description = "Library item detail and backlinks.", body = LibraryItemDetailView)),
)]
async fn handle_get_library_item_detail(
    InLinked(ws): InLinked,
    Path((_, item_key)): Path<(String, String)>,
    QueryParams(query): QueryParams<ItemDetailQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let owner_id = optional_uuid(&query.owner_id, "ownerId")?;
    let library_id = non_empty_opt(&query.library_id);
    let detail = ws
        .app
        .get_library_item_detail(
            reader_of(&ws),
            &item_key,
            owner_id.as_deref(),
            library_id.as_deref(),
        )
        .await?;
    Ok(json_response(&detail))
}

/// Batch update visibility for the caller's own library items
///
/// Shares or unshares up to 500 caller-owned items between private (`owner`) and
/// shared (`workspace`) visibility. Accepts either a browser session or
/// `Authorization: Bearer fvoci_dav_...` with the `library_sync` scope. Only items
/// owned by the caller are ever modified.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/library/visibility",
    operation_id = "batchUpdateLibraryVisibility",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId),
    request_body = BatchVisibilityRequest,
    responses((status = 200, description = "Number of caller-owned items updated.", body = BatchVisibilityResponse)),
)]
async fn handle_batch_update_library_visibility(
    auth: auth::LibrarySyncWorkspace,
    body: Bytes,
) -> ApiResult {
    auth.require_no_guest()?;
    let req: BatchVisibilityRequest = decode_object(&body)?;
    let res = auth
        .app
        .batch_update_library_visibility(auth.reader(), req)
        .await?;
    Ok(json_response(&res))
}

/// Search visible library papers and indexed pages
///
/// Searches Korean and multilingual page-level text and bibliographic metadata using
/// PostgreSQL 18 full-text search (at most 400 matches ranked by `ts_rank` against at
/// most 32 lexemes of the query, taken in no order of relevance) with `pg_trgm` fallback
/// (for three letters or digits in a row), returning page numbers and original NFC
/// snippets mapped by character offsets. Where more matched than are ranked, or the
/// query was cut, `queryCut` says so. A search is one of the caller's allowance of
/// searches (429, `Retry-After`, once it is spent), takes one of the turns of the
/// server's searches of the database, and is answered within three seconds or not at all
/// (503 with the reason `search_unavailable`), its waits for a turn and a connection
/// included.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/search",
    operation_id = "searchLibraryPapers",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, LibraryQueryParam, LibraryScopeParam, LibrarySearchLimitParam),
    responses((status = 200, description = "Ranked paper hits.", body = PaperSearchResponse)),
)]
async fn handle_search_library_papers(
    InLinked(ws): InLinked,
    QueryParams(query): QueryParams<SearchLibraryQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    if query.q.chars().count() > PAPER_SEARCH_MAX_QUERY_CHARS {
        return Err(AppError::bad_request(format_args!(
            "q must be at most {PAPER_SEARCH_MAX_QUERY_CHARS} characters"
        ))
        .with_parameter("q"));
    }
    let scope = parse_scope(&query.scope)?;
    let limit = if query.limit.is_empty() {
        PAPER_SEARCH_DEFAULT_LIMIT
    } else {
        query
            .limit
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=PAPER_SEARCH_MAX_LIMIT).contains(n))
            .ok_or_else(|| {
                AppError::bad_request(format_args!(
                    "limit must be between 1 and {PAPER_SEARCH_MAX_LIMIT}"
                ))
                .with_parameter("limit")
            })?
    };
    let res = ws
        .app
        .search_library_papers(reader_of(&ws), &query.q, scope, limit)
        .await?;
    Ok(json_response(&res))
}

/// Read bounded NFC page text from an indexed library document
///
/// Returns at most 10 pages and 32 KiB of original NFC text per request, along with
/// permission-filtered Lab Citation Backlinks for the paper.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/pages",
    operation_id = "readLibraryPages",
    tag = tag::LIBRARY,
    params(
        MemberWorkspaceId,
        LibraryItemKeyQuery,
        LibraryOwnerIdParam,
        ZoteroLibraryIdParam,
        LibraryDavNodeIdQuery,
        LibraryFromPage,
        LibraryToPage,
    ),
    responses((status = 200, description = "Bounded page-level NFC text.", body = PaperPagesResponse)),
)]
async fn handle_read_library_pages(
    InLinked(ws): InLinked,
    QueryParams(query): QueryParams<ReadPagesQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let from = if query.from_page.is_empty() {
        1
    } else {
        query.from_page.parse::<u32>().map_err(|_| {
            AppError::bad_request("fromPage must be a positive integer").with_parameter("fromPage")
        })?
    };
    let to = if query.to_page.is_empty() {
        from
    } else {
        query.to_page.parse::<u32>().map_err(|_| {
            AppError::bad_request("toPage must be a positive integer").with_parameter("toPage")
        })?
    };
    let range = PageRange::new(from, to)
        .map_err(|e| AppError::bad_request(e.to_string()).with_parameter("toPage"))?;
    let item_key = non_empty_opt(&query.item_key);
    let owner_id = optional_uuid(&query.owner_id, "ownerId")?;
    let library_id = non_empty_opt(&query.library_id);
    let dav_node_id = optional_uuid(&query.dav_node_id, "davNodeId")?;
    let locator = LibraryItemLocator {
        item_key: item_key.as_deref(),
        owner_id: owner_id.as_deref(),
        library_id: library_id.as_deref(),
        dav_node_id: dav_node_id.as_deref(),
    };
    let res = ws
        .app
        .read_library_pages(reader_of(&ws), locator, range)
        .await?;
    Ok(json_response(&res))
}

/// Download or view a visible library file
///
/// Streams the backing WebDAV PDF/file when the caller owns it or it is shared with the
/// workspace. Private files belonging to another member answer 404.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/files/{davNodeId}",
    operation_id = "downloadLibraryFile",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, LibraryDavNodeIdPath),
    responses((status = 200, description = "File bytes.", content_type = "application/octet-stream")),
)]
async fn handle_download_library_file(
    InLinked(ws): InLinked,
    Path((_, dav_node_id)): Path<(String, String)>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let (name, content_type, size, stream) = ws
        .app
        .open_library_file(reader_of(&ws), &dav_node_id)
        .await?;
    let ct = HeaderValue::from_str(&content_type)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    let clean = CleanFilename::parse(&name).unwrap_or_else(|_| {
        CleanFilename::parse("document.pdf").expect("static fallback filename")
    });
    let (disp_header, disp_value) = content_disposition(Disposition::Attachment, &clean)?;
    let mut builder = axum::http::Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, ct)
        .header(disp_header, disp_value)
        .header(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"))
        .header(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if size >= 0 {
        builder = builder.header(CONTENT_LENGTH, size.to_string());
    }
    let response = builder
        .body(Body::from_stream(stream))
        .map_err(|e| AppError::internal(format_args!("build library file response: {e}")))?;
    Ok(response.into_response())
}

/// Ingest a paper by DOI or arXiv identifier
///
/// Fetches bibliographic metadata (and Open-Access PDF when allowlisted) from Crossref or
/// arXiv under strict SSRF controls, gated by `can_ingest_doi_arxiv`. Returns 404 for
/// guests and personal spaces (no outbound network calls from personal spaces).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/library/ingest/identifier",
    operation_id = "ingestPaperIdentifier",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId),
    request_body = IngestIdentifierRequest,
    responses((status = 201, description = "Ingested library item.", body = IngestIdentifierResponse)),
)]
async fn handle_ingest_paper_identifier(InLinked(ws): InLinked, body: Bytes) -> ApiResult {
    let ws = ws.require_people()?;
    let req: IngestIdentifierRequest = decode_object(&body)?;
    let res = ws.app.ingest_paper_identifier(reader_of(&ws), req).await?;
    Ok(super::created(&res))
}

/// Import a batch `.bib` (BibTeX), `.ris` or EndNote (`.enw`, XML) bibliography
///
/// Parses up to 2 MiB (16 MiB of EndNote XML, without a document type) and 1,000 entries
/// locally in pure Rust with zero outbound network calls, deduplicating per owner by DOI
/// or citekey.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/library/import/bibliography",
    operation_id = "importBibliography",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, LibraryFormatParam, LibraryVisibilityParam),
    request_body(content = String, content_type = "text/plain"),
    responses((status = 200, description = "Import summary.", body = ImportBibliographyResponse)),
)]
async fn handle_import_bibliography(
    InLinked(ws): InLinked,
    headers: HeaderMap,
    QueryParams(query): QueryParams<ImportBibQuery>,
    body: Body,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let format = match query.format.as_str() {
        "" => None,
        "bibtex" | "bib" => Some(BibliographyFormat::BibTex),
        "ris" => Some(BibliographyFormat::Ris),
        "enw" => Some(BibliographyFormat::Enw),
        "endnote" | "xml" => Some(BibliographyFormat::EndNoteXml),
        _ => {
            return Err(
                AppError::bad_request("format must be bibtex, ris, enw or endnote")
                    .with_parameter("format"),
            );
        }
    };
    let visibility = match query.visibility.as_str() {
        "" | "owner" => PaperVisibilityKind::Owner,
        "workspace" => PaperVisibilityKind::Workspace,
        _ => {
            return Err(
                AppError::bad_request("visibility must be owner or workspace")
                    .with_parameter("visibility"),
            );
        }
    };
    let most = format.unwrap_or(BibliographyFormat::EndNoteXml).max_bytes();
    let limit = u64::try_from(most).unwrap_or(u64::MAX);
    let bytes = read_bounded_body(&headers, body, limit).await?;
    let res = ws
        .app
        .import_bibliography(reader_of(&ws), bytes, format, visibility)
        .await?;
    Ok(json_response(&res))
}

/// List permission-filtered Lab Citation Backlinks for a paper
///
/// Returns every board card and wiki page citing the paper that the caller is permitted
/// to read (never diaries, never unreadable private containers).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/backlinks",
    operation_id = "listPaperBacklinks",
    tag = tag::LIBRARY,
    params(
        MemberWorkspaceId,
        LibraryItemKeyQuery,
        LibraryOwnerIdParam,
        ZoteroLibraryIdParam,
        LibraryDavNodeIdQuery,
    ),
    responses((status = 200, description = "Caller-readable citation backlinks.", body = PaperBacklinksResponse)),
)]
async fn handle_list_paper_backlinks(
    InLinked(ws): InLinked,
    QueryParams(query): QueryParams<BacklinksQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let item_key = non_empty_opt(&query.item_key);
    let owner_id = optional_uuid(&query.owner_id, "ownerId")?;
    let library_id = non_empty_opt(&query.library_id);
    let dav_node_id = optional_uuid(&query.dav_node_id, "davNodeId")?;
    let locator = LibraryItemLocator {
        item_key: item_key.as_deref(),
        owner_id: owner_id.as_deref(),
        library_id: library_id.as_deref(),
        dav_node_id: dav_node_id.as_deref(),
    };
    let res = ws.app.list_paper_backlinks(reader_of(&ws), locator).await?;
    Ok(json_response(&res))
}
