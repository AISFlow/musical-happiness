//! The collection of an Anki deck (`collection.anki21` or `collection.anki2`), read from
//! a temporary copy with SQLite, read-only, as nothing of the file's own runs: the
//! connection is defensive, with views, triggers, the trusted schema, attached databases
//! and URIs off; `col`, `notes` and `cards` must be tables (a view of one of those names
//! would run the file's SQL); a value is at most [`MAX_VALUE_BYTES`]; every statement is
//! one of the fixed reads below, each with a `LIMIT`, and a progress handler ends any of
//! them past the deadline. Rows past [`MAX_CARDS`] are refused before they are read.

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;

/// The most cards (and notes) a deck may have.
pub(crate) const MAX_CARDS: i64 = 5_000;
/// The most bytes of one value read (a note's fields, the collection's note types).
const MAX_VALUE_BYTES: i32 = 16 * 1024 * 1024;
/// The most note types and decks a collection may have.
const MAX_MODELS: usize = 1_000;
/// The most fields and templates of one note type.
const MAX_FIELDS: usize = 100;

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

/// A note: its type, tags (space separated) and fields; a field not UTF-8 is `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) model: i64,
    pub(crate) tags: String,
    pub(crate) fields: Option<Vec<String>>,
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
    /// `queue`: below 0 suspended or buried.
    pub(crate) queue: i64,
    pub(crate) due: i64,
    pub(crate) ivl: i64,
    pub(crate) factor: i64,
    pub(crate) reps: i64,
    pub(crate) lapses: i64,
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
    pub(crate) cards: Vec<Card>,
    /// The last review of each card, in milliseconds, from `revlog`.
    pub(crate) last_reviews: HashMap<i64, i64>,
}

/// Reads the collection at `path`, a temporary copy nothing else opens.
pub(crate) fn read_collection(
    path: &Path,
    deadline: Instant,
) -> Result<Collection, CollectionError> {
    let mut conn = open(path, deadline)?;
    let tables = tables(&conn)?;
    for required in ["col", "notes", "cards"] {
        if tables.get(required).map(String::as_str) != Some("table") {
            return Err(CollectionError::NotAnki(format!(
                "{required} is not a table"
            )));
        }
    }
    for counted in ["cards", "notes"] {
        let count: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM {counted}"), [], |row| {
            row.get(0)
        })?;
        if count > MAX_CARDS {
            return Err(CollectionError::TooManyCards(count));
        }
    }
    let (created_secs, models, decks): (i64, String, String) =
        conn.query_row("SELECT crt, models, decks FROM col LIMIT 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
    let mut collection = Collection {
        created_secs,
        note_types: note_types(&models)?,
        decks: decks_of(&decks)?,
        ..Collection::default()
    };
    read_notes(&conn, &mut collection)?;
    read_cards(&conn, &mut collection)?;
    if tables.get("revlog").map(String::as_str) == Some("table") {
        let mut statement =
            conn.prepare("SELECT cid, MAX(id) FROM revlog GROUP BY cid LIMIT 5001")?;
        let rows =
            statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
        for row in rows {
            let (card, at) = row?;
            collection.last_reviews.insert(card, at);
        }
    }
    conn.progress_handler(0, None::<fn() -> bool>)?;
    Ok(collection)
}

fn open(path: &Path, deadline: Instant) -> Result<Connection, CollectionError> {
    // No `SQLITE_OPEN_URI`: the path is a path, never parameters of a URI.
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, MAX_VALUE_BYTES)?;
    conn.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, 4_096)?;
    conn.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    conn.set_limit(Limit::SQLITE_LIMIT_EXPR_DEPTH, 64)?;
    conn.set_limit(Limit::SQLITE_LIMIT_TRIGGER_DEPTH, 0)?;
    conn.progress_handler(10_000, Some(move || Instant::now() >= deadline))?;
    conn.execute_batch("PRAGMA query_only = ON")?;
    Ok(conn)
}

/// The kind (`table`, `view`, `index`, `trigger`) of each object of the schema the reader
/// asks for, by name.
fn tables(conn: &Connection) -> Result<HashMap<String, String>, CollectionError> {
    let mut statement = conn.prepare(
        "SELECT name, type FROM sqlite_schema \
         WHERE name IN ('col', 'notes', 'cards', 'revlog') LIMIT 16",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut kinds = HashMap::new();
    for row in rows {
        let (name, kind) = row?;
        kinds.entry(name).or_insert(kind);
    }
    Ok(kinds)
}

fn read_notes(conn: &Connection, collection: &mut Collection) -> Result<(), CollectionError> {
    let mut statement =
        conn.prepare("SELECT id, mid, tags, flds FROM notes ORDER BY id LIMIT 5001")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let fields = row
            .get_ref(3)?
            .as_str()
            .ok()
            .filter(|text| !text.contains('\0'))
            .map(|text| {
                text.split('\u{1f}')
                    .take(MAX_FIELDS)
                    .map(str::to_owned)
                    .collect()
            });
        let tags = row
            .get_ref(2)?
            .as_str()
            .map_or_else(|_| String::new(), str::to_owned);
        collection.notes.insert(
            row.get(0)?,
            Note {
                model: row.get(1)?,
                tags,
                fields,
            },
        );
    }
    Ok(())
}

fn read_cards(conn: &Connection, collection: &mut Collection) -> Result<(), CollectionError> {
    let mut statement = conn.prepare(
        "SELECT id, nid, did, ord, type, queue, due, ivl, factor, reps, lapses \
         FROM cards ORDER BY id LIMIT 5001",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Card {
            id: row.get(0)?,
            note: row.get(1)?,
            deck: row.get(2)?,
            ord: row.get(3)?,
            kind: row.get(4)?,
            queue: row.get(5)?,
            due: row.get(6)?,
            ivl: row.get(7)?,
            factor: row.get(8)?,
            reps: row.get(9)?,
            lapses: row.get(10)?,
        })
    })?;
    for row in rows {
        collection.cards.push(row?);
    }
    Ok(())
}

#[derive(Deserialize)]
struct ModelJson {
    #[serde(rename = "type", default)]
    kind: i64,
    #[serde(default)]
    flds: Vec<OrderedName>,
    #[serde(default)]
    tmpls: Vec<TemplateJson>,
}

#[derive(Deserialize)]
struct OrderedName {
    #[serde(default)]
    name: String,
    #[serde(default)]
    ord: i64,
}

#[derive(Deserialize)]
struct TemplateJson {
    #[serde(default)]
    qfmt: String,
    #[serde(default)]
    afmt: String,
    #[serde(default)]
    ord: i64,
}

#[derive(Deserialize)]
struct DeckJson {
    #[serde(default)]
    name: String,
}

fn parse_json<T: for<'de> Deserialize<'de>>(text: &str, what: &str) -> Result<T, CollectionError> {
    crate::app::import::bundle::check_json_safety(text.as_bytes(), 16)
        .map_err(|error| CollectionError::NotAnki(format!("{what}: {error}")))?;
    serde_json::from_str(text).map_err(|error| CollectionError::NotAnki(format!("{what}: {error}")))
}

/// The note types of `col.models`, by identifier, at most [`MAX_MODELS`].
fn note_types(models: &str) -> Result<HashMap<i64, NoteType>, CollectionError> {
    let parsed: HashMap<String, ModelJson> = parse_json(models, "the note types")?;
    let mut out = HashMap::new();
    for (id, mut model) in parsed.into_iter().take(MAX_MODELS) {
        let Ok(id) = id.parse::<i64>() else {
            continue;
        };
        model.flds.sort_by_key(|field| field.ord);
        model.tmpls.sort_by_key(|template| template.ord);
        out.insert(
            id,
            NoteType {
                cloze: model.kind == 1,
                fields: model
                    .flds
                    .into_iter()
                    .take(MAX_FIELDS)
                    .map(|f| f.name)
                    .collect(),
                templates: model
                    .tmpls
                    .into_iter()
                    .take(MAX_FIELDS)
                    .map(|t| (t.qfmt, t.afmt))
                    .collect(),
            },
        );
    }
    Ok(out)
}

/// The decks of `col.decks`, by identifier: their names.
fn decks_of(decks: &str) -> Result<HashMap<i64, String>, CollectionError> {
    let parsed: HashMap<String, DeckJson> = parse_json(decks, "the decks")?;
    Ok(parsed
        .into_iter()
        .take(MAX_MODELS)
        .filter_map(|(id, deck)| Some((id.parse().ok()?, deck.name)))
        .collect())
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
