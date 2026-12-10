//! The reader's imports, under `/w/{workspaceId}/reader`: the feeds of an OPML file and
//! the bookmarks of an export, kept without fetching anything, and the snapshots of
//! those bookmarks, fetched a few at a time when asked for.
//!
//! Who may not import, or not now, is told so before the file is read.

use axum::body::Bytes;
use axum::extract::Multipart;
use axum::extract::multipart::MultipartRejection;
use axum::http::HeaderMap;
use fvoci_model::reader::SnapshotReaderItems;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::params::ReaderWorkspaceId;
use super::super::contract::tag;
use super::super::migrations::import_form::{self, body_limit, refuse_unread};
use super::super::workspace::{InLinked, InWorkspace};
use super::super::{ApiResult, decode_object, json_response};
use super::reading;
use crate::app::import::coldstart::{
    BOOKMARKS_MAX_BYTES, OPML_MAX_BYTES, ReaderImported, ReaderSnapshots,
};
use crate::app::{App, Claim};
use crate::error::AppError;

/// The route that takes JSON.
pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_snapshot_reader_items))
}

/// The routes that take a file, each within its own limit.
pub(super) fn upload_routes() -> OpenApiRouter<App> {
    let opml = OpenApiRouter::new()
        .routes(routes!(handle_import_reader_opml))
        .layer(body_limit(OPML_MAX_BYTES));
    let bookmarks = OpenApiRouter::new()
        .routes(routes!(handle_import_reader_bookmarks))
        .layer(body_limit(BOOKMARKS_MAX_BYTES));
    opml.merge(bookmarks)
}

/// The form of an import into the reader.
#[derive(Debug, ToSchema)]
#[expect(dead_code, reason = "describes the multipart upload body in OpenAPI")]
pub(crate) struct ImportReaderFileForm {
    /// The file.
    #[schema(value_type = String, format = Binary)]
    file: Vec<u8>,
}

/// The workspace of an import and the user's place among the imports, or why not:
/// told before the file is read. The import takes a place on the server once it has it.
fn ready_to_import(linked: InLinked) -> Result<(InWorkspace, Claim), AppError> {
    let ws = reading(linked)?;
    let claim = ws.app.claim_import(&ws.caller.user_id)?;
    Ok((ws, claim))
}

/// Import feeds from an OPML file
///
/// Subscribes the workspace to the feeds of an OPML file (Feedly, Inoreader,
/// `NetNewsWire`; at most 4 MiB), each filed in a folder named by the outlines around it
/// (`Tech / Rust`, at most 60 characters), without reading any: a feed is read at its
/// first refresh (`refreshReaderFeeds`). A feed of an address the reader does not fetch
/// (`createReaderFeed`) is skipped and said in `warnings`, nothing being sent to it; a
/// feed the workspace subscribes to already is counted in `existing`, and one past the
/// workspace's 200 in `overLimit`. A file that declares a document type, or is no OPML,
/// is 422. A user runs one import at a time (429 `import_running`).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/reader/import-opml",
    operation_id = "importReaderOpml",
    tag = tag::READER,
    params(ReaderWorkspaceId),
    request_body(content = ImportReaderFileForm, content_type = "multipart/form-data"),
    responses((status = 200, description = "What the import did.", body = ReaderImported)),
)]
async fn handle_import_reader_opml(
    linked: InLinked,
    headers: HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> ApiResult {
    let (ws, claim) = match ready_to_import(linked) {
        Ok(ready) => ready,
        Err(refused) => return Err(refuse_unread(&headers, multipart, refused).await),
    };
    let form = import_form::read(&headers, multipart, OPML_MAX_BYTES, &[]).await?;
    let imported = ws
        .app
        .import_reader_opml((&ws.workspace_id, &ws.caller.user_id), form.bytes, claim)
        .await?;
    Ok(json_response(&imported))
}

/// Import bookmarks
///
/// Keeps the bookmarks of an export as items of the workspace, without fetching any
/// page (at most 16 MiB and 5,000 bookmarks): a browser's bookmarks HTML (Chrome,
/// Safari, Firefox, Edge, Raindrop), Pocket's HTML, or the CSV of Pocket, Raindrop or
/// Instapaper. Its folders and tags become its tags (at most 10), its note its excerpt,
/// and its note and highlights the text it is kept with until its page is read
/// (`snapshotReaderItems`); a favorite is starred and an archived one archived and read.
/// A bookmark of an address the reader does not fetch is skipped and said in
/// `warnings`; one the workspace keeps already is counted in `existing`, and one past the
/// workspace's 20,000 items in `overLimit`. A user runs one import at a time.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/reader/import-bookmarks",
    operation_id = "importReaderBookmarks",
    tag = tag::READER,
    params(ReaderWorkspaceId),
    request_body(content = ImportReaderFileForm, content_type = "multipart/form-data"),
    responses((status = 200, description = "What the import did.", body = ReaderImported)),
)]
async fn handle_import_reader_bookmarks(
    linked: InLinked,
    headers: HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> ApiResult {
    let (ws, claim) = match ready_to_import(linked) {
        Ok(ready) => ready,
        Err(refused) => return Err(refuse_unread(&headers, multipart, refused).await),
    };
    let form = import_form::read(&headers, multipart, BOOKMARKS_MAX_BYTES, &[]).await?;
    let imported = ws
        .app
        .import_reader_bookmarks((&ws.workspace_id, &ws.caller.user_id), form.bytes, claim)
        .await?;
    Ok(json_response(&imported))
}

/// Read the pages of imported bookmarks
///
/// Fetches the page of each item (1 to 5) that an import kept without one, as
/// `clipReaderUrl` fetches a page, side by side, and keeps its article after what the
/// import noted of it, which stays first. An item whose page was read already is
/// answered as it is; one whose page could not be read, or past the fetches a user may
/// ask for (30 a minute), is answered as it is and said in `missed`. 429 when the user
/// may ask for no fetch now.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/reader/import-bookmarks/snapshots",
    operation_id = "snapshotReaderItems",
    tag = tag::READER,
    params(ReaderWorkspaceId),
    request_body = SnapshotReaderItems,
    responses((status = 200, description = "The items, and those not read.", body = ReaderSnapshots)),
)]
async fn handle_snapshot_reader_items(linked: InLinked, body: Bytes) -> ApiResult {
    let ws = reading(linked)?;
    let request: SnapshotReaderItems = decode_object(&body)?;
    let item_ids = request.check()?;
    let snapshots = ws
        .app
        .snapshot_reader_items((&ws.workspace_id, &ws.caller.user_id), &item_ids)
        .await?;
    Ok(json_response(&snapshots))
}
