//! Importing boards and wikis from native `.fvoci` v1 archives (`super::export`) and
//! external exports (Trello JSON, Notion Markdown & CSV ZIP, a Confluence space ZIP,
//! Jira, Linear, GitHub Issues or Asana issues, and the notes of Evernote, Google Keep,
//! Bear, Apple Notes, Logseq and Roam: [`notes`]).
//!
//! Native `fvoci` imports stream each `container.jsonl` in two passes (`native_stream`)
//! and commit across all boards in one database transaction (`native_atomic`). External
//! formats convert into a [`staged::StagedArchive`] and commit atomically.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use fvoci_model::{
    CardPropertyDefinition, ContainerKind, ContainerMember, ContainersAndBlocks, PageLimits,
    WorkspaceRole,
};

use super::App;
use crate::error::AppError;
use crate::permissions;
pub(crate) use anki::ANKI_WORK_PREFIX;
pub(crate) use archive::verify_native_header;
use archive::{entry_name, entry_path, open_archive, too_many_entries};
pub(crate) use files::check_native_unpacked_budget;
use files::{ArchiveFiles, FileNames, name_in};
use native_stream::recheck::filter_duplicate_board;
#[cfg(test)]
use native_stream::recheck::{file_names_of, missing_files_of};
use native_stream::{ScannedBoard, build_write_plan, recheck_planned_fields, scan_native_board};
use zip_name::EntryPaths;

/// The most an archive's entries may decompress to together:
/// what keeps a small archive from unfolding into a disk's worth.
const MAX_UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;

/// Largest `container.jsonl` entry read, streamed line by line across two passes.
const MAX_JSONL_BYTES: u64 = 64 * 1024 * 1024;

/// The most entries an archive has.
pub(crate) use fvoci_model::ARCHIVE_MAX_ENTRIES as MAX_ENTRIES;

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
    /// Optional validated external-author -> workspace-member UUID overrides.
    pub(crate) author_map: Arc<HashMap<String, String>>,
    /// Existing `(kind, normalized_title)` pairs skipped when `skipDuplicates` is enabled.
    pub(crate) skip_existing: Arc<HashSet<(ContainerKind, String)>>,
}

impl App {
    /// Takes the card ID prefix off each board of `scanned` that a board of the workspace
    /// has, or one before it in the archive: it comes without one, as a copy does, and
    /// is not refused for it.
    async fn leave_taken_prefixes(
        &self,
        workspace_id: &str,
        scanned: &mut [ScannedBoard],
    ) -> Result<(), AppError> {
        let mut taken = self
            .store()
            .workspace_card_id_prefixes(workspace_id)
            .await?;
        for board in scanned
            .iter_mut()
            .flat_map(|scanned| &mut scanned.containers)
        {
            if let Some(prefix) = &board.card_id_prefix
                && !taken.insert(prefix.clone())
            {
                board.card_id_prefix = None;
            }
        }
        Ok(())
    }

    /// Runs the native fvoci v1 archive import and wraps its outcome in [`ImportSummary`].
    pub(crate) async fn import_native_summary(
        &self,
        path: &Path,
        options: &ImportOptions,
    ) -> Result<ImportSummary, AppError> {
        let (imported, summary_counts, container_ids, skipped_titles) =
            self.import_archive_detailed(path, options).await?;
        let mut summary = ImportSummary {
            format: ImportFormat::Fvoci,
            imported: summary_counts,
            members_left_out: imported.members_left_out,
            container_ids,
            ..ImportSummary::default()
        };
        for title in skipped_titles {
            summary.push_skipped(
                ImportWarningCode::UnsupportedEntrySkipped,
                &title,
                "skipped duplicate container with matching title in this workspace",
            );
        }
        Ok(summary)
    }

    async fn import_archive_detailed(
        &self,
        path: &Path,
        options: &ImportOptions,
    ) -> Result<(Imported, ImportCounts, Vec<String>, Vec<String>), AppError> {
        let zip = open_archive(path).await?;
        if zip.is_empty() {
            return Err(AppError::bad_request("zip: not a valid zip file"));
        }
        if u64::try_from(zip.len()).map_or(true, |entries| entries > MAX_ENTRIES) {
            return Err(too_many_entries());
        }
        let largest_file = self.file_limits().await?.largest_file;
        verify_native_header(&zip).await?;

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

        let mut scanned_boards = Vec::with_capacity(container_entries.len());
        let mut elsewhere: HashSet<String> = HashSet::new();
        let mut skipped_titles: Vec<String> = Vec::new();
        let mut diaries: u32 = 0;
        for (index, dir) in container_entries {
            let mut scanned = scan_native_board(&zip, index, dir, options).await?;
            for (c_idx, container) in scanned.containers.iter().enumerate() {
                self.require_makes(container)
                    .map_err(|error| error.under(&format!("/containers/{c_idx}")))?;
            }
            if !filter_duplicate_board(&mut scanned, &options.skip_existing, &mut skipped_titles) {
                continue;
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
        self.leave_taken_prefixes(&options.workspace_id, &mut scanned_boards)
            .await?;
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
        let (imported, counts, container_ids) = self
            .commit_streamed_native_archive(
                &zip,
                plans,
                Arc::new(all_copies),
                options,
                largest_file,
            )
            .await?;
        Ok((imported, counts, container_ids, skipped_titles))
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

pub(crate) mod anki;
pub(crate) mod archive;
pub(crate) mod bibliography;
pub(crate) mod bundle;
mod bundle_path;
mod bundle_stream;
pub(crate) mod cartridge;
pub(crate) mod coldstart;
mod confluence;
pub(crate) mod document;
mod endnote_xml;
mod entry;
pub(crate) mod exports;
#[cfg(test)]
mod external_tests;
mod files;
#[cfg(test)]
mod heap;
pub(crate) mod held;
pub(crate) mod markdown;
mod markdown_nodes;
mod native_atomic;
pub(crate) mod native_stream;
mod native_stream_write;
pub(super) mod notes;
pub(crate) mod notion;
pub(crate) mod notion_csv;
pub(crate) mod obsidian;
pub(crate) mod personal;
pub(crate) mod places;
mod pointing;
pub(crate) mod spreadsheet;
pub(crate) mod staged;
pub(crate) mod staged_authors;
pub(crate) mod staged_blobs;
pub(crate) mod summary;
#[cfg(test)]
mod tests;
mod trackers;
pub(crate) mod trello;
pub(crate) mod trello_wire;
mod xml_walk;
pub(crate) mod zip_name;

pub use notes::NoteImport;
pub use spreadsheet::{
    IMPORT_PROPERTIES_DENIED, IMPORT_SPREADSHEET_DENIED, SpreadsheetUpload,
    require_spreadsheet_board,
};
pub use summary::{
    BundleLimits, ImportCounts, ImportFormat, ImportSummary, ImportWarning, ImportWarningCode,
    MAX_REPORTED_WARNINGS, NoteGrouping, ParseImportFormatError,
};
