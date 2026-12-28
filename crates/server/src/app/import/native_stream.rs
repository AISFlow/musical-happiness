//! Pass-1 streaming scanner, write-plan builder, and optional post-rewrite field recheck
//! for native fvoci v1 `container.jsonl` archive entries (T12).
//!
//! Pass 1 ([`scan_native_board`]) streams each `container.jsonl` line by line via `BufRead`
//! with a strict per-line byte ceiling ([`MAX_LINE_BYTES`]), validates every container,
//! block, and structural rule (`places::check_places`), drops unreachable orphans, and
//! keeps only lightweight metadata in memory (no card/page/comment bodies are retained).
//!
//! If any kept block could change validity after identifier/relation rewriting (e.g., stale
//! relations dropped or short IDs expanding to 36-char UUIDs), [`recheck_planned_fields`]
//! validates only those flagged line numbers before any database transaction begins.

mod scan;
mod wire;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::BufReader;

use fvoci_model::{
    BODY_MAX_BYTES, Block, BlockError, BlockType, CardPropertyDefinition, Container,
    ContainerMember, DiaryDate, RelationProperties, ValidatedCourseSchedule, new_id,
};
use serde::Deserialize;
use serde_json::Value;

use super::archive::{Archive, entry_name};
use super::{ArchiveFiles, ImportOptions, MAX_JSONL_BYTES};
use crate::auth::now_millis;
use crate::error::{AppError, Reason};
use fvoci_store::StoreError;
use scan::ScanAccum;
pub(super) use wire::{RawArchiveLine, RawJson, decode_archive_block, read_bounded_line};

/// Maximum raw byte length accepted for a single `container.jsonl` line (8 MiB body ceiling
/// plus 2 MiB headroom for fields, title, and JSON framing) to bound per-line memory use.
pub(super) const MAX_LINE_BYTES: usize = BODY_MAX_BYTES + 2 * 1024 * 1024;

/// `BufReader` buffer size for streaming `container.jsonl` entries.
pub(super) const STREAM_READER_BUF_BYTES: usize = 64 * 1024;

/// Shrinks the reusable line buffer back to 64 KiB after reading an unusually large line.
pub(super) const LINE_BUF_SHRINK_THRESHOLD: usize = 256 * 1024;

/// Placeholder used while running Pass-1 validation on a block whose board had an empty
/// identifier (which `build_write_plan` renews to a fresh UUID).
const PENDING_CONTAINER_ID: &str = "__pending__";

/// Maximum `container` lines accepted in a single `container.jsonl` entry.
pub(super) const MAX_CONTAINERS_PER_ENTRY: usize = 64;

/// Maximum `containerMember` lines accepted in a single `container.jsonl` entry.
pub(super) const MAX_MEMBER_LINES: usize = 10_000;

pub(super) fn too_many_archive_items(kind: &str, limit: usize) -> AppError {
    let limit_u64 = u64::try_from(limit).unwrap_or(u64::MAX);
    AppError::too_large(
        format_args!("archive exceeds maximum of {limit} {kind}"),
        limit_u64,
    )
    .with_reason(Reason::ArchiveTooLarge)
}

/// Lightweight per-block metadata retained across Pass 1 (no body, title, or fields).
pub(crate) struct BlockMeta {
    line_number: usize,
    pub(crate) id: String,
    pub(super) container_idx: Option<usize>,
    parent_id: String,
    pub(crate) block_type: BlockType,
    is_template: bool,
    diary_date: Option<DiaryDate>,
    invalid: Option<BlockError>,
    needs_fields_recheck: bool,
}

/// One `courseSchedule` line decoded from `container.jsonl` during Pass 1.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArchiveCourseSchedule {
    #[serde(default)]
    container_id: String,
    start_date: String,
    target_date: String,
    study_days: i32,
}

/// Output of Pass 1 for a single `container.jsonl` entry, holding only structural metadata.
pub(crate) struct ScannedBoard {
    pub(super) zip_index: usize,
    pub(crate) dir: String,
    pub(crate) containers: Vec<Container>,
    pub(crate) members: Vec<ContainerMember>,
    pub(super) schedules: Vec<(usize, ValidatedCourseSchedule)>,
    pub(crate) files: ArchiveFiles,
    pub(crate) blocks: Vec<BlockMeta>,
    pub(crate) keep: Vec<bool>,
    referenced: HashSet<String>,
    pub(super) external_refs: HashSet<String>,
    pub(crate) diaries: u32,
    /// The first [`MAX_DETECTED_AUTHORS`](crate::app::import::staged_authors::MAX_DETECTED_AUTHORS)
    /// distinct `createdBy` of its blocks.
    pub(crate) creators: BTreeSet<String>,
}

/// Compact identifier-renewal plan for Pass 2 of one `container.jsonl` entry.
pub(super) struct BoardWritePlan {
    pub(super) zip_index: usize,
    pub(super) dir: String,
    pub(super) containers: Vec<Container>,
    pub(super) members: Vec<ContainerMember>,
    pub(super) schedules: Vec<(usize, ValidatedCourseSchedule)>,
    pub(super) files: ArchiveFiles,
    /// `line_number -> block_index` for kept blocks needing post-rewrite field validation.
    pub(super) recheck_lines: HashMap<usize, usize>,
    pub(super) stream_plan: StreamPlan,
}

/// Immutable lookup tables moved into the Pass-2 blocking streamer task.
pub(super) struct StreamPlan {
    pub(super) container_new_ids: Vec<String>,
    pub(super) block_container_idx: Vec<Option<u32>>,
    pub(super) card_properties: HashMap<String, Vec<CardPropertyDefinition>>,
    pub(super) new_block_ids: Vec<Option<String>>,
    pub(super) renamed: HashMap<String, String>,
    pub(super) card_boards: HashMap<String, String>,
    pub(super) relations: RelationProperties,
    pub(super) has_children: HashSet<String>,
}

/// Pass 1: streams a `container.jsonl` entry off the Tokio runtime, validates its containers,
/// block placements, and kept blocks, and returns lightweight metadata without keeping
/// block bodies in RAM.
pub(crate) async fn scan_native_board(
    zip: &Archive,
    zip_index: usize,
    dir: String,
    options: &ImportOptions,
) -> Result<ScannedBoard, AppError> {
    let mut zip = zip.clone();
    let workspace_id = options.workspace_id.clone();
    let modified_by = options.modified_by.clone();
    let limits = options.page_limits;
    tokio::task::spawn_blocking(move || {
        scan_native_board_blocking(
            &mut zip,
            zip_index,
            dir,
            &workspace_id,
            &modified_by,
            limits,
        )
    })
    .await
    .map_err(|error| AppError::internal(format_args!("archive task failed: {error}")))?
}

fn scan_native_board_blocking(
    zip: &mut Archive,
    zip_index: usize,
    dir: String,
    workspace_id: &str,
    modified_by: &str,
    limits: fvoci_model::PageLimits,
) -> Result<ScannedBoard, AppError> {
    let entry = zip
        .by_index(zip_index)
        .map_err(|error| AppError::bad_request(format_args!("{error}")))?;
    let entry_label = entry.name().map_or_default(std::borrow::Cow::into_owned);
    let mut reader = BufReader::with_capacity(STREAM_READER_BUF_BYTES, entry);
    let mut state = ScanAccum::new(now_millis());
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
        let line = line_buf.trim_ascii();
        if !line.is_empty() {
            state.take_line(line, line_number, workspace_id, modified_by)?;
        }
        if line_buf.capacity() > LINE_BUF_SHRINK_THRESHOLD {
            line_buf.clear();
            line_buf.shrink_to(STREAM_READER_BUF_BYTES);
        }
    }

    state.finish(zip_index, dir, limits)
}

/// Clears card property values that do not match their definition and tidies copied
/// relation values on a single block.
pub(super) fn clear_block_values_of_another_kind(
    block: &mut Block,
    definitions: &[CardPropertyDefinition],
) {
    let id = block.id.clone();
    if let Some(values) = block.card_values_mut() {
        fvoci_model::clear_values_of_another_kind(&mut *values.0, definitions);
        fvoci_model::tidy_copied_relations(values, &id, definitions);
    }
}

/// Converts a Pass-1 [`ScannedBoard`] into a compact Pass-2 [`BoardWritePlan`], generating
/// fresh container and block IDs in deterministic container-grouped order and returning
/// any cross-board copies (`old_id -> new_id`) requested by `elsewhere`.
pub(super) fn build_write_plan(
    scanned: ScannedBoard,
    elsewhere: &HashSet<String>,
) -> (BoardWritePlan, HashMap<String, String>) {
    let ScannedBoard {
        zip_index,
        dir,
        mut containers,
        members,
        schedules,
        files,
        blocks,
        keep,
        referenced,
        external_refs: _,
        diaries: _,
        creators: _,
    } = scanned;

    let mut old_to_new_container = HashMap::with_capacity(containers.len());
    let mut container_new_ids: Vec<String> = Vec::with_capacity(containers.len());
    let mut card_properties: HashMap<String, Vec<CardPropertyDefinition>> =
        HashMap::with_capacity(containers.len());
    let mut relations = RelationProperties::new();
    for container in &mut containers {
        let old_id = std::mem::take(&mut container.id);
        let new_cid = new_id();
        let mapped = old_to_new_container
            .entry(old_id)
            .or_insert_with(|| new_cid.clone())
            .clone();
        card_properties.insert(new_cid.clone(), container.card_properties.clone());
        relations.add_board(&new_cid, &container.card_properties);
        container.id = new_cid;
        container_new_ids.push(mapped);
    }

    let (block_container_idx, new_block_ids, renamed, card_boards, has_children, recheck_lines) =
        assign_block_ids(&container_new_ids, &blocks, &keep, &referenced, elsewhere);

    // What other boards name, and every board, which the action buttons act on.
    let copies: HashMap<String, String> = renamed
        .iter()
        .filter(|(old, _)| elsewhere.contains(old.as_str()))
        .map(|(old, new)| (old.clone(), new.clone()))
        .chain(old_to_new_container)
        .collect();

    let plan = BoardWritePlan {
        zip_index,
        dir,
        containers,
        members,
        schedules,
        files,
        recheck_lines,
        stream_plan: StreamPlan {
            container_new_ids,
            block_container_idx,
            card_properties,
            new_block_ids,
            renamed,
            card_boards,
            relations,
            has_children,
        },
    };
    (plan, copies)
}

type AssignedBlockIds = (
    Vec<Option<u32>>,
    Vec<Option<String>>,
    HashMap<String, String>,
    HashMap<String, String>,
    HashSet<String>,
    HashMap<usize, usize>,
);

/// Assigns deterministic fresh IDs to kept blocks grouped by container and computes the
/// parent-children set and post-rewrite field recheck set.
fn assign_block_ids(
    container_new_ids: &[String],
    blocks: &[BlockMeta],
    keep: &[bool],
    referenced: &HashSet<String>,
    elsewhere: &HashSet<String>,
) -> AssignedBlockIds {
    let mut indices_by_cidx: Vec<Vec<usize>> = vec![Vec::new(); container_new_ids.len()];
    let mut block_container_idx: Vec<Option<u32>> = vec![None; blocks.len()];
    let mut recheck_lines: HashMap<usize, usize> = HashMap::new();
    for (idx, (meta, &kept)) in blocks.iter().zip(keep).enumerate() {
        if kept && let Some(cidx) = meta.container_idx {
            indices_by_cidx[cidx].push(idx);
            block_container_idx[idx] = u32::try_from(cidx).ok();
            if meta.needs_fields_recheck {
                recheck_lines.insert(meta.line_number, idx);
            }
        }
    }

    let mut new_block_ids: Vec<Option<String>> = vec![None; blocks.len()];
    let mut renamed: HashMap<String, String> = HashMap::new();
    let mut card_boards: HashMap<String, String> = HashMap::new();
    for (cidx, new_cid) in container_new_ids.iter().enumerate() {
        for &idx in &indices_by_cidx[cidx] {
            let meta = &blocks[idx];
            if meta.block_type == BlockType::Card {
                card_boards.insert(meta.id.clone(), new_cid.clone());
            }
            let assigned = if referenced.contains(&meta.id) || elsewhere.contains(&meta.id) {
                renamed
                    .entry(meta.id.clone())
                    .or_insert_with(new_id)
                    .clone()
            } else {
                new_id()
            };
            new_block_ids[idx] = Some(assigned);
        }
    }

    let mut has_children: HashSet<String> = HashSet::new();
    for (meta, assigned) in blocks.iter().zip(&new_block_ids) {
        if assigned.is_some() && !meta.parent_id.is_empty() {
            let parent_new = renamed
                .get(&meta.parent_id)
                .cloned()
                .unwrap_or_else(|| meta.parent_id.clone());
            has_children.insert(parent_new);
        }
    }
    (
        block_container_idx,
        new_block_ids,
        renamed,
        card_boards,
        has_children,
        recheck_lines,
    )
}

pub(super) mod recheck;
pub(super) use recheck::recheck_planned_fields;

#[cfg(test)]
mod tests;
