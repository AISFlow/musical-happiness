//! Bounded CSV task parsers for Todoist, `TickTick`, and Microsoft To Do (`<= 16 MiB`,
//! `<= 10,000` tasks).

use super::tasks::{
    MAX_TASKS, ParsedTaskSet, RawTaskItem, RawTaskNote, is_truthy_done, parse_ms_todo_priority,
    parse_ticktick_priority, parse_todoist_csv_priority, split_tag_list, too_many_tasks,
};
use super::tasks_recurrence::{
    build_task_date_value, parse_task_recurrence, parse_task_recurrence_str, start_day,
};
use crate::app::import::summary::{ImportFormat, ImportSummary, ImportWarningCode};
use crate::error::AppError;

const MAX_CSV_TASK_COLUMNS: usize = 120;

/// Parses a Todoist, `TickTick`, or Microsoft To Do CSV document into a [`ParsedTaskSet`].
pub(super) fn parse_tasks_csv(
    text: &str,
    format: ImportFormat,
    summary: &mut ImportSummary,
) -> Result<ParsedTaskSet, AppError> {
    let body = strip_ticktick_preamble(text, format);
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::None)
        .from_reader(body.as_bytes());
    let headers_rec = reader
        .headers()
        .map_err(|e| AppError::bad_request(format_args!("invalid CSV header row: {e}")))?
        .clone();
    if headers_rec.is_empty() {
        return Err(AppError::bad_request("CSV file has no header columns"));
    }
    if headers_rec.len() > MAX_CSV_TASK_COLUMNS {
        return Err(AppError::bad_request(format_args!(
            "CSV file exceeds maximum of {MAX_CSV_TASK_COLUMNS} columns"
        )));
    }
    let headers: Vec<String> = headers_rec
        .iter()
        .map(|h| h.trim().trim_start_matches('\u{FEFF}').to_ascii_lowercase())
        .collect();

    match format {
        ImportFormat::Todoist => parse_todoist_csv(&headers, &mut reader),
        ImportFormat::Ticktick => parse_ticktick_csv(&headers, &mut reader, summary),
        ImportFormat::MsTodo => parse_ms_todo_csv(&headers, &mut reader),
        _ => Err(AppError::bad_request("unsupported task CSV format")),
    }
}

/// `TickTick` backup CSVs begin with `"Date: ..."`, `"Version: ..."`, and multi-line `"Status: ..."`
/// metadata rows before the `"Folder Name","List Name","Title",...` header line.
fn strip_ticktick_preamble(text: &str, format: ImportFormat) -> &str {
    if format != ImportFormat::Ticktick {
        return text;
    }
    let mut offset = 0_usize;
    for raw_line in text.split_inclusive('\n') {
        let lower = raw_line
            .trim()
            .trim_start_matches('\u{FEFF}')
            .to_ascii_lowercase();
        if lower.contains("\"title\"")
            || lower.starts_with("folder name,")
            || lower.starts_with("\"folder name\",")
            || lower.starts_with("list name,")
            || lower.starts_with("\"list name\",")
            || lower.starts_with("title,")
        {
            return &text[offset..];
        }
        offset += raw_line.len();
    }
    text
}

fn col_idx(headers: &[String], candidates: &[&str]) -> Option<usize> {
    candidates
        .iter()
        .find_map(|wanted| headers.iter().position(|h| h == wanted))
}

struct CsvRow<'a> {
    headers: &'a [String],
    row: &'a csv::StringRecord,
}

impl<'a> CsvRow<'a> {
    fn get(&self, candidates: &[&str]) -> &'a str {
        col_idx(self.headers, candidates)
            .and_then(|i| self.row.get(i))
            .map_or("", str::trim)
    }

    fn opt(&self, candidates: &[&str]) -> Option<String> {
        non_empty(self.get(candidates))
    }
}

fn parse_todoist_csv(
    headers: &[String],
    reader: &mut csv::Reader<&[u8]>,
) -> Result<ParsedTaskSet, AppError> {
    if col_idx(headers, &["type"]).is_none()
        && col_idx(headers, &["content", "title", "task", "name"]).is_none()
    {
        return Err(AppError::bad_request(
            "Todoist CSV is missing `CONTENT` (or `Title`) column",
        ));
    }
    let mut set = ParsedTaskSet::default();
    let mut current_section: Option<String> = None;
    let mut indent_stack: Vec<String> = Vec::new();
    let mut last_task_key: Option<String> = None;
    let mut seq = 0_usize;

    for result in reader.records() {
        let record =
            result.map_err(|e| AppError::bad_request(format_args!("invalid CSV row: {e}")))?;
        let r = CsvRow {
            headers,
            row: &record,
        };
        let kind = r.get(&["type"]).to_ascii_lowercase();
        let content = r.get(&["content", "title", "task", "name"]);
        if kind == "meta" || (kind.is_empty() && content.is_empty()) {
            continue;
        }
        if kind == "section" {
            if let Some(section) = set.push_column(content) {
                current_section = Some(section);
                indent_stack.clear();
            }
            continue;
        }
        if kind == "note" {
            if !content.is_empty()
                && let Some(ref parent_key) = last_task_key
            {
                set.push_note(RawTaskNote {
                    parent_key: parent_key.clone(),
                    author: r.opt(&["author"]),
                    text: content.to_owned(),
                });
            }
            continue;
        }
        if (!kind.is_empty() && kind != "task") || content.is_empty() {
            continue;
        }
        if set.tasks.len() >= MAX_TASKS {
            return Err(too_many_tasks());
        }
        seq += 1;
        let key = format!("td-{seq}");
        let indent = r.get(&["indent"]).parse::<usize>().unwrap_or(1).clamp(1, 4);
        let parent_key = resolve_indent_parent(indent, &mut indent_stack, &key);
        last_task_key = Some(key.clone());

        let explicit_col = r
            .opt(&["section", "project", "column", "list"])
            .and_then(|col| set.push_column(&col));
        let tz = r.opt(&["timezone"]);
        let (date_value, recurrence) = split_date_and_recurrence(
            r.get(&["date", "due date", "due"]),
            r.get(&["recurrence", "repeat"]),
            tz.as_deref(),
        );
        set.tasks.push(RawTaskItem {
            key,
            parent_key,
            title: content.to_owned(),
            description: r.get(&["description", "notes", "body"]).to_owned(),
            checklist: Vec::new(),
            column: explicit_col.or_else(|| current_section.clone()),
            is_done: is_truthy_done(r.get(&["status", "completed", "is_completed", "checked"])),
            priority: parse_todoist_csv_priority(r.get(&["priority"])),
            date_value,
            recurrence,
            recurrence_note: None,
            tags: split_tag_list(r.get(&["labels", "tags"])),
        });
    }
    Ok(set)
}

fn resolve_indent_parent(indent: usize, stack: &mut Vec<String>, key: &str) -> Option<String> {
    let parent = if indent <= 1 {
        stack.clear();
        None
    } else {
        (indent - 1)
            .min(stack.len())
            .checked_sub(1)
            .and_then(|idx| stack.get(idx).cloned())
    };
    if stack.len() >= indent {
        stack.truncate(indent - 1);
    }
    stack.push(key.to_owned());
    parent
}

fn parse_ticktick_csv(
    headers: &[String],
    reader: &mut csv::Reader<&[u8]>,
    summary: &mut ImportSummary,
) -> Result<ParsedTaskSet, AppError> {
    let title_idx = col_idx(headers, &["title", "content", "task", "name"])
        .ok_or_else(|| AppError::bad_request("TickTick CSV is missing `Title` column"))?;
    let content_idx = col_idx(headers, &["content", "description", "notes"]);
    let mut set = ParsedTaskSet::default();
    let mut seq = 0_usize;

    for result in reader.records() {
        let record =
            result.map_err(|e| AppError::bad_request(format_args!("invalid CSV row: {e}")))?;
        let r = CsvRow {
            headers,
            row: &record,
        };
        let title = record.get(title_idx).map_or("", str::trim);
        if title.is_empty() {
            continue;
        }
        let status = r.get(&["status"]);
        if status == "2" || status.eq_ignore_ascii_case("archived") {
            summary.push_skipped(
                ImportWarningCode::ClosedItemSkipped,
                title,
                "archived TickTick task skipped",
            );
            continue;
        }
        if set.tasks.len() >= MAX_TASKS {
            return Err(too_many_tasks());
        }
        seq += 1;
        let key = r
            .opt(&["taskid", "task id", "id"])
            .unwrap_or_else(|| format!("tt-{seq}"));
        let col_name = pick_ticktick_column(
            r.get(&["column name", "column", "section"]),
            r.get(&["list name", "list", "project"]),
            r.get(&["folder name", "folder"]),
        );
        let col_name = col_name.and_then(|col| set.push_column(&col));
        let date_value = build_task_date_value(
            r.opt(&["start date", "startdate"]).as_deref(),
            r.opt(&["due date", "duedate", "date"]).as_deref(),
            r.opt(&["timezone"]).as_deref(),
            parse_opt_bool(r.get(&["is all day", "all day", "isallday"])),
        );
        let raw_desc = match content_idx {
            Some(idx) if idx != title_idx => record.get(idx).map_or("", str::trim),
            _ => "",
        };
        let (description, checklist) = split_ticktick_content(raw_desc);
        let (recurrence, recurrence_note) = parse_task_recurrence(
            r.get(&["repeat", "recurrence"]),
            start_day(date_value.as_ref()),
        );
        set.tasks.push(RawTaskItem {
            key,
            parent_key: r.opt(&["parentid", "parent id"]),
            title: title.to_owned(),
            description,
            checklist,
            column: col_name,
            is_done: status == "1" || is_truthy_done(status),
            priority: parse_ticktick_priority(r.get(&["priority"])),
            date_value,
            recurrence,
            recurrence_note,
            tags: split_tag_list(r.get(&["tags", "labels"])),
        });
    }
    Ok(set)
}

fn parse_ms_todo_csv(
    headers: &[String],
    reader: &mut csv::Reader<&[u8]>,
) -> Result<ParsedTaskSet, AppError> {
    let title_idx = col_idx(
        headers,
        &["title", "subject", "task", "task name", "content"],
    )
    .ok_or_else(|| {
        AppError::bad_request("Microsoft To Do CSV is missing `Title` (or `Subject`) column")
    })?;
    let mut set = ParsedTaskSet::default();
    let mut seq = 0_usize;

    for result in reader.records() {
        let record =
            result.map_err(|e| AppError::bad_request(format_args!("invalid CSV row: {e}")))?;
        let r = CsvRow {
            headers,
            row: &record,
        };
        let title = record.get(title_idx).map_or("", str::trim);
        if title.is_empty() {
            continue;
        }
        if set.tasks.len() >= MAX_TASKS {
            return Err(too_many_tasks());
        }
        seq += 1;
        let key = r
            .opt(&["id", "taskid", "task id"])
            .unwrap_or_else(|| format!("ms-{seq}"));
        let list_col = r
            .opt(&["list", "list name", "folder", "folder name", "project"])
            .and_then(|col| set.push_column(&col));
        let date_value = build_task_date_value(
            r.opt(&["start date", "startdate"]).as_deref(),
            r.opt(&["due date", "duedate", "due", "due date time"])
                .as_deref(),
            None,
            None,
        );
        let (recurrence, recurrence_note) = parse_task_recurrence(
            r.get(&["recurrence", "repeat"]),
            start_day(date_value.as_ref()),
        );
        set.tasks.push(RawTaskItem {
            key: key.clone(),
            parent_key: r.opt(&["parentid", "parent id"]),
            title: title.to_owned(),
            description: r.get(&["notes", "body", "description", "note"]).to_owned(),
            checklist: Vec::new(),
            column: list_col.clone(),
            is_done: is_truthy_done(r.get(&["status", "completed", "is completed"])),
            priority: parse_ms_todo_priority(r.get(&["importance", "priority"])),
            date_value,
            recurrence,
            recurrence_note,
            tags: split_tag_list(r.get(&["categories", "tags", "labels"])),
        });
        push_ms_todo_steps(
            &mut set,
            &mut seq,
            &key,
            list_col.as_ref(),
            r.get(&["steps", "checklist", "subtasks"]),
        )?;
    }
    Ok(set)
}

fn push_ms_todo_steps(
    set: &mut ParsedTaskSet,
    seq: &mut usize,
    parent_key: &str,
    list_col: Option<&String>,
    steps_raw: &str,
) -> Result<(), AppError> {
    for step_line in steps_raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (step_done, step_title) = strip_checkbox_prefix(step_line);
        if step_title.is_empty() {
            continue;
        }
        if set.tasks.len() >= MAX_TASKS {
            return Err(too_many_tasks());
        }
        *seq += 1;
        set.tasks.push(RawTaskItem {
            key: format!("ms-step-{seq}"),
            parent_key: Some(parent_key.to_owned()),
            title: step_title.to_owned(),
            description: String::new(),
            checklist: Vec::new(),
            column: list_col.cloned(),
            is_done: step_done,
            priority: None,
            date_value: None,
            recurrence: None,
            recurrence_note: None,
            tags: Vec::new(),
        });
    }
    Ok(())
}

fn non_empty(raw: &str) -> Option<String> {
    let t = raw.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

fn pick_ticktick_column(col: &str, list: &str, folder: &str) -> Option<String> {
    if !col.is_empty() && !col.eq_ignore_ascii_case("none") {
        Some(col.to_owned())
    } else if !list.is_empty() {
        Some(list.to_owned())
    } else if !folder.is_empty() {
        Some(folder.to_owned())
    } else {
        None
    }
}

fn split_ticktick_content(raw: &str) -> (String, Vec<(String, bool)>) {
    let mut lines = Vec::new();
    let mut checks = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(item) = trimmed
            .strip_prefix('▫')
            .or_else(|| trimmed.strip_prefix("[ ]"))
            && !item.trim().is_empty()
        {
            checks.push((item.trim().to_owned(), false));
            continue;
        }
        if let Some(item) = trimmed
            .strip_prefix('▪')
            .or_else(|| trimmed.strip_prefix("[x]"))
            .or_else(|| trimmed.strip_prefix("[X]"))
            && !item.trim().is_empty()
        {
            checks.push((item.trim().to_owned(), true));
            continue;
        }
        lines.push(line);
    }
    (lines.join("\n").trim().to_owned(), checks)
}

fn strip_checkbox_prefix(line: &str) -> (bool, &str) {
    let s = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .unwrap_or(line);
    if let Some(r) = s
        .strip_prefix("[x]")
        .or_else(|| s.strip_prefix("[X]"))
        .or_else(|| s.strip_prefix('▪'))
    {
        (true, r.trim())
    } else if let Some(r) = s.strip_prefix("[ ]").or_else(|| s.strip_prefix('▫')) {
        (false, r.trim())
    } else {
        (false, s.trim())
    }
}

pub(super) fn split_date_and_recurrence(
    raw_date: &str,
    raw_rec: &str,
    tz: Option<&str>,
) -> (
    Option<fvoci_model::JsonMap>,
    Option<fvoci_model::Recurrence>,
) {
    let explicit_rec = parse_task_recurrence_str(raw_rec);
    // ASCII lowercase keeps every byte where it was, so `idx` is a char boundary of `raw_date`.
    let lower = raw_date.to_ascii_lowercase();
    if let Some(idx) = lower.find("every") {
        let (head, tail) = raw_date.split_at(idx);
        let d = build_task_date_value(None, non_empty(head).as_deref(), tz, None);
        let r = explicit_rec.or_else(|| parse_task_recurrence_str(tail));
        return (d, r);
    }
    if let Some(d) = build_task_date_value(None, non_empty(raw_date).as_deref(), tz, None) {
        return (Some(d), explicit_rec);
    }
    if let Some(rec) = explicit_rec.or_else(|| parse_task_recurrence_str(raw_date)) {
        return (None, Some(rec));
    }
    (None, None)
}

fn parse_opt_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}
