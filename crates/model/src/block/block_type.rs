//! The type of a [`Block`](super::Block): [`BlockType`] and [`ParseBlockTypeError`].

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{BLOCK_FIELDS_MAX_CHARS, BlockError, CARD_FIELDS_MAX_CHARS};
use crate::body::Body;

/// The type of a block.
///
/// A block of a board is `card`, `view`, `comment` or `attachment`, a wiki has `page`
/// and `comment`, a diary has `entry`, a course has `chapter`, `unit` and `comment`,
/// and a journal has `journal_entry`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum BlockType {
    /// A card of a board, with the values of its properties and a body.
    #[default]
    Card,
    /// A board view.
    View,
    /// A comment on a card, a page or a unit.
    Comment,
    /// A file attachment on a card.
    Attachment,
    /// A page of a wiki.
    Page,
    /// The entry of a day of a diary.
    Entry,
    /// A unit of a course.
    Unit,
    /// A chapter of a course: a title-only heading at the top of the course with no body
    /// and no room.
    Chapter,
    /// An entry of a journal ([`crate::journal::JournalEntry`]).
    #[serde(rename = "journal_entry")]
    JournalEntry,
}

impl BlockType {
    /// Every block type, in contract order.
    pub const ALL: [Self; 9] = [
        Self::Card,
        Self::View,
        Self::Comment,
        Self::Attachment,
        Self::Page,
        Self::Entry,
        Self::Unit,
        Self::Chapter,
        Self::JournalEntry,
    ];

    /// The wire words in the order of [`Self::ALL`].
    pub const WORDS: &[&str] = &[
        "card",
        "view",
        "comment",
        "attachment",
        "page",
        "entry",
        "unit",
        "chapter",
        "journal_entry",
    ];

    /// The types whose body is edited together, in a room of the block's own: a card,
    /// a page, an entry, a unit and a journal entry.
    pub const WITH_ROOM: [Self; 5] = [
        Self::Card,
        Self::Page,
        Self::Entry,
        Self::Unit,
        Self::JournalEntry,
    ];

    /// Returns `true` for the types that may have a body.
    #[must_use]
    pub const fn has_body(self) -> bool {
        matches!(
            self,
            Self::Card | Self::Comment | Self::Page | Self::Entry | Self::Unit | Self::JournalEntry
        )
    }

    /// Checks that a block of this type may have `body`.
    ///
    /// # Errors
    ///
    /// Returns [`BlockError::BodyNotAllowed`], [`BlockError::FileBlockInComment`],
    /// [`BlockError::BoardViewNotAllowed`], or [`BlockError::BodyTooLarge`].
    pub fn check_body(self, body: Option<&Body>) -> Result<(), BlockError> {
        let Some(body) = body else {
            return Ok(());
        };
        if !self.has_body() {
            return Err(BlockError::BodyNotAllowed);
        }
        if self == Self::Comment && body.has_file_blocks() {
            return Err(BlockError::FileBlockInComment);
        }
        if !self.shows_board_views() && body.has_board_views() {
            return Err(BlockError::BoardViewNotAllowed);
        }
        body.check_size().map_err(|_| BlockError::BodyTooLarge)
    }

    /// Returns `true` for the types whose body may show a board view: a card, a page,
    /// a unit and a journal entry.
    #[must_use]
    pub const fn shows_board_views(self) -> bool {
        matches!(
            self,
            Self::Card | Self::Page | Self::Unit | Self::JournalEntry
        )
    }

    /// Returns `true` for the types a comment may be on: a card of a board, a page of
    /// a wiki and a unit of a course.
    #[must_use]
    pub const fn takes_comments(self) -> bool {
        matches!(self, Self::Card | Self::Page | Self::Unit)
    }

    /// Returns `true` for the types whose body has a room ([`Self::WITH_ROOM`]).
    #[must_use]
    pub fn has_room(self) -> bool {
        Self::WITH_ROOM.contains(&self)
    }

    /// Returns `true` for the types a block may be given by a write of blocks: a card,
    /// a view, a comment and an attachment.
    #[must_use]
    pub const fn is_current(self) -> bool {
        matches!(
            self,
            Self::Card | Self::View | Self::Comment | Self::Attachment
        )
    }

    /// Returns the maximum number of characters in the serialized `fields` of a block
    /// of this type.
    #[must_use]
    pub const fn fields_max_chars(self) -> usize {
        match self {
            Self::Card
            | Self::Comment
            | Self::Attachment
            | Self::Page
            | Self::Entry
            | Self::Unit
            | Self::Chapter
            | Self::JournalEntry => CARD_FIELDS_MAX_CHARS,
            Self::View => BLOCK_FIELDS_MAX_CHARS,
        }
    }

    /// Returns the wire and database form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::View => "view",
            Self::Comment => "comment",
            Self::Attachment => "attachment",
            Self::Page => "page",
            Self::Entry => "entry",
            Self::Unit => "unit",
            Self::Chapter => "chapter",
            Self::JournalEntry => "journal_entry",
        }
    }

    /// Maps an exact wire string to a known type, if it is one.
    fn known(name: &str) -> Option<Self> {
        Some(match name {
            "card" => Self::Card,
            "view" => Self::View,
            "comment" => Self::Comment,
            "attachment" => Self::Attachment,
            "page" => Self::Page,
            "entry" => Self::Entry,
            "unit" => Self::Unit,
            "chapter" => Self::Chapter,
            "journal_entry" => Self::JournalEntry,
            _ => return None,
        })
    }
}

impl fmt::Display for BlockType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a string names no block type the server recognizes. It does not
/// say the string: that is whatever a client wrote.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("the text names no block type")]
pub struct ParseBlockTypeError(());

impl FromStr for BlockType {
    type Err = ParseBlockTypeError;

    /// Parses one of the known block types, written exactly as [`BlockType::as_str`]
    /// writes it: `Card` is no type.
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::known(name).ok_or(ParseBlockTypeError(()))
    }
}
