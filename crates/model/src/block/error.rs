//! Why a [`Block`](super::Block) is refused before it is stored.

use thiserror::Error;

use super::BlockType;
use crate::card_property::CardPropertyError;
use crate::relation::RelationError;
use crate::view_fields::ViewFieldsError;

/// Reasons a [`Block`](super::Block) is rejected before it is stored.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BlockError {
    /// The block names no board.
    #[error("the block names no board")]
    EmptyContainerId,
    /// The block's parent is not a block of the block's board.
    #[error("the parent is not a block of the board")]
    ParentNotOnContainer,
    /// The block's new parent is the block itself or a block below it.
    #[error("the parent is the block itself or below it")]
    ParentBelowBlock,
    /// A comment that is new, newly a comment or moved is not below a card, a page or a
    /// unit of its container ([`BlockType::takes_comments`]).
    #[error(
        "the parent of a comment is a card of the board, a page of the wiki or a unit of the course"
    )]
    CommentNotOnCardOrPage,
    /// A block that is new or moved is below a comment: a comment has no blocks below
    /// it.
    #[error("a comment is the parent of no block")]
    ParentIsComment,
    /// A write attempts to change the type of an existing block.
    #[error("a block's type does not change")]
    TypeChanges,
    /// The title is longer than [`BLOCK_TITLE_MAX_CHARS`](super::BLOCK_TITLE_MAX_CHARS).
    #[error("block title size limit exceeded")]
    TitleSizeLimitExceeded,
    /// The serialized fields are longer than the limit of the block's type
    /// ([`BlockType::fields_max_chars`]).
    #[error("block fields size limit exceeded")]
    FieldsSizeLimitExceeded,
    /// A new block, or a patch, gives a type that no new block has
    /// ([`BlockType::is_current`]); see [`BlockError::type_not_current`].
    #[error(
        "a block is a `card`, a `view`, a `comment` or an `attachment`: a card's content is its body"
    )]
    TypeNotCurrent,
    /// The `properties` among the fields are not well-formed card property values.
    #[error(transparent)]
    InvalidCardProperties(#[from] CardPropertyError),
    /// A card relation value names what it may not name
    /// ([`crate::check_relation_value`]), or a block that is no card of the board.
    #[error(transparent)]
    InvalidRelation(#[from] RelationError),
    /// A block that is no card, comment, page, entry or unit has a body.
    #[error("only a card, a comment, a page, an entry or a unit has a body")]
    BodyNotAllowed,
    /// An image or a file block of the body that the write makes the block show newly
    /// names no file that the block's board or wiki has when the write is stored.
    #[error("an image or a file block of the body names no file of its board or wiki")]
    BodyFileNotOfContainer,
    /// A comment's body has a file block: files go in the body of a card or a page.
    #[error("a comment's body has no file block")]
    FileBlockInComment,
    /// A comment's body has a transclusion: a card, a page or a unit is shown whole in
    /// the body of one, and named in a comment by a reference.
    #[error("a comment's body shows no card, page or unit whole")]
    TransclusionInComment,
    /// A comment's body has a synced block.
    #[error("a comment's body cannot embed a synced block")]
    SyncedBlockInComment,
    /// A comment's body has an inline action button.
    #[error("a comment's body cannot embed an action button")]
    ActionButtonInComment,
    /// The body of a comment or a diary entry has a board view: a board view goes in the
    /// body of a card, a page or a unit ([`BlockType::shows_board_views`]).
    #[error("only the body of a card, a page or a unit shows a board view")]
    BoardViewNotAllowed,
    /// The body of a diary entry has a synced block or an action button: those go in the
    /// body of a card, a page or a unit, as a board view does.
    #[error("only the body of a card, a page or a unit embeds a synced block or a button")]
    EmbedNotAllowed,
    /// The serialized body exceeds [`crate::BODY_MAX_BYTES`].
    #[error("{}", crate::BodyError::TooLarge)]
    BodyTooLarge,
    /// The title holds U+0000, which PostgreSQL cannot store in text.
    #[error("the title holds the character U+0000")]
    NulInTitle,
    /// A field's name or a text in its value holds U+0000, which PostgreSQL cannot store
    /// in `jsonb`.
    #[error("a field holds the character U+0000")]
    NulInFields,
    /// A field of a card has a value of the wrong kind: `icon` a string, `isTemplate` a
    /// boolean (or either `null`).
    #[error("the field {field} of a card must be {expected}")]
    InvalidCardField {
        /// The field, by its name in the JSON: `icon` or `isTemplate`.
        field: &'static str,
        /// What its value must be.
        expected: &'static str,
    },
    /// A field of a page has a value of the wrong kind: `icon` a string, `order` an
    /// order ([`crate::order_between`]), or either `null`.
    #[error("the field {field} of a page must be {expected}")]
    InvalidPageField {
        /// The field, by its name in the JSON: `icon` or `order`.
        field: &'static str,
        /// What its value must be.
        expected: &'static str,
    },
    /// A write of blocks gives the type of a page, as the type of a new block or of a
    /// patch: see [`BlockError::type_not_current`].
    #[error("a page is made and changed by the operations of pages")]
    PageByBlocks,
    /// A page is stored on a board: a page is a block of a wiki.
    #[error("a page is a block of a wiki, not of a board")]
    PageOffWiki,
    /// A block that is no page is stored on a wiki, and no comment on a page of it: a
    /// wiki has pages and the comments on them only.
    #[error("the blocks of a wiki are pages and the comments on them")]
    NotPageOnWiki,
    /// The parent of a page is no page: a page is at the top of its wiki or below a
    /// page of it.
    #[error("the parent of a page is a page of its wiki")]
    PageNotBelowPage,
    /// The page a new page is to go right after is no page of the same parent.
    #[error("the page to go after is no page of the same parent")]
    AfterNotSibling,
    /// A page would be deeper in its wiki than the limit: a page at the top is at
    /// depth 1 ([`crate::PageLimits`]).
    #[error("the page would be deeper in its wiki than {limit}")]
    PageTooDeep {
        /// The deepest a page may be.
        limit: u32,
    },
    /// The wiki would have more pages than it may, those in the trash not counted.
    #[error("the wiki would have more than {limit} pages")]
    TooManyPages {
        /// The most pages the wiki may have.
        limit: u32,
    },
    /// A field of an entry is missing or has a value it may not have: `date` a day
    /// ([`crate::DiaryDate`]), `mood` a mood ([`crate::Mood`]), `weather` and `place`
    /// short texts, and the title the day as `date` has it.
    #[error("the field {field} of an entry must be {expected}")]
    InvalidEntryField {
        /// The field, by its name in the JSON: `date`, `mood`, `weather`, `place` or
        /// `title`.
        field: &'static str,
        /// What its value must be.
        expected: &'static str,
    },
    /// A write of blocks gives the type of an entry, as the type of a new block or of a
    /// patch: see [`BlockError::type_not_current`].
    #[error("an entry is made and changed by the operations of diaries")]
    EntryByBlocks,
    /// An entry is stored on a board or a wiki: an entry is a block of a diary.
    #[error("an entry is a block of a diary")]
    EntryOffDiary,
    /// A block that is no entry is stored on a diary: a diary has its entries only.
    #[error("the blocks of a diary are its entries")]
    NotEntryOnDiary,
    /// A block that is no note, nor a comment on one, is stored on a trip: a trip's
    /// blocks are its notes (pages at its top) and the comments on them.
    #[error("the blocks of a trip are its notes and the comments on them")]
    NotNoteOnTrip,
    /// A note of a trip is stored below a block: a trip's notes are at its top.
    #[error("a note of a trip is below no block")]
    NoteBelowBlock,
    /// A field of a trip's note is missing or has a value it may not have: its section
    /// (`tripSectionKind`) and the day of a day's note (`dayDate`).
    #[error("the field {field} of a note must be {expected}")]
    InvalidNoteField {
        /// The field, by its name in the JSON.
        field: &'static str,
        /// What its value must be.
        expected: &'static str,
    },
    /// An entry is stored below a block: an entry is directly on its diary.
    #[error("an entry is below no block")]
    EntryBelowBlock,
    /// An entry is stored with another day than it was made with.
    #[error("the day of an entry does not change")]
    EntryDateChanges,
    /// An entry is stored, or comes back from the trash, on a day of its diary that has
    /// an entry: a diary has one entry a day.
    #[error("the diary has an entry of {date} already: a day has one entry")]
    DayTaken {
        /// The day, as an entry has it.
        date: String,
    },
    /// The diary would have more entries than it may, those in the trash not counted.
    #[error("the diary would have more than {limit} entries")]
    TooManyEntries {
        /// The most entries the diary may have.
        limit: u32,
    },
    /// A field of a journal entry is missing or has a value it may not have.
    #[error("the field {field} of a journal entry must be {expected}")]
    InvalidJournalEntryField {
        /// The field, by its name in the JSON.
        field: &'static str,
        /// What its value must be.
        expected: &'static str,
    },
    /// A write of blocks gives the type of a journal entry: see
    /// [`BlockError::type_not_current`].
    #[error("a journal entry is made and changed by the operations of journals")]
    JournalEntryByBlocks,
    /// A journal entry is stored on a container that is no journal.
    #[error("a journal entry is a block of a journal")]
    JournalEntryOffJournal,
    /// A block that is no journal entry is stored on a journal.
    #[error("the blocks of a journal are its entries")]
    NotJournalEntryOnJournal,
    /// A journal entry is stored below another block: a journal entry is directly on its journal.
    #[error("a journal entry is below no block")]
    JournalEntryBelowBlock,
    /// The journal would have more entries than it may, those in the trash not counted.
    #[error("the journal would have more than {limit} entries")]
    TooManyJournalEntries {
        /// The most entries the journal may have.
        limit: u32,
    },
    /// A field of a unit or chapter has a value of the wrong kind: `order` must be an
    /// order ([`crate::order_between`]) or `null`.
    #[error("the field {field} of a unit must be {expected}")]
    InvalidUnitField {
        /// The field, by its name in the JSON: `order`.
        field: &'static str,
        /// What its value must be.
        expected: &'static str,
    },
    /// A write of blocks gives the type of a unit or chapter: see
    /// [`BlockError::type_not_current`].
    #[error("a unit or a chapter is made and changed by the operations of courses")]
    UnitByBlocks,
    /// A unit or chapter is stored on a container that is no course.
    #[error("a unit or a chapter is a block of a course")]
    UnitOffCourse,
    /// A block that is neither a chapter, a unit nor a comment on a unit is stored on a
    /// course.
    #[error("the blocks of a course are its chapters, its units and the comments on its units")]
    NotUnitOnCourse,
    /// A unit is stored below a block that is no chapter of its course.
    #[error("the parent of a unit is a chapter of its course")]
    UnitParentNotChapter,
    /// A chapter is stored below another block: a chapter sits only at the top of its
    /// course.
    #[error("a chapter is below no block")]
    ChapterBelowBlock,
    /// The course would have more units than it may, those in the trash not counted.
    #[error("the course would have more than {limit} units")]
    TooManyUnits {
        /// The most units the course may have.
        limit: u32,
    },
    /// The board would have more cards than it may ([`crate::CARDS_PER_BOARD`]): its
    /// cards that are no templates, those in the trash not counted.
    #[error("the board would have more than {limit} cards")]
    TooManyCards {
        /// The most cards the board may have.
        limit: u32,
    },
    /// The parent of a card is no ordinary card of its board.
    #[error("the parent of a card is a card of its board")]
    CardNotBelowCard,
    /// A card is placed below a template card.
    #[error("a card template cannot be the parent of a card")]
    CardBelowTemplate,
    /// A template card is given a parent card.
    #[error("a card template cannot have a parent card")]
    TemplateCardBelowBlock,
    /// A card that has sub-cards is turned into a template card.
    #[error("a card with sub-cards cannot become a template")]
    TemplateCardHasChildren,
    /// A card is to repeat on a board without a rule of done or a named due date property.
    #[error("a card repeats on a board with a rule of done and a named due date property")]
    RecurrenceNeedsBoardRules,
    /// A card, or a sub-card below it, would be deeper on its board than the limit.
    #[error("the card would be deeper on its board than {limit}")]
    CardTooDeep {
        /// The deepest a card may be.
        limit: u32,
    },
    /// The course would have more chapters than it may, those in the trash not counted.
    #[error("the course would have more than {limit} chapters")]
    TooManyChapters {
        /// The most chapters the course may have.
        limit: u32,
    },
    /// A view block carries an unknown or malformed member in `fields`.
    #[error(transparent)]
    InvalidViewField(#[from] ViewFieldsError),
    /// A view block is placed below another block instead of at the top of its board.
    #[error("a view is below no block")]
    ViewBelowBlock,
    /// Another block is placed below a view block.
    #[error("a view is the parent of no block")]
    ParentIsView,
    /// An attachment block is placed on a board without a live card parent.
    #[error("the parent of an attachment is a card of its board")]
    AttachmentNotOnCard,
    /// Another block is placed below an attachment block.
    #[error("an attachment is the parent of no block")]
    ParentIsAttachment,
    /// An attachment's title is neither empty nor a name of a file as it is kept
    /// ([`crate::CleanFilename`]): it is the name of its file.
    #[error(
        "an attachment's title is the name of its file: one segment, composed (NFC), of at \
         most 255 bytes, without what shows nothing or turns the text around"
    )]
    AttachmentTitleNotAName,
}

impl BlockError {
    /// The refusal of `block_type` as the type of a new block or of a patch.
    #[must_use]
    pub fn type_not_current(block_type: &BlockType) -> Self {
        match block_type {
            BlockType::Page => Self::PageByBlocks,
            BlockType::Entry => Self::EntryByBlocks,
            BlockType::Unit | BlockType::Chapter => Self::UnitByBlocks,
            BlockType::JournalEntry => Self::JournalEntryByBlocks,
            _ => Self::TypeNotCurrent,
        }
    }
}
