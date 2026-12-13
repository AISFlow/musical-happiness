//! Personal productivity & diary migration pack (`Wave 29T`):
//! 1. RFC 5545 `.ics` Calendar (`Google / Apple / Outlook Calendar` -> `Board`),
//! 2. `Todoist / TickTick / Microsoft To Do` (CSV / JSON -> `Board`), and
//! 3. `Day One` (`.zip` JSON + `photos/` -> personal-space `ContainerKind::Diary`).

mod board_append;
mod board_plan;
#[cfg(test)]
mod bounds_tests;
pub(crate) mod dayone;
mod dayone_days;
mod dayone_journal;
mod dayone_photos;
mod done_rule;
#[cfg(test)]
mod done_rule_tests;
#[cfg(test)]
mod fidelity_tests;
pub(crate) mod ics;
mod ics_lines;
mod ics_rrule;
pub(crate) mod ics_time;
#[cfg(test)]
mod task_bounds_tests;
#[cfg(test)]
mod task_tree_tests;
pub(crate) mod tasks;
mod tasks_csv;
mod tasks_json;
mod tasks_recurrence;
mod tasks_shapes;
mod tasks_tree;
mod tasks_wire;
#[cfg(test)]
mod tests;

use std::path::Path;

use fvoci_model::{
    BLOCK_TITLE_MAX_CHARS, BlockType, Body, CONTAINER_TITLE_MAX_CHARS, Container, ContainerKind,
    JsonMap, PropertyColor, Recurrence, Upload,
};
use fvoci_store::personal_imports::PersonalBoardAppend;

use super::ImportOptions;
use super::exports::{ExportFiles, StagedExport};
use super::summary::{
    BundleLimits, ImportCounts, ImportFormat, ImportSummary, ImportWarning, ImportWarningCode,
    truncate_with_warning,
};
use crate::app::{App, CREATE_ENTRY_DENIED, Changes};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

const IMPORT_BOARD_DENIED: &str = "access denied to import cards into the board";
const DAYONE_PERSONAL_ONLY: &str = "Day One imports are permitted only in a personal-space diary";
const MAX_BOARD_PLAN_RETRIES: usize = 3;

/// Primary view placed first on a newly created imported board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrimaryView {
    /// Calendar view first, Kanban view second (`.ics` calendar imports).
    Calendar,
    /// Kanban board view first, Calendar view second (`Todoist`, `TickTick`, `MS To Do`).
    Kanban,
}

/// Normalized 4-level task priority (`P1` urgent -> `P4` low).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TaskPriority {
    P1,
    P2,
    P3,
    P4,
}

impl TaskPriority {
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::P1 => "P1",
            Self::P2 => "P2",
            Self::P3 => "P3",
            Self::P4 => "P4",
        }
    }

    #[must_use]
    pub(crate) const fn color(self) -> PropertyColor {
        match self {
            Self::P1 => PropertyColor::Red,
            Self::P2 => PropertyColor::Orange,
            Self::P3 => PropertyColor::Blue,
            Self::P4 => PropertyColor::Gray,
        }
    }
}

/// Format-neutral intermediate board produced by `.ics` and task-manager converters.
#[derive(Debug)]
pub(crate) struct BoardDraft {
    pub(crate) format: ImportFormat,
    pub(crate) board_title: String,
    pub(crate) board_description: String,
    pub(crate) primary_view: PrimaryView,
    pub(crate) columns: Vec<String>,
    pub(crate) done_column: String,
    pub(crate) has_priority: bool,
    pub(crate) has_location: bool,
    pub(crate) tags: Vec<String>,
    pub(crate) cards: Vec<DraftCard>,
    pub(crate) comments: Vec<DraftComment>,
    pub(crate) summary: ImportSummary,
}

/// One converted card or sub-card inside a [`BoardDraft`].
#[derive(Debug)]
pub(crate) struct DraftCard {
    pub(crate) temp_id: String,
    pub(crate) parent_temp_id: Option<String>,
    pub(crate) title: String,
    pub(crate) column: Option<String>,
    /// Done in its source: the board's done rule is given the value it reads as done.
    pub(crate) done: bool,
    pub(crate) priority: Option<TaskPriority>,
    pub(crate) date_value: Option<JsonMap>,
    pub(crate) location: Option<String>,
    pub(crate) tags: Vec<String>,
    pub(crate) recurrence: Option<Recurrence>,
    pub(crate) ics_uid: Option<String>,
    pub(crate) body: Option<Body>,
}

/// One converted comment attached to a [`DraftCard`].
#[derive(Debug)]
pub(crate) struct DraftComment {
    pub(crate) card_temp_id: String,
    pub(crate) body: Body,
}

/// Stages an `.ics` or a task manager's file as a new board, as its import does.
///
/// # Errors
///
/// Those of the file's converter, before anything is stored.
pub(crate) async fn stage_personal_board(
    path: &Path,
    file_name: &str,
    format: ImportFormat,
    limits: &BundleLimits,
) -> Result<StagedExport, AppError> {
    let draft = convert_draft(path, file_name, format, limits).await?;
    staged_board(draft, limits)
}

async fn convert_draft(
    path: &Path,
    file_name: &str,
    format: ImportFormat,
    limits: &BundleLimits,
) -> Result<BoardDraft, AppError> {
    match format {
        ImportFormat::Ics => ics::convert_ics_file(path, file_name, limits).await,
        ImportFormat::Todoist | ImportFormat::Ticktick | ImportFormat::MsTodo => {
            tasks::convert_tasks_file(path, file_name, format, limits).await
        }
        _ => Err(AppError::bad_request("unsupported personal board format")),
    }
}

/// The new board of `draft`, committed with room for its cards past the default count of
/// a bundle's entries.
fn staged_board(draft: BoardDraft, limits: &BundleLimits) -> Result<StagedExport, AppError> {
    let limits = BundleLimits {
        max_entries: limits.max_entries.max(25_000),
        ..*limits
    };
    let staged = board_plan::draft_to_staged_archive(draft)?;
    Ok(StagedExport::new(staged, limits, ExportFiles::Nowhere))
}

impl App {
    /// Imports an `.ics` or `Todoist` / `TickTick` / `Microsoft To Do` file either as a
    /// new board (`target_board_id == None`) or appended onto `target_board_id`.
    pub(super) async fn import_personal_board(
        &self,
        path: &Path,
        file_name: &str,
        format: ImportFormat,
        options: &ImportOptions,
        target_board_id: Option<&str>,
        limits: &BundleLimits,
    ) -> Result<ImportSummary, AppError> {
        let target_board = match target_board_id {
            Some(board_id) => Some(self.require_target_import_board(board_id, options).await?),
            None => None,
        };
        let draft = convert_draft(path, file_name, format, limits).await?;
        if let Some(initial_board) = target_board {
            self.append_draft_to_board(draft, initial_board, &options.modified_by)
                .await
        } else {
            let export = staged_board(draft, limits)?;
            self.commit_staged_export(export, options).await
        }
    }

    async fn require_target_import_board(
        &self,
        board_id: &str,
        options: &ImportOptions,
    ) -> Result<Container, AppError> {
        let reached = self.reach(&options.modified_by, board_id).await?;
        let board = reached
            .require(ContainerPermission::ManageCards, IMPORT_BOARD_DENIED)?
            .clone();
        if board.kind != ContainerKind::Board || board.workspace_id != options.workspace_id {
            return Err(AppError::not_found("board"));
        }
        Ok(board)
    }

    async fn append_draft_to_board(
        &self,
        mut draft: BoardDraft,
        mut board: Container,
        user_id: &str,
    ) -> Result<ImportSummary, AppError> {
        let board_id = board.id.clone();
        let workspace_id = board.workspace_id.clone();
        let _structure = self.collab().changing_structure(self, &board_id).await;
        let reached = self.reach(user_id, &board_id).await?;
        let _ = reached.require(ContainerPermission::ManageCards, IMPORT_BOARD_DENIED)?;
        let schema_access = if reached
            .grant()
            .allows(ContainerPermission::ManageProperties)
        {
            board_append::SchemaAccess::Extend
        } else {
            board_append::SchemaAccess::ReadOnly
        };

        let mut appended = None;
        let mut plan_warnings = Vec::new();
        for _ in 0..MAX_BOARD_PLAN_RETRIES {
            let (plan, warnings) =
                board_append::plan_for_existing_board(&draft, &board, schema_access)?;
            match self
                .store()
                .append_personal_board_import(&board_id, plan, user_id)
                .await?
            {
                PersonalBoardAppend::Stored(done) => {
                    plan_warnings = warnings;
                    appended = Some(*done);
                    break;
                }
                PersonalBoardAppend::Changed(fresh) => {
                    board = *fresh;
                }
            }
        }
        let mut appended = appended.ok_or_else(|| {
            AppError::conflict("the board changed concurrently; please retry the import")
        })?;

        say_what_was_appended(
            &mut draft.summary,
            &board,
            &appended.board,
            plan_warnings,
            std::mem::take(&mut appended.skipped_duplicates),
        );

        let created_cards = appended
            .blocks
            .iter()
            .filter(|b| b.block_type == BlockType::Card)
            .count();
        let created_comments = appended
            .blocks
            .iter()
            .filter(|b| b.block_type == BlockType::Comment)
            .count();

        if appended.board_changed || !appended.blocks.is_empty() || !appended.renumbered.is_empty()
        {
            let mut changes = Changes::in_workspace(&workspace_id);
            if appended.board_changed {
                changes = changes.made([appended.board], []);
            }
            self.tell_now(
                changes
                    .changed(appended.blocks)
                    .changed(appended.renumbered),
            )
            .await;
        }

        draft.summary.imported = ImportCounts {
            cards: created_cards,
            comments: created_comments,
            ..ImportCounts::default()
        };
        draft.summary.container_ids = vec![board_id];
        Ok(draft.summary)
    }

    /// Imports a completed TUS Day One `.zip` upload into `diary_id` inside the caller's
    /// personal space and always cleans up the upload session afterward.
    ///
    /// # Errors
    ///
    /// Returns an [`AppError`] when the upload is invalid, outside personal space, or storage fails.
    pub async fn import_dayone_upload(
        &self,
        upload: &Upload,
        path: &Path,
        diary_id: &str,
    ) -> Result<ImportSummary, AppError> {
        if let Err(error) = ImportFormat::Dayone.validate_upload(&upload.name, upload.size) {
            self.finish_import_upload(upload).await;
            return Err(error);
        }
        let result = self
            .import_dayone_diary(path, &upload.workspace_id, diary_id, &upload.user_id)
            .await;
        self.finish_import_upload(upload).await;
        result
    }

    /// Imports a Day One `.zip` archive at `path` into `diary_id` inside `workspace_id`,
    /// strictly refusing any non-personal organization or non-diary container.
    ///
    /// # Errors
    ///
    /// Returns an [`AppError`] when `workspace_id` is not personal, `diary_id` is missing, or zip parsing fails.
    pub async fn import_dayone_diary(
        &self,
        path: &Path,
        workspace_id: &str,
        diary_id: &str,
        user_id: &str,
    ) -> Result<ImportSummary, AppError> {
        let org_id = self.require_import_workspace(workspace_id, user_id).await?;
        if !self.store().is_own_space().await? {
            return Err(AppError::forbidden(DAYONE_PERSONAL_ONLY));
        }
        let reached = self.reach(user_id, diary_id).await?;
        let diary = reached.require(ContainerPermission::ManageCards, CREATE_ENTRY_DENIED)?;
        if diary.kind != ContainerKind::Diary || diary.workspace_id != workspace_id {
            return Err(AppError::not_found("diary"));
        }
        let largest_file = self.file_limits().await?.largest_file;
        let limits = BundleLimits::for_largest_file(largest_file);
        dayone::import_dayone_zip(self, path, &org_id, workspace_id, diary_id, user_id, limits)
            .await
    }
}

pub(super) fn decode_utf8_input<'a>(bytes: &'a [u8], label: &str) -> Result<&'a str, AppError> {
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let text = std::str::from_utf8(stripped)
        .map_err(|e| AppError::bad_request(format_args!("{label} is not valid UTF-8: {e}")))?;
    if text.contains('\0') {
        return Err(AppError::bad_request(format_args!(
            "{label} contains U+0000 character"
        )));
    }
    Ok(text)
}

pub(super) fn decode_text_flexible(bytes: &[u8], label: &str) -> Result<String, AppError> {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (cow, _, had_errors) = encoding_rs::UTF_16LE.decode(rest);
        if had_errors {
            return Err(AppError::bad_request(format_args!(
                "{label} is not valid UTF-16LE"
            )));
        }
        return reject_nul(cow.into_owned(), label);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (cow, _, had_errors) = encoding_rs::UTF_16BE.decode(rest);
        if had_errors {
            return Err(AppError::bad_request(format_args!(
                "{label} is not valid UTF-16BE"
            )));
        }
        return reject_nul(cow.into_owned(), label);
    }
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(utf8) = std::str::from_utf8(stripped) {
        return reject_nul(utf8.to_owned(), label);
    }
    let (cow, _, had_errors) = encoding_rs::EUC_KR.decode(stripped);
    if !had_errors {
        return reject_nul(cow.into_owned(), label);
    }
    Err(AppError::bad_request(format_args!(
        "{label} is not valid UTF-8"
    )))
}

fn reject_nul(text: String, label: &str) -> Result<String, AppError> {
    if text.contains('\0') {
        Err(AppError::bad_request(format_args!(
            "{label} contains U+0000 character"
        )))
    } else {
        Ok(text)
    }
}

pub(super) fn file_stem_or(file_name: &str, fallback: &str) -> String {
    Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

fn normalize_title_to(
    raw: &str,
    fallback: &str,
    max_chars: usize,
    summary: &mut ImportSummary,
) -> String {
    let single_line: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '\r' | '\n' | '\t') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let trimmed = single_line.trim();
    if trimmed.is_empty() {
        return fallback.to_owned();
    }
    truncate_with_warning(trimmed, max_chars, "title", summary)
}

pub(super) fn normalize_title(raw: &str, fallback: &str, summary: &mut ImportSummary) -> String {
    normalize_title_to(raw, fallback, BLOCK_TITLE_MAX_CHARS, summary)
}

pub(super) fn normalize_container_title(
    raw: &str,
    fallback: &str,
    summary: &mut ImportSummary,
) -> String {
    normalize_title_to(raw, fallback, CONTAINER_TITLE_MAX_CHARS, summary)
}

/// Says what an append did beside its cards: what its plan gave up, the board's rules if
/// it set them (only where a repeating card was stored, not where each was a duplicate),
/// and the events the board already had.
fn say_what_was_appended(
    summary: &mut ImportSummary,
    before: &Container,
    after: &Container,
    plan_warnings: Vec<ImportWarning>,
    skipped: Vec<(String, String)>,
) {
    for warn in plan_warnings {
        summary.push_warning(warn.code, warn.item, warn.reason);
    }
    if after.due_date_property_id != before.due_date_property_id
        || after.done_when != before.done_when
    {
        summary.push_warning(
            ImportWarningCode::MarkdownDegraded,
            &before.title,
            "the board had no due date or done rule, which repeating cards need: the import \
             set them, and they hold for every card of the board",
        );
    }
    for (uid, title) in skipped {
        let item = if title.is_empty() { uid.clone() } else { title };
        summary.push_skipped(
            ImportWarningCode::DuplicateSkipped,
            item,
            format!("duplicate iCalendar UID skipped: {uid}"),
        );
    }
}
