//! JSON task parsers for Todoist, `TickTick`, and Microsoft To Do (`<= 16 MiB`): each
//! export is read into the typed shapes below by [`read_counted`], which counts its tasks
//! and check items as it reads them, so no export is held whole as a `Value`.

use std::collections::HashMap;

use super::TaskPriority;
use super::tasks::{
    ParsedTaskSet, RawTaskItem, RawTaskNote, is_truthy_done, parse_ms_todo_priority,
    parse_ticktick_priority, parse_todoist_csv_priority, split_tag_list,
};
use super::tasks_recurrence::{
    build_task_date_value, convert_ms_todo_recurrence, parse_task_recurrence,
    parse_task_recurrence_str, start_day,
};
use super::tasks_shapes::{
    MsTodoExport, MsTodoTask, Names, TagList, TickTickExport, TickTickTask, TodoistExport,
    TodoistItem,
};
use super::tasks_wire::{Loose, Root, Shape, first_flag, first_id, first_text, read_counted};
use crate::app::import::bundle::check_json_safety;
use crate::app::import::summary::{BundleLimits, ImportFormat, ImportSummary, ImportWarningCode};
use crate::error::AppError;

/// Parses a Todoist, `TickTick`, or Microsoft To Do JSON export into a [`ParsedTaskSet`].
pub(super) fn parse_tasks_json(
    text: &str,
    format: ImportFormat,
    limits: &BundleLimits,
    summary: &mut ImportSummary,
) -> Result<ParsedTaskSet, AppError> {
    // The decoded text, not the file's bytes: UTF-16 has a 0 byte in every ASCII character.
    let json = text.trim_start_matches('\u{FEFF}');
    check_json_safety(json.as_bytes(), limits.max_json_nesting_depth)?;
    match format {
        ImportFormat::Todoist => Ok(parse_todoist_json(read_counted(json, format)?)?),
        ImportFormat::Ticktick => parse_ticktick_json(read_counted(json, format)?, summary),
        ImportFormat::MsTodo => parse_ms_todo_json(read_counted(json, format)?),
        _ => Err(AppError::bad_request("unsupported task JSON format")),
    }
}

/// The tags of `lists` as `tags_of` read them: the names of the arrays together, or the
/// first text of them.
fn tags_of(lists: &[&TagList]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for list in lists {
        match list {
            TagList::Names(names) => {
                for name in names {
                    if out.len() < 32 && !out.iter().any(|t| t.eq_ignore_ascii_case(name)) {
                        out.push(name.clone());
                    }
                }
            }
            TagList::Text(text) => return split_tag_list(text),
            TagList::Absent => {}
        }
    }
    out
}

/// The names of `lists` by their ids, each a column of the board.
fn collect_named_map(lists: &[&Names], set: &mut ParsedTaskSet) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for entry in lists.iter().flat_map(|list| &list.items) {
        if let (Some(id), Some(name)) = (
            entry.id.id(),
            first_text(&[&entry.name, &entry.title]).and_then(|name| set.push_column(name)),
        ) {
            map.insert(id, name);
        }
    }
    map
}

fn parse_todoist_json(root: Root<TodoistExport, TodoistItem>) -> Result<ParsedTaskSet, AppError> {
    let mut set = ParsedTaskSet::default();
    let (items, project_names, section_names) = match root {
        Root::Tasks(items) => (items, HashMap::new(), HashMap::new()),
        Root::Object(export) => {
            set.board_title =
                first_text(&[&export.project_name, &export.name, &export.title]).map(str::to_owned);
            let projects = collect_named_map(&[&export.projects], &mut set);
            let sections = collect_named_map(&[&export.sections], &mut set);
            let notes = export.notes.unwrap_or(export.comments);
            set.notes_past = notes.past;
            for note in notes.items {
                let parent = first_id(&[&note.item_id, &note.task_id, &note.task_id_camel]);
                if let (Some(parent_key), Some(text)) =
                    (parent, first_text(&[&note.content, &note.text, &note.body]))
                {
                    set.push_note(RawTaskNote {
                        parent_key,
                        author: first_text(&[&note.posted_uid, &note.author]).map(str::to_owned),
                        text: text.to_owned(),
                    });
                }
            }
            let items = export.items.or(export.tasks).ok_or_else(|| {
                AppError::bad_request(
                    "Todoist JSON must be a task array or contain `items` / `tasks`",
                )
            })?;
            (items, projects, sections)
        }
    };
    let names = ColumnNames {
        projects: &project_names,
        sections: &section_names,
    };
    let mut seq = 0_usize;
    for item in &items.0 {
        push_todoist_json_task(item, None, &names, &mut seq, &mut set);
    }
    Ok(set)
}

struct ColumnNames<'n> {
    projects: &'n HashMap<String, String>,
    sections: &'n HashMap<String, String>,
}

fn push_todoist_json_task(
    item: &TodoistItem,
    inherited_parent: Option<&str>,
    names: &ColumnNames<'_>,
    seq: &mut usize,
    set: &mut ParsedTaskSet,
) {
    let Some(title) = first_text(&[&item.content, &item.title, &item.name]) else {
        return;
    };
    *seq += 1;
    let key = item.id.id().unwrap_or_else(|| format!("tdj-{seq}"));
    let parent_key = first_id(&[&item.parent_id, &item.parent_id_camel])
        .or_else(|| inherited_parent.map(str::to_owned));
    let column_keys = [
        &item.section_name,
        &item.section,
        &item.project_name,
        &item.column,
    ];
    let col = first_text(&column_keys)
        .map(str::to_owned)
        .or_else(|| {
            first_id(&[&item.section_id, &item.section_id_camel])
                .and_then(|id| names.sections.get(&id).cloned())
        })
        .or_else(|| {
            first_id(&[&item.project_id, &item.project_id_camel])
                .and_then(|id| names.projects.get(&id).cloned())
        })
        .and_then(|col| set.push_column(&col));

    let (date_value, recurrence) = todoist_due(item);
    let is_done = first_flag(&[&item.checked, &item.is_completed, &item.completed]);
    set.tasks.push(RawTaskItem {
        key: key.clone(),
        parent_key,
        title: title.to_owned(),
        description: first_text(&[&item.description, &item.notes])
            .unwrap_or("")
            .to_owned(),
        checklist: Vec::new(),
        column: col,
        is_done: is_done.unwrap_or(false),
        priority: todoist_priority(&item.priority),
        date_value,
        recurrence,
        recurrence_note: None,
        tags: tags_of(&[&item.labels, &item.tags]),
    });

    for child in item
        .subtasks
        .0
        .iter()
        .chain(&item.children.0)
        .chain(&item.items.0)
    {
        push_todoist_json_task(child, Some(&key), names, seq, set);
    }
}

fn todoist_due(
    item: &TodoistItem,
) -> (
    Option<fvoci_model::JsonMap>,
    Option<fvoci_model::Recurrence>,
) {
    if let Some(due) = item.due.object() {
        let dt = first_text(&[&due.datetime, &due.date]);
        let date_val = build_task_date_value(None, dt, due.timezone.text(), None);
        let is_rec = first_flag(&[&due.is_recurring, &due.is_recurring_camel]).unwrap_or(false);
        let rec = first_text(&[&due.recurrence, &due.string]).and_then(|s| {
            let repeats = is_rec
                || s.to_ascii_lowercase().contains("every")
                || s.to_ascii_uppercase().contains("FREQ=");
            repeats.then(|| parse_task_recurrence_str(s)).flatten()
        });
        return (date_val, rec);
    }
    let dt = first_text(&[&item.due_date, &item.due_date_camel, &item.date]);
    let rec = first_text(&[&item.recurrence, &item.repeat]).and_then(parse_task_recurrence_str);
    (build_task_date_value(None, dt, None, None), rec)
}

/// Todoist's REST/Sync API priorities: 4 = P1 (urgent), 3 = P2, 2 = P3, 1 = P4.
fn todoist_priority(priority: &Loose) -> Option<TaskPriority> {
    match priority {
        Loose::Number(_) => match priority.int() {
            Some(4) => Some(TaskPriority::P1),
            Some(3) => Some(TaskPriority::P2),
            Some(2) => Some(TaskPriority::P3),
            Some(1) => Some(TaskPriority::P4),
            _ => None,
        },
        Loose::Text(text) => parse_todoist_csv_priority(text),
        _ => None,
    }
}

fn parse_ticktick_json(
    root: Root<TickTickExport, TickTickTask>,
    summary: &mut ImportSummary,
) -> Result<ParsedTaskSet, AppError> {
    let mut set = ParsedTaskSet::default();
    let (tasks, lists, columns) = match root {
        Root::Tasks(tasks) => (tasks, HashMap::new(), HashMap::new()),
        Root::Object(export) => {
            set.board_title = first_text(&[&export.name, &export.title]).map(str::to_owned);
            let named = [&export.projects, &export.lists, &export.project_profiles];
            let lists = collect_named_map(&named, &mut set);
            let columns = collect_named_map(&[&export.columns], &mut set);
            let tasks = export.tasks.or(export.items).ok_or_else(|| {
                AppError::bad_request("TickTick JSON must contain `tasks` or be an array")
            })?;
            (tasks, lists, columns)
        }
    };
    let mut seq = 0_usize;
    for task in &tasks.0 {
        push_ticktick_json_task(task, &lists, &columns, &mut seq, &mut set, summary);
    }
    Ok(set)
}

fn push_ticktick_json_task(
    t: &TickTickTask,
    lists: &HashMap<String, String>,
    cols: &HashMap<String, String>,
    seq: &mut usize,
    set: &mut ParsedTaskSet,
    summary: &mut ImportSummary,
) {
    let Some(title) = first_text(&[&t.title, &t.content, &t.name]) else {
        return;
    };
    let status = t.status.int();
    if status == Some(2) || first_flag(&[&t.deleted, &t.is_deleted]) == Some(true) {
        summary.push_skipped(
            ImportWarningCode::ClosedItemSkipped,
            title,
            "archived TickTick task skipped",
        );
        return;
    }
    *seq += 1;
    let key = first_id(&[&t.id, &t.task_id]).unwrap_or_else(|| format!("ttj-{seq}"));
    let col = first_text(&[&t.column_name, &t.list_name, &t.project_name])
        .map(str::to_owned)
        .or_else(|| t.column_id.id().and_then(|id| cols.get(&id).cloned()))
        .or_else(|| first_id(&[&t.project_id, &t.list_id]).and_then(|id| lists.get(&id).cloned()))
        .and_then(|col| set.push_column(&col));

    let date_value = build_task_date_value(
        t.start_date.text(),
        first_text(&[&t.due_date, &t.date]),
        first_text(&[&t.time_zone, &t.timezone_lower]),
        first_flag(&[&t.is_all_day, &t.all_day]),
    );
    let (recurrence, recurrence_note) = first_text(&[&t.repeat_flag, &t.repeat, &t.recurrence])
        .map_or((None, None), |rule| {
            parse_task_recurrence(rule, start_day(date_value.as_ref()))
        });
    let checklist = t
        .items
        .0
        .iter()
        .filter_map(|sub| {
            let done = sub.status.int() == Some(1)
                || first_flag(&[&sub.completed, &sub.checked]).unwrap_or(false);
            first_text(&[&sub.title, &sub.content]).map(|text| (text.to_owned(), done))
        })
        .collect();
    set.tasks.push(RawTaskItem {
        key,
        parent_key: first_id(&[&t.parent_id, &t.parent_id_snake]),
        title: title.to_owned(),
        description: first_text(&[&t.desc, &t.content, &t.notes])
            .filter(|d| *d != title)
            .unwrap_or("")
            .to_owned(),
        checklist,
        column: col,
        is_done: status == Some(1) || t.completed.flag().unwrap_or(false),
        priority: parse_ticktick_priority(&t.priority.id().unwrap_or_default()),
        date_value,
        recurrence,
        recurrence_note,
        tags: tags_of(&[&t.tags, &t.labels]),
    });
}

fn parse_ms_todo_json(root: Root<MsTodoExport, MsTodoTask>) -> Result<ParsedTaskSet, AppError> {
    let mut set = ParsedTaskSet::default();
    let mut seq = 0_usize;
    let tasks = match root {
        Root::Tasks(tasks) => tasks,
        Root::Object(export) => {
            if let Some(lists) = export.lists.or(export.task_lists) {
                for list in &lists.items {
                    let list_name = first_text(&[&list.display_name, &list.name, &list.title])
                        .and_then(|name| set.push_column(name));
                    let tasks = list.tasks.as_ref().unwrap_or(&list.items);
                    for task in &tasks.0 {
                        push_ms_todo_json_task(
                            task,
                            list_name.as_deref(),
                            None,
                            &mut seq,
                            &mut set,
                        );
                    }
                }
                return Ok(set);
            }
            set.board_title =
                first_text(&[&export.display_name, &export.name, &export.title]).map(str::to_owned);
            export.value.or(export.tasks).ok_or_else(|| {
                AppError::bad_request(
                    "Microsoft To Do JSON must contain `lists`, `value`, `tasks`, or be an array",
                )
            })?
        }
    };
    for task in &tasks.0 {
        push_ms_todo_json_task(task, None, None, &mut seq, &mut set);
    }
    Ok(set)
}

fn push_ms_todo_json_task(
    task: &MsTodoTask,
    inherited_list: Option<&str>,
    inherited_parent: Option<&str>,
    seq: &mut usize,
    set: &mut ParsedTaskSet,
) {
    let named = [&task.title, &task.subject, &task.display_name, &task.name];
    let Some(title) = first_text(&named) else {
        return;
    };
    *seq += 1;
    let key = first_id(&[&task.id, &task.task_id]).unwrap_or_else(|| format!("msj-{seq}"));
    let list_col = first_text(&[&task.list_name, &task.list, &task.folder])
        .or(inherited_list)
        .and_then(|name| set.push_column(name));
    let desc = task
        .body
        .object()
        .and_then(|body| body.content.text())
        .or_else(|| task.body.text())
        .or_else(|| first_text(&[&task.notes, &task.description]))
        .unwrap_or("");

    let due = task.due_date_time.object();
    let (due_dt, due_tz) = due.map_or_else(
        || (first_text(&[&task.due_date, &task.due]), None),
        |due| (due.date_time.text(), due.time_zone.text()),
    );
    let start_dt = task
        .start_date_time
        .object()
        .and_then(|s| s.date_time.text());
    // To Do has no time: midnight of `timeZone` is a day, Seoul's midnight in UTC an instant.
    let at_midnight = |dt: Option<&str>| dt.is_none_or(|dt| dt.contains("T00:00:00"));
    let days = at_midnight(due_dt) && at_midnight(start_dt);
    let date_value = build_task_date_value(start_dt, due_dt, due_tz, Some(days));
    let start = start_day(date_value.as_ref());
    let (recurrence, recurrence_note) = match &task.recurrence {
        Shape::Object(rule) => convert_ms_todo_recurrence(rule, start),
        Shape::Text(rule) => parse_task_recurrence(rule, start),
        Shape::Absent => (None, None),
    };
    let is_done = task.status.text().is_some_and(is_truthy_done)
        || first_flag(&[&task.is_checked, &task.completed]).unwrap_or(false);

    set.tasks.push(RawTaskItem {
        key: key.clone(),
        parent_key: first_id(&[&task.parent_id, &task.parent_id_snake])
            .or_else(|| inherited_parent.map(str::to_owned)),
        title: title.to_owned(),
        description: desc.to_owned(),
        checklist: Vec::new(),
        column: list_col.clone(),
        is_done,
        priority: first_text(&[&task.importance, &task.priority]).and_then(parse_ms_todo_priority),
        date_value,
        recurrence,
        recurrence_note,
        tags: tags_of(&[&task.categories, &task.tags]),
    });

    let steps = task
        .checklist_items
        .0
        .iter()
        .chain(&task.steps.0)
        .chain(&task.subtasks.0);
    for step in steps {
        push_ms_todo_json_task(step, list_col.as_deref(), Some(&key), seq, set);
    }
}
