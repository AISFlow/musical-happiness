//! Materializes a [`BoardDraft`] into a brand-new [`StagedArchive`] board (with
//! Calendar + Kanban views, `due_date_property_id`, and `done_when` recurrence rules)
//! and builds card/comment [`Block`] trees.

use std::collections::HashMap;

use fvoci_model::{
    Block, BlockType, CARD_VALUES_FIELD, CONTENT_ORDER_FIELD, CardPropertyDefinition, Container,
    ContainerKind, ContainerVisibility, DoneWhen, JsonMap, PAGE_ORDER_FIELD, PropertyColor,
    PropertyOption, PropertyType, RECURRENCE_FIELD, new_id, spread_view_orders,
};
use fvoci_store::personal_imports::ICS_UID_FIELD;
use serde_json::{Value, json};

use super::done_rule::DoneRule;
use super::{BoardDraft, DraftCard, DraftComment, PrimaryView, TaskPriority};
use crate::app::import::staged::{StagedArchive, StagedContainer};
use crate::app::import::staged_authors::StagedAuthors;
use crate::app::import::summary::{ImportSummary, ImportWarningCode};
use crate::error::AppError;

pub(super) const OPTION_COLORS: [PropertyColor; 8] = [
    PropertyColor::Blue,
    PropertyColor::Purple,
    PropertyColor::Orange,
    PropertyColor::Yellow,
    PropertyColor::Pink,
    PropertyColor::Brown,
    PropertyColor::Gray,
    PropertyColor::Red,
];

pub(super) struct PropertyBinding {
    pub(super) status_prop_id: Option<String>,
    pub(super) status_opts_lower: HashMap<String, String>,
    pub(super) priority_prop_id: Option<String>,
    pub(super) priority_opts: HashMap<TaskPriority, String>,
    pub(super) date_prop_id: Option<String>,
    pub(super) location_prop_id: Option<String>,
    pub(super) tags_prop_id: Option<String>,
    pub(super) tag_opts_lower: HashMap<String, String>,
    pub(super) recurrence_supported: bool,
    pub(super) done_rule: Option<DoneRule>,
}

/// Converts `draft` into a single-board [`StagedArchive`] ready for `commit_staged_archive`.
pub(super) fn draft_to_staged_archive(mut draft: BoardDraft) -> Result<StagedArchive, AppError> {
    let board_id = new_id();
    let NewBoardSchema {
        props,
        shown_props,
        status_prop_id,
        done_opt_id,
        visible_groups,
        date_prop_id,
        binding,
    } = build_new_board_schema(&draft);

    let views = build_board_views(
        &board_id,
        draft.primary_view,
        &status_prop_id,
        &visible_groups,
        &date_prop_id,
        &shown_props,
    );
    let content_blocks = materialize_blocks(
        &board_id,
        &draft.cards,
        &draft.comments,
        &binding,
        BlockOrderMode::NewBoard,
        &mut draft.summary,
    )?;

    let mut blocks = Vec::with_capacity(views.len() + content_blocks.len());
    blocks.extend(views);
    blocks.extend(content_blocks);

    let done_when = done_opt_id.map(|opt_id| DoneWhen {
        property_id: status_prop_id,
        option_ids: vec![opt_id],
    });
    let container = Container {
        id: board_id,
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title: draft.board_title,
        show_description: !draft.board_description.is_empty(),
        description: draft.board_description,
        card_properties: props,
        due_date_property_id: Some(date_prop_id),
        done_when,
        ..Container::default()
    };

    Ok(StagedArchive {
        containers: vec![StagedContainer {
            container,
            blocks,
            files: Vec::new(),
        }],
        summary: draft.summary,
        authors: StagedAuthors::default(),
    })
}

struct NewBoardSchema {
    props: Vec<CardPropertyDefinition>,
    shown_props: Vec<String>,
    status_prop_id: String,
    done_opt_id: Option<String>,
    visible_groups: Vec<String>,
    date_prop_id: String,
    binding: PropertyBinding,
}

fn build_new_board_schema(draft: &BoardDraft) -> NewBoardSchema {
    let mut props = Vec::new();
    let mut shown_props = Vec::new();
    let (status_def, status_opts, done_opt_id, visible_groups) =
        make_status_property(&draft.columns, &draft.done_column);
    let status_prop_id = status_def.id.clone();
    props.push(status_def);

    let (priority_prop_id, priority_opts) = if draft.has_priority {
        let (def, map) = make_priority_property();
        let pid = def.id.clone();
        shown_props.push(pid.clone());
        props.push(def);
        (Some(pid), map)
    } else {
        (None, HashMap::new())
    };

    let date_prop_id = new_id();
    shown_props.push(date_prop_id.clone());
    props.push(CardPropertyDefinition::new(
        date_prop_id.clone(),
        "Date",
        PropertyType::Date,
    ));

    let location_prop_id = draft.has_location.then(|| {
        let lid = new_id();
        shown_props.push(lid.clone());
        props.push(CardPropertyDefinition::new(
            lid.clone(),
            "Location",
            PropertyType::Text,
        ));
        lid
    });

    let (tags_prop_id, tag_opts_lower) = if draft.tags.is_empty() {
        (None, HashMap::new())
    } else {
        let (def, map) = make_tags_property(&draft.tags);
        let tid = def.id.clone();
        shown_props.push(tid.clone());
        props.push(def);
        (Some(tid), map)
    };

    let binding = PropertyBinding {
        status_prop_id: Some(status_prop_id.clone()),
        status_opts_lower: status_opts,
        priority_prop_id,
        priority_opts,
        date_prop_id: Some(date_prop_id.clone()),
        location_prop_id,
        tags_prop_id,
        tag_opts_lower,
        recurrence_supported: true,
        done_rule: done_opt_id
            .as_ref()
            .map(|option| DoneRule::select(&status_prop_id, option)),
    };
    NewBoardSchema {
        props,
        shown_props,
        status_prop_id,
        done_opt_id,
        visible_groups,
        date_prop_id,
        binding,
    }
}

pub(super) fn make_status_property(
    columns: &[String],
    done_column: &str,
) -> (
    CardPropertyDefinition,
    HashMap<String, String>,
    Option<String>,
    Vec<String>,
) {
    let mut options = Vec::with_capacity(columns.len());
    let mut map = HashMap::with_capacity(columns.len());
    let mut visible = Vec::with_capacity(columns.len());
    let mut done_opt = None;
    for (idx, col) in columns.iter().enumerate() {
        let opt_id = new_id();
        let is_done = col.eq_ignore_ascii_case(done_column);
        let color = if is_done {
            PropertyColor::Green
        } else {
            OPTION_COLORS[idx % OPTION_COLORS.len()]
        };
        if is_done {
            done_opt = Some(opt_id.clone());
        }
        visible.push(opt_id.clone());
        map.insert(col.to_lowercase(), opt_id.clone());
        options.push(PropertyOption::new(opt_id, col.clone(), color));
    }
    let def = CardPropertyDefinition {
        id: new_id(),
        name: "Status".to_owned(),
        property_type: PropertyType::Select,
        options,
        ..CardPropertyDefinition::default()
    };
    (def, map, done_opt, visible)
}

pub(super) fn make_priority_property() -> (CardPropertyDefinition, HashMap<TaskPriority, String>) {
    let mut options = Vec::with_capacity(4);
    let mut map = HashMap::with_capacity(4);
    for prio in [
        TaskPriority::P1,
        TaskPriority::P2,
        TaskPriority::P3,
        TaskPriority::P4,
    ] {
        let opt_id = new_id();
        map.insert(prio, opt_id.clone());
        options.push(PropertyOption::new(opt_id, prio.label(), prio.color()));
    }
    let def = CardPropertyDefinition {
        id: new_id(),
        name: "Priority".to_owned(),
        property_type: PropertyType::Select,
        options,
        ..CardPropertyDefinition::default()
    };
    (def, map)
}

pub(super) fn make_tags_property(
    tags: &[String],
) -> (CardPropertyDefinition, HashMap<String, String>) {
    let mut options = Vec::with_capacity(tags.len());
    let mut map = HashMap::with_capacity(tags.len());
    for (idx, tag) in tags.iter().take(200).enumerate() {
        let opt_id = new_id();
        map.insert(tag.to_lowercase(), opt_id.clone());
        let color = OPTION_COLORS[idx % OPTION_COLORS.len()];
        options.push(PropertyOption::new(opt_id, tag.clone(), color));
    }
    let def = CardPropertyDefinition {
        id: new_id(),
        name: "Tags".to_owned(),
        property_type: PropertyType::MultiSelect,
        options,
        ..CardPropertyDefinition::default()
    };
    (def, map)
}

fn build_board_views(
    board_id: &str,
    primary: PrimaryView,
    status_prop_id: &str,
    visible_groups: &[String],
    date_prop_id: &str,
    shown_properties: &[String],
) -> Vec<Block> {
    let orders = spread_view_orders(2);
    let (cal_order, kanban_order) = match primary {
        PrimaryView::Calendar => (&orders[0], &orders[1]),
        PrimaryView::Kanban => (&orders[1], &orders[0]),
    };
    let cal_view = Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::View,
        title: "Calendar".to_owned(),
        fields: json_map(json!({
            "viewType": "calendar",
            "dateProperty": date_prop_id,
            "shownProperties": shown_properties,
            "sort": [],
            "filter": {"operation": "and", "filters": []},
            "defaultTemplateId": "",
            "order": cal_order,
        })),
        ..Block::default()
    };
    let kanban_view = Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::View,
        title: "Board".to_owned(),
        fields: json_map(json!({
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
            "order": kanban_order,
        })),
        ..Block::default()
    };
    match primary {
        PrimaryView::Calendar => vec![cal_view, kanban_view],
        PrimaryView::Kanban => vec![kanban_view, cal_view],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BlockOrderMode {
    NewBoard,
    Append,
}

pub(super) fn materialize_blocks(
    board_id: &str,
    cards: &[DraftCard],
    comments: &[DraftComment],
    binding: &PropertyBinding,
    mode: BlockOrderMode,
    summary: &mut ImportSummary,
) -> Result<Vec<Block>, AppError> {
    let orders = spread_view_orders(cards.len());
    let mut blocks = Vec::with_capacity(cards.len() + comments.len());
    for (card, order) in cards.iter().zip(orders) {
        let mut values = build_card_values(card, binding);
        if let Some(rule) = &binding.done_rule {
            if card.done {
                rule.mark(&mut values);
            } else if rule.unmark(&mut values) {
                summary.push_warning(
                    ImportWarningCode::MarkdownDegraded,
                    &card.title,
                    "open in its export, but its column or tags are what marks a card done \
                     on this board: imported without them",
                );
            }
        }
        let mut fields = JsonMap::new();
        fields.insert(CARD_VALUES_FIELD.to_owned(), Value::from(values));
        fields.insert(CONTENT_ORDER_FIELD.to_owned(), Value::Array(Vec::new()));
        if mode == BlockOrderMode::NewBoard || card.parent_temp_id.is_some() {
            fields.insert(PAGE_ORDER_FIELD.to_owned(), Value::String(order));
        }
        if let Some(ref uid) = card.ics_uid {
            fields.insert(ICS_UID_FIELD.to_owned(), Value::String(uid.clone()));
        }
        if let Some(ref rec) = card.recurrence {
            if binding.recurrence_supported {
                let rec_val = serde_json::to_value(rec).map_err(|e| {
                    AppError::internal(format_args!("failed to serialize recurrence: {e}"))
                })?;
                fields.insert(RECURRENCE_FIELD.to_owned(), rec_val);
            } else {
                summary.push_warning(
                    ImportWarningCode::MarkdownDegraded,
                    &card.title,
                    "recurrence skipped because target board lacks completion/due-date rules",
                );
            }
        }
        blocks.push(Block {
            id: card.temp_id.clone(),
            container_id: board_id.to_owned(),
            parent_id: card.parent_temp_id.clone().unwrap_or_default(),
            block_type: BlockType::Card,
            title: card.title.clone(),
            fields,
            body: card.body.clone(),
            ..Block::default()
        });
    }
    for comment in comments {
        blocks.push(Block {
            id: new_id(),
            container_id: board_id.to_owned(),
            parent_id: comment.card_temp_id.clone(),
            block_type: BlockType::Comment,
            body: Some(comment.body.clone()),
            ..Block::default()
        });
    }
    if mode == BlockOrderMode::Append {
        fvoci_model::generate_block_ids(&mut blocks);
    }
    Ok(blocks)
}

fn build_card_values(card: &DraftCard, binding: &PropertyBinding) -> JsonMap {
    let mut vals = JsonMap::new();
    if let (Some(pid), Some(col)) = (&binding.status_prop_id, &card.column)
        && let Some(opt_id) = binding.status_opts_lower.get(&col.to_lowercase())
    {
        vals.insert(pid.clone(), Value::String(opt_id.clone()));
    }
    if let (Some(pid), Some(prio)) = (&binding.priority_prop_id, card.priority)
        && let Some(opt_id) = binding.priority_opts.get(&prio)
    {
        vals.insert(pid.clone(), Value::String(opt_id.clone()));
    }
    if let (Some(pid), Some(dv)) = (&binding.date_prop_id, &card.date_value) {
        vals.insert(pid.clone(), Value::from(dv.clone()));
    }
    if let (Some(pid), Some(loc)) = (&binding.location_prop_id, &card.location) {
        vals.insert(pid.clone(), Value::String(loc.clone()));
    }
    if let Some(pid) = &binding.tags_prop_id {
        let selected: Vec<Value> = card
            .tags
            .iter()
            .filter_map(|t| binding.tag_opts_lower.get(&t.to_lowercase()))
            .map(|id| Value::String(id.clone()))
            .collect();
        if !selected.is_empty() {
            vals.insert(pid.clone(), Value::Array(selected));
        }
    }
    vals
}

fn json_map(val: Value) -> JsonMap {
    match val {
        Value::Object(m) => m.into(),
        _ => JsonMap::new(),
    }
}
