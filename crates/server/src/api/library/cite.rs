//! Inline citations and bibliography downloads:
//! - `GET /w/{workspaceId}/library/citekeys?keys=a,b`: what `[@a]` and `[@b]` name for
//!   the caller, as the hover preview of a page or a card shows it;
//! - `GET /w/{workspaceId}/library/export?format=bibtex|ris`: the caller's library, one
//!   scope of it, or one item, as `.bib` or `.ris`;
//! - `GET /w/{workspaceId}/containers/{containerId}/blocks/{blockId}/bibliography`: the
//!   items a wiki page or a card cites, as `.bib` or `.ris`;
//! - `GET /w/{workspaceId}/containers/{containerId}/blocks/{blockId}/overleaf`: the page in
//!   Markdown with `\cite{…}`, its `main.tex` and `references.bib`, in a ZIP.
//!
//! Every one reads what the caller sees and nothing else: a guest of the workspace, who
//! has no library there, is 404, and a block is read only on a board or a wiki the caller
//! reads (never a diary, which the routes do not reach).

use axum::extract::Path;
use axum::http::HeaderValue;
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::response::IntoResponse as _;
use fvoci_model::paper::inline_citation::CitekeyResolutionResponse;
use fvoci_model::paper::{BibliographyFormat, PaperScope};
use fvoci_model::{Block, BlockType, CleanFilename, WorkspaceRole};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::{optional_uuid, parse_scope, reader_of};
use super::citations::citing;
use crate::api::contract::params::{
    BlockId, CitekeysParam, ContainerId, ExportFormatParam, LibraryItemKeyQuery,
    LibraryOwnerIdParam, LibraryScopeParam, MemberWorkspaceId, ZoteroLibraryIdParam,
};
use crate::api::contract::tag;
use crate::api::disposition::{Disposition, content_disposition};
use crate::api::query::{QueryParams, non_empty_opt};
use crate::api::workspace::{InLinked, InWorkspace};
use crate::api::{ApiResult, json_response, require_container_permission};
use crate::app::App;
use crate::app::bibliography::{Extent, WrittenBibliography, write_bibliography};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

const READ_DENIED: &str = "you cannot read this page";

/// A guest of the workspace has no library there: answered as a workspace of nothing,
/// before anything the request asks is read.
fn no_guest(ws: &InWorkspace) -> Result<(), AppError> {
    if ws.role == WorkspaceRole::Guest {
        return Err(AppError::not_found("workspace"));
    }
    Ok(())
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_resolve_citekeys))
        .routes(routes!(handle_export_library_bibliography))
        .routes(routes!(handle_export_block_bibliography))
        .routes(routes!(handle_export_block_overleaf))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct CitekeysQuery {
    keys: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct LibraryExportQuery {
    format: String,
    scope: String,
    item_key: String,
    owner_id: String,
    library_id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct FormatQuery {
    format: String,
}

fn format_of(raw: &str) -> Result<BibliographyFormat, AppError> {
    match raw {
        "" | "bibtex" | "bib" => Ok(BibliographyFormat::BibTex),
        "ris" => Ok(BibliographyFormat::Ris),
        _ => Err(AppError::bad_request("format must be bibtex or ris").with_parameter("format")),
    }
}

/// `written` as a download named `stem` with its extension.
fn bibliography_download(written: WrittenBibliography, stem: &str) -> ApiResult {
    let name = CleanFilename::from_title(&format!("{stem}.{}", written.extension))
        .or_else(|| CleanFilename::from_title(&format!("references.{}", written.extension)))
        .ok_or_else(|| AppError::internal("no name for the bibliography"))?;
    let (disposition, saved_as) = content_disposition(Disposition::Attachment, &name)?;
    let headers = [
        (CONTENT_TYPE, HeaderValue::from_static(written.content_type)),
        (disposition, saved_as),
        (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
    ];
    Ok((headers, written.text).into_response())
}

/// Resolve inline citation keys
///
/// What each of `keys` (`[@key]` written in a page or a card) names for the caller in the
/// workspace: an item shared into the workspace before the caller's own private one, of
/// several shared the one shared first, and none where the caller sees no item of that
/// key. Keys are compared without case; each is answered once, in the order asked.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/citekeys",
    operation_id = "resolveCitekeys",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, CitekeysParam),
    responses((status = 200, description = "What each key names.", body = CitekeyResolutionResponse)),
)]
async fn handle_resolve_citekeys(
    InLinked(ws): InLinked,
    QueryParams(query): QueryParams<CitekeysQuery>,
) -> ApiResult {
    no_guest(&ws)?;
    let keys: Vec<String> = query
        .keys
        .split(',')
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .collect();
    let citations = ws.app.resolve_citekeys(reader_of(&ws), &keys).await?;
    Ok(json_response(&CitekeyResolutionResponse { citations }))
}

/// Export the library as BibTeX or RIS
///
/// The caller's library items in `scope` (`all` by default, at most 1,000, newest
/// first), or the one item named by `itemKey` (`ownerId`, `libraryId`), as a `.bib` or
/// `.ris` download. Values are NFC, LaTeX's special characters escaped in BibTeX, and
/// every value of RIS on one line.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/export",
    operation_id = "exportLibraryBibliography",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, ExportFormatParam, LibraryScopeParam, LibraryItemKeyQuery, LibraryOwnerIdParam, ZoteroLibraryIdParam),
    responses((status = 200, description = "The bibliography.", body = String, content_type = "application/x-bibtex")),
)]
async fn handle_export_library_bibliography(
    InLinked(ws): InLinked,
    QueryParams(query): QueryParams<LibraryExportQuery>,
) -> ApiResult {
    no_guest(&ws)?;
    let format = format_of(&query.format)?;
    let reader = reader_of(&ws);
    let _slot = ws.app.start_export(&ws.caller.user_id)?;
    let (written, stem) = if let Some(key) = non_empty_opt(&query.item_key) {
        let owner = optional_uuid(&query.owner_id, "ownerId")?;
        let library = non_empty_opt(&query.library_id);
        let row = ws
            .app
            .resolve_visible_library_item(reader, &key, owner.as_deref(), library.as_deref())
            .await?;
        let stem = row.item.citekey.clone().unwrap_or(key);
        (write_bibliography(&[row], format), stem)
    } else {
        let scope = match query.scope.as_str() {
            "" => PaperScope::All,
            raw => parse_scope(raw)?,
        };
        let library = ws
            .app
            .library_bibliography(reader, scope, format, Extent::Whole)
            .await?;
        (library.written, "library".to_owned())
    };
    bibliography_download(written, &stem)
}

/// The wiki page or card `block_id` of `container_id`, which the caller reads.
async fn cited_block(
    ws: &InWorkspace,
    container_id: &str,
    block_id: &str,
) -> Result<Block, AppError> {
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        container_id,
        ContainerPermission::View,
        READ_DENIED,
    )
    .await?;
    let block = ws.app.block(block_id).await?;
    if block.container_id != container_id
        || !matches!(block.block_type, BlockType::Card | BlockType::Page)
    {
        return Err(AppError::not_found("block"));
    }
    Ok(block)
}

/// Export what a page or a card cites as BibTeX or RIS
///
/// The library items the `[@key]` citations of the wiki page or card name for the caller,
/// in the order first cited, each under the key it is cited by. A key that names no item
/// the caller sees is left out.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/containers/{containerId}/blocks/{blockId}/bibliography",
    operation_id = "exportBlockBibliography",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, ContainerId, BlockId, ExportFormatParam),
    responses((status = 200, description = "The bibliography.", body = String, content_type = "application/x-bibtex")),
)]
async fn handle_export_block_bibliography(
    InLinked(ws): InLinked,
    Path((_, container_id, block_id)): Path<(String, String, String)>,
    QueryParams(query): QueryParams<FormatQuery>,
) -> ApiResult {
    no_guest(&ws)?;
    let format = format_of(&query.format)?;
    let ws = citing(ws);
    let block = cited_block(&ws, &container_id, &block_id).await?;
    let _slot = ws.app.start_export(&ws.caller.user_id)?;
    let written = ws
        .app
        .cited_bibliography(reader_of(&ws), block.body.as_ref(), format)
        .await?;
    let stem = if block.title.trim().is_empty() {
        "references"
    } else {
        block.title.as_str()
    };
    bibliography_download(written, stem)
}

/// Export a page or a card for Overleaf
///
/// A ZIP of one folder, named after the page: `page.tex`, the page in LaTeX as the
/// caller reads it, every character of its text escaped, with every `[@a; @b]` written
/// `\cite{a,b}` (`[@a, p. 3]` as `\cite[p. 3]{a}`; the locators of several keys are not
/// written), a `main.tex` that reads it, and `references.bib` of the items cited that the
/// caller sees. Names are NFC and marked as UTF-8 in the ZIP.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/containers/{containerId}/blocks/{blockId}/overleaf",
    operation_id = "exportBlockOverleaf",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, ContainerId, BlockId),
    responses((status = 200, description = "The ZIP for Overleaf.", body = Vec<u8>, content_type = "application/zip")),
)]
async fn handle_export_block_overleaf(
    InLinked(ws): InLinked,
    Path((_, container_id, block_id)): Path<(String, String, String)>,
) -> ApiResult {
    no_guest(&ws)?;
    let ws = citing(ws);
    let block = cited_block(&ws, &container_id, &block_id).await?;
    let _slot = ws.app.start_export(&ws.caller.user_id)?;
    let bundle = ws
        .app
        .overleaf_bundle(
            (reader_of(&ws), ws.markdown_reader()),
            &container_id,
            &block,
        )
        .await?;
    let (disposition, saved_as) = content_disposition(Disposition::Attachment, &bundle.name)?;
    let headers = [
        (CONTENT_TYPE, HeaderValue::from_static("application/zip")),
        (disposition, saved_as),
        (CONTENT_LENGTH, HeaderValue::from(bundle.bytes.len())),
        (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
    ];
    Ok((headers, bundle.bytes).into_response())
}
