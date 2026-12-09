//! Asana, as CSV or JSON.
//!
//! CSV: a project's "Export → CSV". Columns read (their case aside): `Task ID`, `Name`,
//! `Notes` (plain text), `Section/Column` (the board's columns), `Completed At`,
//! `Assignee`, `Start Date`, `Due Date`, `Tags` (split at commas), `Priority`,
//! `Parent task` (the parent's name), `Blocked By (Dependencies)` and `Blocking
//! (Dependencies)` (task IDs or names, split at commas), and `Projects` for the board's
//! title. Where there is no `Section/Column`, a row whose name ends in `:` and that has
//! nothing else of a task (notes, people, days, tags, links) is a section of the rows
//! below it, as older exports write them; the summary tells of one that has a task ID.
//!
//! JSON: a project's "Export → JSON" or the API's tasks (`{"data": [...]}` or an
//! array): `gid`, `name`, `notes`, `completed`, `memberships[].section`, `assignee`,
//! `start_on`, `due_on`, `tags`, `parent`, `custom_fields` (the one named "Priority"),
//! `dependencies` and `dependents`, `stories` of the type `comment`, and the project
//! of `memberships` or `projects` for the board's title.

use serde::Deserialize;

use super::table::{CellLists, Table, cell};
use super::text::{non_blank, parse_day, parse_millis, plain_markdown, within_bound};
use super::wire::{Many, Named, Ref, Text, names, read_lists, refs};
use super::{Export, Issue, IssueComment, TrackerLimits, not_a_shape};
use crate::error::AppError;

const SHAPES: &str = "a project's JSON export or the API's tasks, `{\"data\": [...]}` or an array";

/// Reads Asana's CSV export.
///
/// # Errors
///
/// Returns 400 for a CSV without the columns `Task ID` and `Name`, and the errors of
/// [`Table::read`].
pub(crate) fn read_csv(bytes: &[u8], limits: &TrackerLimits) -> Result<Export, AppError> {
    let table = Table::read(bytes, limits, &[])?;
    if !table.has_all(&["Task ID", "Name"]) {
        return Err(AppError::bad_request(
            "not an Asana CSV export: it has no columns `Task ID` and `Name`",
        ));
    }
    let col = |names: &[&str]| table.column(names);
    let (id, name, notes) = (col(&["Task ID"]), col(&["Name"]), col(&["Notes"]));
    let section = col(&["Section/Column", "Section"]);
    let (completed, assignee) = (col(&["Completed At"]), col(&["Assignee"]));
    let (start, due) = (col(&["Start Date"]), col(&["Due Date"]));
    let (tags, priority) = (col(&["Tags"]), col(&["Priority"]));
    let parent = col(&["Parent task", "Parent Task"]);
    let blocked_by = col(&["Blocked By (Dependencies)", "Blocked By"]);
    let blocking = col(&["Blocking (Dependencies)", "Blocking"]);
    let project = col(&["Projects", "Project"]);
    let task = [
        notes, completed, assignee, start, due, tags, priority, parent, blocked_by, blocking,
    ];
    let mut export = Export::default();
    let mut lists = CellLists::new(limits);
    let mut current_section: Option<String> = None;
    for row in table.rows() {
        let title = cell(row, name);
        let key = cell(row, id);
        if section.is_none()
            && title.ends_with(':')
            && task.iter().all(|&column| cell(row, column).is_empty())
        {
            current_section = non_blank(title.trim_end_matches(':'));
            if !key.is_empty() {
                export.skipped.push((
                    title.to_owned(),
                    "nothing but its name ending in `:`: it is read as the section of the \
                     rows below it, as older exports write sections, not as a task"
                        .to_owned(),
                ));
            }
            continue;
        }
        if export.title.is_empty()
            && let Some(first) = cell(row, project)
                .split(',')
                .map(str::trim)
                .find(|name| !name.is_empty())
        {
            first.clone_into(&mut export.title);
        }
        let status = non_blank(cell(row, section))
            .or_else(|| current_section.clone())
            .or_else(|| {
                let open = cell(row, completed).is_empty();
                Some(if open { OPEN } else { COMPLETED }.to_owned())
            });
        let notes = within_bound(cell(row, notes), "its notes", key, &mut export.skipped);
        export.issues.push(Issue {
            key: key.to_owned(),
            aliases: vec![title.to_owned()],
            title: title.to_owned(),
            description: notes.map_or_default(plain_markdown),
            status,
            priority: non_blank(cell(row, priority)),
            labels: lists.split([cell(row, tags)], ',', "tags", key)?,
            assignee: non_blank(cell(row, assignee)),
            start: parse_day(cell(row, start)),
            due: parse_day(cell(row, due)),
            parent: non_blank(cell(row, parent)),
            blocked_by: lists.split([cell(row, blocked_by)], ',', "blocking tasks", key)?,
            blocks: lists.split([cell(row, blocking)], ',', "blocked tasks", key)?,
            ..Issue::default()
        });
    }
    export.skipped.extend(lists.skipped);
    Ok(export)
}

/// The columns of tasks in no section, as they are done or not.
const OPEN: &str = "Open";
const COMPLETED: &str = "Completed";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AsanaTask {
    gid: Text,
    name: Text,
    notes: Text,
    completed: Option<bool>,
    memberships: Many<Membership>,
    projects: Many<Named>,
    assignee: Named,
    start_on: Text,
    due_on: Text,
    tags: Many<Named>,
    parent: Ref,
    custom_fields: Many<CustomField>,
    dependencies: Many<Ref>,
    dependents: Many<Ref>,
    stories: Many<Story>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Membership {
    section: Named,
    project: Named,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CustomField {
    name: Text,
    display_value: Text,
    enum_value: Named,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Story {
    #[serde(rename = "type")]
    kind: Text,
    resource_subtype: Text,
    text: Text,
    created_by: Named,
    created_at: Text,
}

/// Reads Asana's JSON.
///
/// # Errors
///
/// Returns 400 for JSON of none of the shapes read (or whose tasks have no gid), and the
/// error of a conversion past its deadline.
pub(crate) fn read_json(bytes: &[u8], limits: &TrackerLimits) -> Result<Export, AppError> {
    let tasks: Many<AsanaTask> =
        read_lists(bytes, limits, |error| not_a_shape("Asana", SHAPES, error))?;
    let mut export = Export::default();
    for task in tasks.0 {
        limits.deadline.check()?;
        let Some(key) = task.gid.0 else {
            export.skip_keyless(task.name.0.as_deref(), "gid");
            continue;
        };
        let membership = task.memberships.0.into_iter().next().unwrap_or_default();
        if export.title.is_empty() {
            export.title = membership
                .project
                .0
                .or_else(|| names(task.projects).into_iter().next())
                .unwrap_or_default();
        }
        let priority = task
            .custom_fields
            .0
            .into_iter()
            .find(|field| {
                field
                    .name
                    .0
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case("priority"))
            })
            .and_then(|field| field.display_value.0.or(field.enum_value.0));
        let title = task.name.0.unwrap_or_default();
        let skipped = &mut export.skipped;
        let notes = within_bound(
            task.notes.0.as_deref().unwrap_or(""),
            "its notes",
            &key,
            skipped,
        );
        let description = notes.map_or_default(plain_markdown);
        let comments = task
            .stories
            .0
            .into_iter()
            .filter_map(|story| comment_of(story, &key, skipped))
            .collect();
        export.issues.push(Issue {
            key,
            aliases: vec![title.clone()],
            title,
            description,
            status: membership.section.0.or_else(|| {
                let done = task.completed.unwrap_or(false);
                Some(if done { COMPLETED } else { OPEN }.to_owned())
            }),
            priority,
            labels: names(task.tags),
            assignee: task.assignee.0,
            start: task.start_on.0.as_deref().and_then(parse_day),
            due: task.due_on.0.as_deref().and_then(parse_day),
            parent: task.parent.0,
            blocked_by: refs(task.dependencies),
            blocks: refs(task.dependents),
            comments,
            ..Issue::default()
        });
    }
    export.check_keys("Asana", SHAPES, "gid")?;
    Ok(export)
}

/// A story of the task `key` that is a comment, as one; one past [`within_bound`] is left
/// out, as `skipped` tells.
fn comment_of(
    story: Story,
    key: &str,
    skipped: &mut Vec<(String, String)>,
) -> Option<IssueComment> {
    let comment = story.kind.0.as_deref() == Some("comment")
        || story.resource_subtype.0.as_deref() == Some("comment_added");
    if !comment {
        return None;
    }
    let text = within_bound(
        story.text.0.as_deref().unwrap_or(""),
        "a comment",
        key,
        skipped,
    )?;
    Some(IssueComment {
        author: story.created_by.0.unwrap_or_default(),
        markdown: plain_markdown(text),
        created_at: story.created_at.0.as_deref().and_then(parse_millis),
    })
}
