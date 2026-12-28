//! The first pass over an archive: what its blocks are, which of them are reached from the
//! container, and what refuses it.

use std::collections::{BTreeSet, HashMap, HashSet};

use fvoci_model::{
    ATTACHMENT_FILE_FIELD, CARD_VALUES_FIELD, CONTENT_ORDER_FIELD, DEFAULT_TEMPLATE_FIELD,
};
use fvoci_model::{
    Block, BlockError, BlockType, Container, ContainerKind, ContainerMember,
    ContainersAndBlocksError, CourseScheduleUpdate, PropertyType, RelationProperties,
    ValidatedCourseSchedule, collect_block_references,
};
use fvoci_store::StoreError;

use super::{
    ArchiveCourseSchedule, BlockMeta, MAX_CONTAINERS_PER_ENTRY, MAX_MEMBER_LINES,
    PENDING_CONTAINER_ID, RawArchiveLine, RawJson, ScannedBoard,
    clear_block_values_of_another_kind, decode_archive_block, recheck, too_many_archive_items,
};
use crate::app::import::ArchiveFiles;
use crate::app::import::places::{self, BlockPlace};
use crate::app::import::staged_authors::MAX_DETECTED_AUTHORS;
use crate::error::AppError;

/// Accumulator for one `container.jsonl` during Pass 1.
#[derive(Default)]
pub(super) struct ScanAccum {
    now: i64,
    containers: Vec<Container>,
    container_has_relations: Vec<bool>,
    container_idx_by_id: HashMap<String, usize>,
    relations: RelationProperties,
    members: Vec<ContainerMember>,
    raw_schedules: Vec<(String, ValidatedCourseSchedule, usize)>,
    files: ArchiveFiles,
    blocks: Vec<BlockMeta>,
    referenced: HashSet<String>,
    body_refs: HashSet<String>,
    creators: BTreeSet<String>,
    current_container_idx: Option<usize>,
}

impl ScanAccum {
    pub(super) fn new(now: i64) -> Self {
        Self {
            now,
            ..Self::default()
        }
    }

    pub(super) fn take_line(
        &mut self,
        line: &[u8],
        line_number: usize,
        workspace_id: &str,
        modified_by: &str,
    ) -> Result<(), AppError> {
        let archive_line: RawArchiveLine = serde_json::from_slice(line).map_err(|error| {
            AppError::bad_request(format_args!(
                "error parsing archive line {line_number}: {error}"
            ))
        })?;
        let raw_data = archive_line.data.as_ref().map_or("null", RawJson::get);
        match archive_line.line_type.as_str() {
            "container" => self.take_container(raw_data, line_number, workspace_id, modified_by),
            "block" => self.take_block(raw_data, line_number, modified_by),
            "containerMember" => {
                if self.members.len() >= MAX_MEMBER_LINES {
                    return Err(too_many_archive_items("members", MAX_MEMBER_LINES));
                }
                let member: ContainerMember = serde_json::from_str(raw_data).map_err(|error| {
                    AppError::bad_request(format_args!(
                        "invalid containerMember in archive line {line_number}: {error}"
                    ))
                })?;
                self.members.push(member);
                Ok(())
            }
            "courseSchedule" => self.take_course_schedule(raw_data, line_number),
            other => Err(AppError::bad_request(format_args!(
                "unsupported archive line type; got {other}, line {line_number}"
            ))),
        }
    }

    fn take_course_schedule(&mut self, raw_data: &str, line_number: usize) -> Result<(), AppError> {
        let parsed: ArchiveCourseSchedule = serde_json::from_str(raw_data).map_err(|error| {
            AppError::bad_request(format_args!(
                "invalid courseSchedule in archive line {line_number}: {error}"
            ))
        })?;
        let update = CourseScheduleUpdate {
            start_date: parsed.start_date,
            target_date: parsed.target_date,
            study_days: parsed.study_days,
            auto_assign: false,
        };
        let validated = update.check_request().map_err(|error| {
            AppError::bad_request(format_args!(
                "invalid courseSchedule in archive line {line_number}: {error}"
            ))
        })?;
        self.raw_schedules
            .push((parsed.container_id, validated, line_number));
        Ok(())
    }

    fn take_container(
        &mut self,
        raw_data: &str,
        line_number: usize,
        workspace_id: &str,
        modified_by: &str,
    ) -> Result<(), AppError> {
        if self.containers.len() >= MAX_CONTAINERS_PER_ENTRY {
            return Err(too_many_archive_items("boards", MAX_CONTAINERS_PER_ENTRY));
        }
        let mut container: Container = serde_json::from_str(raw_data).map_err(|error| {
            AppError::bad_request(format_args!(
                "invalid container in archive line {line_number}: {error}"
            ))
        })?;
        // A trip's plan is not blocks, and an archive has none: a trip comes in by its
        // workbook.
        if container.kind == ContainerKind::Trip {
            return Err(AppError::bad_request(format_args!(
                "a trip cannot be imported from an archive (line {line_number}): import its workbook"
            )));
        }
        recheck::collect_archive_file_extras(&mut self.files, raw_data);
        modified_by.clone_into(&mut container.modified_by);
        container.updated_at = self.now;
        container.deleted_at = None;
        workspace_id.clone_into(&mut container.workspace_id);
        container
            .check_storable()
            .map_err(|error| AppError::from(StoreError::InvalidContainer(error)))?;
        let next_idx = self.containers.len();
        let canonical_idx = *self
            .container_idx_by_id
            .entry(container.id.clone())
            .or_insert(next_idx);
        self.current_container_idx = Some(canonical_idx);
        if canonical_idx == next_idx {
            self.relations
                .add_board(&container.id, &container.card_properties);
        }
        let has_rel = container
            .card_properties
            .iter()
            .any(|prop| prop.property_type == PropertyType::Relation);
        self.container_has_relations.push(has_rel);
        self.containers.push(container);
        Ok(())
    }

    fn take_block(
        &mut self,
        raw_data: &str,
        line_number: usize,
        modified_by: &str,
    ) -> Result<(), AppError> {
        let mut block = decode_archive_block(raw_data, line_number)?;
        modified_by.clone_into(&mut block.modified_by);
        block.updated_at = self.now;
        block.deleted_at = None;
        let container_idx = self.current_container_idx;
        let container_state = if let Some(idx) = container_idx {
            block.container_id.clone_from(&self.containers[idx].id);
            clear_block_values_of_another_kind(&mut block, &self.containers[idx].card_properties);
            if self.container_has_relations[idx] {
                Pass1Container::WithRelations
            } else {
                Pass1Container::WithoutRelations
            }
        } else {
            block.container_id.clear();
            Pass1Container::Missing
        };
        collect_block_references(&block, &self.relations, &mut self.referenced);
        if let Some(body) = &block.body {
            let named = body.linked_ids().into_iter().map(str::to_owned);
            self.body_refs.extend(named.chain(body.action_target_ids()));
        }
        let diary_date = (block.block_type == BlockType::Entry)
            .then(|| fvoci_model::entry_date(&block))
            .flatten();
        let is_template = block.is_template();
        if self.creators.len() < MAX_DETECTED_AUTHORS && fvoci_model::is_id(&block.created_by) {
            self.creators.insert(block.created_by.clone());
        }
        let (invalid, needs_fields_recheck) = validate_pass1_block(&mut block, container_state);
        self.blocks.push(BlockMeta {
            line_number,
            id: block.id,
            container_idx,
            parent_id: block.parent_id,
            block_type: block.block_type,
            is_template,
            diary_date,
            invalid,
            needs_fields_recheck,
        });
        // `block` (including its body and fields) is dropped here.
        Ok(())
    }

    pub(super) fn finish(
        self,
        zip_index: usize,
        dir: String,
        limits: fvoci_model::PageLimits,
    ) -> Result<ScannedBoard, AppError> {
        let places: Vec<BlockPlace<'_>> = self
            .blocks
            .iter()
            .map(|meta| BlockPlace {
                id: &meta.id,
                container_id: meta
                    .container_idx
                    .map_or("", |idx| self.containers[idx].id.as_str()),
                parent_id: &meta.parent_id,
                block_type: &meta.block_type,
                is_template: meta.is_template,
                diary_date: meta.diary_date,
            })
            .collect();
        places::check_places(&self.containers, &places, limits)?;
        drop(places);

        let (keep, orphans) = compute_reachable(&self.blocks);
        if orphans > 0 {
            tracing::warn!(
                orphans,
                "skipped blocks of the archive whose parent is not in the archive"
            );
        }
        validate_kept_structure(&self.containers, &self.blocks, &keep)?;
        let schedules = resolve_course_schedules(
            &self.containers,
            &self.container_idx_by_id,
            self.raw_schedules,
        )?;

        let own_kept: HashSet<&str> = self
            .blocks
            .iter()
            .zip(&keep)
            .filter_map(|(meta, &kept)| kept.then_some(meta.id.as_str()))
            .collect();
        let external_refs: HashSet<String> = self
            .body_refs
            .into_iter()
            .filter(|id| !own_kept.contains(id.as_str()))
            .collect();
        let diaries = u32::try_from(
            self.containers
                .iter()
                .filter(|one| one.kind == ContainerKind::Diary)
                .count(),
        )
        .unwrap_or(u32::MAX);

        Ok(ScannedBoard {
            zip_index,
            dir,
            containers: self.containers,
            members: self.members,
            schedules,
            files: self.files,
            blocks: self.blocks,
            keep,
            referenced: self.referenced,
            external_refs,
            diaries,
            creators: self.creators,
        })
    }
}

/// Resolves validated `courseSchedule` lines to their course container index, rejecting
/// missing/non-course targets and duplicate schedules for the same course.
fn resolve_course_schedules(
    containers: &[Container],
    container_idx_by_id: &HashMap<String, usize>,
    raw_schedules: Vec<(String, ValidatedCourseSchedule, usize)>,
) -> Result<Vec<(usize, ValidatedCourseSchedule)>, AppError> {
    let mut seen: HashSet<usize> = HashSet::with_capacity(raw_schedules.len());
    let mut resolved = Vec::with_capacity(raw_schedules.len());
    for (container_id, schedule, line_number) in raw_schedules {
        let idx = if container_id.is_empty() && containers.len() == 1 {
            0
        } else {
            let Some(&idx) = container_idx_by_id.get(&container_id) else {
                return Err(AppError::bad_request(format_args!(
                    "courseSchedule in archive line {line_number} names no course of the archive"
                )));
            };
            idx
        };
        if containers[idx].kind != ContainerKind::Course {
            return Err(AppError::bad_request(format_args!(
                "courseSchedule in archive line {line_number} applies only to a course"
            )));
        }
        if !seen.insert(idx) {
            return Err(AppError::bad_request(format_args!(
                "duplicate courseSchedule in archive line {line_number}"
            )));
        }
        resolved.push((idx, schedule));
    }
    Ok(resolved)
}

/// Container context available during Pass-1 block validation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass1Container {
    Missing,
    WithoutRelations,
    WithRelations,
}

/// Validates a block during Pass 1 while accounting for identifier/relation rewrites that
/// occur in Pass 2: empty board IDs are renewed before storage, stale relations may shrink
/// `fields`, and short IDs in order/relation fields may expand to 36-char UUIDs.
fn validate_pass1_block(
    block: &mut Block,
    container: Pass1Container,
) -> (Option<BlockError>, bool) {
    let had_empty_cid = container != Pass1Container::Missing && block.container_id.is_empty();
    if had_empty_cid {
        PENDING_CONTAINER_ID.clone_into(&mut block.container_id);
    }
    let mut invalid = block.validate().err();
    if had_empty_cid {
        block.container_id.clear();
    }
    let has_card_relations =
        block.block_type == BlockType::Card && container == Pass1Container::WithRelations;
    if invalid == Some(BlockError::FieldsSizeLimitExceeded) && has_card_relations {
        // Stale/unmatched relation IDs are dropped and truncated to `RELATION_LIMIT` on
        // rewrite; defer final size validation until Pass 1.5 with the full rewrite map.
        invalid = None;
        return (invalid, true);
    }
    let needs_recheck = invalid.is_none() && may_expand_fields_on_rewrite(block, container);
    (invalid, needs_recheck)
}

/// Returns `true` when rewriting short IDs in `fields` to 36-char UUIDs could plausibly
/// push serialized `fields` past `block_type.fields_max_chars()`.
fn may_expand_fields_on_rewrite(block: &Block, container: Pass1Container) -> bool {
    let has_card_relations =
        block.block_type == BlockType::Card && container == Pass1Container::WithRelations;
    let has_attachment_file = block.block_type == BlockType::Attachment
        && block.fields.contains_key(ATTACHMENT_FILE_FIELD);
    let has_rewritten_field = [CONTENT_ORDER_FIELD, DEFAULT_TEMPLATE_FIELD]
        .iter()
        .any(|field| block.fields.contains_key(field))
        || has_attachment_file
        || (has_card_relations && block.fields.contains_key(CARD_VALUES_FIELD));
    if !has_rewritten_field {
        return false;
    }
    // A 1-char JSON string element (`"1",`, 4 chars) expands at most ~10x to a 36-char UUID;
    // a 1-char attachment `fileId` (`"1"`, 3 chars) expands at most ~21x to a 60-char stored name.
    let multiplier = if has_attachment_file { 21 } else { 10 };
    serde_json::to_string(&block.fields).map_or(true, |json| {
        json.chars().count().saturating_mul(multiplier) > block.block_type.fields_max_chars()
    })
}

/// Same O(N) reachability walk as [`super::super::drop_orphans`], operating on [`BlockMeta`].
fn compute_reachable(blocks: &[BlockMeta]) -> (Vec<bool>, usize) {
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
    let mut kept_count = 0usize;
    while let Some(index) = reached.pop() {
        if !std::mem::replace(&mut keep[index], true) {
            kept_count += 1;
            reached.extend(below.get(blocks[index].id.as_str()).into_iter().flatten());
        }
    }
    (keep, blocks.len() - kept_count)
}

/// Validates container/block membership and per-block validation results for kept blocks.
fn validate_kept_structure(
    containers: &[Container],
    blocks: &[BlockMeta],
    keep: &[bool],
) -> Result<(), AppError> {
    if containers.is_empty() {
        return Err(AppError::bad_request(format_args!(
            "the archive's boards and blocks do not fit together: {}",
            ContainersAndBlocksError::NoContainers
        )));
    }
    for (meta, &kept) in blocks.iter().zip(keep) {
        if !kept {
            continue;
        }
        if meta.container_idx.is_none() {
            let error = ContainersAndBlocksError::BlockWithoutContainer {
                block_id: meta.id.clone(),
            };
            return Err(AppError::bad_request(format_args!(
                "the archive's boards and blocks do not fit together: {error}"
            )));
        }
        if let Some(source) = &meta.invalid {
            return Err(AppError::from(StoreError::InvalidBlock {
                id: meta.id.clone(),
                source: source.clone(),
            }));
        }
    }
    Ok(())
}
