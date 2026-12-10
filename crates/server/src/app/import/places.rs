//! Where the blocks of an archive may be, checked as the store checks a write before
//! anything of the archive is stored: a block's parent on its own board, a comment on a
//! card or a page with nothing below it (`fvoci_store`'s `comment_places`), of a board
//! the types a write of blocks makes, of a wiki its pages and the comments on them, the
//! pages a tree within the organization's limits (`page_places`, [`PageTree`]). Each
//! check takes time in proportion to the blocks, whatever their shape.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    BlockError, BlockType, CARDS_PER_BOARD, CHAPTERS_PER_COURSE, COURSE_DEPTH, Container,
    ContainerKind, ContainersAndBlocks, DiaryDate, MAX_CARD_DEPTH, PageLimits, PageNode, PageTree,
    UNITS_PER_COURSE,
};
use fvoci_store::StoreError;

use crate::app::pages::refused_without_member;
use crate::auth::now_millis;
use crate::error::AppError;

/// Lightweight structural projection of a block used by [`check_places`] so streaming
/// imports can verify tree, parent, and diary rules without retaining block bodies in RAM.
#[derive(Debug, Clone, Copy)]
pub(super) struct BlockPlace<'a> {
    pub(super) id: &'a str,
    pub(super) container_id: &'a str,
    pub(super) parent_id: &'a str,
    pub(super) block_type: &'a BlockType,
    pub(super) is_template: bool,
    pub(super) diary_date: Option<DiaryDate>,
}

/// Checks the blocks of each board of `containers_and_blocks` against the kind of their
/// board and against each other, as they are read from an archive (each with its board
/// and its parent by their identifiers in the archive). A block of a board whose parent
/// the archive does not have is left to the caller, which drops what nothing leads to;
/// of a wiki, it is refused. A block that is on no board of them is held to a board's
/// types.
///
/// # Errors
///
/// Returns a bad request, with the store's message, for a block of a type its board's
/// kind does not take (a page of a board, anything but a page or a comment of a wiki, a
/// type no write makes), a parent on another board, a comment on anything but a card or
/// a page, a block below a comment, a page below anything but a page; and for a wiki, a
/// parent the archive does not have, two blocks of one identifier, pages that are each
/// other's parents, and pages more or deeper than `limits` let a wiki have.
pub(crate) fn check(
    containers_and_blocks: &ContainersAndBlocks,
    limits: PageLimits,
) -> Result<(), AppError> {
    let places: Vec<BlockPlace<'_>> = containers_and_blocks
        .blocks
        .iter()
        .map(|block| BlockPlace {
            id: &block.id,
            container_id: &block.container_id,
            parent_id: &block.parent_id,
            block_type: &block.block_type,
            is_template: block.is_template(),
            diary_date: (block.block_type == BlockType::Entry)
                .then(|| fvoci_model::entry_date(block))
                .flatten(),
        })
        .collect();
    check_places(&containers_and_blocks.containers, &places, limits)
}

/// Same rules as [`check`], operating over lightweight [`BlockPlace`] metadata collected
/// while streaming `container.jsonl` line by line.
pub(super) fn check_places(
    containers: &[Container],
    blocks: &[BlockPlace<'_>],
    limits: PageLimits,
) -> Result<(), AppError> {
    // The first block of an identifier is the one named, as the copy names it.
    let mut placed: HashMap<&str, BlockPlace<'_>> = HashMap::with_capacity(blocks.len());
    let mut on_container: HashMap<&str, Vec<BlockPlace<'_>>> =
        HashMap::with_capacity(containers.len());
    for &block in blocks {
        placed.entry(block.id).or_insert(block);
        on_container
            .entry(block.container_id)
            .or_default()
            .push(block);
    }
    let container_ids: HashSet<&str> = containers
        .iter()
        .map(|container| container.id.as_str())
        .collect();
    for container in containers {
        let mine = on_container
            .remove(container.id.as_str())
            .unwrap_or_default();
        let place = Place {
            container_id: &container.id,
            kind: container.kind,
            placed: &placed,
            containers: &container_ids,
        };
        for &block in &mine {
            place.check(block)?;
        }
        match container.kind {
            ContainerKind::Wiki => check_tree(&container.id, &mine, limits)?,
            ContainerKind::Diary => check_days(&container.id, &mine)?,
            ContainerKind::Course => check_course(&container.id, &mine)?,
            ContainerKind::Board => check_board_cards(&container.id, &mine)?,
            ContainerKind::Journal => check_journal(&container.id, &mine)?,
            ContainerKind::Trip => {}
        }
    }
    // What is on none of the boards is dropped later, unless something leads to it; of a
    // type no write makes, it is refused all the same.
    for block in on_container.into_values().flatten() {
        check_type(block, ContainerKind::Board)?;
    }
    Ok(())
}

/// The refusal of `block` as the store refuses it.
fn refused(block: BlockPlace<'_>, source: BlockError) -> AppError {
    StoreError::InvalidBlock {
        id: block.id.to_owned(),
        source,
    }
    .into()
}

/// The board the blocks are checked on, and the rest of the archive they are checked
/// against.
struct Place<'a> {
    container_id: &'a str,
    kind: ContainerKind,
    /// Every block of the archive by its identifier: the first of an identifier.
    placed: &'a HashMap<&'a str, BlockPlace<'a>>,
    /// The boards of the archive.
    containers: &'a HashSet<&'a str>,
}

impl Place<'_> {
    /// Checks one block of the board: its type, and its parent as a write would find it.
    fn check(&self, block: BlockPlace<'_>) -> Result<(), AppError> {
        check_type(block, self.kind)?;
        // A block directly on its board has no parent; the board is none, and is refused
        // as another board of the archive is.
        let parent_id = block.parent_id;
        if self.kind == ContainerKind::Diary && !parent_id.is_empty() {
            return Err(refused(block, BlockError::EntryBelowBlock));
        }
        if self.kind == ContainerKind::Journal && !parent_id.is_empty() {
            return Err(refused(block, BlockError::JournalEntryBelowBlock));
        }
        if self.kind == ContainerKind::Course
            && *block.block_type == BlockType::Chapter
            && !parent_id.is_empty()
        {
            return Err(refused(block, BlockError::ChapterBelowBlock));
        }
        if self.kind == ContainerKind::Board {
            if *block.block_type == BlockType::Attachment && parent_id.is_empty() {
                return Err(refused(block, BlockError::AttachmentNotOnCard));
            }
            if *block.block_type == BlockType::Card {
                if block.is_template && !parent_id.is_empty() {
                    return Err(refused(block, BlockError::TemplateCardBelowBlock));
                }
                if !parent_id.is_empty() && parent_id == block.id {
                    return Err(refused(block, BlockError::ParentBelowBlock));
                }
            }
        }
        let parent_block = if parent_id.is_empty() {
            None
        } else if let Some(parent) = self.placed.get(parent_id) {
            if parent.container_id != self.container_id {
                return Err(refused(block, BlockError::ParentNotOnContainer));
            }
            Some(*parent)
        } else if self.containers.contains(parent_id)
            || matches!(self.kind, ContainerKind::Wiki | ContainerKind::Course)
        {
            // Another board of the archive, or what a wiki's or course's tree does not have.
            return Err(refused(block, BlockError::ParentNotOnContainer));
        } else {
            // What nothing leads to is dropped: no write is asked of it.
            return Ok(());
        };
        let parent_type = parent_block.map(|parent| parent.block_type);
        // In the store's order: where a page or unit may be, then where a comment may be,
        // then board card parent rules.
        let refusal = match (block.block_type, parent_type) {
            (BlockType::Page, Some(parent)) if *parent != BlockType::Page => {
                Some(BlockError::PageNotBelowPage)
            }
            (BlockType::Unit, Some(parent)) if *parent != BlockType::Chapter => {
                Some(BlockError::UnitParentNotChapter)
            }
            (BlockType::Comment, parent)
                if !parent.copied().is_some_and(BlockType::takes_comments) =>
            {
                Some(BlockError::CommentNotOnCardOrPage)
            }
            (_, Some(BlockType::Comment)) => Some(BlockError::ParentIsComment),
            (BlockType::View, Some(_)) => Some(BlockError::ViewBelowBlock),
            (_, Some(BlockType::View)) => Some(BlockError::ParentIsView),
            (BlockType::Attachment, parent) if parent != Some(&BlockType::Card) => {
                Some(BlockError::AttachmentNotOnCard)
            }
            (_, Some(BlockType::Attachment)) => Some(BlockError::ParentIsAttachment),
            (BlockType::Card, Some(parent)) if *parent != BlockType::Card => {
                Some(BlockError::CardNotBelowCard)
            }
            (BlockType::Card, Some(BlockType::Card))
                if parent_block.is_some_and(|parent| parent.is_template) =>
            {
                Some(BlockError::CardBelowTemplate)
            }
            _ => None,
        };
        refusal.map_or(Ok(()), |source| Err(refused(block, source)))
    }
}

/// Checks that a block is of a type a board of `kind` takes: of a board, what a write of
/// blocks makes and no page, entry, journal entry, unit or chapter; of a wiki or a trip, a
/// page or a comment; of a diary, an entry; of a journal, a journal entry; of a course, a
/// chapter, a unit or a comment.
fn check_type(block: BlockPlace<'_>, kind: ContainerKind) -> Result<(), AppError> {
    let refusal = match (kind, block.block_type) {
        (ContainerKind::Course, BlockType::Unit | BlockType::Chapter | BlockType::Comment)
        | (ContainerKind::Diary, BlockType::Entry)
        | (ContainerKind::Journal, BlockType::JournalEntry) => None,
        (ContainerKind::Course, _) => Some(BlockError::NotUnitOnCourse),
        (ContainerKind::Diary, _) => Some(BlockError::NotEntryOnDiary),
        (ContainerKind::Journal, _) => Some(BlockError::NotJournalEntryOnJournal),
        (ContainerKind::Board | ContainerKind::Wiki, BlockType::Entry) => {
            Some(BlockError::EntryOffDiary)
        }
        (ContainerKind::Board | ContainerKind::Wiki, BlockType::JournalEntry) => {
            Some(BlockError::JournalEntryOffJournal)
        }
        (ContainerKind::Board | ContainerKind::Wiki, BlockType::Unit | BlockType::Chapter) => {
            Some(BlockError::UnitOffCourse)
        }
        (ContainerKind::Board, BlockType::Page) => Some(BlockError::PageOffWiki),
        (ContainerKind::Board, block_type) if !block_type.is_current() => {
            Some(BlockError::TypeNotCurrent)
        }
        (ContainerKind::Wiki | ContainerKind::Trip, BlockType::Page | BlockType::Comment)
        | (ContainerKind::Board, _) => None,
        (ContainerKind::Wiki, _) => Some(BlockError::NotPageOnWiki),
        (ContainerKind::Trip, _) => Some(BlockError::NotNoteOnTrip),
    };
    refusal.map_or(Ok(()), |source| Err(refused(block, source)))
}

/// Checks that the entries of the journal are no more than a journal may hold
/// ([`ENTRIES_PER_JOURNAL`](fvoci_model::journal::ENTRIES_PER_JOURNAL)) and that no
/// identifier is there twice: what the store refuses one entry at a time, said of the
/// archive before anything of it is stored.
fn check_journal(journal_id: &str, blocks: &[BlockPlace<'_>]) -> Result<(), AppError> {
    let limit = fvoci_model::journal::ENTRIES_PER_JOURNAL;
    if blocks.len() > usize::try_from(limit).unwrap_or(usize::MAX) {
        return Err(StoreError::InvalidBlock {
            id: journal_id.to_owned(),
            source: BlockError::TooManyJournalEntries { limit },
        }
        .into());
    }
    let mut ids = HashSet::with_capacity(blocks.len());
    if let Some(twice) = blocks.iter().find(|block| !ids.insert(block.id)) {
        return Err(AppError::bad_request(format_args!(
            "the archive's journal {journal_id} has two blocks of the identifier {}",
            twice.id
        )));
    }
    Ok(())
}

/// Checks that the entries of the diary are no more than a diary may have, and each of
/// a day of its own that an entry may be made on today: what the store refuses one
/// entry at a time and a request for an entry is refused, said of the archive before
/// anything of it is stored. An entry that says no day is the store's to refuse.
fn check_days(diary_id: &str, blocks: &[BlockPlace<'_>]) -> Result<(), AppError> {
    check_days_at(diary_id, blocks, DiaryDate::of_utc_millis(now_millis()))
}

/// Checks diary entry count, future-date reach (at most `ENTRY_DAYS_AHEAD` past
/// `today`), and per-day uniqueness for an archive diary.
fn check_days_at(
    diary_id: &str,
    blocks: &[BlockPlace<'_>],
    today: Option<DiaryDate>,
) -> Result<(), AppError> {
    let limit = fvoci_model::ENTRIES_PER_DIARY;
    if blocks.len() > usize::try_from(limit).unwrap_or(usize::MAX) {
        return Err(StoreError::InvalidBlock {
            id: diary_id.to_owned(),
            source: BlockError::TooManyEntries { limit },
        }
        .into());
    }
    let mut days = HashSet::new();
    for block in blocks {
        let Some(date) = block.diary_date else {
            continue;
        };
        // No export holds such a day: none was ever made.
        if today.is_some_and(|today| !date.is_within_reach_of(today)) {
            return Err(AppError::bad_request(format_args!(
                "the archive's diary {diary_id} has an entry of {date}, a day that is yet to come"
            )));
        }
        if !days.insert(date) {
            // Of the archive, which is wrong in itself: no day of a diary that is
            // there is taken.
            return Err(AppError::bad_request(format_args!(
                "the archive's diary {diary_id} has two entries of {date}: a day has one entry"
            )));
        }
    }
    Ok(())
}

/// Checks that the pages of the wiki are a tree within `limits`: each identifier once,
/// each page reached from the top, no more and no deeper pages than a wiki may have. The
/// parents are those [`Place::check`] took: a page of the wiki, or none.
fn check_tree(
    wiki_id: &str,
    blocks: &[BlockPlace<'_>],
    limits: PageLimits,
) -> Result<(), AppError> {
    let pages: Vec<BlockPlace<'_>> = blocks
        .iter()
        .copied()
        .filter(|block| *block.block_type == BlockType::Page)
        .collect();
    // Of the whole wiki: as a copy of it is refused, naming no member of a request.
    let refused_whole = |source| {
        refused_without_member(StoreError::InvalidBlock {
            id: wiki_id.to_owned(),
            source,
        })
    };
    // Counted before anything is walked: an archive of many pages is refused at once.
    if usize::try_from(limits.pages).is_ok_and(|most| pages.len() > most) {
        return Err(refused_whole(BlockError::TooManyPages {
            limit: limits.pages,
        }));
    }
    let mut ids = HashSet::with_capacity(blocks.len());
    if let Some(twice) = blocks.iter().find(|block| !ids.insert(block.id)) {
        return Err(AppError::bad_request(format_args!(
            "the archive's wiki {wiki_id} has two blocks of the identifier {}",
            twice.id
        )));
    }
    let tree: PageTree = pages
        .iter()
        .map(|page| PageNode {
            id: page.id.to_owned(),
            parent_id: page.parent_id.to_owned(),
            ..PageNode::default()
        })
        .collect();
    // A page that the top does not lead to is below itself, or below one that is.
    let mut reached: HashSet<&str> = HashSet::with_capacity(tree.len());
    for top in tree.siblings("", "") {
        reached.extend(tree.below(&top.id));
    }
    if let Some(&looped) = pages.iter().find(|page| !reached.contains(page.id)) {
        return Err(refused(looped, BlockError::ParentBelowBlock));
    }
    tree.check_whole(limits).map_err(refused_whole)
}

/// Checks that the cards of a board in an archive have unique identifiers, no parent
/// cycles, stay within [`MAX_CARD_DEPTH`] levels, and are at most [`CARDS_PER_BOARD`]
/// that are no templates.
fn check_board_cards(board_id: &str, blocks: &[BlockPlace<'_>]) -> Result<(), AppError> {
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
fn check_course(course_id: &str, blocks: &[BlockPlace<'_>]) -> Result<(), AppError> {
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

#[cfg(test)]
#[path = "places_tests.rs"]
mod tests;
