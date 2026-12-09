//! Collections no Anki writes, each built here against one protection of the reader:
//! with that protection taken away, its test fails.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fvoci_model::new_id;
use rusqlite::config::DbConfig;
use tokio::sync::RwLock;

use super::{
    CARDS_SQL, COL_SQL, COUNT_CARDS_SQL, COUNT_NOTES_SQL, Collection, CollectionError, HIDDEN_SQL,
    KIND_SQL, MAX_CARDS, MAX_NOTE_BYTES, NOT_PLAIN_SQL, NOTES_SQL, REVLOG_SQL, open,
    read_collection, read_collection_within,
};

/// Held to read by every test of the crate that uses SQLite, and to write by the one
/// that fills SQLite's heap: its limit is the process's.
pub(in crate::app::import::anki) static SQLITE_HEAP: RwLock<()> = RwLock::const_new(());

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-anki-collection-{}", new_id()));
        std::fs::create_dir_all(&path).expect("a temp dir");
        Self(path)
    }

    /// A database made by `script` with no limit of the reader's.
    fn crafted(&self, script: &str) -> PathBuf {
        let path = self.0.join(format!("{}.anki2", new_id()));
        let conn = rusqlite::Connection::open(&path).expect("a database to write");
        conn.execute_batch(script).expect("the crafted collection");
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("the temp dir {} stays: {error}", self.0.display());
        }
    }
}

const MODELS: &str = r#"{"1":{"type":0,"flds":[{"name":"Front","ord":0},{"name":"Back","ord":1}],"tmpls":[{"qfmt":"{{Front}}","afmt":"{{Back}}","ord":0}]}}"#;

/// A collection of one note and its card, as plain as Anki's.
fn base() -> String {
    format!(
        "CREATE TABLE col (id integer primary key, crt integer, models text, decks text);
         CREATE TABLE notes (id integer primary key, mid integer, tags text, flds text);
         CREATE TABLE cards (id integer primary key, nid integer, did integer, ord integer, type integer, queue integer, due integer, ivl integer, factor integer, reps integer, lapses integer);
         CREATE TABLE revlog (id integer primary key, cid integer);
         INSERT INTO col VALUES (1, 0, '{MODELS}', '{{\"1\":{{\"name\":\"Default\"}}}}');
         INSERT INTO notes VALUES (10, 1, 'tag', 'front' || char(31) || 'back');
         INSERT INTO cards VALUES (100, 10, 1, 0, 0, 0, 0, 0, 0, 0, 0);
         INSERT INTO revlog VALUES (5, 100);
         INSERT INTO revlog VALUES (7, 100);
         INSERT INTO revlog VALUES (9, 999);"
    )
}

fn read(path: &Path) -> Result<Collection, CollectionError> {
    read_collection(path, Instant::now() + Duration::from_secs(60))
}

fn refused(path: &Path) -> String {
    match read(path) {
        Ok(collection) => panic!("read: {:?}", collection.notes.keys()),
        Err(error) => error.to_string(),
    }
}

#[test]
fn a_plain_collection_is_read_and_its_last_review_is_the_latest() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let collection = read(&dir.crafted(&base())).expect("a plain collection");
    assert_eq!(collection.cards.len(), 1);
    assert_eq!(
        collection.notes[&10].fields.as_deref(),
        Ok(&["front".to_owned(), "back".to_owned()][..])
    );
    assert_eq!(collection.last_reviews.get(&100), Some(&7));
    assert_eq!(
        collection.last_reviews.len(),
        1,
        "no card of the deck: not kept"
    );
}

#[test]
fn a_virtual_table_anywhere_refuses_the_collection() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let fts_notes = base().replace(
        "CREATE TABLE notes (id integer primary key, mid integer, tags text, flds text);",
        "CREATE VIRTUAL TABLE notes USING fts4(id, mid, tags, flds);",
    );
    let error = refused(&dir.crafted(&fts_notes));
    assert!(error.contains("notes is not a plain table"), "{error}");
    let beside = format!(
        "{}\nCREATE VIRTUAL TABLE search USING fts5(body); INSERT INTO search VALUES ('x');",
        base()
    );
    let error = refused(&dir.crafted(&beside));
    assert!(error.contains("search is not a plain table"), "{error}");
}

#[test]
fn a_view_in_a_tables_place_refuses_the_collection() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let view = base()
        .replace(
            "CREATE TABLE notes (id integer primary key, mid integer, tags text, flds text);",
            "CREATE TABLE real_notes (id integer primary key, mid integer, tags text, flds text);
             CREATE VIEW notes AS SELECT * FROM real_notes;",
        )
        .replace("INSERT INTO notes", "INSERT INTO real_notes");
    let error = refused(&dir.crafted(&view));
    assert!(error.contains("notes is not a table"), "{error}");
}

#[test]
fn a_generated_column_refuses_the_collection() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let generated = base()
        .replace(
            "flds text);",
            "flds text GENERATED ALWAYS AS ('front' || char(31) || 'back') VIRTUAL);",
        )
        .replace("'tag', 'front' || char(31) || 'back'", "'tag'")
        .replace(
            "INSERT INTO notes VALUES",
            "INSERT INTO notes (id, mid, tags) VALUES",
        );
    let error = refused(&dir.crafted(&generated));
    assert!(
        error.contains("notes has a generated or hidden column"),
        "{error}"
    );
    let stored = base().replace(
        "lapses integer);",
        "lapses integer, late integer GENERATED ALWAYS AS (due + 1) STORED);",
    );
    let error = refused(&dir.crafted(&stored));
    assert!(
        error.contains("cards has a generated or hidden column"),
        "{error}"
    );
}

/// The reader's connection to a collection holding a table `t` with a trigger, and a
/// view `v` of its own.
fn opened(dir: &Dir) -> rusqlite::Connection {
    let path = dir.crafted(&format!(
        "{}\nCREATE TABLE t (x); CREATE VIEW v AS SELECT 1 AS one;
         CREATE TRIGGER tr AFTER INSERT ON t BEGIN INSERT INTO t VALUES (2); END;",
        base()
    ));
    open(&path, Instant::now() + Duration::from_secs(60)).expect("opened")
}

#[test]
fn no_view_of_the_file_runs() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let view = opened(&dir).query_row("SELECT one FROM v", [], |row| row.get::<_, i64>(0));
    assert!(
        view.as_ref()
            .is_err_and(|e| e.to_string().contains("prohibited")),
        "a view of the file runs: {view:?}"
    );
}

#[test]
fn the_connection_writes_nothing_not_even_a_temporary_table() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let conn = opened(&dir);
    assert!(
        conn.execute("INSERT INTO t VALUES (1)", []).is_err(),
        "read-only"
    );
    let temp = conn.execute_batch("CREATE TEMP TABLE scratch (x)");
    assert!(temp.is_err(), "query_only refuses even a temporary table");
}

#[test]
fn the_connection_is_defensive_its_schema_cannot_be_made_writable() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let conn = opened(&dir);
    conn.execute_batch("PRAGMA writable_schema = ON")
        .expect("asked, as any statement may");
    let writable: i64 = conn
        .query_row("PRAGMA writable_schema", [], |row| row.get(0))
        .expect("writable_schema");
    assert_eq!(writable, 0, "defensive: the schema cannot be made writable");
}

#[test]
fn the_files_schema_is_untrusted_and_its_triggers_are_off() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let conn = opened(&dir);
    let trusted: i64 = conn
        .query_row("PRAGMA trusted_schema", [], |row| row.get(0))
        .expect("trusted_schema");
    assert_eq!(trusted, 0, "the file's schema is not trusted");
    assert!(
        !conn
            .db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER)
            .expect("the trigger setting"),
        "triggers are off"
    );
}

#[test]
fn no_extension_loads_and_no_database_is_attached() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let conn = opened(&dir);
    let extension = conn.query_row("SELECT load_extension('nothing')", [], |row| {
        row.get::<_, i64>(0)
    });
    assert!(
        extension
            .as_ref()
            .is_err_and(|e| e.to_string().contains("not authorized")),
        "{extension:?}"
    );
    let attached = conn.execute_batch("ATTACH ':memory:' AS other");
    assert!(
        attached
            .as_ref()
            .is_err_and(|e| e.to_string().contains("too many attached")),
        "{attached:?}"
    );
}

#[test]
fn a_value_past_what_a_note_may_have_refuses_the_collection() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    // A card's value past what a note may have, though no integer is read from it.
    let long_value = format!(
        "{}\nINSERT INTO cards VALUES (101, 10, 1, 0, 0, 0, 'x' || hex(zeroblob({})), 0, 0, 0, 0);",
        base(),
        MAX_NOTE_BYTES / 2 + 1
    );
    let error = refused(&dir.crafted(&long_value));
    assert!(error.contains("too big"), "{error}");
}

#[test]
fn note_types_past_the_value_col_may_have_refuse_the_collection() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    // A note type whose field's name is past the 8 MiB of `col`'s values.
    let models = format!(
        "{}\nUPDATE col SET models = '{{\"1\":{{\"type\":0,\"flds\":[{{\"name\":\"' || hex(zeroblob(4400000)) || '\",\"ord\":0}}],\"tmpls\":[]}}}}';",
        base()
    );
    let error = refused(&dir.crafted(&models));
    assert!(error.contains("too big"), "{error}");
}

#[test]
fn a_statement_of_the_schema_past_its_length_refuses_the_collection() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let long_create = format!(
        "{}\nCREATE TABLE long_one (x DEFAULT '{}');",
        base(),
        "a".repeat(5_000)
    );
    let error = refused(&dir.crafted(&long_create));
    assert!(
        error.contains("too long") || error.contains("malformed"),
        "{error}"
    );
}

#[test]
fn a_table_past_its_columns_refuses_the_collection() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let mut wide = String::from("CREATE TABLE wide (c0");
    for column in 1..=64 {
        write!(wide, ", c{column}").expect("a column");
    }
    let error = refused(&dir.crafted(&format!("{}\n{wide});", base())));
    assert!(
        error.contains("too many columns") || error.contains("malformed"),
        "{error}"
    );
}

#[test]
fn an_expression_past_its_depth_refuses_the_collection() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let deep = format!(
        "{}\nCREATE TABLE deep (x CHECK ({}1 > 0));",
        base(),
        "1 + ".repeat(70)
    );
    let error = refused(&dir.crafted(&deep));
    assert!(
        error.contains("too large") || error.contains("malformed"),
        "{error}"
    );
}

#[test]
fn the_progress_handler_ends_a_statement_past_the_deadline() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let path = dir.crafted(&format!(
        "{}\nWITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {}) \
         INSERT INTO cards SELECT 1000 + i, 10, 1, 0, 0, 0, 0, 0, 0, 0, 0 FROM n;",
        base(),
        MAX_CARDS - 1
    ));
    let read = read_collection(&path, Instant::now()).map(|c| c.cards.len());
    let error = read.expect_err("a statement past the deadline is ended");
    assert!(error.to_string().contains("interrupt"), "{error}");
}

#[test]
fn a_note_past_its_bytes_or_past_the_notes_budget_is_left_out_and_counted() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let budget = 1024 * 1024;
    let path = dir.crafted(&format!(
        "{}
         INSERT INTO notes VALUES (11, 1, '', hex(zeroblob({half})));
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20) \
         INSERT INTO notes SELECT 100 + i, 1, '', hex(zeroblob(51200)) FROM n;",
        base(),
        half = MAX_NOTE_BYTES / 2 + 1
    ));
    let collection =
        read_collection_within(&path, Instant::now() + Duration::from_secs(60), budget)
            .expect("read, the notes past it left out");
    let large = collection.notes[&11]
        .fields
        .as_ref()
        .expect_err("too large");
    assert!(large.contains("larger than"), "{large}");
    let (kept, past): (Vec<_>, Vec<_>) = (101..=120)
        .map(|id| &collection.notes[&id].fields)
        .partition(|fields| fields.is_ok());
    assert!(!kept.is_empty() && !past.is_empty(), "{} kept", kept.len());
    let held: usize = kept
        .iter()
        .filter_map(|fields| fields.as_ref().ok())
        .flatten()
        .map(String::len)
        .sum();
    assert!(
        i64::try_from(held).is_ok_and(|held| held <= budget),
        "{held} bytes held"
    );
    assert!(
        past.iter()
            .all(|fields| fields.as_ref().is_err_and(|why| why.contains("past the"))),
        "{past:?}"
    );
}

#[test]
fn a_card_a_value_of_which_is_not_an_integer_is_left_out_and_counted() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    let path = dir.crafted(&format!(
        "{}
         INSERT INTO cards VALUES (101, 10, 1, 0, 0, 0, 'soon', 0, 0, 0, 0);
         INSERT INTO cards VALUES (102, 10, 1, 0, 0, 0, 0, 1.5, 0, 0, 0);",
        base()
    ));
    let collection = read(&path).expect("read, the two cards left out");
    assert_eq!(
        collection.cards.len(),
        1,
        "the two cards not of integers are left out"
    );
    let unread: Vec<_> = collection
        .unread
        .iter()
        .map(|u| (u.item.as_str(), u.reason.as_str()))
        .collect();
    assert_eq!(
        unread,
        [
            ("card 101", "its due is not an integer"),
            ("card 102", "its ivl is not an integer")
        ]
    );
}

#[test]
fn no_statement_of_the_reader_sorts_or_makes_a_temporary_table() {
    let _shared = SQLITE_HEAP.blocking_read();
    let dir = Dir::new();
    // Not one id is a rowid here: an ORDER BY or GROUP BY would sort.
    let path = dir.crafted(
        "CREATE TABLE col (crt integer, models text, decks text);
         CREATE TABLE notes (id integer, mid integer, tags text, flds text);
         CREATE TABLE cards (id integer, nid integer, did integer, ord integer, type integer, queue integer, due integer, ivl integer, factor integer, reps integer, lapses integer);
         CREATE TABLE revlog (id integer, cid integer);",
    );
    let conn = open(&path, Instant::now() + Duration::from_secs(60)).expect("opened");
    for sql in [
        NOT_PLAIN_SQL,
        KIND_SQL,
        HIDDEN_SQL,
        COUNT_CARDS_SQL,
        COUNT_NOTES_SQL,
        COL_SQL,
        NOTES_SQL,
        CARDS_SQL,
        REVLOG_SQL,
    ] {
        let mut explained = conn.prepare(&format!("EXPLAIN {sql}")).expect("explained");
        let unbound = std::iter::repeat_n(rusqlite::types::Null, explained.parameter_count());
        let opcodes: Vec<String> = explained
            .query_map(rusqlite::params_from_iter(unbound), |row| {
                row.get::<_, String>(1)
            })
            .expect("the program")
            .collect::<Result<_, _>>()
            .expect("its opcodes");
        for kept_aside in ["SorterOpen", "OpenEphemeral", "OpenAutoindex"] {
            assert!(
                !opcodes.iter().any(|op| op == kept_aside),
                "{sql} has {kept_aside}"
            );
        }
    }
}

#[test]
fn past_its_heap_sqlite_refuses_a_schema_that_would_hold_more() {
    // Every other test of SQLite waits: while this one fills the heap, theirs is full.
    let _alone = SQLITE_HEAP.blocking_write();
    let dir = Dir::new();
    // A partial index's condition is kept in memory for a read-only file (a CHECK is not).
    let list = vec!["0"; 1_900].join(",");
    let mut script = base();
    for table in 0..2_000 {
        write!(
            script,
            "\nCREATE TABLE b{table} (x); CREATE INDEX i{table} ON b{table} (x) WHERE x IN ({list});"
        )
        .expect("a table");
    }
    // Written with no limit on the heap, which this test alone uses while it runs; read
    // with the reader's, which `open` sets again.
    // SAFETY: `sqlite3_hard_heap_limit64` takes a number and reads no memory of ours.
    unsafe { rusqlite::ffi::sqlite3_hard_heap_limit64(0) };
    let path = dir.crafted(&script);
    let error = refused(&path);
    assert!(error.contains("out of memory"), "{error}");
}
