//! The collection, read with SQLite once the child is confined ([`super`]), and written
//! to the parent as frames ([`crate::wire`]) as it is read.
//!
//! None of this is what keeps the server safe from a file: the child is, held to its
//! address space and CPU time, killed at the deadline, and shut out of everything but
//! its pipes. What is here is cheap and keeps an honest reading quick and a hostile one
//! short:
//!
//! - The connection is read-only and `query_only`, defensive, with views, triggers,
//!   extensions and attached databases off, temporary storage in memory (SQLite's own
//!   sorts, as of `sqlite_stat4` when the schema loads, would otherwise spill to a file,
//!   which the filter forbids) and every cell's size checked.
//! - Every object of the schema is made by a plain `CREATE TABLE`, `INDEX`, `VIEW` or
//!   `TRIGGER`: a virtual table's module (FTS, R*Tree) would run on the file's own tables
//!   once it is named. `col`, `notes`, `cards` and `revlog` are tables with rowids as
//!   SQLite parsed them, with no generated or hidden column and none that hides their
//!   rowid. The text is UTF-8, as Anki writes it.
//! - Limits on a value's length, on a statement's (the schema's `CREATE`s among them), on
//!   a table's columns and on an expression's depth; a progress handler that ends any
//!   statement past the deadline.
//! - Every statement is one of the fixed reads below. Each scans its table by its rowids
//!   (`NOT INDEXED`: no index of the file's stands in for the reader's expressions) and
//!   none sorts, makes a temporary table or counts a whole table (`count(*)` walks a
//!   b-tree in one step that no progress handler sees).
//! - A table whose rowids do not rise as it is scanned is damaged: a page of its b-tree
//!   is shared, and a scan would read it again and again. Notes that read more bytes than
//!   the file has share their pages too. Either refuses the collection.
//! - A note's fields and tags are read only when together at most
//!   [`Limits::note_bytes`], as the row's own header says. What SQLite hands over is
//!   charged to the notes' budget by its bytes, and what is kept of it by what the parent
//!   will hold of it ([`wire::held`]); a note past either is left out, with no tags, and
//!   counted. More than [`Limits::cards`] notes or cards refuses the collection.

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::time::Instant;

use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::serialize::OwnedData;
use rusqlite::{Connection, OpenFlags, OptionalExtension as _};

use super::models;
use crate::Limits;
use crate::collection::{Card, Note};
use crate::wire::{self, Body, DETAIL_BYTES, Refusal, tag};
use values::{Rising, bytes_of, fields_of, integer, left_out, tags_of};

/// The most bytes of one statement, the schema's own among them.
const MAX_SQL_BYTES: i32 = 4_096;
/// The most columns of a table (Anki's widest, `cards`, has 18).
const MAX_COLUMNS: i32 = 64;
/// The deepest expression.
const MAX_EXPR_DEPTH: i32 = 64;
/// The steps of a statement between two looks at the deadline.
const PROGRESS_STEPS: i32 = 10_000;

/// The tables read; `revlog` may be missing.
const TABLES: [&str; 4] = ["col", "notes", "cards", "revlog"];
/// An object of the schema no plain `CREATE` made: a virtual table, at least.
pub(super) const NOT_PLAIN_SQL: &str = "SELECT name FROM sqlite_schema \
     WHERE coalesce(sql, '') <> '' \
     AND sql NOT LIKE 'CREATE TABLE %' AND sql NOT LIKE 'CREATE INDEX %' \
     AND sql NOT LIKE 'CREATE UNIQUE INDEX %' AND sql NOT LIKE 'CREATE VIEW %' \
     AND sql NOT LIKE 'CREATE TRIGGER %' LIMIT 1";
/// The kind of a table as SQLite parsed it (`sqlite_schema.type` is the file's word),
/// and whether it has no rowid.
pub(super) const KIND_SQL: &str = "SELECT type, wr FROM pragma_table_list \
     WHERE schema = 'main' AND name = ?1 COLLATE NOCASE LIMIT 1";
/// A column of a table that is generated or hidden, or that hides its rowid.
pub(super) const HIDDEN_SQL: &str = "SELECT name FROM pragma_table_xinfo(?1) \
     WHERE hidden <> 0 OR lower(name) = 'rowid' OR lower(name) = '_rowid_' \
     OR lower(name) = 'oid' LIMIT 1";
pub(super) const COL_SQL: &str = "SELECT crt, models, decks FROM col NOT INDEXED LIMIT 1";
/// A note's fields and tags only when their bytes (`octet_length`, which reads the row's
/// header and not the value) are at most `?1`.
pub(super) const NOTES_SQL: &str = "SELECT _rowid_, id, mid, \
     octet_length(flds) + coalesce(octet_length(tags), 0), \
     CASE WHEN octet_length(flds) + coalesce(octet_length(tags), 0) <= ?1 THEN flds END, \
     CASE WHEN octet_length(flds) + coalesce(octet_length(tags), 0) <= ?1 THEN tags END \
     FROM notes NOT INDEXED LIMIT ?2";
pub(super) const CARDS_SQL: &str = "SELECT _rowid_, id, nid, did, ord, type, queue, due, \
     ivl, factor, reps, lapses FROM cards NOT INDEXED LIMIT ?1";
/// The columns of [`CARDS_SQL`] after the rowid, by their place.
const CARD_COLUMNS: [&str; 11] = [
    "id", "nid", "did", "ord", "type", "queue", "due", "ivl", "factor", "reps", "lapses",
];
pub(super) const REVLOG_SQL: &str = "SELECT _rowid_, cid, id FROM revlog NOT INDEXED";

/// Why a reading stopped before its end.
pub(super) enum Stop {
    /// The collection is refused: the parent is told why.
    Refused(Refusal),
    /// The pipe to the parent failed.
    Pipe(io::Error),
}

impl From<rusqlite::Error> for Stop {
    fn from(error: rusqlite::Error) -> Self {
        Self::Refused(Refusal::Unreadable(error.to_string()))
    }
}

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        Self::Pipe(error)
    }
}

fn not_anki(detail: impl Into<String>) -> Stop {
    Stop::Refused(Refusal::NotAnki(detail.into()))
}

fn damaged(detail: impl Into<String>) -> Stop {
    Stop::Refused(Refusal::Unreadable(detail.into()))
}

/// A connection to an empty database in memory, set as the reader reads, its
/// randomness seeded: opened before the child shuts itself out, since SQLite seeds it
/// from `/dev/urandom` the first time.
pub(crate) fn connect() -> rusqlite::Result<Connection> {
    // No `SQLITE_OPEN_URI`; the database is put in place by `hold`.
    let conn = Connection::open_in_memory_with_flags(
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    // With views and triggers off and no generated column read, no function of the
    // schema's runs; this keeps it so should either change.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    let mut seed = [0_u8; 1];
    // SAFETY: `sqlite3_randomness` writes as many bytes as it is told, 1, to `seed`.
    unsafe { rusqlite::ffi::sqlite3_randomness(1, seed.as_mut_ptr().cast()) };
    Ok(conn)
}

/// Puts `collection` in place of the connection's main database, read-only. SQLite
/// does not read it yet: its schema is parsed by the first statement that needs it.
pub(crate) fn hold(conn: &mut Connection, collection: OwnedData) -> rusqlite::Result<()> {
    conn.deserialize(rusqlite::MAIN_DB, collection, true)
}

/// Sets the connection's limits, its deadline and the pragmas of the reader, before the
/// first statement that reads the file's schema.
pub(super) fn settle(
    conn: &mut Connection,
    limits: &Limits,
    deadline: Instant,
) -> rusqlite::Result<()> {
    let col_bytes = i32::try_from(limits.col_value_bytes.get()).unwrap_or(i32::MAX);
    conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, col_bytes)?;
    conn.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, MAX_SQL_BYTES)?;
    conn.set_limit(Limit::SQLITE_LIMIT_COLUMN, MAX_COLUMNS)?;
    conn.set_limit(Limit::SQLITE_LIMIT_EXPR_DEPTH, MAX_EXPR_DEPTH)?;
    conn.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    conn.progress_handler(PROGRESS_STEPS, Some(move || Instant::now() >= deadline))?;
    // None of the three reads the schema; `temp_store` must come before what does.
    conn.execute_batch(
        "PRAGMA temp_store = MEMORY; PRAGMA query_only = ON; PRAGMA cell_size_check = ON;",
    )
}

/// Reads the collection the connection holds, of `collection_bytes`, within `limits`
/// and before `deadline`, and writes it to `output`: its frames and its end, or a
/// refusal.
///
/// # Errors
///
/// If `output` cannot be written.
pub(crate) fn answer(
    conn: &mut Connection,
    limits: &Limits,
    collection_bytes: u64,
    deadline: Instant,
    output: &mut impl Write,
) -> io::Result<()> {
    let mut reading = Reading {
        limits,
        output,
        collection_bytes,
        read: 0,
        notes_left: limits.notes_bytes.get(),
        kept_left: limits.notes_bytes.get(),
    };
    let read = settle(conn, limits, deadline)
        .map_err(Stop::from)
        .and_then(|()| reading.read(conn));
    let output = reading.output;
    match read {
        Ok(()) => Body::default().write(output, tag::END),
        Err(Stop::Refused(refusal)) => wire::refusal_body(&refusal).write(output, tag::REFUSAL),
        Err(Stop::Pipe(error)) => Err(error),
    }
}

/// A reading under way: what it writes to and what is left of its budgets.
struct Reading<'limits, W> {
    limits: &'limits Limits,
    output: W,
    /// The bytes of the file: the notes read hold no more, unless they share pages.
    collection_bytes: u64,
    /// The bytes of notes SQLite handed over, every note's.
    read: u64,
    /// What is left of the budget of the bytes of notes taken.
    notes_left: u64,
    /// What is left of the budget of the bytes the parent holds of the notes kept.
    kept_left: u64,
}

impl<W: Write> Reading<'_, W> {
    fn read(&mut self, conn: &Connection) -> Result<(), Stop> {
        let has_revlog = check_schema(conn)?;
        self.read_col(conn)?;
        let note_bytes = i32::try_from(self.limits.note_bytes.get()).unwrap_or(i32::MAX);
        conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, note_bytes)?;
        self.read_notes(conn)?;
        let cards = self.read_cards(conn)?;
        if has_revlog {
            self.read_last_reviews(conn, &cards)?;
        }
        Ok(())
    }

    /// The creation, the note types and the decks of `col`, within the bytes they may
    /// take of the parent.
    fn read_col(&mut self, conn: &Connection) -> Result<(), Stop> {
        let row = conn
            .query_row(COL_SQL, [], |row| {
                Ok((
                    integer(row, 0)?,
                    row.get_ref(1)?.as_str().ok().map(str::to_owned),
                    row.get_ref(2)?.as_str().ok().map(str::to_owned),
                ))
            })
            .optional()?;
        let Some((Some(created), Some(models), Some(decks))) = row else {
            return Err(not_anki(
                "its col has no row of a creation, note types and decks",
            ));
        };
        let note_types = models::note_types(&models).map_err(not_anki)?;
        let decks = models::decks_of(&decks).map_err(not_anki)?;
        drop(models);
        Body::default()
            .i64(created)
            .write(&mut self.output, tag::CREATED)?;
        let mut left = wire::col_budget(self.limits);
        let past =
            || not_anki("its note types and decks are past the bytes a collection's may take");
        for (id, kind) in &note_types {
            let body = wire::note_type_body(*id, kind);
            let strings = kind.fields.len() + 2 * kind.templates.len();
            left = left
                .checked_sub(wire::col_cost(body.len(), strings))
                .ok_or_else(past)?;
            body.write(&mut self.output, tag::NOTE_TYPE)?;
        }
        for (id, name) in &decks {
            let mut body = Body::default();
            body.i64(*id).str(name);
            left = left
                .checked_sub(wire::col_cost(body.len(), 1))
                .ok_or_else(past)?;
            body.write(&mut self.output, tag::DECK)?;
        }
        Ok(())
    }

    fn read_notes(&mut self, conn: &Connection) -> Result<(), Stop> {
        let most = self.limits.cards.get();
        let mut statement = conn.prepare(NOTES_SQL)?;
        let note_bytes = i64::from(self.limits.note_bytes.get());
        let mut rows = statement.query([note_bytes, i64::from(most) + 1])?;
        let (mut read, mut rising) = (0_u64, Rising::new("notes"));
        while let Some(row) = rows.next()? {
            read += 1;
            if read > u64::from(most) {
                return Err(Stop::Refused(Refusal::TooManyCards(read)));
            }
            rising.check(row.get(0)?)?;
            let Some(id) = integer(row, 1)? else {
                self.unread(&format!("note row {read}"), "its id is not an integer")?;
                continue;
            };
            let (fields, tags) = (row.get_ref(4)?, row.get_ref(5)?);
            let bytes = bytes_of(fields).saturating_add(bytes_of(tags));
            self.read = self.read.saturating_add(bytes);
            if self.read > self.collection_bytes {
                return Err(damaged(
                    "its notes read more bytes than the file has: their pages are shared",
                ));
            }
            let model = integer(row, 2)?;
            let note = match (model, integer(row, 3)?) {
                (None, _) => left_out("its note type is not an integer"),
                (_, None) => left_out("it has no fields"),
                (Some(_), Some(size)) if size > note_bytes => left_out(&format!(
                    "its fields and tags are larger than {note_bytes} bytes"
                )),
                (Some(_), Some(_)) if bytes > self.notes_left => self.past_the_budget(),
                (Some(model), Some(_)) => {
                    self.notes_left -= bytes;
                    match fields_of(fields, self.limits) {
                        Ok(fields) => Note {
                            model,
                            tags: tags_of(tags, self.limits),
                            fields: Ok(fields),
                        },
                        Err(reason) => left_out(reason),
                    }
                }
            };
            self.note(id, &note)?;
        }
        Ok(())
    }

    fn past_the_budget(&self) -> Note {
        left_out(&format!(
            "past the {} bytes of notes a deck is read with",
            self.limits.notes_bytes
        ))
    }

    /// Writes the note `id`, if what the parent holds of it is within what is left of
    /// the budget, else that it was left out.
    fn note(&mut self, id: i64, note: &Note) -> io::Result<()> {
        let mut body = wire::note_body(id, note);
        if note.fields.is_ok() {
            match self.kept_left.checked_sub(wire::held(body.len(), note)) {
                Some(left) => self.kept_left = left,
                None => body = wire::note_body(id, &self.past_the_budget()),
            }
        }
        body.write(&mut self.output, tag::NOTE)
    }

    /// The cards, written as they are read: their identifiers.
    fn read_cards(&mut self, conn: &Connection) -> Result<HashSet<i64>, Stop> {
        let most = self.limits.cards.get();
        let mut statement = conn.prepare(CARDS_SQL)?;
        let mut rows = statement.query([i64::from(most) + 1])?;
        let (mut read, mut rising, mut ids) = (0_u64, Rising::new("cards"), HashSet::new());
        while let Some(row) = rows.next()? {
            read += 1;
            if read > u64::from(most) {
                return Err(Stop::Refused(Refusal::TooManyCards(read)));
            }
            rising.check(row.get(0)?)?;
            let mut values = [0_i64; CARD_COLUMNS.len()];
            let mut wrong = None;
            for (index, value) in values.iter_mut().enumerate() {
                let Some(found) = integer(row, index + 1)? else {
                    wrong = Some(CARD_COLUMNS[index]);
                    break;
                };
                *value = found;
            }
            if let Some(column) = wrong {
                let item = integer(row, 1)?
                    .map_or_else(|| format!("card row {read}"), |id| format!("card {id}"));
                self.unread(&item, &format!("its {column} is not an integer"))?;
                continue;
            }
            let [
                id,
                note,
                deck,
                ord,
                kind,
                queue,
                due,
                ivl,
                factor,
                reps,
                lapses,
            ] = values;
            let card = Card {
                id,
                note,
                deck,
                ord,
                kind,
                queue,
                due,
                ivl,
                factor,
                reps,
                lapses,
            };
            wire::card_body(&card).write(&mut self.output, tag::CARD)?;
            ids.insert(id);
        }
        Ok(ids)
    }

    /// The last review of each card of the deck, from `revlog` in its own order: one a
    /// card, whatever the rows; a review whose values are not integers is not one.
    fn read_last_reviews(&mut self, conn: &Connection, cards: &HashSet<i64>) -> Result<(), Stop> {
        let mut last: HashMap<i64, i64> = HashMap::new();
        let mut statement = conn.prepare(REVLOG_SQL)?;
        let mut rows = statement.query([])?;
        let mut rising = Rising::new("revlog");
        while let Some(row) = rows.next()? {
            rising.check(row.get(0)?)?;
            let (Some(card), Some(at)) = (integer(row, 1)?, integer(row, 2)?) else {
                continue;
            };
            if cards.contains(&card) {
                let latest = last.entry(card).or_insert(at);
                *latest = (*latest).max(at);
            }
        }
        for (card, at) in last {
            Body::default()
                .i64(card)
                .i64(at)
                .write(&mut self.output, tag::REVIEW)?;
        }
        Ok(())
    }

    /// Writes a row left out: what it is and why.
    fn unread(&mut self, item: &str, reason: &str) -> io::Result<()> {
        Body::default()
            .str(wire::cut(item, DETAIL_BYTES))
            .str(wire::cut(reason, DETAIL_BYTES))
            .write(&mut self.output, tag::UNREAD)
    }
}

/// Refuses a schema with an object no plain `CREATE` made, and a table read that is not
/// one with rowids, has a generated or hidden column, or one that hides its rowid; and
/// text that is not UTF-8. Whether `revlog` is there to read.
fn check_schema(conn: &Connection) -> Result<bool, Stop> {
    // First: `pragma_table_list` connects every virtual table there is before it answers.
    if let Some(name) = conn
        .query_row(NOT_PLAIN_SQL, [], |row| row.get::<_, String>(0))
        .optional()?
    {
        return Err(not_anki(format!(
            "{name} is not a plain table, index, view or trigger"
        )));
    }
    let encoding: String = conn.query_row("PRAGMA encoding", [], |row| row.get(0))?;
    if encoding != "UTF-8" {
        return Err(not_anki(format!("its text is {encoding}, not UTF-8")));
    }
    let mut has_revlog = false;
    for table in TABLES {
        let kind: Option<(String, i64)> = conn
            .query_row(KIND_SQL, [table], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        match kind {
            Some((kind, 0)) if kind == "table" => {}
            None if table == "revlog" => continue,
            _ => return Err(not_anki(format!("{table} is not a table with rowids"))),
        }
        let hidden: Option<String> = conn
            .query_row(HIDDEN_SQL, [table], |row| row.get(0))
            .optional()?;
        if let Some(column) = hidden {
            return Err(not_anki(format!(
                "{table} has a generated or hidden column, or one named as its rowid: {column}"
            )));
        }
        has_revlog = has_revlog || table == "revlog";
    }
    Ok(has_revlog)
}

#[cfg(test)]
mod tests;
mod values;
