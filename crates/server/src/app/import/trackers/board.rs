//! The board an export of issues makes: its properties ([`Properties`]), a card for
//! each issue with its values, description and comments, parents and "is blocked by"
//! as [`super::links`] gives them, a Kanban view by status and, where issues have days,
//! a Gantt view that draws the dependencies.

use std::collections::HashSet;

use fvoci_model::{
    BLOCK_TITLE_MAX_CHARS, Block, BlockType, Container, ContainerKind, ContainerVisibility,
    JsonMap, RelationLink, check_date_value, new_id, spread_view_orders,
};
use fvoci_model::{CARD_VALUES_FIELD, CONTENT_ORDER_FIELD, PAGE_ORDER_FIELD};
use serde_json::{Value, json};

use super::links::{Keys, parents, predecessors};
use super::properties::Properties;
use super::text::{MOST_TEXT_BYTES, attribution, plain_markdown};
use super::{Export, Issue, IssueComment, TrackerLimits};
use crate::app::import::markdown::{
    BodyContext, ExternalOnlyResolver, blocks_to_body, markdown_to_blocks, text_paragraph,
};
use crate::app::import::markdown_nodes::BodyBudget;
use crate::app::import::staged::StagedContainer;
use crate::app::import::summary::{ImportFormat, ImportSummary, ImportWarningCode, truncate_chars};
use crate::error::{AppError, ErrorKind};

/// The most characters of a text value (a key, an assignee's name).
const TEXT_VALUE_CHARS: usize = 200;

/// Builds the board of `export`. A description or comment past the limits of a body is
/// left out of its card, and the summary tells so.
///
/// # Errors
///
/// Returns 413 past the nodes all bodies of an import hold together, and the error of a
/// conversion past its deadline.
pub(crate) fn build_board(
    format: ImportFormat,
    export: Export,
    limits: &TrackerLimits,
    summary: &mut ImportSummary,
) -> Result<StagedContainer, AppError> {
    let issues = without_repeated_keys(export.issues, summary);
    note_numbering(format, &issues, summary);
    let keys = Keys::of(&issues);
    let parent = parents(&issues, &keys, summary);
    let before = predecessors(&issues, &keys, summary);
    let props = Properties::of(&issues, &before, summary);
    let board_id = new_id();
    let card_ids: Vec<String> = issues.iter().map(|_| new_id()).collect();

    let mut budget = BodyBudget::default();
    let mut blocks = views(&board_id, &props);
    let mut comments = Vec::new();
    let mut cards = Vec::with_capacity(issues.len());
    for (at, issue) in issues.into_iter().enumerate() {
        limits.deadline.check()?;
        let mut values = props.values_of(&issue);
        if let Some(relation) = &props.relation
            && !before[at].is_empty()
        {
            let links = before[at]
                .iter()
                .map(|&pred| RelationLink::new(card_ids[pred].clone()).to_value())
                .collect();
            values.insert(relation.clone(), Value::Array(links));
        }
        let card = Card {
            id: &card_ids[at],
            parent: parent[at].map_or_else(String::new, |above| card_ids[above].clone()),
            values,
        };
        let rank = props.status_rank(&issue);
        comments.extend(comment_blocks(
            &board_id,
            &card,
            &issue,
            limits,
            &mut budget,
            summary,
        )?);
        let title = card_title(format, &issue);
        let block = card_block(
            &board_id,
            card,
            &issue,
            &title,
            limits,
            &mut budget,
            summary,
        )?;
        cards.push((block, rank, at));
    }
    // Kanban order: by status column, then as the export had them.
    cards.sort_by_key(|(_, rank, at)| (*rank, *at));
    let orders = spread_view_orders(cards.len());
    for ((mut card, _, _), order) in cards.into_iter().zip(orders) {
        card.fields
            .insert(PAGE_ORDER_FIELD.to_owned(), Value::String(order));
        blocks.push(card);
    }
    blocks.extend(comments);

    let title = clean_title(
        &export.title,
        &format!("{} import", tracker_name(format)),
        summary,
    );
    let container = Container {
        id: board_id,
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title,
        card_properties: props.definitions,
        ..Container::default()
    };
    Ok(StagedContainer {
        container,
        blocks,
        files: Vec::new(),
    })
}

/// What a card is made of besides its issue.
struct Card<'a> {
    id: &'a str,
    parent: String,
    values: JsonMap,
}

/// The name a tracker goes by.
pub(crate) const fn tracker_name(format: ImportFormat) -> &'static str {
    match format {
        ImportFormat::Jira => "Jira",
        ImportFormat::Linear => "Linear",
        ImportFormat::Github => "GitHub Issues",
        ImportFormat::Asana => "Asana",
        ImportFormat::Fvoci => "fvoci",
        ImportFormat::Trello => "Trello",
        ImportFormat::Notion => "Notion",
        ImportFormat::Obsidian => "Obsidian",
        ImportFormat::Ics => "iCalendar",
        ImportFormat::Todoist => "Todoist",
        ImportFormat::Ticktick => "TickTick",
        ImportFormat::MsTodo => "Microsoft To Do",
        ImportFormat::Dayone => "Day One",
        ImportFormat::Confluence => "Confluence",
        ImportFormat::Evernote => "Evernote",
        ImportFormat::Keep => "Google Keep",
        ImportFormat::Bear => "Bear",
        ImportFormat::AppleNotes => "Apple Notes",
        ImportFormat::Logseq => "Logseq",
        ImportFormat::Roam => "Roam Research",
    }
}

/// Tells that the board numbers its cards anew (`#1`, `#2`, …), as it numbers every
/// card made on it: the tracker's keys are in the cards' titles and "Issue Key", and
/// what descriptions and comments say of `#412` or `DEV-99` names the tracker's issues.
fn note_numbering(format: ImportFormat, issues: &[Issue], summary: &mut ImportSummary) {
    if format == ImportFormat::Asana || issues.is_empty() {
        return;
    }
    summary.push_warning(
        ImportWarningCode::UnresolvedReference,
        tracker_name(format),
        "the cards are numbered anew (#1, #2, …): each issue's key is at the start of its \
         card's title and in \"Issue Key\", and a key named in a description or comment \
         is the tracker's, not the card's number",
    );
}

/// The title of an issue's card: the tracker's key first, where people read it (not
/// Asana's task ID), so that searching the board finds the issue by its key.
fn card_title(format: ImportFormat, issue: &Issue) -> String {
    let title = issue.title.trim();
    let key = issue.key.trim();
    if format == ImportFormat::Asana || title.is_empty() || title.starts_with(key) {
        return title.to_owned();
    }
    format!("{key} {title}")
}

/// The issues of an export without those whose key an issue before them has, or that
/// have none.
fn without_repeated_keys(issues: Vec<Issue>, summary: &mut ImportSummary) -> Vec<Issue> {
    let mut seen = HashSet::new();
    issues
        .into_iter()
        .filter(|issue| {
            if issue.key.trim().is_empty() {
                let what = truncate_chars(&issue.title, 80);
                summary.push_skipped(
                    ImportWarningCode::UnsupportedEntrySkipped,
                    what,
                    "an issue without a key is left out",
                );
                return false;
            }
            if seen.insert(issue.key.clone()) {
                return true;
            }
            summary.push_skipped(
                ImportWarningCode::UnsupportedEntrySkipped,
                &issue.key,
                "another issue of the export has this key; the first is kept",
            );
            false
        })
        .collect()
}

fn card_block(
    board_id: &str,
    card: Card<'_>,
    issue: &Issue,
    title: &str,
    limits: &TrackerLimits,
    budget: &mut BodyBudget,
    summary: &mut ImportSummary,
) -> Result<Block, AppError> {
    let body = markdown_body(
        &issue.description,
        BodyContext::Document,
        &issue.key,
        limits,
        summary,
    )
    .and_then(blocks_to_body);
    let body = left_out_where_past(body, &issue.key, "its description", summary)?.flatten();
    budget.charge(body.as_ref())?;
    let mut fields = JsonMap::new();
    fields.insert(CARD_VALUES_FIELD.to_owned(), Value::Object(card.values));
    fields.insert(CONTENT_ORDER_FIELD.to_owned(), Value::Array(Vec::new()));
    Ok(Block {
        id: card.id.to_owned(),
        container_id: board_id.to_owned(),
        parent_id: card.parent,
        block_type: BlockType::Card,
        title: clean_title(title, &issue.key, summary),
        fields,
        body,
        ..Block::default()
    })
}

/// The comments of the card of `issue`, oldest first, each opening with who wrote it and
/// when as text (a comment is stored as made now).
fn comment_blocks(
    board_id: &str,
    card: &Card<'_>,
    issue: &Issue,
    limits: &TrackerLimits,
    budget: &mut BodyBudget,
    summary: &mut ImportSummary,
) -> Result<Vec<Block>, AppError> {
    let mut ordered: Vec<&IssueComment> = issue.comments.iter().collect();
    ordered.sort_by_key(|comment| comment.created_at.unwrap_or(0));
    let mut blocks = Vec::with_capacity(ordered.len());
    for comment in ordered {
        limits.deadline.check()?;
        let author = comment.author.trim();
        // The author is named as text only: no account of the workspace is linked.
        let mut nodes = vec![text_paragraph(&attribution(author, comment.created_at))];
        let body = markdown_body(
            &comment.markdown,
            BodyContext::Comment,
            author,
            limits,
            summary,
        )
        .and_then(|converted| {
            nodes.extend(converted);
            blocks_to_body(nodes)
        });
        let Some(body) = left_out_where_past(body, &issue.key, "a comment", summary)? else {
            continue;
        };
        budget.charge(body.as_ref())?;
        blocks.push(Block {
            id: new_id(),
            container_id: board_id.to_owned(),
            parent_id: card.id.to_owned(),
            block_type: BlockType::Comment,
            body,
            ..Block::default()
        });
    }
    Ok(blocks)
}

/// What a body made of one text is: `None` where the text is past the limits of a body
/// (or its Markdown past [`MOST_TEXT_BYTES`]), as the summary tells of `what` of the
/// issue `key`.
///
/// # Errors
///
/// Returns any other error of making it.
fn left_out_where_past<T>(
    made: Result<T, AppError>,
    key: &str,
    what: &str,
    summary: &mut ImportSummary,
) -> Result<Option<T>, AppError> {
    match made {
        Ok(made) => Ok(Some(made)),
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::BadRequest | ErrorKind::PayloadTooLarge
            ) =>
        {
            summary.push_skipped(
                ImportWarningCode::UnsupportedEntrySkipped,
                key,
                format!("{what} is left out: {error}"),
            );
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// The nodes of `markdown`, its notices told in the summary under `item`.
///
/// # Errors
///
/// Returns 413 for Markdown past [`MOST_TEXT_BYTES`], and 400 or 413 for one past the
/// limits of a body.
fn markdown_body(
    markdown: &str,
    context: BodyContext,
    item: &str,
    limits: &TrackerLimits,
    summary: &mut ImportSummary,
) -> Result<Vec<Value>, AppError> {
    if markdown.trim().is_empty() {
        return Ok(Vec::new());
    }
    if markdown.len() > MOST_TEXT_BYTES {
        return Err(AppError::too_large(
            format_args!(
                "its Markdown is more than {MOST_TEXT_BYTES} bytes, more than a body holds"
            ),
            u64::try_from(MOST_TEXT_BYTES).unwrap_or(u64::MAX),
        ));
    }
    let read = |text: &str| {
        markdown_to_blocks(
            text,
            context,
            limits.markdown_depth,
            &mut ExternalOnlyResolver,
        )
    };
    let converted = match read(markdown) {
        Ok(converted) => Ok(converted),
        // Markdown nested deeper than a body takes: the text is kept, as plain text.
        Err(error) if error.kind() == ErrorKind::BadRequest => {
            summary.push_warning(
                ImportWarningCode::MarkdownDegraded,
                item,
                "its text nests deeper than a body takes; it is kept as plain text",
            );
            read(&plain_markdown(markdown))
        }
        Err(error) => Err(error),
    }
    .map_err(|error| error.context(format!("the issue {}", truncate_chars(item, 80))))?;
    for notice in converted.notices {
        summary.push_warning(notice.code, item, notice.reason);
    }
    Ok(converted.nodes)
}

/// The views of the board: a Kanban by status and, where issues have days, a Gantt
/// chart of them that draws "is blocked by".
fn views(board_id: &str, props: &Properties) -> Vec<Block> {
    let shown = props.shown();
    let common = json!({
        "shownProperties": shown,
        "hiddenGroups": [],
        "collapsedGroups": [],
        "sort": [],
        "filter": {"operation": "and", "filters": []},
        "columnWidths": {},
        "columnCalculations": {},
        "groupCalculations": {},
        "defaultTemplateId": "",
    });
    let mut kanban = object(common.clone());
    kanban.insert("viewType".to_owned(), json!("board"));
    kanban.insert("groupBy".to_owned(), json!(props.status.id));
    kanban.insert("visibleGroups".to_owned(), json!(props.status.option_ids));
    let mut views = vec![view_block(board_id, "Board", kanban)];
    if let Some(dates) = &props.dates {
        let mut gantt = object(common);
        gantt.insert("viewType".to_owned(), json!("gantt"));
        gantt.insert("dateProperty".to_owned(), json!(dates));
        gantt.insert("ganttZoom".to_owned(), json!("week"));
        if let Some(relation) = &props.relation {
            gantt.insert("dependencyPropertyId".to_owned(), json!(relation));
        }
        views.push(view_block(board_id, "Timeline", gantt));
    }
    views
}

fn view_block(board_id: &str, title: &str, fields: JsonMap) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::View,
        title: title.to_owned(),
        fields,
        ..Block::default()
    }
}

fn object(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map,
        _ => JsonMap::new(),
    }
}

/// The date value of a card that starts on `start` and is due on `due`: a range where
/// both are and the due day is later, else the one day.
pub(crate) fn date_value(start: Option<&str>, due: Option<&str>) -> Option<JsonMap> {
    let mut map = JsonMap::new();
    match (start, due) {
        (Some(from), Some(to)) if to > from => {
            map.insert("from".to_owned(), json!(from));
            map.insert("to".to_owned(), json!(to));
        }
        (_, Some(day)) | (Some(day), None) => {
            map.insert("from".to_owned(), json!(day));
        }
        (None, None) => return None,
    }
    check_date_value(&map).ok()?;
    Some(map)
}

/// A text value: trimmed and at most [`TEXT_VALUE_CHARS`] characters.
pub(crate) fn text_value(text: &str) -> String {
    truncate_chars(text.trim(), TEXT_VALUE_CHARS)
}

/// `raw` as a title: trimmed, `fallback` where blank, cut to [`BLOCK_TITLE_MAX_CHARS`].
fn clean_title(raw: &str, fallback: &str, summary: &mut ImportSummary) -> String {
    let trimmed = raw.trim();
    let trimmed = if trimmed.is_empty() {
        fallback.trim()
    } else {
        trimmed
    };
    if trimmed.chars().count() > BLOCK_TITLE_MAX_CHARS {
        summary.push_warning(
            ImportWarningCode::ContentTruncated,
            truncate_chars(trimmed, 80),
            format!("title truncated to {BLOCK_TITLE_MAX_CHARS} characters"),
        );
        return truncate_chars(trimmed, BLOCK_TITLE_MAX_CHARS);
    }
    if trimmed.is_empty() {
        "Untitled".to_owned()
    } else {
        trimmed.to_owned()
    }
}
