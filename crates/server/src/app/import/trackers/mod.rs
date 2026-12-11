//! Issue trackers' exports into one board: Jira (CSV or JSON), Linear (CSV or JSON),
//! GitHub Issues (JSON) and Asana (CSV or JSON).
//!
//! Each tracker's reader ([`jira`], [`linear`], [`github`], [`asana`]) turns its export
//! into [`Issue`]s, and [`board`] makes one board of them, as the import of a Trello
//! board does: a status `select` whose options are the Kanban columns, priority and
//! type `select`s, a labels `multiSelect`, a `date` of start and due days, the
//! tracker's own key in a `text` property "Issue Key", the assignee's name as text
//! (no account is linked), epics and parents as parent cards, "is blocked by" as a
//! `relation` whose Gantt view draws the finish-to-start arrows, and comments as
//! comments of their cards whose author is named in a first line `가져옴: <name>`.
//! Nothing a tracker links to is fetched.
//!
//! Every export is read whole, at most [`MAX_EXPORT_BYTES`]; at most [`MAX_ISSUES`]
//! issues and [`MAX_COMMENTS`] comments. A file of another shape is refused with a 400
//! that names the shapes read.

mod adf;
mod asana;
mod board;
mod github;
mod jira;
mod jira_markup;
mod linear;
mod links;
mod properties;
mod table;
#[cfg(test)]
mod tests;
pub(super) mod text;
mod wire;

use std::path::Path;
use std::time::{Duration, Instant};

use super::bundle::{check_json_safety, read_bounded_file};
use super::bundle_stream::check_parse_deadline;
use super::exports::{ExportFiles, StagedExport};
use super::staged::StagedArchive;
use super::staged_authors::StagedAuthors;
use super::summary::{
    BundleLimits, ImportFormat, ImportSummary, ImportWarningCode, truncate_chars,
};
use super::{App, ImportOptions};
use crate::error::{AppError, Reason};

/// The largest export read: what a tracker's CSV or JSON of [`MAX_ISSUES`] issues holds.
pub(crate) const MAX_EXPORT_BYTES: u64 = 64 * 1024 * 1024;

/// The most issues of one export: as many cards as a board holds
/// ([`fvoci_model::CARDS_PER_BOARD`]).
pub(crate) const MAX_ISSUES: usize = 10_000;

/// The most comments of one export, of all its issues together.
pub(crate) const MAX_COMMENTS: usize = 50_000;

/// The most items the lists of an export's issues hold together (comments, labels,
/// links, stories), refused as they are read: many times what [`MAX_ISSUES`] issues
/// and [`MAX_COMMENTS`] comments need, and a bound on what holding them costs.
const MAX_LIST_ITEMS: usize = 1_000_000;

/// The most columns of a CSV export: Jira repeats a column for each comment, label and
/// watcher of the issue that has the most.
const MAX_COLUMNS: usize = 2_000;

/// The views a board of issues has besides its cards (Kanban and Gantt).
const VIEWS: usize = 2;

/// The most items an import of an export makes: the board, its cards, their comments
/// and its views.
pub(crate) const MAX_ITEMS: usize = 1 + MAX_ISSUES + MAX_COMMENTS + VIEWS;

/// One issue of an export, as each tracker's reader gives it.
#[derive(Debug, Default, Clone)]
pub(crate) struct Issue {
    /// The tracker's key, shown in "Issue Key": `DEV-108`, `#412`, an Asana task ID.
    pub(crate) key: String,
    /// Other names other issues refer to this one by (Jira's numeric ID, Asana's name).
    pub(crate) aliases: Vec<String>,
    pub(crate) title: String,
    /// The description, in Markdown.
    pub(crate) description: String,
    pub(crate) status: Option<String>,
    pub(crate) priority: Option<String>,
    /// The tracker's kind of issue: Epic, Story, Bug.
    pub(crate) kind: Option<String>,
    pub(crate) labels: Vec<String>,
    pub(crate) assignee: Option<String>,
    /// The day work starts, `YYYY-MM-DD`.
    pub(crate) start: Option<String>,
    /// The day it is due, `YYYY-MM-DD`.
    pub(crate) due: Option<String>,
    /// The key or alias of the parent (or epic).
    pub(crate) parent: Option<String>,
    /// The keys or aliases of the issues that block this one.
    pub(crate) blocked_by: Vec<String>,
    /// The keys or aliases of the issues this one blocks.
    pub(crate) blocks: Vec<String>,
    pub(crate) comments: Vec<IssueComment>,
}

/// A comment of an [`Issue`].
#[derive(Debug, Default, Clone)]
pub(crate) struct IssueComment {
    /// The name the tracker gives its author, kept as text.
    pub(crate) author: String,
    /// What it says, in Markdown.
    pub(crate) markdown: String,
    /// When it was written, in milliseconds since the epoch.
    pub(crate) created_at: Option<i64>,
}

/// The issues of an export and the name of the board they make.
#[derive(Debug, Default)]
pub(crate) struct Export {
    pub(crate) title: String,
    pub(crate) issues: Vec<Issue>,
    /// What of the export was left out, and why: `(item, reason)`.
    pub(crate) skipped: Vec<(String, String)>,
    /// How many issues were left out for having no key.
    keyless: usize,
}

impl Export {
    /// Leaves out an issue titled `title` that has no `member` (its key), telling so.
    pub(crate) fn skip_keyless(&mut self, title: Option<&str>, member: &str) {
        let title = title.map(str::trim).filter(|title| !title.is_empty());
        self.skipped.push((
            truncate_chars(title.unwrap_or("an issue"), 80),
            format!("it has no `{member}`; it is left out"),
        ));
        self.keyless += 1;
    }

    /// Refuses an export of `tracker` whose every issue was left out for having no
    /// `member`: it is no export of its `shapes`.
    ///
    /// # Errors
    ///
    /// Returns the 400 of [`not_a_shape`].
    pub(crate) fn check_keys(
        &self,
        tracker: &str,
        shapes: &str,
        member: &str,
    ) -> Result<(), AppError> {
        if self.issues.is_empty() && self.keyless > 0 {
            return Err(not_a_shape(
                tracker,
                shapes,
                format_args!("no issue has a `{member}`"),
            ));
        }
        Ok(())
    }
}

/// What an export is read with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TrackerLimits {
    pub(crate) issues: usize,
    pub(crate) comments: usize,
    /// The items of the lists of the issues of a JSON export, together.
    pub(crate) items: usize,
    pub(crate) columns: usize,
    pub(crate) json_depth: usize,
    pub(crate) markdown_depth: usize,
    pub(crate) deadline: Deadline,
}

impl TrackerLimits {
    /// The limits of an import whose bundle limits are `limits`, its conversion ending
    /// [`BundleLimits::parse_timeout`] from now at the latest.
    pub(crate) fn of(limits: &BundleLimits) -> Self {
        Self {
            issues: MAX_ISSUES,
            comments: MAX_COMMENTS,
            items: MAX_LIST_ITEMS,
            columns: MAX_COLUMNS,
            json_depth: limits.max_json_nesting_depth,
            markdown_depth: limits.max_markdown_depth,
            deadline: Deadline::after(limits.parse_timeout),
        }
    }
}

/// When the conversion of an export ends at the latest: past it the import is refused,
/// as one of a Confluence space is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadline {
    at: Instant,
    timeout: Duration,
}

impl Deadline {
    /// The deadline `timeout` from now.
    pub(crate) fn after(timeout: Duration) -> Self {
        Self {
            at: Instant::now() + timeout,
            timeout,
        }
    }

    /// Whether it has passed.
    pub(crate) fn passed(self) -> bool {
        Instant::now() >= self.at
    }

    /// Refuses once it has passed.
    ///
    /// # Errors
    ///
    /// Returns the 400 of an import that took longer than its timeout.
    pub(crate) fn check(self) -> Result<(), AppError> {
        check_parse_deadline(self.at, self.timeout)
    }
}

impl App {
    /// Imports the tracker export at `path` in `format` as one board.
    ///
    /// # Errors
    ///
    /// Returns 413 past [`MAX_EXPORT_BYTES`], [`MAX_ISSUES`] or [`MAX_COMMENTS`], 400 for
    /// an export of no shape the format reads, and the errors of a staged commit.
    pub(super) async fn import_tracker(
        &self,
        path: &Path,
        format: ImportFormat,
        options: &ImportOptions,
        limits: &BundleLimits,
    ) -> Result<ImportSummary, AppError> {
        let export = stage_tracker(path, format, limits).await?;
        self.commit_staged_export(export, options).await
    }
}

/// Stages the tracker export at `path` in `format` as one board, as its import does.
///
/// # Errors
///
/// As [`App::import_tracker`], before anything is stored.
pub(crate) async fn stage_tracker(
    path: &Path,
    format: ImportFormat,
    limits: &BundleLimits,
) -> Result<StagedExport, AppError> {
    let bytes = read_bounded_file(path, MAX_EXPORT_BYTES).await?;
    let tracker = TrackerLimits::of(limits);
    let staged = tokio::task::spawn_blocking(move || convert_export(format, &bytes, &tracker))
        .await
        .map_err(|error| {
            AppError::internal(format_args!("tracker conversion task failed: {error}"))
        })??;
    let limits = BundleLimits {
        max_entries: u64::try_from(MAX_ITEMS).unwrap_or(u64::MAX),
        ..*limits
    };
    Ok(StagedExport::new(staged, limits, ExportFiles::Nowhere))
}

/// Converts the bytes of a tracker's export into a staged board.
///
/// # Errors
///
/// As [`App::import_tracker`], before anything is stored.
pub(crate) fn convert_export(
    format: ImportFormat,
    bytes: &[u8],
    limits: &TrackerLimits,
) -> Result<StagedArchive, AppError> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if bytes.contains(&0) {
        return Err(AppError::bad_request("the export contains a U+0000 byte"));
    }
    let mut summary = ImportSummary::new(format);
    let json = is_json(bytes);
    if json {
        check_json_safety(bytes, limits.json_depth)?;
    }
    let export = match (format, json) {
        (ImportFormat::Jira, true) => jira::read_json(bytes, limits)?,
        (ImportFormat::Jira, false) => jira::read_csv(bytes, limits)?,
        (ImportFormat::Linear, true) => linear::read_json(bytes, limits)?,
        (ImportFormat::Linear, false) => linear::read_csv(bytes, limits)?,
        (ImportFormat::Github, true) => github::read_json(bytes, limits)?,
        (ImportFormat::Asana, true) => asana::read_json(bytes, limits)?,
        (ImportFormat::Asana, false) => asana::read_csv(bytes, limits)?,
        (ImportFormat::Github, false) => {
            return Err(AppError::bad_request(
                "a GitHub Issues export is JSON: the array `gh issue list --json` or the \
                 REST API gives",
            ));
        }
        (
            ImportFormat::Fvoci
            | ImportFormat::Trello
            | ImportFormat::Notion
            | ImportFormat::Obsidian
            | ImportFormat::Ics
            | ImportFormat::Todoist
            | ImportFormat::Ticktick
            | ImportFormat::MsTodo
            | ImportFormat::Dayone
            | ImportFormat::Confluence
            | ImportFormat::Evernote
            | ImportFormat::Keep
            | ImportFormat::Bear
            | ImportFormat::AppleNotes
            | ImportFormat::Logseq
            | ImportFormat::Roam,
            _,
        ) => {
            return Err(AppError::internal(format_args!(
                "{format} is not a tracker's export"
            )));
        }
    };
    check_counts(&export, limits)?;
    for (item, reason) in &export.skipped {
        summary.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            item,
            reason.clone(),
        );
    }
    let container = board::build_board(format, export, limits, &mut summary)?;
    // A text converted as time ran out was converted in part: the import is refused.
    limits.deadline.check()?;
    Ok(StagedArchive {
        containers: vec![container],
        summary,
        authors: StagedAuthors::default(),
    })
}

/// Whether an export is JSON: its first letter that is no space opens an object or array.
fn is_json(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| matches!(byte, b'{' | b'['))
}

/// Refuses an export of more issues or comments than [`TrackerLimits`] lets in.
fn check_counts(export: &Export, limits: &TrackerLimits) -> Result<(), AppError> {
    if export.issues.len() > limits.issues {
        return Err(too_many("issues", limits.issues));
    }
    let comments = export.issues.iter().fold(0_usize, |sum, issue| {
        sum.saturating_add(issue.comments.len())
    });
    if comments > limits.comments {
        return Err(too_many("comments", limits.comments));
    }
    if export.issues.is_empty() {
        return Err(AppError::bad_request("the export contains no issues"));
    }
    Ok(())
}

/// The refusal of an export of more than `limit` of `what`.
pub(crate) fn too_many(what: &str, limit: usize) -> AppError {
    AppError::too_large(
        format_args!("the export has more than {limit} {what}"),
        u64::try_from(limit).unwrap_or(u64::MAX),
    )
    .with_reason(Reason::ArchiveTooLarge)
}

/// The refusal of a JSON export of none of the shapes `shapes` names.
pub(crate) fn not_a_shape(tracker: &str, shapes: &str, error: impl std::fmt::Display) -> AppError {
    AppError::bad_request(format_args!("not a {tracker} export ({shapes}): {error}"))
}
