//! The collection of an Anki deck (`collection.anki21`, `collection.anki2`): an SQLite
//! database a member sent, read in a child process that confines itself
//! (`fvoci-confine`), never in the server's.
//!
//! [`Reader::read`] hands the child the server's copy of the collection on its standard
//! input, and reads back what the child read of it as bounded, typed records
//! ([`Collection`]): note types, decks, notes cut to what a card keeps of them, cards,
//! and the last review of each. Only the child's code calls SQLite: the layers guard of
//! `cargo xtask check` keeps `rusqlite` named in `child` and the tests' `fixtures` alone,
//! and the server's `main` alone names the child's entry. SQLite is linked into the
//! server's executable all the same, since that executable is the child: what keeps a
//! file's SQL out of the server is that the parent never opens a connection, not the
//! binary. The parent trusts nothing it reads from the child: every length, count and
//! string is checked again against the [`Limits`], and what it holds is charged to them
//! as it reads (`wire`).
//!
//! The server's executable is the child: its `main` calls [`run_if_child`] first. With
//! `test-util`, `Reader::in_process` reads without a child, for the tests, and
//! `fixtures` writes the collections they read.

mod child;
mod collection;
mod error;
#[cfg(any(test, feature = "test-util"))]
pub mod fixtures;
mod limits;
mod notes;
mod parent;
mod wire;

pub use child::{ChildError, run_if_child};
pub use collection::{Card, Collection, Note, NoteType, Side, Template, Unread};
pub use error::{ProtocolError, ReadError};
pub use fvoci_confine::{Confinement, Death, MemoryBudget, MemorySource};
pub use limits::{CARD_MEDIA, Limits};
pub use notes::card_sides;
pub use parent::{ChildCommand, Reader, memory_of_this_host};
