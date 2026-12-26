//! Pass 1.5 post-rewrite block field validation for streamed native `.fvoci` archives.

use std::collections::{BTreeMap, HashSet};

use fvoci_model::{CleanFilename, ContainerKind, UnmatchedRelation, rewrite_block_ids};
use serde::de::IgnoredAny;
use unicode_normalization::UnicodeNormalization as _;

use super::super::FileNames;
use super::super::staged_authors::normalize_dup_title;
use super::{
    AppError, Archive, ArchiveFiles, BlockType, BoardWritePlan, BufReader, CardPropertyDefinition,
    HashMap, MAX_JSONL_BYTES, MAX_LINE_BYTES, RawArchiveLine, RawJson, RelationProperties,
    STREAM_READER_BUF_BYTES, ScannedBoard, StoreError, StreamPlan, Value,
    clear_block_values_of_another_kind, decode_archive_block, entry_name, read_bounded_line,
};
use crate::app::files::stored_extension;
use crate::auth::secret::SECRET_LENGTH;

/// Pass 1.5: validates the exact post-rewrite `Block` for any kept block flagged during
/// Pass 1 (`recheck_lines`), skipping all unflagged lines without JSON parsing. Runs
/// before any board is committed so multi-board archives still reject invalid blocks 400
/// before storing earlier boards.
pub(in crate::app::import) async fn recheck_planned_fields(
    zip: &Archive,
    plan: &BoardWritePlan,
    modified_by: &str,
) -> Result<(), AppError> {
    if plan.recheck_lines.is_empty() {
        return Ok(());
    }
    let staged_names = simulated_staged_file_names(zip, &plan.dir, &plan.files)?;
    let mut zip = zip.clone();
    let zip_index = plan.zip_index;
    let recheck_lines = plan.recheck_lines.clone();
    let stream_plan = StreamPlanSnapshot::from(&plan.stream_plan);
    let modified_by = modified_by.to_owned();
    tokio::task::spawn_blocking(move || {
        recheck_planned_fields_blocking(
            &mut zip,
            zip_index,
            &recheck_lines,
            &stream_plan,
            &staged_names,
            &modified_by,
        )
    })
    .await
    .map_err(|error| AppError::internal(format_args!("archive recheck task failed: {error}")))?
}

fn simulated_staged_file_names(
    zip: &Archive,
    board_dir: &str,
    files: &ArchiveFiles,
) -> Result<HashMap<String, String>, AppError> {
    let secret_placeholder = "x".repeat(SECRET_LENGTH);
    let mut names = HashMap::new();
    for index in 0..zip.len() {
        let (dir, filename) = entry_name(zip, index)?;
        if dir != board_dir
            || filename.is_empty()
            || filename == "version.json"
            || filename == "container.jsonl"
            || files.missing.contains(&filename)
        {
            continue;
        }
        let upload_name = files
            .names
            .get(&filename)
            .map_or(filename.as_str(), CleanFilename::as_str);
        let ext = stored_extension(upload_name);
        names.insert(filename, format!("{secret_placeholder}{ext}"));
    }
    Ok(names)
}

struct StreamPlanSnapshot {
    container_new_ids: Vec<String>,
    block_container_idx: Vec<Option<u32>>,
    card_properties: HashMap<String, Vec<CardPropertyDefinition>>,
    new_block_ids: Vec<Option<String>>,
    renamed: HashMap<String, String>,
    card_boards: HashMap<String, String>,
    relations: RelationProperties,
}

impl From<&StreamPlan> for StreamPlanSnapshot {
    fn from(plan: &StreamPlan) -> Self {
        Self {
            container_new_ids: plan.container_new_ids.clone(),
            block_container_idx: plan.block_container_idx.clone(),
            card_properties: plan.card_properties.clone(),
            new_block_ids: plan.new_block_ids.clone(),
            renamed: plan.renamed.clone(),
            card_boards: plan.card_boards.clone(),
            relations: plan.relations.clone(),
        }
    }
}

fn recheck_planned_fields_blocking(
    zip: &mut Archive,
    zip_index: usize,
    recheck_lines: &HashMap<usize, usize>,
    plan: &StreamPlanSnapshot,
    staged_names: &HashMap<String, String>,
    modified_by: &str,
) -> Result<(), AppError> {
    let entry = zip
        .by_index(zip_index)
        .map_err(|error| AppError::bad_request(format_args!("{error}")))?;
    let entry_label = entry.name().map_or_default(std::borrow::Cow::into_owned);
    let mut reader = BufReader::with_capacity(STREAM_READER_BUF_BYTES, entry);
    let mut line_buf = Vec::with_capacity(4096);
    let mut total_read: u64 = 0;
    let mut line_number: usize = 0;
    while read_bounded_line(
        &mut reader,
        &mut line_buf,
        MAX_LINE_BYTES,
        &mut total_read,
        MAX_JSONL_BYTES,
        &entry_label,
    )? {
        line_number += 1;
        let Some(&idx) = recheck_lines.get(&line_number) else {
            continue;
        };
        let line = line_buf.trim_ascii();
        let archive_line: RawArchiveLine = serde_json::from_slice(line).map_err(|error| {
            AppError::bad_request(format_args!(
                "error parsing archive line {line_number}: {error}"
            ))
        })?;
        let raw_data = archive_line.data.as_ref().map_or("null", RawJson::get);
        let mut block = decode_archive_block(raw_data, line_number)?;
        let Some(new_block_id) = plan.new_block_ids.get(idx).and_then(Clone::clone) else {
            continue;
        };
        let Some(cidx) = plan
            .block_container_idx
            .get(idx)
            .and_then(|c| c.and_then(|v| usize::try_from(v).ok()))
        else {
            continue;
        };
        let new_cid = &plan.container_new_ids[cidx];
        modified_by.clone_into(&mut block.modified_by);
        if let Some(defs) = plan.card_properties.get(new_cid) {
            clear_block_values_of_another_kind(&mut block, defs);
        }
        block.container_id.clone_from(new_cid);
        rewrite_block_ids(
            &mut block,
            new_block_id,
            &plan.renamed,
            &plan.card_boards,
            &plan.relations,
            UnmatchedRelation::Dropped,
        );
        if block.block_type == BlockType::Attachment
            && let Some(old) = block.fields.get_str(fvoci_model::ATTACHMENT_FILE_FIELD)
        {
            let simulated = staged_names.get(old).cloned().unwrap_or_default();
            block.fields.insert(
                fvoci_model::ATTACHMENT_FILE_FIELD.to_owned(),
                Value::String(simulated),
            );
        }
        block.validate().map_err(|source| {
            AppError::from(StoreError::InvalidBlock {
                id: block.id.clone(),
                source,
            })
        })?;
    }
    Ok(())
}

/// Removes containers from `scanned` whose `(kind, normalized title)` already exist in
/// `existing`, recording skipped container titles into `skipped_titles`. Returns `true`
/// when at least one container remains to be imported.
pub(in crate::app::import) fn filter_duplicate_board(
    scanned: &mut ScannedBoard,
    existing: &HashSet<(ContainerKind, String)>,
    skipped_titles: &mut Vec<String>,
) -> bool {
    if existing.is_empty() {
        return true;
    }
    let mut remap: Vec<Option<usize>> = Vec::with_capacity(scanned.containers.len());
    let mut kept_containers = Vec::with_capacity(scanned.containers.len());
    let mut skipped_any = false;
    for container in std::mem::take(&mut scanned.containers) {
        let key = (container.kind, normalize_dup_title(&container.title));
        if existing.contains(&key) {
            skipped_titles.push(container.title);
            remap.push(None);
            skipped_any = true;
        } else {
            remap.push(Some(kept_containers.len()));
            kept_containers.push(container);
        }
    }
    scanned.containers = kept_containers;
    if !skipped_any {
        return true;
    }
    if scanned.containers.is_empty() {
        return false;
    }
    for (meta, kept) in scanned.blocks.iter_mut().zip(&mut scanned.keep) {
        if let Some(new_idx) = meta
            .container_idx
            .and_then(|old| remap.get(old).copied().flatten())
        {
            meta.container_idx = Some(new_idx);
        } else {
            meta.container_idx = None;
            *kept = false;
        }
    }
    scanned.schedules = std::mem::take(&mut scanned.schedules)
        .into_iter()
        .filter_map(|(old_idx, schedule)| {
            remap
                .get(old_idx)
                .copied()
                .flatten()
                .map(|new_idx| (new_idx, schedule))
        })
        .collect();
    scanned.diaries = u32::try_from(
        scanned
            .containers
            .iter()
            .filter(|c| c.kind == ContainerKind::Diary)
            .count(),
    )
    .unwrap_or(u32::MAX);
    true
}

/// What a `container` line says of the files of its directory, which only an archive has.
#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(in crate::app::import) struct ArchiveContainerExtras {
    file_names: Option<Member<BTreeMap<String, Member<String>>>>,
    missing_files: Option<Member<Vec<Member<String>>>>,
}

/// A member of the line that has its shape, or another, which says nothing of a file.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Member<T> {
    Fit(T),
    Unfit(IgnoredAny),
}

impl<T> Member<T> {
    fn fit(&self) -> Option<&T> {
        match self {
            Self::Fit(value) => Some(value),
            Self::Unfit(IgnoredAny) => None,
        }
    }
}

/// The names a board line gives the files of its directory (`fileNames`, keyed in NFC to
/// match [`entry_name`]), parsed via [`CleanFilename::parse`] with matching extension.
pub(in crate::app::import) fn file_names_of(extras: &ArchiveContainerExtras) -> FileNames {
    let mut kept = FileNames::new();
    let names = extras.file_names.as_ref().and_then(Member::fit);
    for (entry, name) in names.into_iter().flatten() {
        let Some(name) = name.fit() else {
            continue;
        };
        let nfc_entry: String = entry.nfc().collect();
        match CleanFilename::parse(name) {
            Ok(name) if stored_extension(name.as_str()) == stored_extension(&nfc_entry) => {
                kept.insert(nfc_entry, name);
            }
            Ok(_) => {}
            Err(unfit) => {
                tracing::debug!(%unfit, "a name of fileNames is no file's; its entry's is kept");
            }
        }
    }
    kept
}

/// The stored names a board line says the export did not find (`missingFiles`, in NFC).
pub(in crate::app::import) fn missing_files_of(extras: &ArchiveContainerExtras) -> HashSet<String> {
    let missing = extras.missing_files.as_ref().and_then(Member::fit);
    missing
        .into_iter()
        .flatten()
        .filter_map(Member::fit)
        .map(|name| name.nfc().collect())
        .collect()
}

/// Takes the `fileNames` and `missingFiles` of a raw `container` line into `files`.
pub(super) fn collect_archive_file_extras(files: &mut ArchiveFiles, raw_data: &str) {
    let extras: ArchiveContainerExtras = serde_json::from_str(raw_data).unwrap_or_default();
    files.names.extend(file_names_of(&extras));
    files.missing.extend(missing_files_of(&extras));
}
