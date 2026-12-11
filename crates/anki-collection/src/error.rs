//! Why a collection was not read: the file's fault, a limit, or the child's.

use std::io;
use std::num::NonZeroU64;
use std::time::Duration;

use fvoci_confine::Death;
use thiserror::Error;

/// Why [`crate::Reader::read`] gave no collection.
#[derive(Debug, Error)]
pub enum ReadError {
    /// The collection is larger than [`crate::Limits::collection_bytes`]; no child was
    /// started.
    #[error("the deck's collection has {bytes} bytes, over the limit of {limit}")]
    TooLarge {
        /// How large the collection is.
        bytes: u64,
        /// The limit it is over.
        limit: NonZeroU64,
    },
    /// The deck has more cards or notes than [`crate::Limits::cards`]: as many as the
    /// child counted before it stopped.
    #[error("the deck has more than {limit} cards or notes ({counted})")]
    TooManyCards {
        /// As many as were counted.
        counted: u64,
        /// The limit.
        limit: u32,
    },
    /// The file is not a collection Anki writes: the detail says how.
    #[error("the deck's collection is not an Anki collection: {0}")]
    NotAnki(String),
    /// The collection could not be read: SQLite's error, or the collection is damaged.
    #[error("the deck's collection could not be read: {0}")]
    Unreadable(String),
    /// The child did not answer before the deadline and was killed, or the deadline came
    /// before one was started.
    #[error("the deck's collection was not read within {0:?}")]
    TimedOut(Duration),
    /// The memory the readers' children may take together ([`crate::MemoryBudget`]) had
    /// no room for this one's address space before the deadline: no child was started.
    #[error("the readers of files take all the memory they may; try again later")]
    Busy,
    /// The child ended before it answered: its file made it use up its CPU time or its
    /// memory, or worse.
    #[error("the deck's collection could not be read: its reader ended ({0})")]
    Killed(Death),
    /// No child could be started (none fits in the whole of the memory the children may
    /// take, among the reasons), or the child that [`crate::Reader::confinement`] asked
    /// could not confine itself: a fault of the machine or its configuration, not of the
    /// file. A child reading a collection that refuses it says so of the file
    /// ([`ReadError::Unreadable`]): once it holds the file, what it says is the file's.
    /// The collection is not read unconfined.
    #[error("the reader of Anki decks is unavailable: {0}")]
    Unavailable(#[source] io::Error),
    /// The child wrote what the protocol does not allow; it was killed.
    #[error("the reader of Anki decks broke its protocol: {0}")]
    Protocol(ProtocolError),
}

/// How a child broke the protocol.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProtocolError {
    /// It wrote more than an answer within the limits can hold.
    #[error("it wrote more than {bound} bytes")]
    TooLong {
        /// The most bytes an answer within the limits takes.
        bound: u64,
    },
    /// What it wrote is not an answer: the reason says where it went wrong.
    #[error("its answer is garbled: {0}")]
    Garbled(&'static str),
}
