//! Jira, as CSV or JSON.
//!
//! CSV: "Export Excel CSV (all fields)" of the issue navigator. Columns read (their case
//! aside): `Issue key`, `Summary`, `Issue id`, `Issue Type`, `Status`, `Priority`,
//! `Assignee`, `Description` (wiki markup), every `Labels`, `Due Date` / `Due date`,
//! `Custom field (Start date)` / `Start date`, `Parent` / `Parent id` / `Parent key` and
//! `Custom field (Epic Link)`, every `Inward issue link (Blocks)` (issues that block
//! this one) and `Outward issue link (Blocks)` (issues it blocks), every `Comment`
//! (`<time>;<author>;<text>`), and `Project name` for the board's title.
//!
//! JSON: the answer of `GET /rest/api/{2,3}/search` (`{"issues": [...]}`, its `names`
//! naming the custom fields) or an array of its issues: `key`, `id`, and of `fields`
//! `summary`, `description` (ADF or wiki markup), `status`, `priority`, `issuetype`,
//! `labels`, `assignee`, `duedate`, `parent`, `project`, `comment.comments`,
//! `issuelinks` of the type `Blocks`, and the custom fields `names` calls "Start date"
//! and "Epic Link".

mod json;

use super::jira_markup::jira_to_markdown;
use super::table::{CellLists, Table, cell, cells};
use super::text::{non_blank, parse_day, parse_millis, within_bound};
use super::{Deadline, Export, Issue, IssueComment, TrackerLimits};
use crate::error::AppError;

pub(crate) use json::read_json;

/// The columns of the CSV export that hold a comment each.
const COMMENT_COLUMNS: [&str; 2] = ["Comment", "Comments"];

/// Reads Jira's CSV export.
///
/// # Errors
///
/// Returns 400 for a CSV without the columns `Issue key` and `Summary`, and the errors
/// of [`Table::read`].
pub(crate) fn read_csv(bytes: &[u8], limits: &TrackerLimits) -> Result<Export, AppError> {
    let table = Table::read(bytes, limits, &COMMENT_COLUMNS)?;
    if !table.has_all(&["Issue key", "Summary"]) {
        return Err(AppError::bad_request(
            "not a Jira CSV export: it has no columns `Issue key` and `Summary`",
        ));
    }
    let col = |names: &[&str]| table.column(names);
    let key = col(&["Issue key"]);
    let id = col(&["Issue id"]);
    let summary = col(&["Summary"]);
    let kind = col(&["Issue Type"]);
    let status = col(&["Status"]);
    let priority = col(&["Priority"]);
    let assignee = col(&["Assignee"]);
    let description = col(&["Description"]);
    let due = col(&["Due Date", "Due date"]);
    let start = col(&[
        "Custom field (Start date)",
        "Start date",
        "Custom field (Start Date)",
    ]);
    let parent = col(&["Parent key", "Parent", "Parent id"]);
    let epic = col(&["Custom field (Epic Link)", "Epic Link"]);
    let project = col(&["Project name"]);
    let labels = table.columns(&["Labels"]);
    let comments = table.columns(&COMMENT_COLUMNS);
    let inward = table.columns(&["Inward issue link (Blocks)"]);
    let outward = table.columns(&["Outward issue link (Blocks)"]);

    let deadline = limits.deadline;
    let mut export = Export::default();
    let mut lists = CellLists::new(limits);
    for row in table.rows() {
        deadline.check()?;
        if export.title.is_empty() {
            cell(row, project).clone_into(&mut export.title);
        }
        let issue_key = cell(row, key);
        let skipped = &mut export.skipped;
        let issue = Issue {
            key: issue_key.to_owned(),
            aliases: non_blank(cell(row, id)).into_iter().collect(),
            title: cell(row, summary).to_owned(),
            description: within_bound(
                cell(row, description),
                "its description",
                issue_key,
                skipped,
            )
            .map_or_default(|markup| jira_to_markdown(markup, deadline)),
            status: non_blank(cell(row, status)),
            priority: non_blank(cell(row, priority)),
            kind: non_blank(cell(row, kind)),
            labels: lists.split(cells(row, &labels), ' ', "labels", issue_key)?,
            assignee: non_blank(cell(row, assignee)),
            start: parse_day(cell(row, start)),
            due: parse_day(cell(row, due)),
            parent: non_blank(cell(row, parent)).or_else(|| non_blank(cell(row, epic))),
            blocked_by: lists.split(cells(row, &inward), ',', "blocking issues", issue_key)?,
            blocks: lists.split(cells(row, &outward), ',', "blocked issues", issue_key)?,
            comments: cells(row, &comments)
                .into_iter()
                .filter_map(|value| within_bound(value, "a comment", issue_key, skipped))
                .map(|value| csv_comment(value, deadline))
                .collect(),
        };
        export.issues.push(issue);
    }
    export.skipped.extend(lists.skipped);
    Ok(export)
}

/// A comment of a CSV cell: `<time>;<author>;<text>` where its first part is a time,
/// else all of it is text.
fn csv_comment(value: &str, deadline: Deadline) -> IssueComment {
    let mut parts = value.splitn(3, ';');
    if let (Some(time), Some(author), Some(text)) = (parts.next(), parts.next(), parts.next())
        && let Some(created_at) = parse_millis(time)
    {
        return IssueComment {
            author: author.trim().to_owned(),
            markdown: jira_to_markdown(text, deadline),
            created_at: Some(created_at),
        };
    }
    IssueComment {
        markdown: jira_to_markdown(value, deadline),
        ..IssueComment::default()
    }
}
