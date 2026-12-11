//! A probe of the tests: what the child does when SQLite runs a statement the reader
//! never would, confined as a reading is. Built with `test-util` alone.

use std::io::{self, Write};

use rusqlite::Connection;

use crate::wire::{Body, Refusal, refusal_body, tag};

/// The argument that has the child count the cards with `count(*)`.
const COUNT: &str = "probe-count";

/// A statement the reader never runs.
#[derive(Debug, Clone, Copy)]
pub(super) enum Probe {
    /// `SELECT count(*) FROM cards`: one step of SQLite's, which walks the whole b-tree
    /// with no look at a progress handler. Over a b-tree whose pages are shared it does
    /// not end, and only the parent's deadline ends the child.
    Count,
}

impl Probe {
    /// The probe the argument `name` names.
    pub(super) fn named(name: &str) -> Option<Self> {
        (name == COUNT).then_some(Self::Count)
    }

    /// Runs the probe on the collection `conn` holds, and answers with how many cards it
    /// counted as the collection's creation, or why it could not.
    pub(super) fn run(self, conn: &mut Connection, output: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Count => {
                match conn.query_row("SELECT count(*) FROM cards", [], |row| row.get::<_, i64>(0)) {
                    Ok(counted) => {
                        Body::default().i64(counted).write(output, tag::CREATED)?;
                        Body::default().write(output, tag::END)
                    }
                    Err(error) => refusal_body(&Refusal::Unreadable(error.to_string()))
                        .write(output, tag::REFUSAL),
                }
            }
        }
    }
}
