//! Trello board JSON export converter.
//!
//! Converts a Trello board export JSON file into a [`StagedArchive`] containing one
//! `ContainerKind::Board`, a Kanban view grouped by Trello lists, card properties for
//! lists (`select`), labels (`multiSelect`), and due dates (`date`), cards with Markdown
//! descriptions, checklist `taskList`s, external attachment links (never fetched: SSRF
//! blocked), and `commentCard` comments whose original author is preserved solely as
//! `"가져옴: <name>"` text without linking any fvoci account.
//!
//! Closed/archived Trello lists and cards (including cards inside closed lists) are
//! consistently skipped and reported under [`ImportSummary::skipped`] with
//! [`ImportWarningCode::ClosedItemSkipped`].

mod cards;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use fvoci_model::{
    Block, BlockType, CONTAINER_DESCRIPTION_MAX_CHARS, CONTAINER_TITLE_MAX_CHARS,
    CardPropertyDefinition, Container, ContainerKind, ContainerVisibility, JsonMap, PropertyColor,
    PropertyOption, PropertyType, check_date_value, new_id,
};
use serde_json::{Map, Value, json};

use super::bundle::{check_json_safety, read_bounded_file};
use super::markdown_nodes::BodyBudget;
use super::staged::{StagedArchive, StagedContainer};
use super::summary::{
    BundleLimits, ImportFormat, ImportSummary, ImportWarningCode, truncate_with_warning,
};
use super::trello_wire::{
    TRELLO_LIMIT_PREFIX, TrelloAuthorBuilder, TrelloBoard, TrelloCard, TrelloLabel, TrelloList,
    check_trello_counts, too_many,
};
use crate::error::AppError;
use cards::{CardMapping, build_cards, build_comments, group_checklists};

/// Rotating option colors assigned to Trello lists.
const LIST_COLORS: [PropertyColor; 9] = {
    use PropertyColor::{Blue, Brown, Gray, Green, Orange, Pink, Purple, Red, Yellow};
    [Gray, Blue, Green, Orange, Purple, Yellow, Pink, Brown, Red]
};

/// Reads and converts a Trello JSON export file at `path` into a [`StagedArchive`].
///
/// # Errors
///
/// Returns 413 if the file or item counts exceed `limits`, or 400 if the file is not
/// valid UTF-8, exceeds JSON nesting depth, contains U+0000, or is not a Trello board JSON.
pub(crate) async fn convert_trello_file(
    path: &Path,
    limits: &BundleLimits,
) -> Result<StagedArchive, AppError> {
    let bytes = read_bounded_file(path, limits.max_trello_json_bytes).await?;
    let limits = *limits;
    tokio::task::spawn_blocking(move || convert_trello_bytes(&bytes, &limits))
        .await
        .map_err(|error| {
            AppError::internal(format_args!("trello conversion task failed: {error}"))
        })?
}

/// Converts raw Trello JSON bytes into a [`StagedArchive`].
///
/// # Errors
///
/// Returns 400 or 413 on malformed JSON, excessive nesting, NUL bytes, or exceeded limits.
pub(crate) fn convert_trello_bytes(
    bytes: &[u8],
    limits: &BundleLimits,
) -> Result<StagedArchive, AppError> {
    let board = decode_trello_board(bytes, limits)?;
    let (lists, cards, labels, checklists, members, actions) = (
        board.lists.map_or_default(|b| b.0),
        board.cards.map_or_default(|b| b.0),
        board.labels.0,
        board.checklists.0,
        board.members.0,
        board.actions.0,
    );
    check_trello_counts(&lists, &labels, &cards, &checklists, &actions, limits)?;
    let mut authors = TrelloAuthorBuilder::from_members(&members);

    let mut summary = ImportSummary::new(ImportFormat::Trello);
    let mut body_budget = BodyBudget::default();
    let board_id = new_id();
    let (status_prop, list_options, closed_lists, list_rank) =
        build_list_property(lists, &mut summary);
    let (labels_prop, label_options) =
        build_label_property(&labels, &cards, limits.max_trello_labels)?;
    let due_prop_id = cards
        .iter()
        .any(|card| !card.closed && (card.due.is_some() || card.start.is_some()))
        .then(new_id);

    let mut card_properties = vec![status_prop.definition];
    let mut shown_properties = Vec::new();
    if let Some((prop_id, definition)) = labels_prop {
        shown_properties.push(prop_id);
        card_properties.push(definition);
    }
    if let Some(ref due_id) = due_prop_id {
        shown_properties.push(due_id.clone());
        card_properties.push(date_property_definition(due_id, "Due"));
    }

    let checklists_by_card = group_checklists(&checklists);
    let mapping = CardMapping {
        board_id: &board_id,
        list_options: &list_options,
        closed_lists: &closed_lists,
        list_rank: &list_rank,
        status_prop_id: &status_prop.id,
        labels_map: label_options.as_ref(),
        due_prop_id: due_prop_id.as_deref(),
        checklists: &checklists_by_card,
    };
    let built_cards = build_cards(
        cards,
        &mapping,
        limits,
        &mut body_budget,
        &mut summary,
        &mut authors,
    )?;

    let comment_blocks = build_comments(
        &board_id,
        actions,
        &built_cards.id_map,
        limits,
        &mut body_budget,
        &mut summary,
        &mut authors,
    )?;

    let view = build_board_view(
        &board_id,
        &status_prop.id,
        &status_prop.option_ids,
        &shown_properties,
    );

    let mut blocks = Vec::with_capacity(1 + built_cards.blocks.len() + comment_blocks.len());
    blocks.push(view);
    blocks.extend(built_cards.blocks);
    blocks.extend(comment_blocks);

    let container = build_trello_container(
        board_id,
        &board.name,
        &board.desc,
        card_properties,
        &mut summary,
    );

    Ok(StagedArchive {
        containers: vec![StagedContainer {
            container,
            blocks,
            files: Vec::new(),
        }],
        summary,
        authors: authors.finish(),
    })
}

fn decode_trello_board(bytes: &[u8], limits: &BundleLimits) -> Result<TrelloBoard, AppError> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    check_json_safety(bytes, limits.max_json_nesting_depth)?;
    let board: TrelloBoard = serde_json::from_slice(bytes).map_err(|error| {
        let msg = error.to_string();
        if let Some((_, rest)) = msg.split_once(TRELLO_LIMIT_PREFIX) {
            let parsed_limit = rest
                .split(|ch: char| !ch.is_ascii_digit())
                .next()
                .and_then(|digits| digits.parse::<usize>().ok())
                .unwrap_or(usize::MAX);
            return too_many("items", parsed_limit);
        }
        AppError::bad_request(format_args!("invalid Trello board JSON: {error}"))
    })?;
    if board.lists.is_none() && board.cards.is_none() {
        return Err(AppError::bad_request(
            "JSON does not look like a Trello board export: missing `lists` and `cards`",
        ));
    }
    Ok(board)
}

fn build_trello_container(
    board_id: String,
    raw_name: &str,
    raw_desc: &str,
    card_properties: Vec<CardPropertyDefinition>,
    summary: &mut ImportSummary,
) -> Container {
    let title = normalize_title(raw_name, "Trello Board", CONTAINER_TITLE_MAX_CHARS, summary);
    let description = truncate_with_warning(
        raw_desc.trim(),
        CONTAINER_DESCRIPTION_MAX_CHARS,
        "description",
        summary,
    );
    Container {
        id: board_id,
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title,
        show_description: !description.is_empty(),
        description,
        card_properties,
        ..Container::default()
    }
}

struct SelectProperty {
    id: String,
    option_ids: Vec<String>,
    definition: CardPropertyDefinition,
}

fn build_list_property(
    mut lists: Vec<TrelloList>,
    summary: &mut ImportSummary,
) -> (
    SelectProperty,
    HashMap<String, String>,
    HashSet<String>,
    HashMap<String, usize>,
) {
    lists.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    let prop_id = new_id();
    let mut options = Vec::new();
    let mut option_ids = Vec::new();
    let mut by_trello_id = HashMap::new();
    let mut closed = HashSet::new();
    let mut rank = HashMap::new();

    for list in lists {
        if list.closed {
            closed.insert(list.id);
            summary.push_skipped(
                ImportWarningCode::ClosedItemSkipped,
                &list.name,
                "archived Trello list skipped",
            );
            continue;
        }
        let opt_id = new_id();
        let color = LIST_COLORS[options.len() % LIST_COLORS.len()];
        let label = if list.name.trim().is_empty() {
            "Untitled".to_owned()
        } else {
            list.name.trim().to_owned()
        };
        rank.insert(list.id.clone(), options.len());
        by_trello_id.insert(list.id, opt_id.clone());
        option_ids.push(opt_id.clone());
        options.push(PropertyOption::new(opt_id, label, color));
    }

    let definition = CardPropertyDefinition {
        options,
        ..CardPropertyDefinition::new(prop_id.clone(), "Status".to_owned(), PropertyType::Select)
    };
    (
        SelectProperty {
            id: prop_id,
            option_ids,
            definition,
        },
        by_trello_id,
        closed,
        rank,
    )
}

struct LabelPropertyMap {
    prop_id: String,
    by_trello_id: HashMap<String, String>,
}

type LabelPropertyBuild = (
    Option<(String, CardPropertyDefinition)>,
    Option<LabelPropertyMap>,
);

fn build_label_property(
    board_labels: &[TrelloLabel],
    cards: &[TrelloCard],
    max_labels: usize,
) -> Result<LabelPropertyBuild, AppError> {
    let mut seen_ids = HashSet::new();
    let mut ordered = Vec::new();
    for label in board_labels
        .iter()
        .chain(cards.iter().flat_map(|card| card.labels.0.iter()))
    {
        if label.id.is_empty() || !seen_ids.insert(label.id.clone()) {
            continue;
        }
        if seen_ids.len() > max_labels {
            return Err(too_many("Trello labels", max_labels));
        }
        let text = label.name.trim();
        let fallback_color = label.color.as_deref().unwrap_or("").trim();
        if text.is_empty() && fallback_color.is_empty() {
            continue;
        }
        ordered.push(label.clone());
    }
    if ordered.is_empty() {
        return Ok((None, None));
    }

    let prop_id = new_id();
    let mut options = Vec::with_capacity(ordered.len());
    let mut by_trello_id = HashMap::with_capacity(ordered.len());
    for label in ordered {
        let opt_id = new_id();
        let display = if label.name.trim().is_empty() {
            label.color.as_deref().unwrap_or("Label").trim().to_owned()
        } else {
            label.name.trim().to_owned()
        };
        let color = trello_color_to_fvoci(label.color.as_deref());
        by_trello_id.insert(label.id, opt_id.clone());
        options.push(PropertyOption::new(opt_id, display, color));
    }
    let definition = CardPropertyDefinition {
        options,
        ..CardPropertyDefinition::new(
            prop_id.clone(),
            "Labels".to_owned(),
            PropertyType::MultiSelect,
        )
    };
    Ok((
        Some((prop_id.clone(), definition)),
        Some(LabelPropertyMap {
            prop_id,
            by_trello_id,
        }),
    ))
}

fn trello_color_to_fvoci(color: Option<&str>) -> PropertyColor {
    let base = color
        .unwrap_or_default()
        .split('_')
        .next()
        .unwrap_or_default();
    match base {
        "green" | "lime" => PropertyColor::Green,
        "yellow" => PropertyColor::Yellow,
        "orange" => PropertyColor::Orange,
        "red" => PropertyColor::Red,
        "purple" => PropertyColor::Purple,
        "blue" | "sky" => PropertyColor::Blue,
        "pink" => PropertyColor::Pink,
        "black" => PropertyColor::Gray,
        _ => PropertyColor::Default,
    }
}

fn date_property_definition(prop_id: &str, name: &str) -> CardPropertyDefinition {
    CardPropertyDefinition::new(prop_id, name, PropertyType::Date)
}

fn build_board_view(
    board_id: &str,
    status_prop_id: &str,
    visible_groups: &[String],
    shown_properties: &[String],
) -> Block {
    let fields = json_object(json!({
        "viewType": "board",
        "groupBy": status_prop_id,
        "visibleGroups": visible_groups,
        "hiddenGroups": [],
        "collapsedGroups": [],
        "shownProperties": shown_properties,
        "sort": [],
        "filter": {"operation": "and", "filters": []},
        "columnWidths": {},
        "columnCalculations": {},
        "groupCalculations": {},
        "defaultTemplateId": "",
    }));
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::View,
        title: "Board".to_owned(),
        fields,
        ..Block::default()
    }
}

fn trello_date_value(start: Option<&str>, due: Option<&str>) -> Option<JsonMap> {
    let start_day = start.and_then(parse_iso_day);
    let due_day = due.and_then(parse_iso_day);
    let mut map = Map::new();
    match (start_day, due_day) {
        (Some(from), Some(to)) if to > from => {
            map.insert("from".to_owned(), Value::String(from));
            map.insert("to".to_owned(), Value::String(to));
        }
        (_, Some(day)) | (Some(day), None) => {
            map.insert("from".to_owned(), Value::String(day));
        }
        (None, None) => return None,
    }
    check_date_value(&map).ok()?;
    Some(map.into())
}

fn parse_iso_day(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if let Ok(ts) = trimmed.parse::<jiff::Timestamp>() {
        let day = jiff::tz::TimeZone::UTC.to_datetime(ts).date().to_string();
        return Some(day);
    }
    let prefix = trimmed.get(..10)?;
    let mut check = Map::new();
    check.insert("from".to_owned(), Value::String(prefix.to_owned()));
    check_date_value(&check).ok()?;
    Some(prefix.to_owned())
}

fn parse_iso_millis(raw: &str) -> Option<i64> {
    raw.trim()
        .parse::<jiff::Timestamp>()
        .ok()
        .map(jiff::Timestamp::as_millisecond)
        .filter(|&ms| ms > 0)
}

fn normalize_title(
    raw: &str,
    fallback: &str,
    max_chars: usize,
    summary: &mut ImportSummary,
) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback.to_owned();
    }
    truncate_with_warning(trimmed, max_chars, "title", summary)
}

fn json_object(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map.into(),
        _ => JsonMap::new(),
    }
}
