//! The execution layer: one SQL text and one set of parameters for both databases.
//!
//! Queries are written once with `$n` placeholders, which SQLite and PostgreSQL both
//! accept. [`Sql`] builds the text and collects the parameters, [`Scope`] runs it on one
//! connection, and [`Row`] reads the result. The few places where the two databases
//! differ go through [`Dialect`].

use std::sync::atomic::AtomicBool;

use sqlx::postgres::PgConnection;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Uuid;

use crate::Tenant;
use crate::clock::Clock;

mod execute;
mod locks;
mod params;
mod scope;
mod sql_text;
mod statement;

pub(crate) use locks::{
    DeletedContainersHeld, InstanceHeld, LockRank, OrganizationHeld, RowLock, Unranked,
};
pub(crate) use params::{Bound, Id, OptId, Param, to_json_text};
pub(crate) use sql_text::IntoSql;

/// The SQL dialect of the connected database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// SQLite: the database of a server of one organization.
    Sqlite,
    /// PostgreSQL.
    Postgres,
}

/// Compile-time-checked SQL text fragment built exclusively from `'static` SQL pieces
/// and validated table aliases. Prevents accidental `format!` runtime interpolation into
/// SQL statements (`H-6`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SqlFragment(String);

/// A SQL statement under construction: text with `$n` placeholders and their values.
#[derive(Debug, Clone)]
pub(crate) struct Sql {
    dialect: Dialect,
    text: String,
    params: Vec<Param>,
    /// The first bound value that had to be an identifier and was not.
    invalid_id: Option<String>,
    /// Set by [`Self::changing_no_access`].
    changes_no_access: bool,
    /// Whether it may hold a locking clause: one [`Self::push_lock`] ended it with, or
    /// raw text of a test ([`locks::check_clause`]).
    may_lock: bool,
}

/// A borrowed connection to either database.
#[derive(Debug)]
pub(crate) enum ConnRef<'c> {
    Sqlite(&'c mut SqliteConnection),
    Postgres(&'c mut PgConnection),
}

/// One connection, or one transaction. Every query of an operation runs through the same
/// scope.
#[derive(Debug)]
pub(crate) struct Scope<'c> {
    conn: ConnRef<'c>,
    /// Whose rows the operation reaches. On PostgreSQL the transaction was told so when
    /// it began.
    tenant: Tenant,
    /// Whether `fvoci.system` is currently `'on'` in this PostgreSQL transaction.
    wall_open: bool,
    /// Monotonic clock shared with the owning [`crate::Store`].
    clock: Option<&'c Clock>,
    /// Whether a statement ran that may have changed something: anything but a plain
    /// `SELECT`. Set when the statement starts.
    wrote: bool,
    /// Told the same, as the statement starts, if the call is watched: so that a call
    /// given up while such a statement is under way is told as one that wrote
    /// ([`crate::observe::Watch`]).
    writes: Option<&'c AtomicBool>,
    visibility: Option<&'c crate::visibility::Writing<'c>>,
    /// How many versions are kept of a comment and of a card's body.
    versions_kept: VersionsKept,
    /// Whether the store notes changes for the search server
    /// ([`crate::Store::keep_search_outbox`]); `None` for a scope that notes none.
    search_outbox: Option<&'c AtomicBool>,
    /// Whether the writes of blocks of this scope note whom to tell
    /// ([`crate::Store::telling_nobody`], [`crate::Store::quietly`]).
    noting: Noting,
    /// The agent whose writes these are ([`crate::Store::by_agent`]).
    agent: Option<std::sync::Arc<crate::body_versions::AgentOfHandle>>,
    /// The locks taken in this scope, for debug lock-order assertions.
    #[cfg(debug_assertions)]
    locks: Vec<locks::TakenLock>,
}

/// Whom the writes of blocks of a handle, and of its scopes, note to be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Noting {
    /// Whom a write newly names: those its body mentions, those a card is given to.
    #[default]
    Named,
    /// Nobody, as its writer asked: what is written was said before (a copy, a change
    /// taken back or made again). Its writer watches what it writes new all the same.
    Quietly,
    /// Nobody, and nobody comes to watch what is written: for the fixtures of tests
    /// (`Store::telling_nobody`).
    #[cfg(feature = "test-util")]
    Nobody,
}

/// How many versions and how many body bytes the store keeps, as set when a scope begins.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VersionsKept {
    /// Earlier versions of a comment ([`crate::Store::set_comment_versions_kept`]).
    pub(crate) of_comments: u32,
    /// Versions of a card's body ([`crate::Store::set_body_versions_kept`]).
    pub(crate) of_bodies: u32,
    /// Maximum total serialized bytes of kept versions of a card's body
    /// ([`crate::Store::set_body_versions_max_bytes`]).
    pub(crate) body_max_bytes: u64,
}

/// SQLite keeps identifiers as their canonical text.
fn sqlite_id(uuid: Uuid) -> String {
    uuid.hyphenated().to_string()
}

/// PostgreSQL has a type for them.
fn postgres_id(uuid: Uuid) -> Uuid {
    uuid
}

/// Whether a statement is a `SELECT` and nothing else, as this crate writes them: one
/// that changes nothing. A statement that begins otherwise (`WITH ... DELETE`, an
/// `UPDATE ... RETURNING`) counts as one that may write, whatever it does.
fn is_plain_select(text: &str) -> bool {
    text.trim_start().starts_with("SELECT ")
}

fn is_sql_ident(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

mod json;
mod reads;
mod row;
pub(crate) use row::{FromRow, Row};

#[cfg(test)]
mod tests;
