//! What a copy stores in the other workspace: the container and its blocks under new
//! identifiers, parents before their children, within the limits of where they go, and the
//! files they name.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    Block, BlockError, BlockType, Container, ContainerCopy, ContainersAndBlocks, CopyTitle,
    DuplicateAs, PageNode, PageTree, Renewed, renew_containers_and_blocks_ids_told,
};
use fvoci_store::CopyChanges;

use super::super::App;
use super::super::accept_language::Reader;
use super::super::container_copies::titles_in;
use super::super::pages::refused_without_member;
use super::super::templates::TEMPLATE_MARKS;
use crate::error::AppError;

type RenewedStream = (Vec<Container>, Vec<Block>, HashMap<String, String>, String);

pub(super) fn renew_copied_stream(
    container: Container,
    blocks: Vec<Block>,
) -> Result<RenewedStream, AppError> {
    let Renewed {
        containers_and_blocks: ContainersAndBlocks { containers, blocks },
        renamed,
    } = renew_containers_and_blocks_ids_told(
        ContainersAndBlocks {
            containers: vec![container],
            blocks,
        },
        |_| true,
    );
    let id = containers
        .first()
        .map(|c| c.id.clone())
        .ok_or_else(|| AppError::internal("missing renewed container"))?;
    Ok((containers, blocks, renamed, id))
}

pub(super) fn check_wiki_copy_limits(target_app: &App, blocks: &[Block]) -> Result<(), AppError> {
    let limits = target_app.limits().pages;
    let tree: PageTree = blocks
        .iter()
        .filter(|b| b.block_type == BlockType::Page)
        .cloned()
        .map(PageNode::from)
        .collect();
    if tree.len() > usize::try_from(limits.pages).unwrap_or(usize::MAX) {
        return Err(AppError::from(BlockError::TooManyPages {
            limit: limits.pages,
        }));
    }
    for block in blocks.iter().filter(|b| b.block_type == BlockType::Page) {
        if tree.depth(&block.id) > usize::try_from(limits.depth).unwrap_or(usize::MAX) {
            return Err(refused_without_member(fvoci_store::StoreError::from(
                BlockError::PageTooDeep {
                    limit: limits.depth,
                },
            )));
        }
    }
    Ok(())
}

pub(super) fn build_copied_container(
    mut container: Container,
    target_ws_id: &str,
    user_id: &str,
    custom_title: Option<&str>,
    reader: &Reader,
    changes: CopyChanges<'_>,
    now: i64,
) -> Result<Container, AppError> {
    let titles = titles_in(reader.language, container.kind);
    let title = match custom_title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(given) => CopyTitle::Given(given),
        None => CopyTitle::Ruled {
            copy_of: titles.copy_of,
            new_template: titles.new_template,
        },
    };
    container.make_copy(&ContainerCopy {
        by: user_id,
        made_as: DuplicateAs::Copy,
        without_properties: changes.without_properties,
        title,
    });
    // A copy that leaves its workspace keeps no template mark, of a built-in template or
    // not, and is a new container of its own in the target: not of the template's
    // version, modified by its maker, made now.
    for mark in TEMPLATE_MARKS {
        container.properties.remove(mark);
    }
    target_ws_id.clone_into(&mut container.workspace_id);
    container.template_version = 0;
    user_id.clone_into(&mut container.modified_by);
    container.created_at = now;
    container.updated_at = now;
    container.deleted_at = None;
    if container.id.is_empty() {
        container.id = fvoci_model::new_id();
    }
    container.validate()?;
    Ok(container)
}

pub(super) fn collect_referenced_files(blocks: &[Block]) -> Vec<String> {
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    for block in blocks {
        for file_id in block.shown_files() {
            if !file_id.is_empty() && seen.insert(file_id.clone()) {
                files.push(file_id);
            }
        }
    }
    files
}

pub(super) fn order_parents_before_children(blocks: Vec<Block>, container_id: &str) -> Vec<Block> {
    let all_ids: HashSet<String> = blocks.iter().map(|b| b.id.clone()).collect();
    let mut emitted = HashSet::with_capacity(blocks.len());
    let mut ordered = Vec::with_capacity(blocks.len());
    let mut remaining = blocks;
    while !remaining.is_empty() {
        let before = remaining.len();
        let mut deferred = Vec::new();
        for block in remaining {
            let ready = block.parent_id.is_empty()
                || block.parent_id == container_id
                || !all_ids.contains(&block.parent_id)
                || emitted.contains(&block.parent_id);
            if ready {
                emitted.insert(block.id.clone());
                ordered.push(block);
            } else {
                deferred.push(block);
            }
        }
        if deferred.len() == before {
            ordered.extend(deferred);
            break;
        }
        remaining = deferred;
    }
    ordered
}
