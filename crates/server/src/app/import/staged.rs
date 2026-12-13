//! Staged in-memory representation of a converted archive and its atomic commit path.
//!
//! External converters (Trello JSON, Notion ZIP) build a [`StagedArchive`]. Before
//! anything touches the database or file storage, [`App::commit_staged_archive`] verifies
//! caller permissions, runs the exact validation rules of the native import pipeline
//! (`check_storable`, `places::check`, value cleanup, orphan pruning, identifier renewal,
//! `block.validate`), writes any local bundle files to marked storage locations, and
//! commits all containers, files, blocks, and creator admin memberships in a single
//! database transaction. Any failure cleans up every written storage object and rolls
//! back the database transaction so nothing is left behind.

use std::collections::HashMap;
use std::path::Path;

use fvoci_model::{
    Block, BlockType, CONTAINER_DESCRIPTION_MAX_CHARS, CONTAINER_TITLE_MAX_CHARS, CleanFilename,
    Container, ContainerKind, ContainersAndBlocks, ContainersAndBlocksError, FileRecord,
    PROPERTY_NAME_MAX_CHARS, WorkspaceRole, first_chars, renew_containers_and_blocks_ids,
};

use super::bundle::{BundleEntry, SafeBundle};
use super::notes::Base64Span;
use super::staged_authors::StagedAuthors;
use super::staged_blobs::StagedBlobs;
use super::summary::{BundleLimits, ImportCounts, ImportSummary};
use super::zip_name::spelled;
use super::{ImportOptions, clear_values_of_another_kind, drop_orphans, places};
use crate::app::App;
use crate::app::files::{FilePlace, file_record};
use crate::auth::now_millis;
use crate::error::{AppError, Reason};
use fvoci_store::{NewContainers, StoreError};

/// A staged file belonging to a [`StagedContainer`], and where its bytes are read from.
#[derive(Debug, Clone)]
pub(crate) struct StagedFile {
    /// Synthetic single-segment placeholder used as `fileId` in staged block bodies.
    pub(crate) placeholder: String,
    /// The name of the file in the bundle, its last segment ([`upload_name_of`]).
    pub(crate) original_name: String,
    /// Where its bytes are: an entry of the bundle, or a span of the upload.
    pub(crate) source: FileSource,
}

/// Where the bytes of a [`StagedFile`] are read from.
#[derive(Debug, Clone)]
pub(crate) enum FileSource {
    /// An entry inside the validated [`SafeBundle`] ([`FileOrigin::Bundle`]).
    Entry(BundleEntry),
    /// Base64 text in a span of the uploaded file itself ([`FileOrigin::Upload`]), as an
    /// Evernote `.enex` holds its attachments.
    Base64(Base64Span),
}

impl FileSource {
    /// How many bytes the file is, as its source was measured when it was read.
    pub(crate) const fn unpacked_bytes(&self) -> u64 {
        match self {
            Self::Entry(entry) => entry.unpacked_bytes,
            Self::Base64(span) => span.decoded_bytes,
        }
    }

    /// What names the file in a refusal: its entry's path, or the name it was given.
    fn label<'a>(&'a self, original_name: &'a str) -> &'a str {
        match self {
            Self::Entry(entry) => &entry.path,
            Self::Base64(_) => original_name,
        }
    }
}

/// What the files of a [`StagedArchive`] are read from when they are stored.
#[derive(Debug, Clone, Copy)]
pub(crate) enum FileOrigin<'a> {
    /// Nothing: the import stores no file (a Trello export).
    Nowhere,
    /// The entries of a bundle ([`FileSource::Entry`]).
    Bundle(&'a SafeBundle),
    /// The uploaded file at this path ([`FileSource::Base64`]).
    Upload(&'a Path),
}

/// One converted board or wiki with its blocks and local files, ready to validate and store.
#[derive(Debug)]
pub(crate) struct StagedContainer {
    pub(crate) container: Container,
    pub(crate) blocks: Vec<Block>,
    pub(crate) files: Vec<StagedFile>,
}

/// Complete converted output of an external import, before validation and persistence.
#[derive(Debug)]
pub(crate) struct StagedArchive {
    pub(crate) containers: Vec<StagedContainer>,
    pub(crate) summary: ImportSummary,
    pub(crate) authors: StagedAuthors,
}

/// File prepared for streaming into [`StreamingBlobSink`](crate::app::blob_sink::StreamingBlobSink).
pub(crate) struct PreparedFile {
    pub(crate) record: FileRecord,
    pub(crate) source: FileSource,
}

impl App {
    /// Verifies that `user_id` is a non-guest member of `workspace_id` within this handle's
    /// organization and returns that organization's identifier.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace is outside this handle's reach, does not exist, or
    /// `user_id` is not a non-guest member of it.
    pub(crate) async fn require_import_workspace(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<String, AppError> {
        if !self.reaches_workspace(workspace_id) {
            return Err(AppError::not_found("workspace"));
        }
        let Some(org_id) = self.store().tenant().org_id() else {
            return Err(AppError::not_found("workspace"));
        };
        self.store()
            .get_workspace(workspace_id)
            .await
            .map_err(|error| {
                if error.is_not_found() {
                    AppError::not_found("workspace")
                } else {
                    error.into()
                }
            })?;
        let actor = self.actor(user_id, workspace_id).await?;
        match actor.workspace {
            Some(role) if role != WorkspaceRole::Guest => Ok(org_id),
            _ => Err(AppError::not_found("workspace")),
        }
    }

    /// Validates and atomically commits a [`StagedArchive`] into the workspace.
    ///
    /// Staged files are streamed from `origin` one at a time, without a temporary file,
    /// into content-addressed blobs ([`StagedBlobs`]) committed before the single
    /// database transaction that records the containers and their files. If any
    /// validation, blob write, or database statement fails, every staged blob reference
    /// is released and nothing is stored. Blocks that came with times of their own
    /// (`created_at`, the notes of an export) keep them.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace or permissions check fails, 400 or 413 if any staged
    /// container, block, or file fails validation or exceeds limits, or 500 on storage or
    /// database failure.
    pub(crate) async fn commit_staged_archive(
        &self,
        mut staged: StagedArchive,
        origin: FileOrigin<'_>,
        options: &ImportOptions,
        limits: &BundleLimits,
    ) -> Result<ImportSummary, AppError> {
        // Only the notes of an export keep the times they came with: what the other
        // formats bring (a Trello comment's date) is made now, as it always was.
        let keeps_times = staged.summary.format.is_notes();
        if !keeps_times {
            for block in staged
                .containers
                .iter_mut()
                .flat_map(|item| &mut item.blocks)
            {
                block.created_at = 0;
            }
        }
        let org_id = self
            .require_import_workspace(&options.workspace_id, &options.modified_by)
            .await?;

        let (mut combined, mut prepared_files, mut summary) =
            prepare_staged_off_thread(staged, options, *limits, org_id).await?;

        for container in &combined.containers {
            self.require_makes(container)?;
        }

        let staged_blobs =
            StagedBlobs::stream_files(self, origin, &mut prepared_files, limits.max_file_bytes)
                .await?;

        let records: Vec<FileRecord> = prepared_files.into_iter().map(|file| file.record).collect();
        let commit_result = if keeps_times {
            self.store()
                .create_containers_keeping_times(&mut combined, &records, &options.modified_by)
                .await
        } else {
            self.store()
                .create_containers(
                    NewContainers::whole(&mut combined)
                        .recording_committed_blobs(&records)
                        .preserving_block_creators(),
                    &options.modified_by,
                )
                .await
                .map_err(StoreError::from)
        };

        let members = match commit_result {
            Ok(members) => {
                staged_blobs.settle();
                members
            }
            Err(error) => {
                staged_blobs
                    .give_up_with(crate::app::loose_objects::Written::of_store_error(&error))
                    .await;
                return Err(AppError::from(error).context("error committing staged import"));
            }
        };

        self.recheck_made(&combined.containers).await;
        self.announce_created(&combined, &members).await;
        self.file_and_count_imported(&combined.containers, &members)
            .await;

        summary.imported = count_imported(&combined, records.len());
        summary.container_ids = combined
            .containers
            .into_iter()
            .map(|container| container.id)
            .collect();
        Ok(summary)
    }
}

/// Runs [`prepare_staged_for_commit`] off the async runtime so validating and renewing IDs
/// for large imports does not block Tokio worker threads.
async fn prepare_staged_off_thread(
    staged: StagedArchive,
    options: &ImportOptions,
    limits: BundleLimits,
    org_id: String,
) -> Result<(ContainersAndBlocks, Vec<PreparedFile>, ImportSummary), AppError> {
    let blocking_opts = ImportOptions {
        workspace_id: options.workspace_id.clone(),
        modified_by: options.modified_by.clone(),
        page_limits: options.page_limits,
        author_map: std::sync::Arc::clone(&options.author_map),
        skip_existing: std::sync::Arc::clone(&options.skip_existing),
    };
    tokio::task::spawn_blocking(move || {
        prepare_staged_for_commit(staged, &blocking_opts, &limits, &org_id)
    })
    .await
    .map_err(|error| {
        AppError::internal(format_args!(
            "staged import validation task failed: {error}"
        ))
    })?
}

/// Validates every staged container, block, and file in memory (zero side effects),
/// renews all identifiers, assigns storage places, and points block bodies at stored names.
fn prepare_staged_for_commit(
    staged: StagedArchive,
    options: &ImportOptions,
    limits: &BundleLimits,
    org_id: &str,
) -> Result<(ContainersAndBlocks, Vec<PreparedFile>, ImportSummary), AppError> {
    let StagedArchive {
        containers: staged_containers,
        summary,
        authors: _,
    } = staged;
    let (combined, staged_files_by_index) =
        validate_and_merge_staged(staged_containers, options, limits)?;
    // Renew all IDs together so cross-container references (e.g. Wiki -> Board card) remap cleanly.
    let mut renewed = renew_containers_and_blocks_ids(combined);
    let prepared_files =
        bind_staged_files(&mut renewed, staged_files_by_index, options, limits, org_id)?;
    Ok((renewed, prepared_files, summary))
}

fn validate_and_merge_staged(
    staged_containers: Vec<StagedContainer>,
    options: &ImportOptions,
    limits: &BundleLimits,
) -> Result<(ContainersAndBlocks, Vec<Vec<StagedFile>>), AppError> {
    if staged_containers.is_empty() {
        return Err(AppError::bad_request(
            "the import contains no boards or wikis to create",
        ));
    }
    let total_blocks: usize = staged_containers.iter().map(|item| item.blocks.len()).sum();
    let total_files: usize = staged_containers.iter().map(|item| item.files.len()).sum();
    let total_items = u64::try_from(staged_containers.len())
        .unwrap_or(u64::MAX)
        .saturating_add(u64::try_from(total_blocks).unwrap_or(u64::MAX))
        .saturating_add(u64::try_from(total_files).unwrap_or(u64::MAX));
    if total_items > limits.max_entries {
        return Err(AppError::too_large(
            format_args!("import produces more than {} items", limits.max_entries),
            limits.max_entries,
        )
        .with_reason(Reason::ArchiveTooLarge));
    }

    let now = now_millis();
    let mut combined = ContainersAndBlocks::default();
    let mut files_by_index = Vec::with_capacity(staged_containers.len());
    for mut item in staged_containers {
        stamp_container_and_blocks(&mut item.container, &mut item.blocks, options, now);
        let mut single = ContainersAndBlocks {
            containers: vec![item.container],
            blocks: item.blocks,
        };
        for container in &single.containers {
            container
                .check_storable()
                .map_err(|error| AppError::from(StoreError::InvalidContainer(error)))?;
        }
        places::check(&single, options.page_limits)?;
        clear_values_of_another_kind(&mut single);
        drop_orphans(&mut single);
        match single.validate() {
            Ok(()) | Err(ContainersAndBlocksError::NoBlocks) => {}
            Err(error) => {
                return Err(AppError::bad_request(format_args!(
                    "imported boards and blocks do not fit together: {error}"
                )));
            }
        }
        combined.containers.append(&mut single.containers);
        combined.blocks.append(&mut single.blocks);
        files_by_index.push(item.files);
    }
    Ok((combined, files_by_index))
}

fn clamp_in_place(text: &mut String, max_chars: usize) {
    if text.chars().count() > max_chars {
        *text = first_chars(text, max_chars).to_owned();
    }
}

fn stamp_container_and_blocks(
    container: &mut Container,
    blocks: &mut [Block],
    options: &ImportOptions,
    now: i64,
) {
    // Defensive clamp so no staged importer can fail `check_storable()` on overlong upstream text.
    clamp_in_place(&mut container.title, CONTAINER_TITLE_MAX_CHARS);
    clamp_in_place(&mut container.description, CONTAINER_DESCRIPTION_MAX_CHARS);
    for prop in &mut container.card_properties {
        clamp_in_place(&mut prop.name, PROPERTY_NAME_MAX_CHARS);
    }
    container.workspace_id.clone_from(&options.workspace_id);
    container.created_by.clone_from(&options.modified_by);
    container.modified_by.clone_from(&options.modified_by);
    container.updated_at = now;
    container.deleted_at = None;

    for block in blocks {
        block.container_id.clone_from(&container.id);
        if block.created_by.is_empty() {
            block.created_by.clone_from(&options.modified_by);
        }
        block.modified_by.clone_from(&options.modified_by);
        // A block made where it came from keeps when it was last changed there.
        if block.created_at <= 0 {
            block.updated_at = now;
        }
        block.deleted_at = None;
    }
}

fn bind_staged_files(
    renewed: &mut ContainersAndBlocks,
    staged_files_by_index: Vec<Vec<StagedFile>>,
    options: &ImportOptions,
    limits: &BundleLimits,
    org_id: &str,
) -> Result<Vec<PreparedFile>, AppError> {
    let mut prepared_files = Vec::new();
    let mut file_maps: HashMap<String, HashMap<String, String>> = HashMap::new();
    for (container, files) in renewed.containers.iter().zip(staged_files_by_index) {
        let mut rename_map = HashMap::with_capacity(files.len());
        for staged_file in files {
            let bytes = staged_file.source.unpacked_bytes();
            if bytes > limits.max_file_bytes {
                return Err(AppError::too_large(
                    format_args!(
                        "imported file {} exceeds {} bytes",
                        staged_file.original_name, limits.max_file_bytes
                    ),
                    limits.max_file_bytes,
                )
                .with_reason(Reason::ArchiveEntryTooLarge));
            }
            let label = staged_file.source.label(&staged_file.original_name);
            let name = upload_name_of(&staged_file.original_name, label)?;
            let place = FilePlace::new(org_id, &container.id, &name);
            let record = file_record(&container.id, place, bytes, &options.modified_by);
            rename_map.insert(staged_file.placeholder, record.stored_name.clone());
            prepared_files.push(PreparedFile {
                record,
                source: staged_file.source,
            });
        }
        file_maps.insert(container.id.clone(), rename_map);
    }

    for block in &mut renewed.blocks {
        if let Some(body) = block.body.take() {
            let map = file_maps.get(&block.container_id);
            block.body = if body.file_ids().is_empty() {
                Some(body)
            } else {
                body.with_files_renamed(|old| map.and_then(|names| names.get(old).cloned()))
            };
        }
        block.validate().map_err(|source| {
            AppError::from(StoreError::InvalidBlock {
                id: block.id.clone(),
                source,
            })
        })?;
    }
    Ok(prepared_files)
}

/// The name a file of a bundle is stored with: `name`, the last segment of its entry at
/// `path`, read as an upload's name is ([`CleanFilename::parse`]). A page's title takes
/// what a file's name may not (`bundle_path`).
///
/// # Errors
///
/// Returns a bad request that names the entry ([`spelled`]) for a name that is none of a
/// file's: blank, or with a character that shows nothing or turns the text around.
fn upload_name_of(name: &str, path: &str) -> Result<CleanFilename, AppError> {
    CleanFilename::parse(name).map_err(|unfit| {
        AppError::bad_request(format_args!(
            "the archive entry \"{}\" is a file whose name {unfit}",
            spelled(path)
        ))
    })
}

fn count_imported(combined: &ContainersAndBlocks, files: usize) -> ImportCounts {
    let mut counts = ImportCounts {
        files,
        ..ImportCounts::default()
    };
    for container in &combined.containers {
        match container.kind {
            ContainerKind::Board => counts.boards += 1,
            ContainerKind::Wiki => counts.wikis += 1,
            ContainerKind::Course => counts.courses += 1,
            ContainerKind::Journal => counts.journals += 1,
            ContainerKind::Diary | ContainerKind::Trip => {}
        }
    }
    for block in &combined.blocks {
        match block.block_type {
            BlockType::Card => counts.cards += 1,
            BlockType::Page => counts.pages += 1,
            BlockType::Unit => counts.units += 1,
            BlockType::JournalEntry => counts.journal_entries += 1,
            BlockType::Comment => counts.comments += 1,
            _ => {}
        }
    }
    counts
}
