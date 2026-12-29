//! The tools that read: each enters its workspace as the route it stands for does and
//! answers with what that route answers, cut to what an agent works by.

mod items;

pub(super) use items::{card_in_markdown, get_item, page_in_markdown, unit_in_markdown};

use fvoci_model::{
    ApiTokenScope, Block, COMMENT_AGENT_TOKEN_NAME, CompactCard, ContainerKind, ContainerKinds,
    OrgKind, User, UserWorkspace, WorkspaceRole,
};
use serde::Serialize;
use serde_json::json;

use super::arguments::{
    CardOrder, ContentKind, FindPeopleArguments, GetFileTextArguments, GetOutlineArguments,
    ItemKind, ListActivityArguments, ListCardsArguments, ListCommentsArguments, ListFilesArguments,
    SearchArguments, WorkspaceArguments,
};
use super::tools::{McpPayload, ToolError, enter};
use crate::api::board_snapshot::computed_of_cards;
use crate::api::card_activity::card_activity_of;
use crate::api::cards::{CardsListQuery, cards_of_board};
use crate::api::comments::comments_of;
use crate::api::content_search::search_blocks;
use crate::api::courses::unit_tree_read;
use crate::api::files::{container_file_record, require_file_reader};
use crate::api::items::{CardItem, ItemPath, PageItem, UnitItem};
use crate::api::lists::{files_of_card, files_of_container};
use crate::api::overview::overview_of;
use crate::api::query::PagingQuery;
use crate::api::unit_progress::my_progress_in;
use crate::api::wikis::page_tree_read;
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller, Device, FILE};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// How many of the cards below a card `get_item` gives.
const CHILDREN_GIVEN: usize = 50;

/// Maximum UTF-8 byte length of extracted file text returned by `get_file_text` (32 KiB).
pub(super) const MAX_FILE_TEXT_BYTES: usize = 32 * 1024;

/// A workspace as `list_workspaces` answers with it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedWorkspace {
    id: String,
    org_id: String,
    kind: OrgKind,
    name: String,
    role: WorkspaceRole,
}

impl From<UserWorkspace> for ListedWorkspace {
    fn from(workspace: UserWorkspace) -> Self {
        Self {
            id: workspace.id,
            org_id: workspace.org_id,
            kind: workspace.kind,
            name: workspace.name,
            role: workspace.role,
        }
    }
}

/// A person as an agent is told of them: never their email.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Person {
    id: String,
    username: String,
    name: String,
}

impl From<User> for Person {
    fn from(user: User) -> Self {
        let name = if user.display_name.is_empty() {
            user.username.clone()
        } else {
            user.display_name
        };
        Self {
            id: user.id,
            username: user.username,
            name,
        }
    }
}

/// A comment as `list_comments` answers with it: its text in Markdown.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ListedComment {
    id: String,
    created_by: String,
    created_at: i64,
    updated_at: i64,
    edited_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_token_name: Option<String>,
    markdown: String,
}

type McpResult = Result<McpPayload, ToolError>;

/// `value` as JSON.
///
/// # Errors
///
/// Returns a failure of the server if it cannot be written as JSON.
pub(super) fn to_json(value: &impl Serialize) -> Result<McpPayload, AppError> {
    serde_json::to_value(value)
        .map(McpPayload)
        .map_err(|error| AppError::internal(format_args!("an answer as JSON: {error}")))
}

/// Text of an optional argument as a query takes it: empty for none.
pub(super) fn text(value: Option<impl ToString>) -> String {
    value.map_or_default(|value| value.to_string())
}

/// The page a route counts from 0 of one a tool counts from 1, as people do.
pub(super) fn from_one(page: Option<u32>) -> Result<Option<u32>, ToolError> {
    page.map(|page| {
        page.checked_sub(1)
            .ok_or_else(|| ToolError::arguments("page counts from 1"))
    })
    .transpose()
}

async fn enter_read(
    app: &App,
    caller: &Caller,
    workspace_id: &str,
    kinds: ContainerKinds,
) -> Result<InWorkspace, AppError> {
    enter(app, caller, workspace_id, ApiTokenScope::Read, kinds).await
}

pub(super) async fn list_workspaces(app: &App, caller: &Caller) -> McpResult {
    caller.require_scope(ApiTokenScope::Read)?;
    let workspaces: Vec<ListedWorkspace> = app
        .workspaces_let_in(caller.asker())
        .await?
        .into_iter()
        .map(ListedWorkspace::from)
        .collect();
    Ok(McpPayload(json!({ "workspaces": workspaces })))
}

pub(super) async fn overview(
    app: &App,
    caller: &Caller,
    arguments: WorkspaceArguments,
) -> McpResult {
    let ws = enter_read(app, caller, &arguments.workspace_id, ContainerKinds::EVERY).await?;
    Ok(to_json(&overview_of(&ws).await?)?)
}

pub(super) async fn find_people(
    app: &App,
    caller: &Caller,
    arguments: FindPeopleArguments,
) -> McpResult {
    let ws = enter_read(app, caller, &arguments.workspace_id, ContainerKinds::BOARDS).await?;
    let people: Vec<Person> = ws
        .app
        .search_users_in_workspace(
            &ws.caller.user_id,
            &ws.workspace_id,
            ws.role,
            arguments.q.as_deref().unwrap_or_default(),
        )
        .await?
        .into_iter()
        .map(Person::from)
        .collect();
    Ok(McpPayload(json!({ "people": people })))
}

pub(super) async fn search(app: &App, caller: &Caller, arguments: SearchArguments) -> McpResult {
    let ws = enter_read(app, caller, &arguments.workspace_id, ContainerKinds::EVERY).await?;
    let kind = text(arguments.kind.map(ContentKind::as_str));
    let within = arguments.container_id.as_deref();
    let hits = search_blocks(&ws, arguments.q, kind, text(arguments.limit), within).await?;
    Ok(McpPayload(json!({ "hits": hits })))
}

pub(super) async fn list_cards(
    app: &App,
    caller: &Caller,
    arguments: ListCardsArguments,
) -> McpResult {
    let ws = enter_read(app, caller, &arguments.workspace_id, ContainerKinds::BOARDS).await?;
    let query = CardsListQuery {
        page: text(from_one(arguments.page)?),
        per_page: text(arguments.per_page),
        q: text(arguments.q),
        parent_id: text(arguments.parent_id),
        assignee_id: text(arguments.assignee_id),
        property_id: text(arguments.property_id),
        property_value: text(arguments.property_value),
        updated_since: text(arguments.updated_since),
        sort: text(arguments.sort.map(CardOrder::as_str)),
        ..CardsListQuery::default()
    };
    let cards = cards_of_board(&ws, &arguments.board_id, &query).await?;
    let computed = computed_of_cards(&ws, &arguments.board_id, &cards).await?;
    let cards: Vec<CompactCard> = cards.into_iter().map(CompactCard::from).collect();
    Ok(McpPayload(json!({ "cards": cards, "computed": computed })))
}

pub(super) async fn get_outline(
    app: &App,
    caller: &Caller,
    arguments: GetOutlineArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::WIKIS.union(ContainerKinds::COURSES),
    )
    .await?;
    let container_id = arguments.container_id.as_str();
    // Which it is is told only of one the caller reads: of any other, the answer is
    // that there is none, as the routes answer.
    let kind = ws
        .app
        .container_access(&ws.caller.user_id, container_id)
        .await?
        .filter(|access| access.grant.allows(ContainerPermission::View))
        .map(|access| access.container.kind);
    match kind {
        Some(ContainerKind::Wiki) => {
            let ws = ws.reaching(ContainerKinds::WIKIS);
            let pages = page_tree_read(&ws, container_id).await?;
            Ok(McpPayload(json!({ "kind": "wiki", "pages": pages })))
        }
        Some(ContainerKind::Course) => {
            let ws = ws.reaching(ContainerKinds::COURSES);
            let units = unit_tree_read(&ws, container_id).await?;
            let progress = my_progress_in(&ws, container_id).await?;
            let body = json!({ "kind": "course", "units": units, "myProgress": progress });
            Ok(McpPayload(body))
        }
        _ => Err(AppError::not_found("board").into()),
    }
}

pub(super) async fn list_comments(
    app: &App,
    caller: &Caller,
    arguments: ListCommentsArguments,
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
    let (container_id, item_id) = (&arguments.container_id, &arguments.item_id);
    let item = ItemPath::named(container_id, item_id);
    let comments = match arguments.kind {
        ItemKind::Card => comments_of::<CardItem>(&ws, &item).await?,
        ItemKind::Page => comments_of::<PageItem>(&ws, &item).await?,
        ItemKind::Unit => comments_of::<UnitItem>(&ws, &item).await?,
    };
    let mut listed = Vec::with_capacity(comments.len());
    for comment in comments {
        listed.push(listed_comment(&ws, container_id, comment).await?);
    }
    Ok(McpPayload(json!({ "comments": listed })))
}

#[derive(Serialize)]
struct ActivityAnswer<'a> {
    lines: &'a [fvoci_model::CardEvent],
}

pub(super) async fn list_activity(
    app: &App,
    caller: &Caller,
    arguments: ListActivityArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::BOARDS,
    )
    .await?;
    let query = PagingQuery {
        page: text(from_one(arguments.page)?),
        per_page: text(arguments.per_page),
    };
    let lines = card_activity_of(&ws, &arguments.card_id, query).await?;
    Ok(to_json(&ActivityAnswer { lines: &lines })?)
}

/// `comment`, of the container `container_id`, as `list_comments` lists it.
///
/// # Errors
///
/// Returns the store's error.
pub(super) async fn listed_comment(
    ws: &InWorkspace,
    container_id: &str,
    comment: Block,
) -> Result<ListedComment, AppError> {
    let written = ws
        .app
        .body_in_markdown(ws.markdown_reader(), container_id, comment.body.as_ref())
        .await?;
    Ok(ListedComment {
        agent_token_name: comment
            .fields
            .get_str(COMMENT_AGENT_TOKEN_NAME)
            .map(str::to_owned),
        id: comment.id,
        created_by: comment.created_by,
        created_at: comment.created_at,
        updated_at: comment.updated_at,
        edited_at: comment.edited_at,
        markdown: written.markdown,
    })
}

pub(super) async fn list_files(
    app: &App,
    caller: &Caller,
    arguments: ListFilesArguments,
) -> McpResult {
    let files = match &arguments.card {
        None => {
            let ws =
                enter_read(app, caller, &arguments.workspace_id, ContainerKinds::EVERY).await?;
            files_of_container(&ws, &arguments.container_id).await?
        }
        Some(card_id) => {
            let ws =
                enter_read(app, caller, &arguments.workspace_id, ContainerKinds::BOARDS).await?;
            files_of_card(&ws, &arguments.container_id, card_id).await?
        }
    };
    Ok(McpPayload(json!({ "files": files })))
}

/// Extracted text of a file as `get_file_text` answers with it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FileTextAnswer<'a> {
    file_id: &'a str,
    name: &'a str,
    extension: &'a str,
    size: i64,
    search_text: &'a str,
    truncated: bool,
}

/// Truncates `text` to at most `max_bytes` UTF-8 bytes without splitting a character.
pub(super) fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> (&str, bool) {
    if text.len() <= max_bytes {
        return (text, false);
    }
    let cut = text.floor_char_boundary(max_bytes);
    (&text[..cut], true)
}

pub(super) async fn get_file_text(
    app: &App,
    caller: &Caller,
    arguments: GetFileTextArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::SHARED,
    )
    .await?;
    require_file_reader(&ws.app, &ws.caller.user_id, &arguments.container_id).await?;
    if arguments.file.is_empty() || arguments.file.contains('\0') {
        return Err(AppError::not_found(FILE).into());
    }
    let record = container_file_record(&ws.app, &arguments.container_id, &arguments.file).await?;
    let (excerpt, truncated) = truncate_utf8_bytes(&record.search_text, MAX_FILE_TEXT_BYTES);
    Ok(to_json(&FileTextAnswer {
        file_id: &record.stored_name,
        name: &record.name,
        extension: &record.extension,
        size: record.size,
        search_text: excerpt,
        truncated,
    })?)
}

pub(super) async fn today(
    app: &App,
    caller: &Caller,
    arguments: WorkspaceArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::EVERY,
    )
    .await?
    .require_no_guest()?;
    // A tool call says nothing of a device: the day of the zone of the settings.
    let today = ws
        .app
        .workspace_today(&ws.workspace_id, &ws.caller.user_id, &Device::default())
        .await?;
    Ok(to_json(&today)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_utf8_bytes_keeps_char_boundaries_and_flags_truncation() {
        assert_eq!(truncate_utf8_bytes("", MAX_FILE_TEXT_BYTES), ("", false));

        let exact = "a".repeat(MAX_FILE_TEXT_BYTES);
        let (out, truncated) = truncate_utf8_bytes(&exact, MAX_FILE_TEXT_BYTES);
        assert!(!truncated, "exact 32 KiB text must not report truncation");
        assert_eq!(out.len(), MAX_FILE_TEXT_BYTES);

        let over = "a".repeat(MAX_FILE_TEXT_BYTES + 1);
        let (out, truncated) = truncate_utf8_bytes(&over, MAX_FILE_TEXT_BYTES);
        assert!(truncated, "32 KiB + 1 byte must report truncation");
        assert_eq!(out.len(), MAX_FILE_TEXT_BYTES);

        // 3-byte Korean Hangul: 32768 % 3 == 2, so boundary truncates cleanly at 32766 bytes.
        let hangul = "가".repeat(12_000);
        let (out, truncated) = truncate_utf8_bytes(&hangul, MAX_FILE_TEXT_BYTES);
        assert!(truncated, "36000-byte Hangul text must truncate");
        assert_eq!(out.len(), 32_766, "must align to 3-byte char boundary");
        assert!(out.ends_with('가'), "must keep intact trailing char");

        // 1-byte prefix + 4-byte emoji: 32768 leaves 3 bytes of the final emoji -> cut to 32765.
        let emoji = format!("a{}", "🔥".repeat(9_000));
        let (out, truncated) = truncate_utf8_bytes(&emoji, MAX_FILE_TEXT_BYTES);
        assert!(truncated, "emoji text must truncate");
        assert_eq!(out.len(), 32_765, "must align to 4-byte char boundary");
        assert!(out.ends_with('🔥'), "must keep intact trailing emoji");
    }
}
