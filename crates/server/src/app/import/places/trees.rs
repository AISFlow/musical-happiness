//! The trees an archive's blocks make: the cards of a board, and the chapters and units of a
//! course.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    BlockError, BlockType, CARDS_PER_BOARD, CHAPTERS_PER_COURSE, COURSE_DEPTH, MAX_CARD_DEPTH,
    PageNode, PageTree, UNITS_PER_COURSE,
};
use fvoci_store::StoreError;

use super::{BlockPlace, refused};
use crate::error::AppError;

/// Checks that the cards of a board in an archive have unique identifiers, no parent
/// cycles, stay within [`MAX_CARD_DEPTH`] levels, and are at most [`CARDS_PER_BOARD`]
/// that are no templates.
pub(super) fn check_board_cards(board_id: &str, blocks: &[BlockPlace<'_>]) -> Result<(), AppError> {
    let mut ids = HashSet::with_capacity(blocks.len());
    if let Some(twice) = blocks.iter().find(|block| !ids.insert(block.id)) {
        return Err(AppError::bad_request(format_args!(
            "the archive's board {board_id} has two blocks of the identifier {}",
            twice.id
        )));
    }
    let cards: HashMap<&str, BlockPlace<'_>> = blocks
        .iter()
        .copied()
        .filter(|block| *block.block_type == BlockType::Card)
        .map(|block| (block.id, block))
        .collect();
    let ordinary = cards.values().filter(|card| !card.is_template).count();
    if usize::try_from(CARDS_PER_BOARD).is_ok_and(|most| ordinary > most) {
        return Err(StoreError::InvalidBlock {
            id: board_id.to_owned(),
            source: BlockError::TooManyCards {
                limit: CARDS_PER_BOARD,
            },
        }
        .into());
    }
    let max_depth = usize::try_from(MAX_CARD_DEPTH).unwrap_or(usize::MAX);
    for &block in blocks {
        if *block.block_type != BlockType::Card || block.parent_id.is_empty() {
            continue;
        }
        let mut depth = 1usize;
        let mut visited: HashSet<&str> = HashSet::from([block.id]);
        let mut cursor = block.parent_id;
        while !cursor.is_empty() {
            if !visited.insert(cursor) {
                return Err(refused(block, BlockError::ParentBelowBlock));
            }
            let Some(parent) = cards.get(cursor) else {
                break;
            };
            depth += 1;
            if depth > max_depth {
                return Err(refused(
                    block,
                    BlockError::CardTooDeep {
                        limit: MAX_CARD_DEPTH,
                    },
                ));
            }
            cursor = parent.parent_id;
        }
    }
    Ok(())
}

/// Checks that the chapters and units of a course form a valid tree of depth at most
/// [`COURSE_DEPTH`] within [`UNITS_PER_COURSE`] and [`CHAPTERS_PER_COURSE`], with unique
/// identifiers and no parent cycles.
pub(super) fn check_course(course_id: &str, blocks: &[BlockPlace<'_>]) -> Result<(), AppError> {
    let chapters = blocks
        .iter()
        .filter(|block| *block.block_type == BlockType::Chapter)
        .count();
    if usize::try_from(CHAPTERS_PER_COURSE).is_ok_and(|most| chapters > most) {
        return Err(StoreError::InvalidBlock {
            id: course_id.to_owned(),
            source: BlockError::TooManyChapters {
                limit: CHAPTERS_PER_COURSE,
            },
        }
        .into());
    }
    let units = blocks
        .iter()
        .filter(|block| *block.block_type == BlockType::Unit)
        .count();
    if usize::try_from(UNITS_PER_COURSE).is_ok_and(|most| units > most) {
        return Err(StoreError::InvalidBlock {
            id: course_id.to_owned(),
            source: BlockError::TooManyUnits {
                limit: UNITS_PER_COURSE,
            },
        }
        .into());
    }
    let mut ids = HashSet::with_capacity(blocks.len());
    if let Some(twice) = blocks.iter().find(|block| !ids.insert(block.id)) {
        return Err(AppError::bad_request(format_args!(
            "the archive's course {course_id} has two blocks of the identifier {}",
            twice.id
        )));
    }
    let outline: Vec<BlockPlace<'_>> = blocks
        .iter()
        .copied()
        .filter(|block| matches!(block.block_type, BlockType::Unit | BlockType::Chapter))
        .collect();
    let tree: PageTree = outline
        .iter()
        .map(|block| PageNode {
            id: block.id.to_owned(),
            parent_id: block.parent_id.to_owned(),
            ..PageNode::default()
        })
        .collect();
    let mut reached: HashSet<&str> = HashSet::with_capacity(tree.len());
    for top in tree.siblings("", "") {
        reached.extend(tree.below(&top.id));
    }
    if let Some(&looped) = outline.iter().find(|block| !reached.contains(block.id)) {
        return Err(refused(looped, BlockError::ParentBelowBlock));
    }
    let max_depth = usize::try_from(COURSE_DEPTH).unwrap_or(usize::MAX);
    if let Some(&deep) = outline
        .iter()
        .find(|block| tree.depth(block.id) > max_depth)
    {
        return Err(refused(deep, BlockError::UnitParentNotChapter));
    }
    Ok(())
}
