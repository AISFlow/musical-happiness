//! What a wiki knows of its notes besides their titles and bodies: a page's front matter,
//! the page a link by title waits for, the mentions of a note that no link names, and a
//! declarative question of the notes.

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::HeaderValue;
use axum::http::header::CONTENT_TYPE;
use axum::response::IntoResponse as _;
use fvoci_model::knowledge::{
    CANVAS_IMPORT_MAX_BYTES, CanvasImported, JsonCanvas, NoteQuery, NotesFound, PageFrontmatter,
    StubPage, StubPageMade, UnlinkedMention, UnlinkedMentionLink, frontmatter_of,
};
use fvoci_model::{CleanFilename, LinkedBlock};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{BlockId, BoardId, MemberWorkspaceId, PageId, ViewId, WikiId};
use super::contract::tag;
use super::disposition::{Disposition, content_disposition};
use super::query::QueryParams;
use super::wikis::{READ_DENIED, page_reached, page_with_permission};
use super::workspace::{InLinked, InWiki, InWorkspace};
use super::{ApiResult, created, decode_object, json_response};
use super::{Delegated, Read, Write};
use crate::app::{App, PUT_PROPERTIES_DENIED};
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_get_page_properties,
            handle_put_page_properties
        ))
        .routes(routes!(handle_create_page_from_stub))
        .routes(routes!(handle_get_unlinked_mentions))
        .routes(routes!(handle_link_unlinked_mention))
        .routes(routes!(handle_query_notes))
        .routes(routes!(handle_export_canvas))
        .routes(routes!(handle_import_canvas))
}

/// Where the cards of a canvas imported are placed.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct CanvasImportQuery {
    /// A canvas view of the board, where the cards are placed where their nodes are.
    view_id: Option<String>,
}

/// The front matter of a page
///
/// Its other names (`aliases`), its tags (`tags`, without `#`, `/` dividing a tag from
/// the tag above it) and its properties, each with its type, as a vault of notes writes
/// them above a note. For whoever reads the wiki.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/{pageId}/properties",
    operation_id = "getPageProperties",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageId),
    responses((status = 200, description = "The front matter of the page.", body = PageFrontmatter)),
)]
async fn handle_get_page_properties(
    Delegated(InWiki(ws), ..): Delegated<Read, InWiki>,
    Path((_, wiki_id, page_id)): Path<(String, String, String)>,
) -> ApiResult {
    let page = page_with_permission(
        &ws,
        &wiki_id,
        &page_id,
        ContainerPermission::View,
        READ_DENIED,
    )
    .await?;
    Ok(json_response(&frontmatter_of(&page.fields)))
}

/// Change the front matter of a page
///
/// The page's front matter becomes the body, whole, kept as it is cleaned: names and
/// tags trimmed, `#` taken from a tag, the second of two the same whatever the case left
/// out. At most 20 other names (120 characters each, without `[`, `]`, `|`), 30 tags
/// (100 characters, without spaces, `#` or `,`) and 40 properties (a name of 60
/// characters without `:` or `#`, not `aliases`, `tags`, `title`, `created`, `updated`
/// or `icon`; a value of its type: `text` and `select` of 500 characters, a finite
/// `number`, a `checkbox` `true` or `false`, a `date` `YYYY-MM-DD`, an `http`, `https`
/// or `mailto` `url`); 400 at the member refused. An empty body takes it away. For
/// editors of the wiki; the page is written once, and its wiki's members are told as of
/// any write of it. A page that names another by one of its new names in a link by title
/// (`[[name]]`) finds it from now on.
#[utoipa::path(
    put,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/{pageId}/properties",
    operation_id = "putPageProperties",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId, PageId),
    request_body = PageFrontmatter,
    responses((status = 200, description = "The front matter as it is kept.", body = PageFrontmatter)),
)]
async fn handle_put_page_properties(
    Delegated(InWiki(ws), ..): Delegated<Write, InWiki>,
    Path((_, wiki_id, page_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let written: PageFrontmatter = decode_object(&body)?;
    let (on, page) = page_reached(
        &ws,
        &wiki_id,
        &page_id,
        ContainerPermission::ManageCards,
        PUT_PROPERTIES_DENIED,
    )
    .await?;
    let kept = ws
        .app
        .put_page_frontmatter(&on, &page, written, ws.caller.agent())
        .await?;
    Ok(json_response(&kept))
}

/// Make the page a link by title waits for
///
/// The page of the wiki called `title`, by its title or by another name, whatever the
/// case of the letters: 200 with it and `created` `false` where there is one. Else one
/// is made with the title, below `parentId` (left out or empty, the top) and last
/// there, as `createPage` makes one, and 201 with it: the links by its title
/// (`[[title]]`) of up to 50 pages of the wiki become references to it, as their editor
/// writes them (`linkedSources`), and those of the others, if more waited for it
/// (`resolvedStubs`), name it as they are. For editors of the wiki. Two asked at once
/// make one page.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/wikis/{wikiId}/pages/from-stub",
    operation_id = "createPageFromStub",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId),
    request_body = StubPage,
    responses(
        (status = 200, description = "The page already called so.", body = StubPageMade),
        (status = 201, description = "The page made.", body = StubPageMade),
    ),
)]
async fn handle_create_page_from_stub(
    Delegated(InWiki(ws), ..): Delegated<Write, InWiki>,
    Path((_, wiki_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let stub: StubPage = decode_object(&body)?;
    let on = ws.app.reach(&ws.caller.user_id, &wiki_id).await?;
    let made = ws.app.page_from_stub(&on, stub, ws.caller.agent()).await?;
    tracing::debug!(wiki_id, created = made.created, "CreatePageFromStub");
    Ok(if made.created {
        created(&made)
    } else {
        json_response(&made)
    })
}

/// The mentions of a note that no link names
///
/// The cards, pages and units of this workspace, on a board, a wiki or a course the user
/// reads, whose text has the title of the block of the path (or, for a page, another
/// name of it) and whose body has no reference to it: at most 50, the one changed last
/// first, each with the words around the mention. Of the 5000 texts changed last; the
/// ASCII letters of a name are found whatever their case, any other letter as it is
/// written. A diary is never looked in. 404 unless the block is a card, a page or a
/// unit the user reads, as `getReferencesTo` answers.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/blocks/{blockId}/unlinked-mentions",
    operation_id = "getUnlinkedMentions",
    tag = tag::REFERENCES,
    params(MemberWorkspaceId, BlockId),
    responses((status = 200, description = "The mentions.", body = Vec<UnlinkedMention>)),
)]
async fn handle_get_unlinked_mentions(
    Delegated(InLinked(ws), ..): Delegated<Read, InLinked>,
    Path((_, block_id)): Path<(String, String)>,
) -> ApiResult {
    let found = if fvoci_model::is_id(&block_id) {
        ws.app
            .unlinked_mentions(&ws.caller.user_id, &ws.workspace_id, &block_id)
            .await?
    } else {
        None
    };
    let found = found.ok_or_else(|| AppError::not_found("block"))?;
    Ok(json_response(&found))
}

/// Link a mention of a note
///
/// The first mention of `term` (the title of the block of the path, or another name of
/// it) in the text `sourceId` becomes a reference to the block: a link by title of it
/// first, else the first text that is it, outside code and links, not part of a longer
/// word. For an editor of the text; it is written once, as against its last change. 404
/// unless the user reads both; 400 at `/term` for a name the block is not called by;
/// 409 where the text no longer mentions it.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/blocks/{blockId}/unlinked-mentions/link",
    operation_id = "linkUnlinkedMention",
    tag = tag::REFERENCES,
    params(MemberWorkspaceId, BlockId),
    request_body = UnlinkedMentionLink,
    responses((status = 200, description = "The text that now names the block.", body = LinkedBlock)),
)]
async fn handle_link_unlinked_mention(
    Delegated(InLinked(ws), ..): Delegated<Write, InLinked>,
    Path((_, block_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let link: UnlinkedMentionLink = decode_object(&body)?;
    if !fvoci_model::is_id(&block_id) || !fvoci_model::is_id(&link.source_id) {
        return Err(AppError::not_found("block"));
    }
    let linked = ws
        .app
        .link_unlinked_mention(&ws.caller.user_id, &block_id, &link, ws.caller.agent())
        .await?;
    Ok(json_response(&linked))
}

/// Ask the notes
///
/// The pages of the wikis of this workspace the user reads (of `containerIds` alone,
/// where it names any) that keep every rule: of the tag `tagPrefix` or a tag below it,
/// and each of `propertyFilters` (`eq`, `neq`, `contains`, `gte`, `lte`, `exists`; text
/// compared whatever the case of its ASCII letters, a number as a number, a date as its
/// text). In the order of `sortBy` and `sortDir`, at most `limit`, `truncated` where
/// there were more. Nothing of the question is code: it is read as data, and a diary is
/// never asked. 400 at the member refused.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/notes/query",
    operation_id = "queryNotes",
    tag = tag::WIKIS,
    params(MemberWorkspaceId),
    request_body = NoteQuery,
    responses((status = 200, description = "The pages found.", body = NotesFound)),
)]
async fn handle_query_notes(
    Delegated(InWiki(ws), ..): Delegated<Read, InWiki>,
    body: Bytes,
) -> ApiResult {
    let query: NoteQuery = decode_object(&body)?;
    let found = ws
        .app
        .query_notes(&ws.caller.user_id, &ws.workspace_id, query)
        .await?;
    Ok(json_response(&found))
}

/// Export a canvas view as JSON Canvas
///
/// The view as a `.canvas` file of JSON Canvas 1.0, for whoever reads the board: a node of
/// `text` for each card but the board's templates (its id the card's), where the view
/// placed it or in the slot the view draws it in, 220 wide and 76 high, its text the
/// card's title as a heading and its body in Markdown, as `getCard` writes one with
/// `format=markdown`; and an edge for each relation between two of them, from the card
/// a value names to the card that names it, labeled with the property's name. Offered as
/// a download named as the view is. 404 for a view of another board.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/boards/{boardId}/views/{viewId}/export-canvas",
    operation_id = "exportCanvas",
    tag = tag::CONTAINERS,
    params(MemberWorkspaceId, BoardId, ViewId),
    responses((
        status = 200,
        description = "The canvas.",
        body = JsonCanvas,
        headers(("Content-Disposition" = String, description = "`attachment`, named as the view is, `.canvas`.")),
    )),
)]
async fn handle_export_canvas(
    Delegated(ws, ..): Delegated<Read, InWorkspace>,
    Path((_, board_id, view_id)): Path<(String, String, String)>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &board_id).await?;
    let (title, canvas) = ws
        .app
        .export_canvas(&on, ws.markdown_reader(), &view_id)
        .await?;
    let name = canvas_file_name(&title)?;
    let (disposition, saved_as) = content_disposition(Disposition::Attachment, &name)?;
    let mut response = json_response(&canvas).into_response();
    response.headers_mut().insert(disposition, saved_as);
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Ok(response)
}

/// The name a canvas view is saved as: its title with `.canvas`, the title cut where the
/// two are too long for a name, or `canvas.canvas` where the title leaves no name.
fn canvas_file_name(title: &str) -> Result<CleanFilename, AppError> {
    let title = title.trim();
    let named = title
        .chars()
        .any(|character| character != '.' && !character.is_whitespace())
        && CleanFilename::from_title(title).is_some();
    let stem = if named { title } else { "canvas" };
    CleanFilename::from_title(&format!("{stem}.canvas"))
        .ok_or_else(|| AppError::internal(format_args!("no name for the canvas {stem:?}")))
}

/// Import a canvas onto a board
///
/// The cards of a JSON Canvas 1.0 file (at most 5 MiB, 413 `file_too_large` past it — or
/// `request_too_large` past the server's `max_request_bytes`; at most 500 nodes
/// and 2000 edges, 400 past them), for whoever may add cards to the board, made in one
/// write: a node of `text` a card, its first line the title (a `#` heading's text) and
/// the rest its body in Markdown; a node of a file, a link or a group makes nothing
/// (`skippedNodes`). An edge between two nodes of text is a relation of the board's first
/// property of relations, from the card it ends at to the card it starts at, as the
/// canvas view draws the arrow (`relations`); another, or one on a board without such a
/// property, makes none (`skippedEdges`). With `viewId`, a view of the board, the cards
/// are placed on it where their nodes are (`placed`).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/boards/{boardId}/import-canvas",
    operation_id = "importCanvas",
    tag = tag::CONTAINERS,
    params(MemberWorkspaceId, BoardId, CanvasImportQuery),
    request_body = JsonCanvas,
    responses((status = 200, description = "What the canvas made.", body = CanvasImported)),
)]
async fn handle_import_canvas(
    Delegated(ws, ..): Delegated<Write, InWorkspace>,
    Path((_, board_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<CanvasImportQuery>,
    body: Bytes,
) -> ApiResult {
    if body.len() > CANVAS_IMPORT_MAX_BYTES {
        let limit = u64::try_from(CANVAS_IMPORT_MAX_BYTES).unwrap_or(u64::MAX);
        return Err(
            AppError::too_large("imported canvas exceeds the maximum allowed size", limit)
                .with_reason(Reason::FileTooLarge),
        );
    }
    let canvas: JsonCanvas = decode_object(&body)?;
    let on = ws.app.reach(&ws.caller.user_id, &board_id).await?;
    let imported: CanvasImported = ws
        .app
        .import_canvas(&on, query.view_id.as_deref(), canvas)
        .await?;
    Ok(json_response(&imported))
}

#[cfg(test)]
mod tests {
    use super::canvas_file_name;

    #[test]
    fn a_canvas_is_named_as_its_view_and_keeps_its_extension() {
        let named = |title: &str| canvas_file_name(title).expect("a name").into_string();
        assert_eq!(named("Plan v1.2"), "Plan v1.2.canvas");
        assert_eq!(named(""), "canvas.canvas");
        assert_eq!(named(" . "), "canvas.canvas");
        assert_eq!(named("a/b"), "a_b.canvas");
        let long = named(&"계획".repeat(200));
        assert!(long.ends_with("계획.canvas"), "{long}");
        assert!(long.len() <= fvoci_model::MAX_FILENAME_BYTES, "{long}");
    }
}
