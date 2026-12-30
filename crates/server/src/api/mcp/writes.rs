//! The tools that write: each makes the request of the route it stands for, typed as
//! the route reads it, and hands it to what the route does with it, so that what is
//! checked of a change, who is told of it and how it is kept (the version before an
//! agent's, the agent's own, a body added to while people type) are the route's.

mod page_or_unit;

use fvoci_model::{
    ApiTokenScope, Body, BodyChange, Card, CardBatchPatch, CardPatch, CompactCard, ContainerKinds,
    LastPositionChange, UnitProgressUpdate,
};
use serde_json::json;

use self::page_or_unit::{save_page, save_unit};
use super::arguments::{
    ItemKind, PageOrUnit, PostCommentArguments, ProgressArguments, SaveCardArguments,
    SaveCardsArguments, SavePageOrUnitArguments,
};
use super::done::{Done, READ_AT_ALONE, one_body};
use super::reads::{card_in_markdown, listed_comment, to_json};
use super::tools::{McpPayload, ToolError, enter};
use crate::api::access::require_container_permission;
use crate::api::board_ops::batch_patch_cards_with;
use crate::api::card_markdown::append_to_card;
use crate::api::cards::{card_with_permission, create_card_with, patch_card_with};
use crate::api::comments::{CommentParentKind, CommenterOf};
use crate::api::items::{CardItem, ItemPath, PageItem, UnitItem};
use crate::api::unit_progress::{ProgressToRecord, progress_update_to_record};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller, ChangeNotification, NewCardRequest};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// What a page or unit is changed with to be denied.
const CHANGE_DENIED: &str = "access denied to change it";

/// The body `markdown` writes whole over `current` in the container `container_id`,
/// checked as the routes check it before they write it.
async fn body_checked(
    ws: &InWorkspace,
    container_id: &str,
    current: Option<&Body>,
    markdown: &str,
) -> Result<BodyChange, AppError> {
    let change = ws
        .app
        .body_of_markdown_in_container(container_id, current, markdown)
        .await?;
    ws.app
        .check_body_files(container_id, change.new_body())
        .await
        .map_err(|error| error.moved("/body", "/bodyMarkdown"))?;
    Ok(change)
}

pub(super) async fn save_card(
    app: &App,
    caller: &Caller,
    arguments: SaveCardArguments,
) -> Result<McpPayload, ToolError> {
    one_body(
        arguments.body_markdown.as_ref(),
        arguments.append_markdown.as_ref(),
    )?;
    let writes_whole = arguments.title.is_some()
        || arguments.icon.is_some()
        || arguments.parent_id.is_some()
        || arguments.properties.is_some()
        || arguments.deleted_properties.is_some()
        || arguments.recurrence.is_some()
        || arguments.body_markdown.is_some();
    if arguments.read_at.is_some() && !writes_whole {
        return Err(ToolError::arguments(READ_AT_ALONE));
    }
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::BOARDS,
    )
    .await?;
    match (arguments.card_id.clone(), arguments.board_id.clone()) {
        (None, Some(board_id)) => new_card(&ws, &board_id, arguments).await,
        (Some(card_id), None) => change_card(&ws, &card_id, arguments).await,
        _ => Err(ToolError::arguments(
            "boardId makes a card and cardId changes one: send one of them",
        )),
    }
}

pub(super) async fn save_cards(
    app: &App,
    caller: &Caller,
    arguments: SaveCardsArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::BOARDS,
    )
    .await?;
    let batch = CardBatchPatch {
        card_ids: arguments.card_ids,
        updated_properties: arguments.properties.unwrap_or_default(),
        deleted_properties: arguments.deleted_properties.unwrap_or_default(),
        ..CardBatchPatch::default()
    };
    let cards: Vec<CompactCard> =
        batch_patch_cards_with(&ws, &arguments.board_id, &batch, ChangeNotification::Send)
            .await?
            .into_iter()
            .map(CompactCard::from)
            .collect();
    Ok(McpPayload(json!({ "cards": cards })))
}

/// Makes a card on the board `board_id`. Its body, if it has one, is checked before the
/// card is made and written after it as the agent's change, as a page's is: kept as a
/// version by the token, and told to the card's people as the agent's.
async fn new_card(
    ws: &InWorkspace,
    board_id: &str,
    arguments: SaveCardArguments,
) -> Result<McpPayload, ToolError> {
    if arguments.read_at.is_some() || arguments.deleted_properties.is_some() {
        return Err(ToolError::arguments(
            "readAt and deletedProperties change a card: a new card has neither",
        ));
    }
    // A new card has no body to add to: what is added is its body.
    let body_markdown = arguments.body_markdown.or(arguments.append_markdown);
    if let Some(markdown) = &body_markdown {
        // Asked before anything of the board is read for the body.
        require_container_permission(
            &ws.app,
            &ws.caller.user_id,
            board_id,
            ContainerPermission::ManageCards,
            "access denied to create card",
        )
        .await?;
        body_checked(ws, board_id, None, markdown).await?;
    }
    let card = Card {
        title: arguments.title.unwrap_or_default(),
        icon: arguments.icon.unwrap_or_default(),
        parent_id: arguments.parent_id.unwrap_or_default(),
        properties: arguments.properties.unwrap_or_default(),
        recurrence: arguments.recurrence.flatten(),
        ..Card::default()
    };
    let request = NewCardRequest {
        card,
        document: BodyChange::Keep,
    };
    let card = create_card_with(ws, board_id, request, ChangeNotification::Send).await?;
    let done = Done::made(&card.id);
    if let Some(markdown) = body_markdown {
        let patch = CardPatch {
            body_markdown: Some(markdown),
            read_at: Some(card.updated_at),
            ..CardPatch::default()
        };
        patch_card_with(ws, &card.id, patch, ChangeNotification::Send)
            .await
            .map_err(|error| done.told(error))?;
    }
    done.finish(card_in_markdown(ws, &card.id).await)
}

/// Changes the card `card_id`: the fields first, then what is added to the body.
async fn change_card(
    ws: &InWorkspace,
    card_id: &str,
    arguments: SaveCardArguments,
) -> Result<McpPayload, ToolError> {
    // What is added after the other changes is checked before them, so that nothing is
    // changed when it is refused.
    if let Some(markdown) = &arguments.append_markdown {
        let card = card_with_permission(
            &ws.app,
            &ws.caller.user_id,
            card_id,
            ContainerPermission::ManageCards,
            "access denied to change card",
        )
        .await?;
        ws.app
            .markdown_to_append(&card.container_id, markdown)
            .await?;
    }
    let patch = CardPatch {
        parent_id: arguments.parent_id,
        title: arguments.title,
        icon: arguments.icon,
        updated_properties: arguments.properties.unwrap_or_default(),
        deleted_properties: arguments.deleted_properties.unwrap_or_default(),
        body: BodyChange::Keep,
        read_at: arguments.read_at,
        body_markdown: arguments.body_markdown,
        recurrence: arguments.recurrence,
    };
    let mut done = Done::changing(card_id);
    if patch != CardPatch::default() {
        patch_card_with(ws, card_id, patch, ChangeNotification::Send).await?;
        done.wrote();
    } else if arguments.append_markdown.is_none() {
        return Err(ToolError::arguments("there is nothing to change"));
    }
    // The body's room is asked for last, by the one write that keeps what its editors
    // type.
    if let Some(markdown) = &arguments.append_markdown {
        append_to_card(ws, card_id, markdown)
            .await
            .map_err(|error| done.told(error))?;
        done.wrote();
    }
    done.finish(card_in_markdown(ws, card_id).await)
}

pub(super) async fn save_page_or_unit(
    app: &App,
    caller: &Caller,
    arguments: SavePageOrUnitArguments,
) -> Result<McpPayload, ToolError> {
    one_body(
        arguments.body_markdown.as_ref(),
        arguments.append_markdown.as_ref(),
    )?;
    if arguments.id.is_some() && (arguments.parent_id.is_some() || arguments.after.is_some()) {
        return Err(ToolError::arguments(
            "parentId and after place a new one; one that is there stays where it is",
        ));
    }
    if arguments.id.is_none() && arguments.read_at.is_some() {
        return Err(ToolError::arguments("readAt is of one that is changed"));
    }
    let writes_whole =
        arguments.title.is_some() || arguments.icon.is_some() || arguments.body_markdown.is_some();
    if arguments.read_at.is_some() && !writes_whole {
        return Err(ToolError::arguments(READ_AT_ALONE));
    }
    match arguments.kind {
        PageOrUnit::Page => save_page(app, caller, arguments).await,
        PageOrUnit::Unit => save_unit(app, caller, arguments).await,
    }
}

/// What a page's or unit's body is to be written whole with, and what is to be added
/// after it, both checked before anything is written.
struct BodyWrites {
    /// The body written whole, with the fields.
    whole: BodyChange,
    /// The Markdown added after them.
    added: Option<String>,
}

/// The page or unit whose body is written: one that is made, or one that is there,
/// with its body.
#[derive(Clone, Copy)]
enum Written<'a> {
    New,
    There(Option<&'a Body>),
}

/// The writes of the body of a page or unit of the container `container_id`, checked
/// as the routes check them: a new one has no body to add to, and what is added is its
/// body.
async fn body_writes(
    ws: &InWorkspace,
    container_id: &str,
    written: Written<'_>,
    body_markdown: Option<String>,
    append_markdown: Option<String>,
) -> Result<BodyWrites, AppError> {
    let (whole, added, current) = match written {
        Written::New => (body_markdown.or(append_markdown), None, None),
        Written::There(current) => (body_markdown, append_markdown, current),
    };
    let whole = match whole {
        None => BodyChange::Keep,
        Some(markdown) => body_checked(ws, container_id, current, &markdown).await?,
    };
    if let Some(markdown) = &added {
        ws.app.markdown_to_append(container_id, markdown).await?;
    }
    Ok(BodyWrites { whole, added })
}

/// Of the page or unit `current`, if it is there, its body as it is written.
fn written_of(current: Option<&Option<Body>>) -> Written<'_> {
    current.map_or(Written::New, |body| Written::There(body.as_ref()))
}

/// The progress `progress` says, checked before anything is written.
async fn progress_checked(
    ws: &InWorkspace,
    course_id: &str,
    progress: Option<&ProgressArguments>,
) -> Result<Option<ProgressToRecord>, AppError> {
    let Some(progress) = progress else {
        return Ok(None);
    };
    let update = UnitProgressUpdate {
        completed: progress.completed,
        last_position: progress
            .last_position
            .clone()
            .map_or(LastPositionChange::Keep, LastPositionChange::Set),
    };
    Ok(Some(
        progress_update_to_record(ws, course_id, &update).await?,
    ))
}

/// Refuses a page or unit to be made in the container `container_id` by a caller who
/// may not, before anything of it is read for the body: as the route asks.
async fn may_make_in(ws: &InWorkspace, container_id: &str, what: &str) -> Result<(), AppError> {
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        container_id,
        ContainerPermission::ManageCards,
        &format!("access denied to create {what}"),
    )
    .await
}

pub(super) async fn post_comment(
    app: &App,
    caller: &Caller,
    arguments: PostCommentArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::EVERY,
    )
    .await?;
    let item = ItemPath::named(&arguments.container_id, &arguments.item_id);
    match arguments.kind {
        ItemKind::Card => comment_on::<CardItem>(ws, item, &arguments.markdown).await,
        ItemKind::Page => comment_on::<PageItem>(ws, item, &arguments.markdown).await,
        ItemKind::Unit => comment_on::<UnitItem>(ws, item, &arguments.markdown).await,
    }
}

/// Writes the comment saying `markdown` on `item`, as the route that comments on a `K`
/// does, and answers with it as `list_comments` lists it.
async fn comment_on<K: CommentParentKind>(
    ws: InWorkspace,
    item: ItemPath,
    markdown: &str,
) -> Result<McpPayload, ToolError> {
    let commenter = CommenterOf::<K>::admit(ws, item).await?;
    let app = &commenter.ws.app;
    let cid = commenter.on.container_id();
    let text = app
        .comment_text_of_markdown_in_container(cid, markdown, "markdown")
        .await?;
    let asked = (K::WHAT, K::CREATE_DENIED);
    let comment = app
        .create_comment(
            &commenter.on,
            &commenter.parent,
            text,
            asked,
            ChangeNotification::Send,
        )
        .await?;
    let done = Done::made(&comment.id);
    let listed = listed_comment(&commenter.ws, cid, comment)
        .await
        .map_err(|error| done.told(error))?;
    done.finish(to_json(&listed))
}
