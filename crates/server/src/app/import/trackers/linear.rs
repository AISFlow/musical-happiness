//! Linear, as CSV or JSON.
//!
//! CSV: "Export issues as CSV…". Columns read (their case aside): `ID`, `Title`,
//! `Description` (Markdown), `Status`, `Priority`, `Labels` (split at commas),
//! `Assignee`, `Due Date`, `Parent issue` (an ID), and `Project` or `Team` for the
//! board's title. Linear writes no comments or relations in CSV.
//!
//! JSON: issues of Linear's GraphQL API (`{"data": {"issues": {"nodes": [...]}}}`,
//! `{"issues": {"nodes": [...]}}`, `{"issues": [...]}` or an array): `identifier` (and
//! `id`, which other issues may name it by),
//! `title`, `description`, `state` (or `status`), `priorityLabel` (or `priority`, 0 to
//! 4), `labels`, `assignee`, `dueDate`, `parent`, `project` or `team`, `comments`
//! (`body`, `user`, `createdAt`), `relations` of the type `blocks` (issues it blocks)
//! and `inverseRelations` of the type `blocks` (issues that block it).

use serde::Deserialize;

use super::table::{CellLists, Table, cell};
use super::text::{non_blank, parse_day, parse_millis, within_bound};
use super::wire::{Many, Named, Ref, Text, names, read_lists};
use super::{Export, Issue, IssueComment, TrackerLimits, not_a_shape};
use crate::error::AppError;

const SHAPES: &str = "issues of Linear's GraphQL API, under `data.issues.nodes`, `issues` or alone";

/// The priority Linear writes as each number.
const PRIORITIES: [&str; 5] = ["No priority", "Urgent", "High", "Medium", "Low"];

/// Reads Linear's CSV export.
///
/// # Errors
///
/// Returns 400 for a CSV without the columns `ID` and `Title`, and the errors of
/// [`Table::read`].
pub(crate) fn read_csv(bytes: &[u8], limits: &TrackerLimits) -> Result<Export, AppError> {
    let table = Table::read(bytes, limits, &[])?;
    if !table.has_all(&["ID", "Title"]) {
        return Err(AppError::bad_request(
            "not a Linear CSV export: it has no columns `ID` and `Title`",
        ));
    }
    let col = |names: &[&str]| table.column(names);
    let (id, title, description) = (col(&["ID"]), col(&["Title"]), col(&["Description"]));
    let (status, priority, labels) = (col(&["Status"]), col(&["Priority"]), col(&["Labels"]));
    let (assignee, due) = (col(&["Assignee"]), col(&["Due Date", "Due date"]));
    let parent = col(&["Parent issue", "Parent"]);
    let project = col(&["Project", "Team"]);
    let mut export = Export::default();
    let mut lists = CellLists::new(limits);
    for row in table.rows() {
        if export.title.is_empty() {
            cell(row, project).clone_into(&mut export.title);
        }
        let key = cell(row, id);
        let description = cell(row, description);
        export.issues.push(Issue {
            key: key.to_owned(),
            title: cell(row, title).to_owned(),
            description: within_bound(description, "its description", key, &mut export.skipped)
                .unwrap_or_default()
                .to_owned(),
            status: non_blank(cell(row, status)),
            priority: non_blank(cell(row, priority)),
            labels: lists.split([cell(row, labels)], ',', "labels", key)?,
            assignee: non_blank(cell(row, assignee)),
            due: parse_day(cell(row, due)),
            parent: non_blank(cell(row, parent)),
            ..Issue::default()
        });
    }
    export.skipped.extend(lists.skipped);
    Ok(export)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LinearIssue {
    identifier: Text,
    id: Text,
    title: Text,
    description: Text,
    state: Named,
    status: Named,
    #[serde(rename = "priorityLabel")]
    priority_label: Text,
    priority: Text,
    labels: Many<Named>,
    assignee: Named,
    #[serde(rename = "dueDate")]
    due_date: Text,
    parent: Ref,
    project: Named,
    team: Named,
    comments: Many<LinearComment>,
    relations: Many<Relation>,
    #[serde(rename = "inverseRelations")]
    inverse_relations: Many<Relation>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LinearComment {
    body: Text,
    user: Named,
    #[serde(rename = "createdAt")]
    created_at: Text,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Relation {
    #[serde(rename = "type")]
    kind: Text,
    #[serde(rename = "relatedIssue")]
    related: Ref,
    issue: Ref,
}

/// The issues of a GraphQL answer: `data.issues` of it, or itself.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Answer {
    data: Option<Many<LinearIssue>>,
    issues: Option<Many<LinearIssue>>,
    nodes: Option<Many<LinearIssue>>,
}

/// Reads Linear's JSON.
///
/// # Errors
///
/// Returns 400 for JSON of none of the shapes read (or whose issues have no
/// identifier), and the error of a conversion past its deadline.
pub(crate) fn read_json(bytes: &[u8], limits: &TrackerLimits) -> Result<Export, AppError> {
    let array = bytes
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b'[');
    let bad = |error: serde_json::Error| not_a_shape("Linear", SHAPES, error);
    let issues = if array {
        read_lists::<Many<LinearIssue>>(bytes, limits, bad)?
    } else {
        let answer: Answer = read_lists(bytes, limits, bad)?;
        answer
            .data
            .or(answer.issues)
            .or(answer.nodes)
            .unwrap_or_default()
    };
    let mut export = Export::default();
    for issue in issues.0 {
        limits.deadline.check()?;
        let Some(key) = issue.identifier.0 else {
            export.skip_keyless(issue.title.0.as_deref(), "identifier");
            continue;
        };
        if export.title.is_empty() {
            export.title = issue
                .project
                .0
                .clone()
                .or_else(|| issue.team.0.clone())
                .unwrap_or_default();
        }
        let priority = issue.priority_label.0.or_else(|| {
            let number: usize = issue.priority.0?.parse().ok()?;
            PRIORITIES.get(number).map(|label| (*label).to_owned())
        });
        export.issues.push(Issue {
            key,
            aliases: issue.id.0.into_iter().collect(),
            title: issue.title.0.unwrap_or_default(),
            description: issue.description.0.unwrap_or_default(),
            status: issue.state.0.or(issue.status.0),
            priority,
            labels: names(issue.labels),
            assignee: issue.assignee.0,
            due: issue.due_date.0.as_deref().and_then(parse_day),
            parent: issue.parent.0,
            blocks: blocking(issue.relations, |relation| relation.related.0),
            blocked_by: blocking(issue.inverse_relations, |relation| relation.issue.0),
            comments: issue
                .comments
                .0
                .into_iter()
                .map(|comment| IssueComment {
                    author: comment.user.0.unwrap_or_default(),
                    markdown: comment.body.0.unwrap_or_default(),
                    created_at: comment.created_at.0.as_deref().and_then(parse_millis),
                })
                .collect(),
            ..Issue::default()
        });
    }
    export.check_keys("Linear", SHAPES, "identifier")?;
    Ok(export)
}

/// The issues relations of the type `blocks` name, as `other` reads each.
fn blocking(relations: Many<Relation>, other: fn(Relation) -> Option<String>) -> Vec<String> {
    relations
        .0
        .into_iter()
        .filter(|relation| {
            relation
                .kind
                .0
                .as_deref()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("blocks"))
        })
        .filter_map(other)
        .collect()
}
