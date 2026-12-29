//! One item for a model to read: a card, a page or a unit, with its body in Markdown.

use fvoci_model::{
    ApiTokenScope, Body, Card, CompactCard, ContainerKinds, ListedFile, Page, PageNode, Unit,
    UnitKind, UnitNode,
};
use serde::Serialize;
use serde_json::{Value, json};

use super::super::arguments::{GetItemArguments, ItemKind};
use super::super::tools::{McpPayload, ToolError, enter};
use crate::api::cards::{
    BodyFormatValue, CardsListQuery, card_by_number_read, card_read, cards_of_board,
};
use crate::api::courses::{READ_DENIED as UNIT_READ_DENIED, unit_tree_read, unit_with_permission};
use crate::api::lists::files_of_card;
use crate::api::wikis::{READ_DENIED as PAGE_READ_DENIED, page_tree_read, page_with_permission};
use crate::api::workspace::InWorkspace;
use crate::app::{App, BodyInMarkdown, Caller};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

use super::{CHILDREN_GIVEN, McpResult, to_json};

/// `item`, a card, page or unit as JSON, with its body in Markdown in place of it.
fn in_markdown(mut item: Value, written: BodyInMarkdown) -> Result<McpPayload, AppError> {
    if let Value::Object(members) = &mut item {
        members.remove("body");
        members.insert("bodyMarkdown".to_owned(), Value::String(written.markdown));
        members.insert(
            "hasComplexBlocks".to_owned(),
            Value::Bool(!written.complex_blocks.is_empty()),
        );
        members.insert(
            "complexBlocks".to_owned(),
            to_json(&written.complex_blocks)?.0,
        );
    }
    Ok(McpPayload(item))
}

/// `item` of the container `container_id` as JSON, with `body` in Markdown.
async fn written(
    ws: &InWorkspace,
    container_id: &str,
    item: &impl Serialize,
    body: Option<&Body>,
) -> Result<McpPayload, AppError> {
    let markdown = ws
        .app
        .body_in_markdown(ws.markdown_reader(), container_id, body)
        .await?;
    in_markdown(to_json(item)?.0, markdown)
}

/// A card as JSON, its body in Markdown (`getCard` with `format=markdown`).
fn card_json(card: &Card) -> Result<McpPayload, AppError> {
    let mut item = to_json(card)?.0;
    if let Value::Object(members) = &mut item {
        members.remove("body");
    }
    Ok(McpPayload(item))
}

/// The card `card_id` as `getCard` with `format=markdown` answers with it, without the
/// body it reads into Markdown.
///
/// # Errors
///
/// As `getCard` answers.
pub(in crate::api::mcp) async fn card_in_markdown(
    ws: &InWorkspace,
    card_id: &str,
) -> Result<McpPayload, AppError> {
    card_json(&card_read(ws, card_id, BodyFormatValue::Markdown).await?)
}

/// The page `page_id` of the wiki `wiki_id`, as `getPage` reads it, without its body,
/// and the body.
async fn page_read(
    ws: &InWorkspace,
    wiki_id: &str,
    page_id: &str,
) -> Result<(Page, Option<Body>), AppError> {
    let block = page_with_permission(
        ws,
        wiki_id,
        page_id,
        ContainerPermission::View,
        PAGE_READ_DENIED,
    )
    .await?;
    let mut page = Page::from(block);
    let body = page.body.take();
    Ok((page, body))
}

/// The page `page_id` of the wiki `wiki_id` as JSON, its body in Markdown.
///
/// # Errors
///
/// As `getPage` answers.
pub(in crate::api::mcp) async fn page_in_markdown(
    ws: &InWorkspace,
    wiki_id: &str,
    page_id: &str,
) -> Result<McpPayload, AppError> {
    let (page, body) = page_read(ws, wiki_id, page_id).await?;
    written(ws, wiki_id, &page, body.as_ref()).await
}

/// The unit `unit_id` of the course `course_id`, as `getUnit` reads it, without its
/// body, and the body.
async fn unit_read(
    ws: &InWorkspace,
    course_id: &str,
    unit_id: &str,
) -> Result<(Unit, Option<Body>), AppError> {
    let block = unit_with_permission(
        ws,
        course_id,
        unit_id,
        ContainerPermission::View,
        UNIT_READ_DENIED,
    )
    .await?;
    let mut unit = Unit::from(block);
    let body = unit.body.take();
    Ok((unit, body))
}

/// The unit `unit_id` of the course `course_id` as JSON, its body in Markdown.
///
/// # Errors
///
/// As `getUnit` answers.
pub(in crate::api::mcp) async fn unit_in_markdown(
    ws: &InWorkspace,
    course_id: &str,
    unit_id: &str,
) -> Result<McpPayload, AppError> {
    let (unit, body) = unit_read(ws, course_id, unit_id).await?;
    written(ws, course_id, &unit, body.as_ref()).await
}

/// The files of the container `container_id` that `body` names, oldest first.
async fn files_of_body(
    app: &App,
    container_id: &str,
    body: Option<&Body>,
) -> Result<Vec<ListedFile>, AppError> {
    let mut files = Vec::new();
    for file_id in body.map_or_default(Body::file_ids) {
        if let Some(record) = app.file_record(container_id, file_id).await? {
            files.push(ListedFile::from(record));
        }
    }
    files.sort_by(|a, b| (a.created_at, &a.file_id).cmp(&(b.created_at, &b.file_id)));
    Ok(files)
}

/// The item of a page or unit: what it is in, and its identifier.
fn page_or_unit_named(arguments: &GetItemArguments) -> Result<(&str, &str), ToolError> {
    match (&arguments.container_id, &arguments.id, arguments.number) {
        (Some(container_id), Some(id), None) => Ok((container_id, id)),
        _ => Err(ToolError::arguments(
            "a page or unit is named by containerId and id, and has no number",
        )),
    }
}

pub(in crate::api::mcp) async fn get_item(
    app: &App,
    caller: &Caller,
    arguments: GetItemArguments,
) -> Result<McpPayload, ToolError> {
    let kinds = match arguments.kind {
        ItemKind::Card => ContainerKinds::BOARDS,
        ItemKind::Page => ContainerKinds::WIKIS,
        ItemKind::Unit => ContainerKinds::COURSES,
    };
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        kinds,
    )
    .await?;
    match arguments.kind {
        ItemKind::Card => card_item(&ws, &arguments).await,
        ItemKind::Page => {
            let (wiki_id, page_id) = page_or_unit_named(&arguments)?;
            let (page, body) = page_read(&ws, wiki_id, page_id).await?;
            let files = files_of_body(&ws.app, wiki_id, body.as_ref()).await?;
            let children: Vec<PageNode> = page_tree_read(&ws, wiki_id)
                .await?
                .into_iter()
                .filter(|node| node.parent_id == page.id)
                .collect();
            Ok(McpPayload(json!({
                "kind": "page",
                "item": written(&ws, wiki_id, &page, body.as_ref()).await?.0,
                "children": children,
                "files": files,
            })))
        }
        ItemKind::Unit => {
            let (course_id, unit_id) = page_or_unit_named(&arguments)?;
            let (unit, body) = unit_read(&ws, course_id, unit_id).await?;
            let files = files_of_body(&ws.app, course_id, body.as_ref()).await?;
            let children: Vec<UnitNode> = if unit.kind == UnitKind::Chapter {
                unit_tree_read(&ws, course_id)
                    .await?
                    .into_iter()
                    .filter(|node| node.parent_id == unit.id)
                    .collect()
            } else {
                Vec::new()
            };
            Ok(McpPayload(json!({
                "kind": "unit",
                "item": written(&ws, course_id, &unit, body.as_ref()).await?.0,
                "children": children,
                "files": files,
            })))
        }
    }
}

/// A card of `get_item`: by its identifier, or by its board and number.
async fn card_item(ws: &InWorkspace, arguments: &GetItemArguments) -> McpResult {
    let card = match (&arguments.id, &arguments.container_id, arguments.number) {
        (Some(card_id), board_id, None) => {
            let card = card_read(ws, card_id, BodyFormatValue::Markdown).await?;
            if board_id
                .as_ref()
                .is_some_and(|board_id| *board_id != card.board_id)
            {
                return Err(AppError::not_found("card").into());
            }
            card
        }
        (None, Some(board_id), Some(number)) => {
            let mut card = card_by_number_read(ws, board_id, &number.to_string()).await?;
            ws.app
                .put_card_in_markdown(ws.markdown_reader(), &mut card)
                .await?;
            card
        }
        _ => {
            return Err(ToolError::arguments(
                "a card is named by id, or by containerId and number",
            ));
        }
    };
    // One more than are given, to tell whether there are more.
    let below = CardsListQuery {
        parent_id: card.id.clone(),
        per_page: (CHILDREN_GIVEN + 1).to_string(),
        ..CardsListQuery::default()
    };
    let mut children: Vec<CompactCard> = cards_of_board(ws, &card.board_id, &below)
        .await?
        .into_iter()
        .map(CompactCard::from)
        .collect();
    let has_more = children.len() > CHILDREN_GIVEN;
    children.truncate(CHILDREN_GIVEN);
    let files = files_of_card(ws, &card.board_id, &card.id).await?;
    Ok(McpPayload(json!({
        "kind": "card",
        "item": card_json(&card)?.0,
        "children": children,
        "hasMoreChildren": has_more,
        "files": files,
    })))
}
