//! Bounded JSON task parsers for Todoist, `TickTick`, and Microsoft To Do (`<= 16 MiB`,
//! `<= 10,000` tasks).

use std::collections::HashMap;

use serde_json::Value;

use super::TaskPriority;
use super::tasks::{
    MAX_TASKS, ParsedTaskSet, RawTaskItem, RawTaskNote, is_truthy_done, parse_ms_todo_priority,
    parse_ticktick_priority, parse_todoist_csv_priority, split_tag_list, too_many_tasks,
};
use super::tasks_recurrence::{
    MsTodoRecurrence, build_task_date_value, convert_ms_todo_recurrence, parse_task_recurrence_str,
};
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
    let root: Value = serde_json::from_str(json)
        .map_err(|e| AppError::bad_request(format_args!("invalid {format} JSON: {e}")))?;

    match format {
        ImportFormat::Todoist => parse_todoist_json(&root),
        ImportFormat::Ticktick => parse_ticktick_json(&root, summary),
        ImportFormat::MsTodo => parse_ms_todo_json(&root),
        _ => Err(AppError::bad_request("unsupported task JSON format")),
    }
}

fn str_of<'a>(obj: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| obj.get(*k).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn id_of(obj: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        match obj.get(*k) {
            Some(Value::String(s)) if !s.trim().is_empty() => return Some(s.trim().to_owned()),
            Some(Value::Number(n)) => return Some(n.to_string()),
            _ => {}
        }
    }
    None
}

fn bool_of(obj: &Value, keys: &[&str]) -> Option<bool> {
    for k in keys {
        match obj.get(*k) {
            Some(Value::Bool(b)) => return Some(*b),
            Some(Value::Number(n)) => return n.as_i64().map(|v| v != 0),
            Some(Value::String(s)) => return Some(is_truthy_done(s)),
            _ => {}
        }
    }
    None
}

fn tags_of(obj: &Value, keys: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for k in keys {
        match obj.get(*k) {
            Some(Value::Array(arr)) => {
                for item in arr {
                    let candidate = item
                        .as_str()
                        .or_else(|| str_of(item, &["name", "title", "label"]));
                    if let Some(tag) = candidate.map(str::trim).filter(|s| !s.is_empty()) {
                        let clean = tag.trim_start_matches(['#', '@']).trim();
                        if !clean.is_empty()
                            && out.len() < 32
                            && !out.iter().any(|t: &String| t.eq_ignore_ascii_case(clean))
                        {
                            out.push(clean.to_owned());
                        }
                    }
                }
            }
            Some(Value::String(s)) => return split_tag_list(s),
            _ => {}
        }
    }
    out
}

fn collect_named_map(
    obj: &serde_json::Map<String, Value>,
    keys: &[&str],
    set: &mut ParsedTaskSet,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for key in keys {
        if let Some(arr) = obj.get(*key).and_then(Value::as_array) {
            for entry in arr {
                if let (Some(id), Some(name)) =
                    (id_of(entry, &["id"]), str_of(entry, &["name", "title"]))
                {
                    set.push_column(name);
                    map.insert(id, name.to_owned());
                }
            }
        }
    }
    map
}

fn parse_todoist_json(root: &Value) -> Result<ParsedTaskSet, AppError> {
    let mut set = ParsedTaskSet::default();
    let mut project_names: HashMap<String, String> = HashMap::new();
    let mut section_names: HashMap<String, String> = HashMap::new();

    if let Some(obj) = root.as_object() {
        set.board_title = str_of(root, &["project_name", "name", "title"]).map(str::to_owned);
        project_names = collect_named_map(obj, &["projects"], &mut set);
        section_names = collect_named_map(obj, &["sections"], &mut set);
        if let Some(notes) = obj
            .get("notes")
            .or_else(|| obj.get("comments"))
            .and_then(Value::as_array)
        {
            for n in notes {
                if let (Some(parent), Some(content)) = (
                    id_of(n, &["item_id", "task_id", "taskId"]),
                    str_of(n, &["content", "text", "body"]),
                ) {
                    set.notes.push(RawTaskNote {
                        parent_key: parent,
                        author: str_of(n, &["posted_uid", "author"]).map(str::to_owned),
                        text: content.to_owned(),
                    });
                }
            }
        }
    }

    let items = root
        .as_array()
        .or_else(|| root.get("items").and_then(Value::as_array))
        .or_else(|| root.get("tasks").and_then(Value::as_array))
        .ok_or_else(|| {
            AppError::bad_request("Todoist JSON must be a task array or contain `items` / `tasks`")
        })?;
    let mut seq = 0_usize;
    for item in items {
        push_todoist_json_task(
            item,
            None,
            &project_names,
            &section_names,
            &mut seq,
            &mut set,
        )?;
    }
    Ok(set)
}

fn push_todoist_json_task(
    item: &Value,
    inherited_parent: Option<&str>,
    projects: &HashMap<String, String>,
    sections: &HashMap<String, String>,
    seq: &mut usize,
    set: &mut ParsedTaskSet,
) -> Result<(), AppError> {
    let Some(title) = str_of(item, &["content", "title", "name"]) else {
        return Ok(());
    };
    if set.tasks.len() >= MAX_TASKS {
        return Err(too_many_tasks());
    }
    *seq += 1;
    let key = id_of(item, &["id"]).unwrap_or_else(|| format!("tdj-{seq}"));
    let parent_key =
        id_of(item, &["parent_id", "parentId"]).or_else(|| inherited_parent.map(str::to_owned));

    let col = str_of(item, &["section_name", "section", "project_name", "column"])
        .map(str::to_owned)
        .or_else(|| {
            id_of(item, &["section_id", "sectionId"]).and_then(|id| sections.get(&id).cloned())
        })
        .or_else(|| {
            id_of(item, &["project_id", "projectId"]).and_then(|id| projects.get(&id).cloned())
        });
    if let Some(ref c) = col {
        set.push_column(c);
    }

    let (date_value, recurrence) = extract_todoist_json_due(item);
    let priority = parse_todoist_json_priority(item.get("priority"));
    let is_done = bool_of(item, &["checked", "is_completed", "completed"]).unwrap_or(false);

    set.tasks.push(RawTaskItem {
        key: key.clone(),
        parent_key,
        title: title.to_owned(),
        description: str_of(item, &["description", "notes"])
            .unwrap_or("")
            .to_owned(),
        checklist: Vec::new(),
        column: col,
        is_done,
        priority,
        date_value,
        recurrence,
        tags: tags_of(item, &["labels", "tags"]),
    });

    for child_key in ["subtasks", "children", "items"] {
        if let Some(children) = item.get(child_key).and_then(Value::as_array) {
            for child in children {
                push_todoist_json_task(child, Some(&key), projects, sections, seq, set)?;
            }
        }
    }
    Ok(())
}

fn extract_todoist_json_due(
    item: &Value,
) -> (
    Option<fvoci_model::JsonMap>,
    Option<fvoci_model::Recurrence>,
) {
    if let Some(due_obj) = item.get("due").filter(|v| v.is_object()) {
        let dt = str_of(due_obj, &["datetime", "date"]);
        let tz = str_of(due_obj, &["timezone"]);
        let date_val = build_task_date_value(None, dt, tz, None);
        let rec_str = str_of(due_obj, &["recurrence", "string"]);
        let is_rec = bool_of(due_obj, &["is_recurring", "isRecurring"]).unwrap_or(false);
        let rec = rec_str.and_then(|s| {
            if is_rec
                || s.to_ascii_lowercase().contains("every")
                || s.to_ascii_uppercase().contains("FREQ=")
            {
                parse_task_recurrence_str(s)
            } else {
                None
            }
        });
        return (date_val, rec);
    }
    let dt = str_of(item, &["due_date", "dueDate", "date"]);
    let rec = str_of(item, &["recurrence", "repeat"]).and_then(parse_task_recurrence_str);
    (build_task_date_value(None, dt, None, None), rec)
}

fn parse_todoist_json_priority(val: Option<&Value>) -> Option<TaskPriority> {
    match val {
        // Todoist REST/Sync API integer priorities: 4 = P1 (urgent), 3 = P2, 2 = P3, 1 = P4.
        Some(Value::Number(n)) => match n.as_i64() {
            Some(4) => Some(TaskPriority::P1),
            Some(3) => Some(TaskPriority::P2),
            Some(2) => Some(TaskPriority::P3),
            Some(1) => Some(TaskPriority::P4),
            _ => None,
        },
        Some(Value::String(s)) => parse_todoist_csv_priority(s),
        _ => None,
    }
}

fn parse_ticktick_json(
    root: &Value,
    summary: &mut ImportSummary,
) -> Result<ParsedTaskSet, AppError> {
    let mut set = ParsedTaskSet::default();
    let mut list_names: HashMap<String, String> = HashMap::new();
    let mut col_names: HashMap<String, String> = HashMap::new();

    if let Some(obj) = root.as_object() {
        set.board_title = str_of(root, &["name", "title"]).map(str::to_owned);
        list_names = collect_named_map(obj, &["projects", "lists", "projectProfiles"], &mut set);
        col_names = collect_named_map(obj, &["columns"], &mut set);
    }

    let tasks = root
        .as_array()
        .or_else(|| root.get("tasks").and_then(Value::as_array))
        .or_else(|| root.get("items").and_then(Value::as_array))
        .ok_or_else(|| {
            AppError::bad_request("TickTick JSON must contain `tasks` or be an array")
        })?;

    let mut seq = 0_usize;
    for t in tasks {
        push_ticktick_json_task(t, &list_names, &col_names, &mut seq, &mut set, summary)?;
    }
    Ok(set)
}

fn push_ticktick_json_task(
    t: &Value,
    lists: &HashMap<String, String>,
    cols: &HashMap<String, String>,
    seq: &mut usize,
    set: &mut ParsedTaskSet,
    summary: &mut ImportSummary,
) -> Result<(), AppError> {
    let Some(title) = str_of(t, &["title", "content", "name"]) else {
        return Ok(());
    };
    let status_num = t.get("status").and_then(Value::as_i64);
    if status_num == Some(2) || bool_of(t, &["deleted", "isDeleted"]) == Some(true) {
        summary.push_skipped(
            ImportWarningCode::ClosedItemSkipped,
            title,
            "archived TickTick task skipped",
        );
        return Ok(());
    }
    if set.tasks.len() >= MAX_TASKS {
        return Err(too_many_tasks());
    }
    *seq += 1;
    let key = id_of(t, &["id", "taskId"]).unwrap_or_else(|| format!("ttj-{seq}"));
    let col = str_of(t, &["columnName", "listName", "projectName"])
        .map(str::to_owned)
        .or_else(|| id_of(t, &["columnId"]).and_then(|id| cols.get(&id).cloned()))
        .or_else(|| id_of(t, &["projectId", "listId"]).and_then(|id| lists.get(&id).cloned()));
    if let Some(ref c) = col {
        set.push_column(c);
    }

    let prio_str = id_of(t, &["priority"]).unwrap_or_default();
    let tz = str_of(t, &["timeZone", "timezone"]);
    let all_day = bool_of(t, &["isAllDay", "allDay"]);
    let date_value = build_task_date_value(
        str_of(t, &["startDate"]),
        str_of(t, &["dueDate", "date"]),
        tz,
        all_day,
    );
    let recurrence =
        str_of(t, &["repeatFlag", "repeat", "recurrence"]).and_then(parse_task_recurrence_str);
    let mut checklist = Vec::new();
    if let Some(sub_items) = t.get("items").and_then(Value::as_array) {
        for sub in sub_items {
            if let Some(sub_title) = str_of(sub, &["title", "content"]) {
                let done = sub.get("status").and_then(Value::as_i64) == Some(1)
                    || bool_of(sub, &["completed", "checked"]).unwrap_or(false);
                checklist.push((sub_title.to_owned(), done));
            }
        }
    }

    set.tasks.push(RawTaskItem {
        key,
        parent_key: id_of(t, &["parentId", "parent_id"]),
        title: title.to_owned(),
        description: str_of(t, &["desc", "content", "notes"])
            .filter(|d| *d != title)
            .unwrap_or("")
            .to_owned(),
        checklist,
        column: col,
        is_done: status_num == Some(1) || bool_of(t, &["completed"]).unwrap_or(false),
        priority: parse_ticktick_priority(&prio_str),
        date_value,
        recurrence,
        tags: tags_of(t, &["tags", "labels"]),
    });
    Ok(())
}

fn parse_ms_todo_json(root: &Value) -> Result<ParsedTaskSet, AppError> {
    let mut set = ParsedTaskSet::default();
    let mut seq = 0_usize;

    if let Some(lists) = root
        .get("lists")
        .or_else(|| root.get("taskLists"))
        .and_then(Value::as_array)
    {
        for list in lists {
            let list_name = str_of(list, &["displayName", "name", "title"]);
            if let Some(name) = list_name {
                set.push_column(name);
            }
            if let Some(tasks) = list
                .get("tasks")
                .or_else(|| list.get("items"))
                .and_then(Value::as_array)
            {
                for task in tasks {
                    push_ms_todo_json_task(task, list_name, None, &mut seq, &mut set)?;
                }
            }
        }
        return Ok(set);
    }

    set.board_title = str_of(root, &["displayName", "name", "title"]).map(str::to_owned);
    let tasks = root
        .as_array()
        .or_else(|| root.get("value").and_then(Value::as_array))
        .or_else(|| root.get("tasks").and_then(Value::as_array))
        .ok_or_else(|| {
            AppError::bad_request(
                "Microsoft To Do JSON must contain `lists`, `value`, `tasks`, or be an array",
            )
        })?;
    for task in tasks {
        push_ms_todo_json_task(task, None, None, &mut seq, &mut set)?;
    }
    Ok(set)
}

fn push_ms_todo_json_task(
    task: &Value,
    inherited_list: Option<&str>,
    inherited_parent: Option<&str>,
    seq: &mut usize,
    set: &mut ParsedTaskSet,
) -> Result<(), AppError> {
    let Some(title) = str_of(task, &["title", "subject", "displayName", "name"]) else {
        return Ok(());
    };
    if set.tasks.len() >= MAX_TASKS {
        return Err(too_many_tasks());
    }
    *seq += 1;
    let key = id_of(task, &["id", "taskId"]).unwrap_or_else(|| format!("msj-{seq}"));
    let list_col = str_of(task, &["listName", "list", "folder"])
        .or(inherited_list)
        .map(str::to_owned);
    if let Some(ref c) = list_col {
        set.push_column(c);
    }
    let desc = task
        .get("body")
        .and_then(|b| str_of(b, &["content"]).or_else(|| b.as_str()))
        .or_else(|| str_of(task, &["notes", "description"]))
        .unwrap_or("")
        .trim()
        .to_owned();

    let (due_dt, due_tz) = extract_ms_datetime(task.get("dueDateTime"))
        .unwrap_or_else(|| (str_of(task, &["dueDate", "due"]), None));
    let (start_dt, _) = extract_ms_datetime(task.get("startDateTime")).unwrap_or((None, None));
    // To Do has no time: midnight of `timeZone` is a day, Seoul's midnight in UTC an instant.
    let at_midnight = |dt: Option<&str>| dt.is_none_or(|dt| dt.contains("T00:00:00"));
    let days = at_midnight(due_dt) && at_midnight(start_dt);
    let date_value = build_task_date_value(start_dt, due_dt, due_tz, Some(days));
    let recurrence = extract_ms_recurrence(task.get("recurrence"));
    let is_done = str_of(task, &["status"]).is_some_and(is_truthy_done)
        || bool_of(task, &["isChecked", "completed"]).unwrap_or(false);
    let prio = str_of(task, &["importance", "priority"]).and_then(parse_ms_todo_priority);

    set.tasks.push(RawTaskItem {
        key: key.clone(),
        parent_key: id_of(task, &["parentId", "parent_id"])
            .or_else(|| inherited_parent.map(str::to_owned)),
        title: title.to_owned(),
        description: desc,
        checklist: Vec::new(),
        column: list_col.clone(),
        is_done,
        priority: prio,
        date_value,
        recurrence,
        tags: tags_of(task, &["categories", "tags"]),
    });

    for sub_key in ["checklistItems", "steps", "subtasks"] {
        if let Some(steps) = task.get(sub_key).and_then(Value::as_array) {
            for step in steps {
                push_ms_todo_json_task(step, list_col.as_deref(), Some(&key), seq, set)?;
            }
        }
    }
    Ok(())
}

fn extract_ms_datetime(val: Option<&Value>) -> Option<(Option<&str>, Option<&str>)> {
    let v = val.filter(|v| v.is_object())?;
    Some((str_of(v, &["dateTime"]), str_of(v, &["timeZone"])))
}

fn extract_ms_recurrence(val: Option<&Value>) -> Option<fvoci_model::Recurrence> {
    match val? {
        Value::String(s) => parse_task_recurrence_str(s),
        other if other.is_object() => {
            let parsed: MsTodoRecurrence = serde_json::from_value(other.clone()).ok()?;
            convert_ms_todo_recurrence(&parsed)
        }
        _ => None,
    }
}
