//! Importing boards and wikis from the native `.fvoci` archive format of version 1
//! (`super::export`) and external exports (Trello JSON, Notion Markdown & CSV ZIP).
//!
//! Native `fvoci` imports stream each `container.jsonl` in two passes (`native_stream`):
//! Pass 1 scans and validates line by line without holding block bodies in RAM, files
//! are staged under `loose_objects` marks, and Pass 2 streams rewritten blocks in bounded
//! batches across all boards into one single database transaction (`native_atomic`).
//! External formats convert into a [`staged::StagedArchive`] and commit atomically across
//! containers, blocks, and local files.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use fvoci_model::{
    CardPropertyDefinition, ContainerKind, ContainerMember, ContainersAndBlocks, PageLimits,
    Upload, WorkspaceRole,
};

use super::App;
use crate::error::AppError;
use crate::permissions;
use archive::{entry_name, entry_path, open_archive, too_many_entries, verify_native_header};
use files::{ArchiveFiles, check_native_unpacked_budget, file_names_of, missing_files_of, name_in};
use native_stream::{build_write_plan, recheck_planned_fields, scan_native_board};
use zip_name::EntryPaths;

/// The most an archive's entries may decompress to together:
/// what keeps a small archive from unfolding into a disk's worth.
const MAX_UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;

/// The most entries an archive has.
const MAX_ENTRIES: u64 = 10_000;

/// The largest `container.jsonl` that is read. Streamed line by
/// line across two passes (`native_stream`) so peak RAM stays bounded by a single batch
/// instead of scaling with the full file's JSON AST.
const MAX_JSONL_BYTES: u64 = 64 * 1024 * 1024;

/// The largest `version.json` that is read: it is one small object.
const MAX_VERSION_BYTES: u64 = 64 * 1024;

/// Chunk size used when loading newly imported blocks to broadcast to WS/webhooks.
const ANNOUNCE_CHUNK_BLOCKS: usize = 16;

/// How an archive is imported.
#[derive(Debug, Default)]
pub(crate) struct ImportOptions {
    /// The workspace the boards are imported into.
    pub(crate) workspace_id: String,
    /// The user who imports, recorded as the modifier and added as an admin.
    pub(crate) modified_by: String,
    /// How large the tree of a wiki of the archive may be: the organization's limits.
    pub(crate) page_limits: PageLimits,
}

impl App {
    /// Imports a completed TUS archive upload (`purpose == Import`) and always cleans up
    /// the upload session and staged archive file afterward.
    ///
    /// # Errors
    ///
    /// Returns an [`AppError`] when validation, parsing, or storage fails.
    pub async fn import_upload_with_format(
        &self,
        upload: &Upload,
        path: &Path,
        format: ImportFormat,
    ) -> Result<ImportSummary, AppError> {
        self.import_upload_with_target(upload, path, format, None)
            .await
    }

    /// Imports a completed TUS archive upload (`purpose == Import`), optionally appending
    /// `.ics` / task-manager cards onto `board_id`, and cleans up the upload afterward.
    ///
    /// # Errors
    ///
    /// Returns an [`AppError`] when validation, parsing, permission checks, or storage fails.
    pub async fn import_upload_with_target(
        &self,
        upload: &Upload,
        path: &Path,
        format: ImportFormat,
        board_id: Option<&str>,
    ) -> Result<ImportSummary, AppError> {
        if let Err(error) = format.validate_upload(&upload.name, upload.size) {
            self.finish_import_upload(upload).await;
            return Err(error);
        }
        let result = self
            .import_external_archive_into(
                path,
                &upload.name,
                format,
                &upload.workspace_id,
                &upload.user_id,
                board_id,
            )
            .await;
        self.finish_import_upload(upload).await;
        result
    }

    /// Imports an archive or external export file at `path` into `workspace_id` on behalf
    /// of `modified_by`, returning a structured summary.
    ///
    /// # Errors
    ///
    /// Returns an [`AppError`] when the archive is invalid, exceeds limits, or storage fails.
    pub async fn import_external_archive(
        &self,
        path: &Path,
        format: ImportFormat,
        workspace_id: &str,
        modified_by: &str,
    ) -> Result<ImportSummary, AppError> {
        let largest_file = self.file_limits().await?.largest_file;
        let limits = BundleLimits::for_largest_file(largest_file);
        self.import_external_archive_with_limits(path, format, workspace_id, modified_by, limits)
            .await
    }

    /// Like [`App::import_external_archive`], optionally appending onto `board_id`.
    ///
    /// # Errors
    ///
    /// Returns an [`AppError`] when the export is invalid, exceeds limits, or target board access fails.
    pub async fn import_external_archive_into(
        &self,
        path: &Path,
        file_name: &str,
        format: ImportFormat,
        workspace_id: &str,
        modified_by: &str,
        board_id: Option<&str>,
    ) -> Result<ImportSummary, AppError> {
        let largest_file = self.file_limits().await?.largest_file;
        let limits = BundleLimits::for_largest_file(largest_file);
        self.import_external_with_target_and_limits(
            path,
            file_name,
            format,
            workspace_id,
            modified_by,
            board_id,
            limits,
        )
        .await
    }

    /// Like [`App::import_external_archive`], with caller-supplied [`BundleLimits`].
    ///
    /// # Errors
    ///
    /// Returns an [`AppError`] when the archive is invalid, exceeds `limits`, or storage fails.
    pub async fn import_external_archive_with_limits(
        &self,
        path: &Path,
        format: ImportFormat,
        workspace_id: &str,
        modified_by: &str,
        limits: BundleLimits,
    ) -> Result<ImportSummary, AppError> {
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("import");
        self.import_external_with_target_and_limits(
            path,
            file_name,
            format,
            workspace_id,
            modified_by,
            None,
            limits,
        )
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal import dispatch with optional board target and limits"
    )]
    async fn import_external_with_target_and_limits(
        &self,
        path: &Path,
        file_name: &str,
        format: ImportFormat,
        workspace_id: &str,
        modified_by: &str,
        board_id: Option<&str>,
        limits: BundleLimits,
    ) -> Result<ImportSummary, AppError> {
        if format == ImportFormat::Dayone {
            return Err(AppError::forbidden(
                "Day One imports are permitted only in a personal-space diary (`importDiaryDayOne`)",
            ));
        }
        let target_board_id = board_id.map(str::trim).filter(|s| !s.is_empty());
        if target_board_id.is_some() && !format.supports_target_board() {
            return Err(AppError::bad_request(format_args!(
                "import format `{format}` cannot append onto an existing board"
            ))
            .with_field("boardId"));
        }
        self.require_import_workspace(workspace_id, modified_by)
            .await?;
        let largest_file = self.file_limits().await?.largest_file;
        let limits = BundleLimits {
            max_file_bytes: limits.max_file_bytes.min(largest_file),
            ..limits
        };
        let options = ImportOptions {
            workspace_id: workspace_id.to_owned(),
            modified_by: modified_by.to_owned(),
            page_limits: self.limits().pages,
        };
        match format {
            ImportFormat::Fvoci => self.import_native_summary(path, &options).await,
            ImportFormat::Trello => {
                let staged = trello::convert_trello_file(path, &limits).await?;
                self.commit_staged_archive(staged, None, &options, &limits)
                    .await
            }
            ImportFormat::Notion => {
                let temp_root = self.config().tmp_dir();
                let bundle = bundle::SafeBundle::open(path, &temp_root, limits).await?;
                let staged =
                    notion::convert_notion_bundle(&bundle, &limits, options.page_limits).await?;
                self.commit_staged_archive(staged, Some(&bundle), &options, &limits)
                    .await
            }
            ImportFormat::Ics
            | ImportFormat::Todoist
            | ImportFormat::Ticktick
            | ImportFormat::MsTodo => {
                self.import_personal_board(
                    path,
                    file_name,
                    format,
                    &options,
                    target_board_id,
                    &limits,
                )
                .await
            }
            ImportFormat::Dayone => unreachable!("refused above"),
        }
    }

    /// Runs the native fvoci v1 archive import and wraps its outcome in [`ImportSummary`].
    async fn import_native_summary(
        &self,
        path: &Path,
        options: &ImportOptions,
    ) -> Result<ImportSummary, AppError> {
        let (imported, summary_counts, container_ids) =
            self.import_archive_detailed(path, options).await?;
        Ok(ImportSummary {
            format: ImportFormat::Fvoci,
            imported: summary_counts,
            members_left_out: imported.members_left_out,
            container_ids,
            ..ImportSummary::default()
        })
    }

    /// Imports the native fvoci v1 archive in the file at `path`, of zero or more boards
    /// with their blocks and files, using two-pass streaming reads with pre-commit file
    /// staging and a single atomic transaction across all boards.
    async fn import_archive_detailed(
        &self,
        path: &Path,
        options: &ImportOptions,
    ) -> Result<(Imported, ImportCounts, Vec<String>), AppError> {
        let zip = open_archive(path).await?;
        if zip.is_empty() {
            return Err(AppError::bad_request("zip: not a valid zip file"));
        }
        if u64::try_from(zip.len()).map_or(true, |entries| entries > MAX_ENTRIES) {
            return Err(too_many_entries());
        }
        let largest_file = self.file_limits().await?.largest_file;

        verify_native_header(&zip).await?;

        // Two names of one path once composed are refused, naming both ([`EntryPaths`]).
        let mut paths = EntryPaths::default();
        let mut container_entries = Vec::new();
        for index in 0..zip.len() {
            let (dir, filename) = entry_name(&zip, index)?;
            if filename == "container.jsonl" {
                container_entries.push((index, dir.clone()));
            }
            if !filename.is_empty() && !paths.claim(&entry_path(&zip, index)?)? {
                return Err(AppError::bad_request(format_args!(
                    "duplicate archive entry: {dir}/{filename}"
                )));
            }
        }

        check_native_unpacked_budget(&zip, largest_file).await?;

        // Pass 1: stream every `container.jsonl` line by line for validation & cross-board refs.
        let mut scanned_boards = Vec::with_capacity(container_entries.len());
        let mut elsewhere: HashSet<String> = HashSet::new();
        let mut diaries: u32 = 0;
        for (index, dir) in container_entries {
            let scanned = scan_native_board(&zip, index, dir, options).await?;
            for (c_idx, container) in scanned.containers.iter().enumerate() {
                self.require_makes(container)
                    .map_err(|error| error.under(&format!("/containers/{c_idx}")))?;
            }
            diaries = diaries.saturating_add(scanned.diaries);
            elsewhere.extend(scanned.external_refs.iter().cloned());
            scanned_boards.push(scanned);
        }
        if diaries > 0 {
            self.store()
                .check_room_for_diaries(&options.workspace_id, diaries)
                .await?;
        }

        // Build compact write plans and complete cross-board copy map before Pass 2 writes.
        let mut plans = Vec::with_capacity(scanned_boards.len());
        let mut all_copies: HashMap<String, String> = HashMap::new();
        for scanned in scanned_boards {
            let (plan, copies) = build_write_plan(scanned, &elsewhere);
            for (old, new) in copies {
                all_copies.entry(old).or_insert(new);
            }
            plans.push(plan);
        }
        for plan in &plans {
            recheck_planned_fields(&zip, plan, &options.modified_by).await?;
        }
        let all_copies = Arc::new(all_copies);

        self.commit_streamed_native_archive(&zip, plans, all_copies, options, largest_file)
            .await
    }
}

/// What an import did beyond making the archive's boards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Imported {
    /// How many of the users who were members of the archive's boards are no members of
    /// them now: they are not in the workspace (each counted once).
    pub members_left_out: usize,
}

/// The membership with its role lowered to the highest the user may hold in the
/// workspace (`permissions::highest_container_role`), and left as it is if it is not higher.
fn no_more_than_holdable(
    member: ContainerMember,
    workspace_role: WorkspaceRole,
) -> ContainerMember {
    let highest = permissions::highest_container_role(workspace_role);
    if member.role > highest {
        permissions::with_role(member, highest)
    } else {
        member
    }
}

/// Removes the blocks that nothing in the archive leads to, and returns how many went:
/// those whose parent is no block of the archive, the blocks below them, and blocks that
/// are each other's parents without any of them being on a board.
pub(super) fn drop_orphans(containers_and_blocks: &mut ContainersAndBlocks) -> usize {
    let blocks = &mut containers_and_blocks.blocks;
    let mut below: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut reached: Vec<usize> = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if block.parent_id.is_empty() {
            reached.push(index);
        } else {
            below
                .entry(block.parent_id.as_str())
                .or_default()
                .push(index);
        }
    }
    let mut keep = vec![false; blocks.len()];
    while let Some(index) = reached.pop() {
        if !std::mem::replace(&mut keep[index], true) {
            reached.extend(below.get(blocks[index].id.as_str()).into_iter().flatten());
        }
    }

    let before = blocks.len();
    let mut kept = keep.into_iter();
    blocks.retain(|_| kept.next().unwrap_or(false));
    before - blocks.len()
}

/// Tallies created container counts into `counts` and returns container IDs in creation order.
fn tally_container_counts(
    created_order: &[(ContainerKind, String)],
    counts: &mut ImportCounts,
) -> Vec<String> {
    let mut container_ids = Vec::with_capacity(created_order.len());
    for (kind, id) in created_order {
        match kind {
            ContainerKind::Board => counts.boards += 1,
            ContainerKind::Wiki => counts.wikis += 1,
            ContainerKind::Course => counts.courses += 1,
            ContainerKind::Diary | ContainerKind::Trip => {}
        }
        container_ids.push(id.clone());
    }
    container_ids
}

/// Clears the card values that do not fit the kind of their property, and of relation
/// values what a write refuses, as a copy of stored cards does.
fn clear_values_of_another_kind(containers_and_blocks: &mut ContainersAndBlocks) {
    let definitions: HashMap<&str, &[CardPropertyDefinition]> = containers_and_blocks
        .containers
        .iter()
        .map(|container| (container.id.as_str(), container.card_properties.as_slice()))
        .collect();
    for block in &mut containers_and_blocks.blocks {
        let Some(definitions) = definitions.get(block.container_id.as_str()) else {
            continue;
        };
        native_stream::clear_block_values_of_another_kind(block, definitions);
    }
}

mod archive;
mod bundle;
mod bundle_path;
mod bundle_stream;
mod document;
#[cfg(test)]
mod external_tests;
mod files;
pub(super) mod markdown;
mod markdown_nodes;
mod native_atomic;
mod native_stream;
mod native_stream_write;
mod notion;
mod notion_csv;
pub(crate) mod personal;
mod places;
mod pointing;
mod spreadsheet;
mod staged;
mod staged_blobs;
mod summary;
#[cfg(test)]
mod tests;
mod trello;
mod trello_wire;
mod zip_name;

pub use spreadsheet::{
    IMPORT_PROPERTIES_DENIED, IMPORT_SPREADSHEET_DENIED, SpreadsheetUpload,
    require_spreadsheet_board,
};
pub use summary::{
    BundleLimits, ImportCounts, ImportFormat, ImportSummary, ImportWarning, ImportWarningCode,
    MAX_REPORTED_WARNINGS, ParseImportFormatError,
};
