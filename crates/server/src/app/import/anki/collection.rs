//! The collection of an Anki deck (`collection.anki21` or `collection.anki2`), read from
//! a temporary copy with SQLite so that nothing of the file's own runs and what one file
//! makes the process hold is bounded:
//!
//! - The connection is read-only and `query_only`, defensive, with views, triggers,
//!   extensions and attached databases off; nothing it reads may write.
//! - Every object of the schema is made by a plain `CREATE TABLE`, `INDEX`, `VIEW` or
//!   `TRIGGER`: a virtual table's module (FTS, R*Tree) would run on the file's own tables
//!   once it is named. `col`, `notes`, `cards` and `revlog` are tables as SQLite parsed
//!   them, with no generated or hidden column (computed on every read).
//! - Limits on a value's length, on a statement's (the schema's `CREATE`s among them), on
//!   a table's columns and on an expression's depth; a hard limit on SQLite's heap; a
//!   progress handler that ends any statement past the deadline.
//! - Every statement is one of the fixed reads below, and none sorts or makes a temporary
//!   table (cards are put in order once read), so SQLite writes no file of its own.
//! - A note's fields and tags are read only when together at most [`MAX_NOTE_BYTES`], as
//!   SQLite tells from the row's header, and all of them at most [`MAX_NOTES_BYTES`]; a
//!   note past either, and a card a value of which is not an integer, is left out and
//!   counted. Rows past [`MAX_CARDS`] are refused before they are read.

mod models;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, OptionalExtension as _, Row};

/// The most cards (and notes) a deck may have.
pub(crate) const MAX_CARDS: i64 = 5_000;
/// The most bytes of a note's fields and tags together, and so of any value read past
/// `col`: the two sides of a card keep 2 × 10,000 characters of up to four bytes, with
/// room for their markup.
pub(crate) const MAX_NOTE_BYTES: usize = 256 * 1024;
/// The most bytes of all the notes read, together.
pub(crate) const MAX_NOTES_BYTES: i64 = 64 * 1024 * 1024;
/// The most bytes of one value of `col` (its note types and decks, as JSON).
const MAX_COL_VALUE_BYTES: i32 = 8 * 1024 * 1024;
/// The most bytes SQLite's heap holds, for every collection read at once: past it an
/// allocation fails, and the read that asked with it.
const MAX_HEAP_BYTES: i64 = 128 * 1024 * 1024;
/// The most bytes of one statement, the schema's own among them.
const MAX_SQL_BYTES: i32 = 4_096;
/// The most columns of a table (Anki's widest, `cards`, has 18).
const MAX_COLUMNS: i32 = 64;
/// The deepest expression.
const MAX_EXPR_DEPTH: i32 = 64;
/// The steps of a statement between two looks at the deadline.
const PROGRESS_STEPS: i32 = 10_000;
/// The most fields and templates of one note type.
const MAX_FIELDS: usize = 100;

/// The tables read; `revlog` may be missing.
const TABLES: [&str; 4] = ["col", "notes", "cards", "revlog"];
/// An object of the schema no plain `CREATE` made: a virtual table, at least.
const NOT_PLAIN_SQL: &str = "SELECT name FROM sqlite_schema WHERE coalesce(sql, '') <> '' \
     AND sql NOT LIKE 'CREATE TABLE %' AND sql NOT LIKE 'CREATE INDEX %' \
     AND sql NOT LIKE 'CREATE UNIQUE INDEX %' AND sql NOT LIKE 'CREATE VIEW %' \
     AND sql NOT LIKE 'CREATE TRIGGER %' LIMIT 1";
/// The kind of a table as SQLite parsed it (`sqlite_schema.type` is the file's word).
const KIND_SQL: &str = "SELECT type FROM pragma_table_list \
     WHERE schema = 'main' AND name = ?1 COLLATE NOCASE LIMIT 1";
const HIDDEN_SQL: &str = "SELECT count(*) FROM pragma_table_xinfo(?1) WHERE hidden <> 0";
const COUNT_CARDS_SQL: &str = "SELECT count(*) FROM cards";
const COUNT_NOTES_SQL: &str = "SELECT count(*) FROM notes";
const COL_SQL: &str = "SELECT crt, models, decks FROM col LIMIT 1";
/// A note's fields and tags only when their bytes (`octet_length`, which reads the row's
/// header and not the value) are at most `?1`.
const NOTES_SQL: &str = "SELECT id, mid, octet_length(flds) + coalesce(octet_length(tags), 0), \
     CASE WHEN octet_length(flds) + coalesce(octet_length(tags), 0) <= ?1 THEN flds END, \
     CASE WHEN octet_length(flds) + coalesce(octet_length(tags), 0) <= ?1 THEN tags END \
     FROM notes LIMIT ?2";
const CARDS_SQL: &str = "SELECT id, nid, did, ord, type, queue, due, ivl, factor, reps, lapses \
     FROM cards LIMIT ?1";
/// The columns of [`CARDS_SQL`], by their place.
const CARD_COLUMNS: [&str; 11] = [
    "id", "nid", "did", "ord", "type", "queue", "due", "ivl", "factor", "reps", "lapses",
];
const REVLOG_SQL: &str = "SELECT cid, id FROM revlog";

/// Why a collection was not read.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CollectionError {
    #[error("the deck has more than {MAX_CARDS} cards or notes ({0})")]
    TooManyCards(i64),
    #[error("the deck's collection is not an Anki collection: {0}")]
    NotAnki(String),
    #[error("the deck's collection could not be read: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

/// A note type: cloze or standard, its fields by order, its templates by order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NoteType {
    pub(crate) cloze: bool,
    pub(crate) fields: Vec<String>,
    /// Each template's question and answer formats.
    pub(crate) templates: Vec<(String, String)>,
}

/// A note: its type, tags (space separated) and fields, or why they were not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) model: i64,
    pub(crate) tags: String,
    pub(crate) fields: Result<Vec<String>, String>,
}

/// A card as Anki schedules it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Card {
    pub(crate) id: i64,
    pub(crate) note: i64,
    pub(crate) deck: i64,
    pub(crate) ord: i64,
    /// `type`: 0 new, 1 learning, 2 review, 3 relearning.
    pub(crate) kind: i64,
    /// `queue`: -1 suspended, -2 and -3 buried.
    pub(crate) queue: i64,
    pub(crate) due: i64,
    pub(crate) ivl: i64,
    pub(crate) factor: i64,
    pub(crate) reps: i64,
    pub(crate) lapses: i64,
}

/// A row left out: what it is and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unread {
    pub(crate) item: String,
    pub(crate) reason: String,
}

/// A collection, read.
#[derive(Debug, Default)]
pub(crate) struct Collection {
    /// When the collection was created, in seconds: a review card's `due` counts days
    /// from it.
    pub(crate) created_secs: i64,
    pub(crate) note_types: HashMap<i64, NoteType>,
    pub(crate) decks: HashMap<i64, String>,
    pub(crate) notes: HashMap<i64, Note>,
    /// The cards, by identifier.
    pub(crate) cards: Vec<Card>,
    /// The last review of each card, in milliseconds, from `revlog`.
    pub(crate) last_reviews: HashMap<i64, i64>,
    /// The notes and cards that could not be read, beyond a note's own cards.
    pub(crate) unread: Vec<Unread>,
}

/// Reads the collection at `path`, a temporary copy nothing else opens.
pub(crate) fn read_collection(
    path: &Path,
    deadline: Instant,
) -> Result<Collection, CollectionError> {
    read_collection_within(path, deadline, MAX_NOTES_BYTES)
}

/// [`read_collection`] with the notes held to `notes_budget` bytes together.
pub(crate) fn read_collection_within(
    path: &Path,
    deadline: Instant,
    notes_budget: i64,
) -> Result<Collection, CollectionError> {
    let mut conn = open(path, deadline)?;
    let has_revlog = check_schema(&conn)?;
    for counting in [COUNT_CARDS_SQL, COUNT_NOTES_SQL] {
        let count: i64 = conn.query_row(counting, [], |row| row.get(0))?;
        if count > MAX_CARDS {
            return Err(CollectionError::TooManyCards(count));
        }
    }
    let (created_secs, models, decks): (i64, String, String) =
        conn.query_row(COL_SQL, [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
    let mut collection = Collection {
        created_secs,
        note_types: models::note_types(&models)?,
        decks: models::decks_of(&decks)?,
        ..Collection::default()
    };
    let note_bytes = i32::try_from(MAX_NOTE_BYTES).expect("256 KiB is an i32");
    conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, note_bytes)?;
    read_notes(&conn, &mut collection, notes_budget)?;
    read_cards(&conn, &mut collection)?;
    if has_revlog {
        read_last_reviews(&conn, &mut collection)?;
    }
    conn.progress_handler(0, None::<fn() -> bool>)?;
    Ok(collection)
}

/// The connection the reader reads `path` with.
pub(crate) fn open(path: &Path, deadline: Instant) -> Result<Connection, CollectionError> {
    // SAFETY: `sqlite3_hard_heap_limit64` takes a number and reads no memory of ours; it
    // sets the limit under SQLite's own allocator mutex, from any thread.
    unsafe { rusqlite::ffi::sqlite3_hard_heap_limit64(MAX_HEAP_BYTES) };
    // No `SQLITE_OPEN_URI`: the path is a path, never parameters of a URI.
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    // With views and triggers off and no generated column read, no function of the
    // schema's runs; this keeps it so should either change.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, MAX_COL_VALUE_BYTES)?;
    conn.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, MAX_SQL_BYTES)?;
    conn.set_limit(Limit::SQLITE_LIMIT_COLUMN, MAX_COLUMNS)?;
    conn.set_limit(Limit::SQLITE_LIMIT_EXPR_DEPTH, MAX_EXPR_DEPTH)?;
    conn.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    conn.progress_handler(PROGRESS_STEPS, Some(move || Instant::now() >= deadline))?;
    conn.execute_batch("PRAGMA query_only = ON")?;
    Ok(conn)
}

/// Refuses a schema with an object no plain `CREATE` made, and a table read that is not
/// one or has a generated or hidden column. Whether `revlog` is there to read.
fn check_schema(conn: &Connection) -> Result<bool, CollectionError> {
    // First: `pragma_table_list` connects every virtual table there is before it answers.
    if let Some(name) = conn
        .query_row(NOT_PLAIN_SQL, [], |row| row.get::<_, String>(0))
        .optional()?
    {
        return Err(CollectionError::NotAnki(format!(
            "{name} is not a plain table, index, view or trigger"
        )));
    }
    let mut has_revlog = false;
    for table in TABLES {
        let kind: Option<String> = conn
            .query_row(KIND_SQL, [table], |row| row.get(0))
            .optional()?;
        match kind.as_deref() {
            Some("table") => {}
            None if table == "revlog" => continue,
            _ => {
                return Err(CollectionError::NotAnki(format!("{table} is not a table")));
            }
        }
        let hidden: i64 = conn.query_row(HIDDEN_SQL, [table], |row| row.get(0))?;
        if hidden > 0 {
            return Err(CollectionError::NotAnki(format!(
                "{table} has a generated or hidden column"
            )));
        }
        has_revlog = has_revlog || table == "revlog";
    }
    Ok(has_revlog)
}

/// The value at `index` of `row` if it is an integer.
fn integer(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<i64>> {
    Ok(match row.get_ref(index)? {
        ValueRef::Integer(value) => Some(value),
        _ => None,
    })
}

fn read_notes(
    conn: &Connection,
    collection: &mut Collection,
    budget: i64,
) -> Result<(), CollectionError> {
    let mut statement = conn.prepare(NOTES_SQL)?;
    let note_bytes = i64::try_from(MAX_NOTE_BYTES).expect("256 KiB is an i64");
    let mut rows = statement.query([note_bytes, MAX_CARDS + 1])?;
    let (mut read, mut spent) = (0_i64, 0_i64);
    while let Some(row) = rows.next()? {
        read += 1;
        if read > MAX_CARDS {
            return Err(CollectionError::TooManyCards(read));
        }
        let Some(id) = integer(row, 0)? else {
            collection.unread.push(Unread {
                item: format!("note row {read}"),
                reason: "its id is not an integer".to_owned(),
            });
            continue;
        };
        let fields = match (integer(row, 1)?, integer(row, 2)?) {
            (None, _) => Err("its note type is not an integer".to_owned()),
            (_, None) => Err("it has no fields".to_owned()),
            (Some(_), Some(size)) if size > note_bytes => Err(format!(
                "its fields and tags are larger than {MAX_NOTE_BYTES} bytes"
            )),
            (Some(_), Some(size)) if spent.saturating_add(size) > budget => Err(format!(
                "past the {budget} bytes of notes a deck is read with"
            )),
            (Some(_), Some(size)) => {
                spent = spent.saturating_add(size);
                fields_of(row.get_ref(3)?)
            }
        };
        // Tags that are not text are no tags; the note is kept.
        let tags = row
            .get_ref(4)?
            .as_str()
            .map_or_else(|_| String::new(), str::to_owned);
        let model = integer(row, 1)?.unwrap_or_default();
        collection.notes.insert(
            id,
            Note {
                model,
                tags,
                fields,
            },
        );
    }
    Ok(())
}

/// A note's fields, split at U+001F; refused when not UTF-8 text or holding U+0000.
fn fields_of(value: ValueRef<'_>) -> Result<Vec<String>, String> {
    let text = value
        .as_str()
        .map_err(|_| "its fields are not UTF-8 text".to_owned())?;
    if text.contains('\0') {
        return Err("its fields hold U+0000".to_owned());
    }
    Ok(text
        .split('\u{1f}')
        .take(MAX_FIELDS)
        .map(str::to_owned)
        .collect())
}

fn read_cards(conn: &Connection, collection: &mut Collection) -> Result<(), CollectionError> {
    let mut statement = conn.prepare(CARDS_SQL)?;
    let mut rows = statement.query([MAX_CARDS + 1])?;
    let mut read = 0_i64;
    while let Some(row) = rows.next()? {
        read += 1;
        if read > MAX_CARDS {
            return Err(CollectionError::TooManyCards(read));
        }
        let mut values = [0_i64; CARD_COLUMNS.len()];
        let mut wrong = None;
        for (index, value) in values.iter_mut().enumerate() {
            let Some(found) = integer(row, index)? else {
                wrong = Some(CARD_COLUMNS[index]);
                break;
            };
            *value = found;
        }
        if let Some(column) = wrong {
            let item = integer(row, 0)?
                .map_or_else(|| format!("card row {read}"), |id| format!("card {id}"));
            collection.unread.push(Unread {
                item,
                reason: format!("its {column} is not an integer"),
            });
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
        collection.cards.push(Card {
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
        });
    }
    collection.cards.sort_by_key(|card| card.id);
    Ok(())
}

/// The last review of each card of the deck, from `revlog` in its own order: one value a
/// card, whatever the rows; a review whose values are not integers is not one.
fn read_last_reviews(
    conn: &Connection,
    collection: &mut Collection,
) -> Result<(), CollectionError> {
    let cards: HashSet<i64> = collection.cards.iter().map(|card| card.id).collect();
    let mut statement = conn.prepare(REVLOG_SQL)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (Some(card), Some(at)) = (integer(row, 0)?, integer(row, 1)?) else {
            continue;
        };
        if cards.contains(&card) {
            let last = collection.last_reviews.entry(card).or_insert(at);
            *last = (*last).max(at);
        }
    }
    Ok(())
}

/// Whether the deck the bytes `head` begin is a collection Anki wrote in WAL mode: the
/// header's bytes 18 and 19. The copy is set back to a rollback journal before it is
/// opened, so that opening it read-only never looks for a `-wal` or `-shm` beside it.
pub(crate) fn rollback_journal_header(header: &mut [u8]) {
    if header.len() >= 20 && header.starts_with(b"SQLite format 3\0") {
        header[18] = 1;
        header[19] = 1;
    }
}

#[cfg(test)]
pub(super) mod tests;
