//! What a creation of containers is given: the containers, their blocks whole or streamed in
//! batches, and what is recorded and settled with them.

use std::convert::Infallible;

use fvoci_model::{
    Block, Container, ContainerMember, ContainersAndBlocks, FileRecord, ValidatedCourseSchedule,
};
use tokio::sync::mpsc::Receiver;

#[cfg(doc)]
use crate::Store;
use crate::blocks::BlockCreators;
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::loose_objects::BlobAccounting;

/// Message sent from a streaming block producer into [`Store::create_containers`].
/// If the channel closes without [`StreamBatch::Done`], the transaction rolls back with
/// [`StreamCreateError::Incomplete`].
#[derive(Debug)]
pub enum StreamBatch<E> {
    /// A batch of blocks to validate and insert in this transaction.
    Batch(Vec<fvoci_model::Block>),
    /// Clean end-of-stream marker allowing the transaction to commit.
    Done,
    /// Producer failure; causes an immediate rollback and returns [`StreamCreateError::Producer`].
    Err(E),
}

/// Failure returned by [`Store::create_containers`].
#[derive(Debug, thiserror::Error)]
pub enum StreamCreateError<E> {
    /// The database transaction or block validation failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The caller's batch producer returned an error; the transaction was rolled back.
    #[error("{0}")]
    Producer(E),
    /// The producer channel closed before sending [`StreamBatch::Done`].
    #[error("block stream ended before signaling completion")]
    Incomplete,
}

pub(crate) enum StreamAbort<E> {
    Producer(E),
    Incomplete,
}

/// Boards and what is made with them in one transaction ([`Store::create_containers`]).
#[derive(Debug)]
#[must_use = "nothing is made until it is given to `Store::create_containers`"]
pub struct NewContainers<'a, E = Infallible> {
    pub(super) containers: &'a mut [Container],
    pub(super) blocks: NewBlocks<'a, E>,
    pub(super) body_files: NewBodyFiles,
    pub(super) files: &'a [FileRecord],
    pub(super) blobs: BlobAccounting,
    pub(super) settlement: Option<crate::SettleReservation<'a>>,
    pub(super) creator: Creator,
    pub(super) block_creators: BlockCreators,
    pub(super) members: &'a [ContainerMember],
    pub(super) schedules: &'a [(usize, ValidatedCourseSchedule)],
    pub(super) new_cards: &'a mut [Block],
}

#[derive(Debug)]
pub(crate) enum NewBlocks<'a, E> {
    /// All at once, parents first wherever in the list they are.
    Whole(&'a mut Vec<Block>),
    /// Streaming batches from a producer, all stamped with one creation timestamp.
    Streamed(Receiver<StreamBatch<E>>),
}

/// Who is made a member of the boards of [`NewContainers`] besides those it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Creator {
    /// The creator of each board (its `created_by`) is made its administrator, and
    /// must work in its workspace.
    Admin,
    /// Nobody: for boards that are nobody's, such as the built-in templates.
    Nobody,
}

impl<'a> NewContainers<'a> {
    /// The boards and the blocks of `made`, both left as they were stored.
    pub fn whole(made: &'a mut ContainersAndBlocks) -> Self {
        let ContainersAndBlocks { containers, blocks } = made;
        Self::of(containers, NewBlocks::Whole(blocks))
    }
}

impl<'a, E> NewContainers<'a, E> {
    /// The boards `containers`, left as they were stored, with the blocks `batches`
    /// brings.
    pub fn streamed(containers: &'a mut [Container], batches: Receiver<StreamBatch<E>>) -> Self {
        Self::of(containers, NewBlocks::Streamed(batches))
    }

    fn of(containers: &'a mut [Container], blocks: NewBlocks<'a, E>) -> Self {
        Self {
            containers,
            blocks,
            body_files: NewBodyFiles::Recorded,
            files: &[],
            blobs: BlobAccounting::IncrementNew,
            settlement: None,
            creator: Creator::Admin,
            block_creators: BlockCreators::Caller,
            members: &[],
            schedules: &[],
            new_cards: &mut [],
        }
    }

    /// Asks the files the blocks' bodies name as `body_files` says.
    pub fn body_files(mut self, body_files: NewBodyFiles) -> Self {
        self.body_files = body_files;
        self
    }

    /// Records `files`, whose objects were written at places marked with [`Store::mark_writing`].
    pub fn recording(mut self, files: &'a [FileRecord]) -> Self {
        self.files = files;
        self
    }

    /// Records `files` whose blobs an import staged (`StreamingBlobSink::finish_staged`).
    pub fn recording_committed_blobs(mut self, files: &'a [FileRecord]) -> Self {
        (self.files, self.blobs) = (files, BlobAccounting::Staged);
        self
    }

    /// Atomically settles an active storage reservation inside the commit transaction.
    pub fn settling(mut self, settlement: Option<crate::SettleReservation<'a>>) -> Self {
        self.settlement = settlement;
        self
    }

    /// Makes members of the boards as `creator` says.
    pub fn creator(mut self, creator: Creator) -> Self {
        self.creator = creator;
        self
    }

    /// Preserves non-empty pre-validated `block.created_by` IDs on newly inserted blocks.
    pub fn preserving_block_creators(mut self) -> Self {
        self.block_creators = BlockCreators::Prevalidated;
        self
    }

    /// Adds `members` too, each one that is not a member already.
    pub fn with_members(mut self, members: &'a [ContainerMember]) -> Self {
        self.members = members;
        self
    }

    /// Stores each schedule of `schedules` for the course at its index of the boards.
    pub fn with_schedules(mut self, schedules: &'a [(usize, ValidatedCourseSchedule)]) -> Self {
        self.schedules = schedules;
        self
    }

    /// Stores `cards` too, after the blocks: new ordinary cards at the top of one of the
    /// boards, all at once (in a few statements for them all), each placed after the
    /// one before it in the order given (a place it came with is not kept), and left as
    /// it is stored.
    pub fn with_new_cards(mut self, cards: &'a mut [Block]) -> Self {
        self.new_cards = cards;
        self
    }
}

impl From<StreamCreateError<Infallible>> for StoreError {
    /// The error of a write of boards whose producer cannot fail: the store's, or that
    /// its stream ended before its end, which rolled the transaction back as
    /// [`StoreError::NoRows`].
    fn from(error: StreamCreateError<Infallible>) -> Self {
        match error {
            StreamCreateError::Store(error) => error,
            StreamCreateError::Producer(never) => match never {},
            StreamCreateError::Incomplete => Self::NoRows,
        }
    }
}
