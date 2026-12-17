//! Todoist, `TickTick`, and Microsoft To Do (CSV / JSON) -> `Board` converter (`<= 16 MiB`,
//! `<= 10,000` tasks, nested sub-tasks -> sub-cards up to `MAX_CARD_DEPTH = 3`).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use fvoci_model::{BODY_MAX_NODES, Body, BodyNode, JsonMap, MAX_CARD_DEPTH, Recurrence, new_id};
use serde_json::{Value, json};

use super::tasks_csv::parse_tasks_csv;
use super::tasks_json::parse_tasks_json;
use super::tasks_tree::{Moved, TaskTree};
use super::{
    BoardDraft, DraftCard, DraftComment, PrimaryView, TaskPriority, decode_text_flexible,
    file_stem_or, normalize_container_title, normalize_title,
};
use crate::app::import::bundle::read_bounded_file;
use crate::app::import::markdown::{
    BodyContext, ExternalOnlyResolver, blocks_to_body, markdown_to_blocks, text_paragraph,
};
use crate::app::import::markdown_nodes::{BodyBudget, node_count};
use crate::app::import::summary::{
    BundleLimits, ImportFormat, ImportSummary, ImportWarningCode, truncate_chars,
};
use crate::error::{AppError, Reason};

/// Maximum byte size of a Todoist, `TickTick`, or Microsoft To Do export (`16 MiB`).
pub(crate) const MAX_TASK_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum tasks imported into a single board (`10,000`, matching `CARDS_PER_BOARD`).
pub(super) const MAX_TASKS: usize = 10_000;
/// Notes of an export that are kept, one for each task it may hold: the rest are counted
/// and said.
pub(super) const MAX_NOTES: usize = MAX_TASKS;
/// The characters of a column (a project, section or list) name that are kept: a name is
/// copied to each of its tasks.
const COLUMN_NAME_MAX_CHARS: usize = 200;
const DEFAULT_OPEN_COL: &str = "To Do";
const DEFAULT_DONE_COL: &str = "Done";

#[derive(Debug, Default)]
pub(super) struct ParsedTaskSet {
    pub(super) board_title: Option<String>,
    pub(super) columns: Vec<String>,
    pub(super) tasks: Vec<RawTaskItem>,
    pub(super) notes: Vec<RawTaskNote>,
    /// Notes past [`MAX_NOTES`], read past and not kept.
    pub(super) notes_past: usize,
}

impl ParsedTaskSet {
    /// Adds the column named `name` and answers its name as a task holds it, cut to
    /// [`COLUMN_NAME_MAX_CHARS`]: `None` for a blank one.
    pub(super) fn push_column(&mut self, name: &str) -> Option<String> {
        let name = truncate_chars(name.trim(), COLUMN_NAME_MAX_CHARS);
        if name.is_empty() {
            return None;
        }
        if self.columns.len() < 200 && !self.columns.iter().any(|c| c.eq_ignore_ascii_case(&name)) {
            self.columns.push(name.clone());
        }
        Some(name)
    }

    /// Keeps `note` if there is room for it, else counts it as past.
    pub(super) fn push_note(&mut self, note: RawTaskNote) {
        if self.notes.len() < MAX_NOTES {
            self.notes.push(note);
        } else {
            self.notes_past += 1;
        }
    }
}

#[derive(Debug)]
pub(super) struct RawTaskItem {
    pub(super) key: String,
    pub(super) parent_key: Option<String>,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) checklist: Vec<(String, bool)>,
    pub(super) column: Option<String>,
    pub(super) is_done: bool,
    pub(super) priority: Option<TaskPriority>,
    pub(super) date_value: Option<JsonMap>,
    pub(super) recurrence: Option<Recurrence>,
    /// What of its repeat rule a card cannot keep, to be said.
    pub(super) recurrence_note: Option<String>,
    pub(super) tags: Vec<String>,
}

#[derive(Debug)]
pub(super) struct RawTaskNote {
    pub(super) parent_key: String,
    pub(super) author: Option<String>,
    pub(super) text: String,
}

pub(super) fn too_many_tasks() -> AppError {
    AppError::too_large(
        format_args!("task export exceeds maximum of {MAX_TASKS} tasks"),
        u64::try_from(MAX_TASKS).unwrap_or(10_000),
    )
    .with_reason(Reason::ArchiveTooLarge)
}

/// Reads and converts a Todoist, `TickTick`, or Microsoft To Do CSV/JSON file at `path`.
pub(super) async fn convert_tasks_file(
    path: &Path,
    file_name: &str,
    format: ImportFormat,
    limits: &BundleLimits,
) -> Result<BoardDraft, AppError> {
    let cap = MAX_TASK_FILE_BYTES.min(limits.max_text_entry_bytes);
    let bytes = read_bounded_file(path, cap).await?;
    let name = file_name.to_owned();
    let limits = *limits;
    tokio::task::spawn_blocking(move || convert_tasks_bytes(&bytes, &name, format, &limits))
        .await
        .map_err(|error| AppError::internal(format_args!("task conversion task failed: {error}")))?
}

/// Converts raw Todoist, `TickTick`, or Microsoft To Do CSV/JSON bytes into a [`BoardDraft`].
pub(crate) fn convert_tasks_bytes(
    bytes: &[u8],
    file_name: &str,
    format: ImportFormat,
    limits: &BundleLimits,
) -> Result<BoardDraft, AppError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_TASK_FILE_BYTES {
        return Err(
            AppError::too_large("task export exceeds 16 MiB", MAX_TASK_FILE_BYTES)
                .with_reason(Reason::ArchiveTooLarge),
        );
    }
    let text = decode_text_flexible(bytes, "task export")?;
    let mut summary = ImportSummary::new(format);
    let trimmed = text.trim_start_matches('\u{FEFF}').trim_start();
    if trimmed.is_empty() {
        return Err(AppError::bad_request("cannot import an empty task file"));
    }

    let parsed = if trimmed.starts_with('{') || trimmed.starts_with('[') {
        parse_tasks_json(&text, format, limits, &mut summary)?
    } else {
        parse_tasks_csv(&text, format, &mut summary)?
    };
    if parsed.tasks.len() > MAX_TASKS {
        return Err(too_many_tasks());
    }

    assemble_task_board(parsed, file_name, format, limits, summary)
}

fn assemble_task_board(
    parsed: ParsedTaskSet,
    file_name: &str,
    format: ImportFormat,
    limits: &BundleLimits,
    mut summary: ImportSummary,
) -> Result<BoardDraft, AppError> {
    let default_board_name = match format {
        ImportFormat::Todoist => "Todoist Tasks",
        ImportFormat::Ticktick => "TickTick Tasks",
        ImportFormat::MsTodo => "To Do Tasks",
        _ => "Imported Tasks",
    };
    let stem = file_stem_or(file_name, default_board_name);
    let raw_title = parsed
        .board_title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&stem);
    let board_title = normalize_container_title(raw_title, default_board_name, &mut summary);

    let (columns, done_column, default_open) = settle_kanban_columns(parsed.columns);
    let mut body_budget = BodyBudget::default();
    let BuiltTaskCards {
        cards,
        key_to_temp_id,
        all_tags,
        has_priority,
    } = build_draft_cards(
        &parsed.tasks,
        &columns,
        &done_column,
        &default_open,
        limits,
        &mut body_budget,
        &mut summary,
    )?;
    let comments = build_task_comments(
        &parsed.notes,
        &key_to_temp_id,
        limits,
        &mut body_budget,
        &mut summary,
    )?;
    if parsed.notes_past > 0 {
        summary.push_warning(
            ImportWarningCode::ContentTruncated,
            "notes",
            format!(
                "{} notes past the first {MAX_NOTES} were not imported",
                parsed.notes_past
            ),
        );
    }

    Ok(BoardDraft {
        format,
        board_title,
        board_description: String::new(),
        primary_view: PrimaryView::Kanban,
        columns,
        done_column,
        has_priority,
        has_location: false,
        tags: all_tags,
        cards,
        comments,
        summary,
    })
}

struct BuiltTaskCards {
    cards: Vec<DraftCard>,
    key_to_temp_id: HashMap<String, String>,
    all_tags: Vec<String>,
    has_priority: bool,
}

fn build_draft_cards(
    tasks: &[RawTaskItem],
    columns: &[String],
    done_column: &str,
    default_open: &str,
    limits: &BundleLimits,
    body_budget: &mut BodyBudget,
    summary: &mut ImportSummary,
) -> Result<BuiltTaskCards, AppError> {
    let tree = TaskTree::of(tasks);
    let mut key_to_temp_id: HashMap<String, String> = HashMap::with_capacity(tasks.len());
    let mut temp_ids = vec![String::new(); tasks.len()];
    let mut cards = Vec::with_capacity(tasks.len());
    let mut all_tags = Vec::new();
    let mut seen_tags = HashSet::new();
    let mut has_priority = false;

    for &idx in &tree.order {
        let item = &tasks[idx];
        let temp_id = new_id();
        let parent_temp_id = tree.parent[idx].map(|parent| temp_ids[parent].clone());
        warn_of_move(tree.moved[idx], &item.title, summary);
        temp_ids[idx].clone_from(&temp_id);
        key_to_temp_id.insert(item.key.clone(), temp_id.clone());

        let title = normalize_title(&item.title, "Untitled task", summary);
        let body = build_task_body(
            &title,
            &item.description,
            &item.checklist,
            limits,
            body_budget,
            summary,
        )?;
        has_priority |= item.priority.is_some();
        for tag in &item.tags {
            if seen_tags.insert(tag.to_lowercase()) {
                all_tags.push(tag.clone());
            }
        }
        if let Some(note) = item.recurrence_note.as_deref().filter(|_| !item.is_done) {
            summary.push_warning(ImportWarningCode::MarkdownDegraded, &title, note);
        }
        let assigned_col = if item.is_done {
            done_column.to_owned()
        } else {
            open_column(item, columns, done_column, default_open, summary)
        };
        cards.push(DraftCard {
            temp_id,
            parent_temp_id,
            title,
            column: Some(assigned_col),
            done: item.is_done,
            priority: item.priority,
            date_value: item.date_value.clone(),
            location: None,
            tags: item.tags.clone(),
            recurrence: if item.is_done {
                None
            } else {
                item.recurrence.clone()
            },
            ics_uid: None,
            body,
        });
    }
    Ok(BuiltTaskCards {
        cards,
        key_to_temp_id,
        all_tags,
        has_priority,
    })
}

fn settle_kanban_columns(mut discovered: Vec<String>) -> (Vec<String>, String, String) {
    let existing_done = discovered
        .iter()
        .find(|c| {
            matches!(
                c.to_ascii_lowercase().as_str(),
                "done" | "completed" | "완료"
            )
        })
        .cloned();
    if discovered.is_empty() || (discovered.len() == 1 && existing_done.is_some()) {
        discovered.insert(0, DEFAULT_OPEN_COL.to_owned());
    }
    let default_open = discovered
        .iter()
        .find(|c| Some(*c) != existing_done.as_ref())
        .cloned()
        .unwrap_or_else(|| DEFAULT_OPEN_COL.to_owned());
    let done_col = if let Some(done) = existing_done {
        done
    } else {
        discovered.push(DEFAULT_DONE_COL.to_owned());
        DEFAULT_DONE_COL.to_owned()
    };
    (discovered, done_col, default_open)
}

/// The column of an open task: its own, unless that is the column that marks cards done
/// (a list named "Done" holding open tasks), which would make it done on the board.
fn open_column(
    item: &RawTaskItem,
    columns: &[String],
    done_column: &str,
    default_open: &str,
    summary: &mut ImportSummary,
) -> String {
    let own = item
        .column
        .as_deref()
        .and_then(|name| columns.iter().find(|col| col.eq_ignore_ascii_case(name)));
    match own {
        Some(col) if col.eq_ignore_ascii_case(done_column) => {
            summary.push_warning(
                ImportWarningCode::MarkdownDegraded,
                &item.title,
                format!(
                    "open in \"{col}\", the column that marks cards done on the board: \
                     imported in \"{default_open}\""
                ),
            );
            default_open.to_owned()
        }
        Some(col) => col.clone(),
        None => default_open.to_owned(),
    }
}

/// Says where a task is not where its export put it.
fn warn_of_move(moved: Option<Moved>, title: &str, summary: &mut ImportSummary) {
    let reason = match moved {
        None => return,
        Some(Moved::UnderAncestor) => {
            format!("sub-task nesting clamped to maximum card depth ({MAX_CARD_DEPTH})")
        }
        Some(Moved::OutOfCycle) => {
            "its parents lead back to it: imported as a top-level card".to_owned()
        }
    };
    summary.push_warning(ImportWarningCode::ContentTruncated, title, reason);
}

fn build_task_body(
    title: &str,
    description: &str,
    checklist: &[(String, bool)],
    limits: &BundleLimits,
    body_budget: &mut BodyBudget,
    summary: &mut ImportSummary,
) -> Result<Option<Body>, AppError> {
    let mut nodes = Vec::new();
    if !description.trim().is_empty() {
        let mut resolver = ExternalOnlyResolver;
        let converted = markdown_to_blocks(
            description,
            BodyContext::Document,
            limits.max_markdown_depth,
            &mut resolver,
        )?;
        for notice in converted.notices {
            summary.push_warning(notice.code, title, notice.reason);
        }
        nodes.extend(converted.nodes);
    }
    if !checklist.is_empty() {
        // The room the description leaves, all its nodes counted, for a `taskList` and
        // items of a `taskItem`, a paragraph and its text each, in a `doc`.
        let room = BODY_MAX_NODES.saturating_sub(node_count(&nodes).saturating_add(2));
        let max_items = room / 3;
        if checklist.len() > max_items {
            summary.push_warning(
                ImportWarningCode::ContentTruncated,
                title,
                format!(
                    "{} checklist items past the first {max_items} were not imported: the \
                     card holds no more",
                    checklist.len() - max_items
                ),
            );
        }
        let items: Vec<Value> = checklist
            .iter()
            .take(max_items)
            .map(|(text, checked)| {
                json!({
                    "type": "taskItem",
                    "attrs": {"checked": *checked},
                    "content": [text_paragraph(text)],
                })
            })
            .collect();
        if !items.is_empty() {
            nodes.push(BodyNode(json!({"type": "taskList", "content": items})));
        }
    }
    let body = blocks_to_body(nodes)?;
    body_budget.charge(body.as_ref())?;
    Ok(body)
}

fn build_task_comments(
    notes: &[RawTaskNote],
    key_to_temp_id: &HashMap<String, String>,
    limits: &BundleLimits,
    body_budget: &mut BodyBudget,
    summary: &mut ImportSummary,
) -> Result<Vec<DraftComment>, AppError> {
    let mut out = Vec::new();
    for note in notes {
        let Some(card_temp_id) = key_to_temp_id.get(&note.parent_key) else {
            continue;
        };
        let mut blocks = Vec::new();
        // Said in no language, as a reader of any reads it. A number is Todoist's
        // `posted_uid`, the poster's id there, which names no one here.
        if let Some(author) = note
            .author
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.bytes().all(|b| b.is_ascii_digit()))
        {
            let safe = truncate_chars(author, 100);
            blocks.push(text_paragraph(&format!("— {safe}")));
        }
        let mut resolver = ExternalOnlyResolver;
        let converted = markdown_to_blocks(
            &note.text,
            BodyContext::Comment,
            limits.max_markdown_depth,
            &mut resolver,
        )?;
        for notice in converted.notices {
            summary.push_warning(notice.code, "note", notice.reason);
        }
        blocks.extend(converted.nodes);
        if let Some(body) = blocks_to_body(blocks)? {
            body_budget.charge(Some(&body))?;
            out.push(DraftComment {
                card_temp_id: card_temp_id.clone(),
                body,
            });
        }
    }
    Ok(out)
}

pub(super) use super::tasks_recurrence::{
    is_truthy_done, parse_ms_todo_priority, parse_ticktick_priority, parse_todoist_csv_priority,
    split_tag_list,
};
