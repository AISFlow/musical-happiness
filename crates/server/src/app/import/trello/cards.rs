//! The cards of a Trello board: their values, their bodies with the checklists and the
//! attachments, and their comments.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    BLOCK_TITLE_MAX_CHARS, BODY_MAX_NODES, Block, BlockType, BodyNode, JsonMap, new_id,
    spread_view_orders,
};
use fvoci_model::{CARD_VALUES_FIELD, CONTENT_ORDER_FIELD, PAGE_ORDER_FIELD};
use serde_json::{Value, json};

use super::{LabelPropertyMap, normalize_title, parse_iso_millis, trello_date_value};
use crate::app::import::bundle::has_url_scheme;
use crate::app::import::markdown::{
    BodyContext, ExternalOnlyResolver, blocks_to_body, linked_text_node, markdown_to_blocks,
    text_heading, text_paragraph,
};
use crate::app::import::markdown_nodes::BodyBudget;
use crate::app::import::summary::{BundleLimits, ImportSummary, ImportWarningCode, truncate_chars};
use crate::app::import::trello_wire::{
    TrelloAction, TrelloAttachment, TrelloAuthorBuilder, TrelloCard, TrelloCheckItem,
    TrelloChecklist,
};
use crate::error::AppError;

pub(super) struct ChecklistIndex<'a> {
    by_card: HashMap<&'a str, Vec<&'a TrelloChecklist>>,
    by_id: HashMap<&'a str, &'a TrelloChecklist>,
}

pub(super) fn group_checklists(checklists: &[TrelloChecklist]) -> ChecklistIndex<'_> {
    let mut by_id: HashMap<&str, &TrelloChecklist> = HashMap::with_capacity(checklists.len());
    let mut by_card: HashMap<&str, Vec<&TrelloChecklist>> = HashMap::new();
    for checklist in checklists {
        by_id.insert(checklist.id.as_str(), checklist);
        if !checklist.id_card.is_empty() {
            by_card
                .entry(checklist.id_card.as_str())
                .or_default()
                .push(checklist);
        }
    }
    for list in by_card.values_mut() {
        list.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    }
    ChecklistIndex { by_card, by_id }
}

pub(super) struct BuiltCards {
    pub(super) blocks: Vec<Block>,
    pub(super) id_map: HashMap<String, String>,
}

/// What the cards of a Trello board are mapped with: the board they go on, its lists
/// (the status option of each, the closed ones, their order), the identifiers of the
/// properties of the status, the labels and the due date, and the checklists of each
/// card.
#[derive(Clone, Copy)]
pub(super) struct CardMapping<'a> {
    pub(super) board_id: &'a str,
    pub(super) list_options: &'a HashMap<String, String>,
    pub(super) closed_lists: &'a HashSet<String>,
    pub(super) list_rank: &'a HashMap<String, usize>,
    pub(super) status_prop_id: &'a str,
    pub(super) labels_map: Option<&'a LabelPropertyMap>,
    pub(super) due_prop_id: Option<&'a str>,
    pub(super) checklists: &'a ChecklistIndex<'a>,
}

pub(super) fn build_cards(
    mut cards: Vec<TrelloCard>,
    mapping: &CardMapping<'_>,
    limits: &BundleLimits,
    body_budget: &mut BodyBudget,
    summary: &mut ImportSummary,
    authors: &mut TrelloAuthorBuilder,
) -> Result<BuiltCards, AppError> {
    let CardMapping {
        board_id,
        list_options,
        closed_lists,
        list_rank,
        status_prop_id,
        labels_map,
        due_prop_id,
        checklists,
    } = *mapping;
    cards.sort_by(|a, b| {
        let ra = list_rank.get(&a.id_list).copied().unwrap_or(usize::MAX);
        let rb = list_rank.get(&b.id_list).copied().unwrap_or(usize::MAX);
        ra.cmp(&rb).then_with(|| a.pos.total_cmp(&b.pos))
    });

    let mut blocks = Vec::new();
    let mut id_map = HashMap::new();
    let mut claimed_checklists: HashSet<&str> = HashSet::new();

    for card in cards {
        if card.closed || closed_lists.contains(&card.id_list) {
            summary.push_skipped(
                ImportWarningCode::ClosedItemSkipped,
                &card.name,
                "archived Trello card or card in archived list skipped",
            );
            continue;
        }
        let card_id = new_id();
        authors.record_card(&card_id, &card);
        let title = normalize_title(&card.name, "Untitled card", BLOCK_TITLE_MAX_CHARS, summary);
        let properties = build_card_properties(
            &card,
            list_options,
            status_prop_id,
            labels_map,
            due_prop_id,
            summary,
        );
        let matched_checklists = checklists_for_card(&card, checklists, &mut claimed_checklists);
        let body = build_card_body(&card, &matched_checklists, limits, summary)?;
        body_budget.charge(body.as_ref())?;

        let mut fields = JsonMap::new();
        fields.insert(CARD_VALUES_FIELD.to_owned(), Value::from(properties));
        fields.insert(CONTENT_ORDER_FIELD.to_owned(), Value::Array(Vec::new()));

        id_map.insert(card.id, card_id.clone());
        blocks.push(Block {
            id: card_id,
            container_id: board_id.to_owned(),
            block_type: BlockType::Card,
            title,
            fields,
            body,
            ..Block::default()
        });
    }
    // The cards' places on the board, in the order of their lists and of their places
    // there.
    let orders = spread_view_orders(blocks.len());
    for (block, order) in blocks.iter_mut().zip(orders) {
        block
            .fields
            .insert(PAGE_ORDER_FIELD.to_owned(), Value::String(order));
    }
    Ok(BuiltCards { blocks, id_map })
}

fn build_card_properties(
    card: &TrelloCard,
    list_options: &HashMap<String, String>,
    status_prop_id: &str,
    labels_map: Option<&LabelPropertyMap>,
    due_prop_id: Option<&str>,
    summary: &mut ImportSummary,
) -> JsonMap {
    let mut properties = JsonMap::new();
    if let Some(opt_id) = list_options.get(&card.id_list) {
        properties.insert(status_prop_id.to_owned(), Value::String(opt_id.clone()));
    } else if !card.id_list.is_empty() {
        summary.push_warning(
            ImportWarningCode::UnresolvedReference,
            &card.name,
            "card referenced an unknown Trello list; imported without status",
        );
    }

    if let Some(labels) = labels_map {
        let mut selected = Vec::new();
        let mut seen = HashSet::new();
        let raw_ids = card
            .id_labels
            .0
            .iter()
            .map(String::as_str)
            .chain(card.labels.0.iter().map(|label| label.id.as_str()));
        for trello_label_id in raw_ids {
            if let Some(opt_id) = labels.by_trello_id.get(trello_label_id)
                && seen.insert(opt_id.as_str())
            {
                selected.push(Value::String(opt_id.clone()));
            }
        }
        if !selected.is_empty() {
            properties.insert(labels.prop_id.clone(), Value::Array(selected));
        }
    }

    if let Some(due_id) = due_prop_id
        && let Some(date_value) = trello_date_value(card.start.as_deref(), card.due.as_deref())
    {
        properties.insert(due_id.to_owned(), Value::from(date_value));
    }
    properties
}

/// Collects checklists belonging to `card`, enforcing single-card ownership via `claimed`
/// so a crafted export cannot amplify memory by referencing one checklist from many cards.
fn checklists_for_card<'a>(
    card: &TrelloCard,
    index: &ChecklistIndex<'a>,
    claimed: &mut HashSet<&'a str>,
) -> Vec<&'a TrelloChecklist> {
    let mut matched = Vec::new();
    if let Some(owned) = index.by_card.get(card.id.as_str()) {
        for &checklist in owned {
            if claimed.insert(checklist.id.as_str()) {
                matched.push(checklist);
            }
        }
    }
    if !card.id_checklists.0.is_empty() {
        for checklist_id in &card.id_checklists.0 {
            if let Some(&checklist) = index.by_id.get(checklist_id.as_str())
                && (checklist.id_card.is_empty() || checklist.id_card == card.id)
                && claimed.insert(checklist.id.as_str())
            {
                matched.push(checklist);
            }
        }
        matched.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    }
    matched
}

fn build_card_body(
    card: &TrelloCard,
    checklists: &[&TrelloChecklist],
    limits: &BundleLimits,
    summary: &mut ImportSummary,
) -> Result<Option<fvoci_model::Body>, AppError> {
    let mut nodes = Vec::new();
    let mut estimated_nodes: usize = 1;
    if !card.desc.trim().is_empty() {
        let mut resolver = ExternalOnlyResolver;
        let converted = markdown_to_blocks(
            &card.desc,
            BodyContext::Document,
            limits.max_markdown_depth,
            &mut resolver,
        )?;
        for notice in converted.notices {
            summary.push_warning(notice.code, &card.name, notice.reason);
        }
        estimated_nodes = estimated_nodes.saturating_add(converted.nodes.len());
        nodes.extend(converted.nodes);
    }

    for checklist in checklists {
        append_checklist(&mut nodes, &mut estimated_nodes, checklist)?;
    }
    append_attachments(
        &mut nodes,
        &mut estimated_nodes,
        &card.name,
        &card.attachments.0,
        summary,
    )?;
    blocks_to_body(nodes)
}

fn append_checklist(
    nodes: &mut Vec<BodyNode>,
    estimated_nodes: &mut usize,
    checklist: &TrelloChecklist,
) -> Result<(), AppError> {
    if checklist.check_items.0.is_empty() {
        return Ok(());
    }
    // Each taskItem contributes taskItem + paragraph + text (~3 nodes), plus heading/taskList.
    let needed = checklist
        .check_items
        .0
        .len()
        .saturating_mul(3)
        .saturating_add(3);
    *estimated_nodes = estimated_nodes.saturating_add(needed);
    if *estimated_nodes > BODY_MAX_NODES {
        return Err(AppError::bad_request(format_args!(
            "Trello card body exceeds maximum of {BODY_MAX_NODES} nodes"
        )));
    }
    let name = checklist.name.trim();
    if !name.is_empty() {
        nodes.push(text_heading(3, name));
    }
    let mut items: Vec<&TrelloCheckItem> = checklist.check_items.0.iter().collect();
    items.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    let task_items: Vec<Value> = items
        .into_iter()
        .map(|item| {
            let checked = item.state.eq_ignore_ascii_case("complete");
            json!({
                "type": "taskItem",
                "attrs": {"checked": checked},
                "content": [text_paragraph(item.name.trim())],
            })
        })
        .collect();
    nodes.push(BodyNode(json!({"type": "taskList", "content": task_items})));
    Ok(())
}

fn append_attachments(
    nodes: &mut Vec<BodyNode>,
    estimated_nodes: &mut usize,
    card_name: &str,
    attachments: &[TrelloAttachment],
    summary: &mut ImportSummary,
) -> Result<(), AppError> {
    let needed = attachments.len().saturating_mul(3).saturating_add(3);
    *estimated_nodes = estimated_nodes.saturating_add(needed);
    if *estimated_nodes > BODY_MAX_NODES {
        return Err(AppError::bad_request(format_args!(
            "Trello card body exceeds maximum of {BODY_MAX_NODES} nodes"
        )));
    }
    let mut items = Vec::new();
    for attachment in attachments {
        let url = attachment.url.trim();
        let name = attachment.name.trim();
        if url.is_empty() && name.is_empty() {
            continue;
        }
        // SSRF protection: external Trello attachment URLs are NEVER fetched by the server.
        // Only link absolute URLs with an allowed scheme; keep relative paths as plain text
        // so they do not turn into clickable internal fvoci paths.
        let (inline, kept_link) = if url.is_empty() {
            (BodyNode(json!({"type": "text", "text": name})), false)
        } else if has_url_scheme(url) {
            linked_text_node(name, url)
        } else {
            let shown = if name.is_empty() { url } else { name };
            (BodyNode(json!({"type": "text", "text": shown})), false)
        };
        if !url.is_empty() {
            if kept_link {
                summary.push_warning(
                    ImportWarningCode::ExternalAttachmentLinked,
                    card_name,
                    format!(
                        "external Trello attachment kept as link without fetching: {}",
                        truncate_chars(if name.is_empty() { url } else { name }, 120)
                    ),
                );
            } else {
                summary.push_warning(
                    ImportWarningCode::MarkdownDegraded,
                    card_name,
                    "attachment with disallowed URL scheme kept as plain text",
                );
            }
        }
        items.push(json!({
            "type": "listItem",
            "content": [{"type": "paragraph", "content": [inline]}],
        }));
    }
    if !items.is_empty() {
        nodes.push(text_heading(3, "Attachments"));
        nodes.push(BodyNode(json!({"type": "bulletList", "content": items})));
    }
    Ok(())
}

pub(super) fn build_comments(
    board_id: &str,
    actions: Vec<TrelloAction>,
    card_id_map: &HashMap<String, String>,
    limits: &BundleLimits,
    body_budget: &mut BodyBudget,
    summary: &mut ImportSummary,
    authors: &mut TrelloAuthorBuilder,
) -> Result<Vec<Block>, AppError> {
    let mut comments: Vec<(i64, TrelloAction)> = actions
        .into_iter()
        .filter(|action| action.action_type == "commentCard")
        .map(|action| {
            let ts = action
                .date
                .as_deref()
                .and_then(parse_iso_millis)
                .unwrap_or(0);
            (ts, action)
        })
        .collect();
    comments.sort_by_key(|(ts, _)| *ts);

    let mut blocks = Vec::new();
    for (created_at, action) in comments {
        let Some(card_ref) = action.data.card.as_ref() else {
            continue;
        };
        let Some(parent_id) = card_id_map.get(&card_ref.id) else {
            continue;
        };
        let text = action.data.text.as_deref().unwrap_or("").trim();
        let author = action
            .member_creator
            .as_ref()
            .and_then(|member| {
                member
                    .full_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        member
                            .username
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    })
            })
            .unwrap_or("알 수 없음");
        let safe_author = truncate_chars(author, 100);
        let mut nodes = vec![text_paragraph(&format!("가져옴: {safe_author}"))];
        if !text.is_empty() {
            let mut resolver = ExternalOnlyResolver;
            let converted = markdown_to_blocks(
                text,
                BodyContext::Comment,
                limits.max_markdown_depth,
                &mut resolver,
            )?;
            for notice in converted.notices {
                summary.push_warning(notice.code, author, notice.reason);
            }
            nodes.extend(converted.nodes);
        }
        let body = blocks_to_body(nodes)?;
        body_budget.charge(body.as_ref())?;
        let comment_id = new_id();
        authors.record_comment(&comment_id, action.member_creator.as_ref());
        blocks.push(Block {
            id: comment_id,
            container_id: board_id.to_owned(),
            parent_id: parent_id.clone(),
            block_type: BlockType::Comment,
            body,
            created_at,
            ..Block::default()
        });
    }
    Ok(blocks)
}
