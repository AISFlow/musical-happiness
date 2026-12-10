//! GitHub Issues, as JSON: the array `gh issue list --json
//! number,title,body,state,stateReason,labels,milestone,assignees,comments,createdAt,url`
//! writes, or the array of the REST API's `GET /repos/{owner}/{repo}/issues` (pull
//! requests in it are left out), alone or under `issues`.
//!
//! An issue's key is `#<number>`; its status is open or closed (closed as not planned
//! apart); a label `priority: <word>`, `priority/<word>` or `P0`–`P4` is its priority;
//! its milestone's due day is its due day; `type` is its type. Where an issue has
//! `parent` (a number, or an object with one) it hangs below that issue, and
//! `blockedBy` / `blocked_by` and `blocking` (numbers, or objects with one) are its
//! dependencies.

use serde::Deserialize;

use super::text::{non_blank, parse_day, parse_millis};
use super::wire::{Many, Named, Ref, Text, names, read_lists, refs};
use super::{Export, Issue, IssueComment, TrackerLimits, not_a_shape};
use crate::error::AppError;

const SHAPES: &str = "the array `gh issue list --json` writes, or the REST API's array of issues";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct GhIssue {
    number: Text,
    title: Text,
    body: Text,
    state: Text,
    #[serde(rename = "stateReason", alias = "state_reason")]
    state_reason: Text,
    labels: Many<Named>,
    milestone: Option<GhMilestone>,
    assignees: Many<Named>,
    comments: Many<GhComment>,
    #[serde(rename = "createdAt", alias = "created_at")]
    created_at: Text,
    url: Text,
    html_url: Text,
    pull_request: Option<serde::de::IgnoredAny>,
    #[serde(rename = "type", alias = "issueType")]
    kind: Named,
    parent: Ref,
    #[serde(rename = "blockedBy", alias = "blocked_by")]
    blocked_by: Many<Ref>,
    blocking: Many<Ref>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct GhMilestone {
    #[serde(rename = "dueOn", alias = "due_on")]
    due: Text,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct GhComment {
    author: Named,
    user: Named,
    body: Text,
    #[serde(rename = "createdAt", alias = "created_at")]
    created_at: Text,
}

/// Reads a GitHub Issues export.
///
/// # Errors
///
/// Returns 400 for JSON of none of the shapes read (or whose issues have no number), and
/// the error of a conversion past its deadline.
pub(crate) fn read_json(bytes: &[u8], limits: &TrackerLimits) -> Result<Export, AppError> {
    let issues: Many<GhIssue> = read_lists(bytes, limits, |error| {
        not_a_shape("GitHub Issues", SHAPES, error)
    })?;
    let mut export = Export::default();
    for issue in issues.0 {
        limits.deadline.check()?;
        let number = issue.number.0.clone().unwrap_or_default();
        if issue.pull_request.is_some() {
            export.skipped.push((
                format!("#{number}"),
                "a pull request, not an issue".to_owned(),
            ));
            continue;
        }
        if number.is_empty() {
            export.skip_keyless(issue.title.0.as_deref(), "number");
            continue;
        }
        if export.title.is_empty() {
            let url = issue.html_url.0.as_deref().or(issue.url.0.as_deref());
            export.title = url.and_then(repository_of).unwrap_or_default();
        }
        export.issues.push(issue_of(issue, &number));
    }
    export.check_keys("GitHub Issues", SHAPES, "number")?;
    if export.title.is_empty() {
        "GitHub Issues".clone_into(&mut export.title);
    }
    Ok(export)
}

fn issue_of(issue: GhIssue, number: &str) -> Issue {
    let mut labels = Vec::new();
    let mut priority = None;
    for label in names(issue.labels) {
        match priority_of(&label) {
            Some(found) if priority.is_none() => priority = Some(found),
            _ => labels.push(label),
        }
    }
    let assignees = names(issue.assignees);
    Issue {
        key: format!("#{number}"),
        title: issue.title.0.unwrap_or_default(),
        description: issue.body.0.unwrap_or_default(),
        status: Some(status_of(
            issue.state.0.as_deref().unwrap_or("open"),
            issue.state_reason.0.as_deref(),
        )),
        priority,
        kind: issue.kind.0,
        labels,
        assignee: (!assignees.is_empty()).then(|| assignees.join(", ")),
        due: issue
            .milestone
            .and_then(|milestone| milestone.due.0)
            .and_then(|due| parse_day(&due)),
        parent: issue.parent.0,
        blocked_by: refs(issue.blocked_by),
        blocks: refs(issue.blocking),
        comments: issue
            .comments
            .0
            .into_iter()
            .map(|comment| IssueComment {
                author: comment.author.0.or(comment.user.0).unwrap_or_default(),
                markdown: comment.body.0.unwrap_or_default(),
                created_at: comment.created_at.0.as_deref().and_then(parse_millis),
            })
            .collect(),
        ..Issue::default()
    }
}

/// The column of an issue in `state`, closed as not planned apart.
fn status_of(state: &str, reason: Option<&str>) -> String {
    if !state.eq_ignore_ascii_case("closed") {
        return "Open".to_owned();
    }
    match reason {
        Some(reason) if reason.eq_ignore_ascii_case("not_planned") => {
            "Closed (not planned)".to_owned()
        }
        _ => "Closed".to_owned(),
    }
}

/// The priority a label names: `priority: high`, `priority/high`, `P1`.
fn priority_of(label: &str) -> Option<String> {
    let lower = label.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("priority") {
        let word = rest.trim_start_matches([':', '/', '-', ' ', '_']);
        return non_blank(&label[label.len() - word.len()..]);
    }
    let bytes = lower.as_bytes();
    (bytes.len() == 2 && bytes[0] == b'p' && (b'0'..=b'4').contains(&bytes[1]))
        .then(|| label.to_ascii_uppercase())
}

/// The `owner/repo` of an issue's address on github.com or of the API's.
fn repository_of(url: &str) -> Option<String> {
    let path = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("https://api.github.com/repos/"))?;
    let mut parts = path.split('/');
    let owner = parts.next().filter(|part| !part.is_empty())?;
    let repo = parts.next().filter(|part| !part.is_empty())?;
    Some(format!("{owner}/{repo}"))
}
