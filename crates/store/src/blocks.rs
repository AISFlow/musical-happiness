//! The blocks that exist: cards, views, comments and what is on a card.
//!
//! A block is its board's, and below the top level its parent's, which is a block of the
//! same board. Deleting moves a block to the trash and restoring brings it back; both
//! are in [`crate::trash`]. Lists come oldest first, by creation time and then by
//! identifier.

use std::collections::HashSet;
use std::num::NonZeroU32;

use fvoci_model::{BODY_VERSION, Block, BlockPatch, BlockType, Body, BodySummary};

use crate::block_derived::{self, Before};
use crate::body_versions::{self, BodyWrite};
use crate::card_hierarchy;
use crate::card_numbers;
use crate::card_room::{self, CardRooms};
use crate::card_values;
use crate::comment_versions;
#[cfg(test)]
use crate::comment_versions::EDITED_AT_COLUMN;
use crate::containers;
use crate::db::{Id, OptId, Param, Scope, Sql};
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::{self, Telling};

/// The name of every block column, in the order rows are read and written.
pub(crate) const BLOCK_COLUMNS: &str = "id, parent_id, created_by, modified_by, type, title, \
                             fields, created_at, updated_at, container_id, number, body";

/// The column of a block read with [`BLOCK_COLUMNS`] + [`crate::comment_versions::EDITED_AT_COLUMN`]
/// that says when its body was last changed.
const EDITED_AT: usize = 12;

/// The columns that [`BLOCK_COLUMNS`] does not read: what is worked out from the body
/// when it is stored.
const BODY_SUMMARY_COLUMNS: &str =
    "body_version, body_text, body_tasks_total, body_tasks_done, body_first_image";

/// The columns of a listed block: [`BLOCK_COLUMNS`] with no body, and what a list says
/// about the body in its place.
const LISTED_BLOCK_COLUMNS: &str = "id, parent_id, created_by, modified_by, type, title, \
                             fields, created_at, updated_at, container_id, number, NULL, \
                             body IS NOT NULL, body_tasks_total, body_tasks_done";

/// When the last comment on `blocks.id` was posted (`NULL` for none), read after
/// [`LISTED_BLOCK_COLUMNS`] at [`LISTED_LAST_COMMENT_AT`] and by [`crate::Store::get_last_comment_at`].
pub(crate) const LAST_COMMENT_AT_COLUMN: &str = "(SELECT MAX(c.created_at) FROM blocks c \
                                      WHERE c.parent_id = blocks.id AND c.type = 'comment')";

const LISTED_HAS_BODY: usize = 12;
const LISTED_TASKS_TOTAL: usize = 13;
const LISTED_TASKS_DONE: usize = 14;
const LISTED_LAST_COMMENT_AT: usize = 15;
/// Plain-text prefix and first image file ID worked out at write time for list previews.
const PREVIEW_COLUMNS: &str = "SUBSTR(body_text, 1, 201), body_first_image";
const LISTED_BODY_TEXT: usize = 16;
const LISTED_FIRST_IMAGE: usize = 17;

/// The order of every list of blocks.
pub(crate) const OLDEST_FIRST: &str = " ORDER BY created_at, id";

/// The non-diary titled document block types: the list of the partial index
/// `blocks_container_titled_updated_at_idx` in `0001_baseline.sql`.
pub(crate) const TITLED_BLOCK_TYPES_SQL: &str = "('card', 'page', 'unit', 'journal_entry')";

/// Every block type whose body is a collaborative rich-text document
/// ([`fvoci_model::BlockType::WITH_ROOM`]).
pub(crate) const DOCUMENT_BLOCK_TYPES_SQL: &str =
    "('card', 'page', 'entry', 'unit', 'journal_entry')";

/// Which blocks [`crate::Store::get_blocks`] returns. Unset members do not filter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockFilter {
    /// Only blocks of this board.
    pub container_id: Option<String>,
    /// Only blocks with this parent.
    pub parent_id: Option<String>,
    /// Only blocks of this type.
    pub block_type: Option<BlockType>,
    /// Only one page of the result.
    pub paging: Option<Paging>,
}

impl BlockFilter {
    /// All blocks of a board.
    pub fn container(container_id: &str) -> Self {
        Self {
            container_id: Some(container_id.to_owned()),
            ..Self::default()
        }
    }

    /// Narrows the filter to blocks with the given parent.
    #[must_use]
    pub fn with_parent(mut self, parent_id: &str) -> Self {
        self.parent_id = Some(parent_id.to_owned());
        self
    }

    /// Narrows the filter to blocks of the given type.
    #[must_use]
    pub fn with_type(mut self, block_type: BlockType) -> Self {
        self.block_type = Some(block_type);
        self
    }
}

/// One page of a result. A read of every record takes no page (`Option<Paging>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paging {
    /// The zero-based page number.
    pub page: u32,
    /// The number of records per page.
    pub per_page: NonZeroU32,
}

impl Paging {
    /// How many records come before the page; at most `i64::MAX`, past every record.
    #[must_use]
    pub fn offset(self) -> i64 {
        i64::from(self.page).saturating_mul(i64::from(self.per_page.get()))
    }
}

/// The titles a copy of a board or a wiki is given, in the language of whoever asked
/// for it. The store has no words of its own: the caller brings them.
#[derive(Debug, Clone, Copy)]
pub struct CopyTitles {
    /// The title of a copy of the same kind as the source, built from the source title.
    pub copy_of: fn(&str) -> String,
    /// The title of a template made from a board.
    pub new_template: &'static str,
}

/// What a copy of a board changes relative to the source board. The store
/// knows neither what a caller keeps among a board's properties nor what day it is: the
/// caller brings both. The default changes nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct CopyChanges<'c> {
    /// The names of the board's own properties that the copy is made without.
    pub without_properties: &'c [&'c str],
    /// How many days later than the source dates the copy's dates are: the date values of
    /// its cards and the days its views filter dates by. Earlier for a negative number.
    pub days_later: i64,
}

/// A block as a list gives it: without its body, with what the list says about it.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedBlock {
    /// The block, without its body.
    pub block: Block,
    /// What the list says about the body.
    pub summary: BodySummary,
    /// When the block's last comment was posted; zero if it has none.
    pub last_comment_at: i64,
    /// What a preview shows of the body, if the list was asked for previews.
    pub preview: Option<BodyPreview>,
}

/// What a list asked for previews reads of a block's body.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BodyPreview {
    /// The beginning of the body's plain text, as it is searched (a line per paragraph):
    /// its first 201 characters.
    pub text: String,
    /// The stored name of the file of the body's first image, if it has one.
    pub first_image: Option<String>,
}

/// Whether a list of blocks reads what previews show of their bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Previews {
    /// It does not.
    Without,
    /// It reads the plain text and the first image of each body.
    With,
}

/// How a block is written, beyond what it is and by whom.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Written<'a> {
    /// How the files its body names newly are asked for.
    pub(crate) new_files: NewBodyFiles,
    /// What the write is for the versions kept of a card's body.
    pub(crate) body_write: BodyWrite<'a>,
    /// Who is told of whom it newly names.
    pub(crate) telling: Telling,
}

mod insert;
mod last_comments;
mod listed;
mod new_cards;
mod previews;
mod read;
mod renumbering;
mod write;

use insert::insert_block_inner;
pub(crate) use insert::{insert_block, insert_block_among, insert_block_at};
pub(crate) use new_cards::{insert_new_cards, store_new_cards};
use read::listed_block_from_row;
pub(crate) use read::{
    block_from_row, block_type_column, fetch_blocks, find_block, find_container_id,
    find_container_ids, get_block, get_blocks, listed_blocks, select_blocks,
};
pub(crate) use write::{
    BlockCreators, insert_block_row, insert_blocks, parents_first, patch_block, patch_block_naming,
    patched, store_blocks, stream_block_batches,
};
use write::{BodyColumns, push_body};

#[cfg(test)]
mod tests;
