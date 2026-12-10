//! Collections no Anki writes, each built here against one protection of the reader:
//! with that protection taken away, its test fails. They are read in this process, as
//! the child would read them, and what it writes is taken as the parent takes it.

use std::fmt::Write as _;
use std::num::NonZeroU64;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use rusqlite::config::DbConfig;
use rusqlite::functions::FunctionFlags;

use super::super::{answer_in_process, mend_header, take_collection};
use super::{
    CARDS_SQL, COL_SQL, HIDDEN_SQL, KIND_SQL, NOT_PLAIN_SQL, NOTES_SQL, REVLOG_SQL, Reading, settle,
};
use crate::fixtures::{base, database, shared_btree, shared_overflow, tables};
use crate::wire::Refusal;
use crate::wire::assemble::decode;
use crate::{Collection, Limits};

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

fn read_with(bytes: &[u8], limits: &Limits, deadline: Instant) -> Result<Collection, Refusal> {
    let answer = answer_in_process(bytes, limits, deadline).expect("an answer");
    decode(&answer, limits)
}

fn read(script: &str) -> Result<Collection, Refusal> {
    read_with(&database(script), &Limits::default(), soon())
}

fn refused(script: &str) -> String {
    refusal(read(script))
}

fn refusal(read: Result<Collection, Refusal>) -> String {
    match read {
        Ok(collection) => panic!("read: {:?}", collection.notes.keys()),
        Err(refusal) => format!("{refusal:?}"),
    }
}

/// The reader's connection to a collection holding a table `t` with a trigger, and a
/// view `v` of its own: settled, nothing of it read yet.
fn opened() -> Connection {
    let bytes = database(&format!(
        "{}\nCREATE TABLE t (x); CREATE VIEW v AS SELECT 1 AS one;
         CREATE TRIGGER tr AFTER INSERT ON t BEGIN INSERT INTO t VALUES (2); END;",
        base()
    ));
    let length = u64::try_from(bytes.len()).expect("a length");
    let Ok(Ok(mut conn)) = take_collection(&mut &bytes[..], length) else {
        panic!("the collection is held");
    };
    settle(&mut conn, &Limits::default(), soon()).expect("settled");
    conn
}

#[test]
fn a_plain_collection_is_read_and_its_last_review_is_the_latest() {
    let collection = read(&base()).expect("a plain collection");
    assert_eq!(collection.cards.len(), 1);
    let fields = collection.notes[&10].fields.as_deref().expect("its fields");
    let texts: Vec<&str> = fields.iter().map(|side| side.text.as_str()).collect();
    assert_eq!(texts, ["front", "back"]);
    assert_eq!(collection.notes[&10].tags, ["tag"]);
    assert_eq!(collection.last_reviews.get(&100), Some(&7));
    assert_eq!(
        collection.last_reviews.len(),
        1,
        "no card of the deck: not kept"
    );
    assert_eq!(collection.decks[&1], "Default");
}

#[test]
fn a_collection_anki_left_in_wal_mode_is_read() {
    let mut bytes = database(&base());
    bytes[18] = 2;
    bytes[19] = 2;
    let mut mended = bytes.clone();
    mend_header(&mut mended);
    assert_eq!(&mended[18..20], [1, 1], "a rollback journal");
    let collection = read_with(&bytes, &Limits::default(), soon()).expect("read");
    assert_eq!(collection.cards.len(), 1);
}

#[test]
fn a_virtual_table_anywhere_refuses_the_collection() {
    let fts_notes = base().replace(
        "CREATE TABLE notes (id integer primary key, mid integer, tags text, flds text);",
        "CREATE VIRTUAL TABLE notes USING fts4(id, mid, tags, flds);",
    );
    let error = refused(&fts_notes);
    assert!(error.contains("notes is not a plain table"), "{error}");
    let beside = format!(
        "{}\nCREATE VIRTUAL TABLE search USING fts5(body); INSERT INTO search VALUES ('x');",
        base()
    );
    let error = refused(&beside);
    assert!(error.contains("search is not a plain table"), "{error}");
}

#[test]
fn a_view_in_a_tables_place_refuses_the_collection() {
    let view = base()
        .replace(
            "CREATE TABLE notes (id integer primary key, mid integer, tags text, flds text);",
            "CREATE TABLE real_notes (id integer primary key, mid integer, tags text, flds text);
             CREATE VIEW notes AS SELECT * FROM real_notes;",
        )
        .replace("INSERT INTO notes", "INSERT INTO real_notes");
    let error = refused(&view);
    assert!(error.contains("notes is not a table"), "{error}");
}

#[test]
fn a_table_without_rowids_or_with_a_column_named_as_its_rowid_refuses_the_collection() {
    let without = base().replace(
        "CREATE TABLE notes (id integer primary key, mid integer, tags text, flds text);",
        "CREATE TABLE notes (id integer primary key, mid integer, tags text, flds text) WITHOUT ROWID;",
    );
    let error = refused(&without);
    assert!(
        error.contains("notes is not a table with rowids"),
        "{error}"
    );
    let named = base().replace(
        "CREATE TABLE revlog (id integer primary key, cid integer);",
        "CREATE TABLE revlog (id integer primary key, cid integer, _ROWID_ integer);",
    );
    let error = refused(
        &named
            .replace("VALUES (5, 100)", "VALUES (5, 100, 0)")
            .replace("VALUES (7, 100)", "VALUES (7, 100, 0)")
            .replace("VALUES (9, 999)", "VALUES (9, 999, 0)"),
    );
    assert!(error.contains("one named as its rowid: _ROWID_"), "{error}");
}

#[test]
fn a_generated_column_refuses_the_collection() {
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
    let error = refused(&generated);
    assert!(
        error.contains("notes has a generated or hidden column"),
        "{error}"
    );
    let stored = base().replace(
        "lapses integer);",
        "lapses integer, late integer GENERATED ALWAYS AS (due + 1) STORED);",
    );
    let error = refused(&stored);
    assert!(
        error.contains("cards has a generated or hidden column"),
        "{error}"
    );
}

#[test]
fn text_other_than_utf8_refuses_the_collection() {
    let error = refused(&format!("PRAGMA encoding = 'UTF-16le';\n{}", base()));
    assert!(error.contains("its text is UTF-16le"), "{error}");
}

#[test]
fn no_view_of_the_file_runs() {
    let view = opened().query_row("SELECT one FROM v", [], |row| row.get::<_, i64>(0));
    assert!(
        view.as_ref()
            .is_err_and(|e| e.to_string().contains("prohibited")),
        "a view of the file runs: {view:?}"
    );
}

#[test]
fn the_connection_writes_nothing_not_even_a_temporary_table_and_keeps_its_temporary_storage_in_memory()
 {
    let conn = opened();
    assert!(
        conn.execute("INSERT INTO t VALUES (1)", []).is_err(),
        "read-only"
    );
    let temp = conn.execute_batch("CREATE TEMP TABLE scratch (x)");
    assert!(temp.is_err(), "query_only refuses even a temporary table");
    let store: i64 = conn
        .query_row("PRAGMA temp_store", [], |row| row.get(0))
        .expect("temp_store");
    assert_eq!(store, 2, "in memory");
}

#[test]
fn the_connection_is_defensive_its_schema_cannot_be_made_writable() {
    let conn = opened();
    conn.execute_batch("PRAGMA writable_schema = ON")
        .expect("asked, as any statement may");
    let writable: i64 = conn
        .query_row("PRAGMA writable_schema", [], |row| row.get(0))
        .expect("writable_schema");
    assert_eq!(writable, 0, "defensive: the schema cannot be made writable");
}

#[test]
fn the_files_schema_is_untrusted_and_its_triggers_are_off() {
    let conn = opened();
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
    let conn = opened();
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
fn a_collection_with_sqlites_statistics_is_read() {
    // `sqlite_stat4` is read, and sorted, by SQLite itself as the schema loads: in
    // memory, where the filter of the child lets it.
    let mut script = base();
    script.push_str("\nCREATE INDEX by_type ON notes (mid);");
    for id in 11..200 {
        write!(script, "\nINSERT INTO notes VALUES ({id}, 1, '', 'x');").expect("a note");
    }
    script.push_str("\nANALYZE;");
    let collection = read(&script).expect("read");
    assert_eq!(collection.notes.len(), 190);
}

#[test]
fn a_value_past_what_a_note_may_have_refuses_the_collection() {
    let half = Limits::default().note_bytes.get() / 2 + 1;
    // A card's value past what a note may have, though no integer is read from it.
    let error = refused(&format!(
        "{}\nINSERT INTO cards VALUES (101, 10, 1, 0, 0, 0, 'x' || hex(zeroblob({half})), 0, 0, 0, 0);",
        base(),
    ));
    assert!(error.contains("too big"), "{error}");
}

#[test]
fn note_types_past_the_value_col_may_have_refuse_the_collection() {
    // A note type whose field's name is past the 8 MiB of `col`'s values.
    let error = refused(&format!(
        "{}\nUPDATE col SET models = '{{\"1\":{{\"type\":0,\"flds\":[{{\"name\":\"' || hex(zeroblob(4400000)) || '\",\"ord\":0}}],\"tmpls\":[]}}}}';",
        base()
    ));
    assert!(error.contains("too big"), "{error}");
}

#[test]
fn the_schema_past_its_statements_columns_or_depth_refuses_the_collection() {
    let long = format!(
        "{}\nCREATE TABLE long_one (x DEFAULT '{}');",
        base(),
        "a".repeat(5_000)
    );
    let mut wide = String::from("CREATE TABLE wide (c0");
    for column in 1..=64 {
        write!(wide, ", c{column}").expect("a column");
    }
    let wide = format!("{}\n{wide});", base());
    let deep = format!(
        "{}\nCREATE TABLE deep (x CHECK ({}1 > 0));",
        base(),
        "1 + ".repeat(70)
    );
    for (script, said) in [
        (long, "too long"),
        (wide, "too many columns"),
        (deep, "too large"),
    ] {
        let error = refused(&script);
        assert!(
            error.contains(said) || error.contains("malformed"),
            "{error}"
        );
    }
}

#[test]
fn the_progress_handler_ends_a_statement_past_the_deadline() {
    let bytes = database(&format!(
        "{}\nWITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 4999) \
         INSERT INTO cards SELECT 1000 + i, 10, 1, 0, 0, 0, 0, 0, 0, 0, 0 FROM n;",
        base(),
    ));
    let error = refusal(read_with(&bytes, &Limits::default(), Instant::now()));
    assert!(error.contains("interrupt"), "{error}");
}

#[test]
fn more_cards_than_the_limit_refuse_the_collection_without_counting_them() {
    let bytes = database(&format!(
        "{}\nINSERT INTO cards VALUES (101, 10, 1, 0, 0, 0, 0, 0, 0, 0, 0);
         INSERT INTO cards VALUES (102, 10, 1, 0, 0, 0, 0, 0, 0, 0, 0);",
        base(),
    ));
    let limits = Limits {
        cards: 2.try_into().expect("two"),
        ..Limits::default()
    };
    assert_eq!(
        read_with(&bytes, &limits, soon()),
        Err(Refusal::TooManyCards(3))
    );
}

#[test]
fn a_btree_whose_pages_are_shared_refuses_the_collection_at_its_second_row() {
    let started = Instant::now();
    let error = refusal(read_with(&shared_btree(5), &Limits::default(), soon()));
    assert!(error.contains("cards table is damaged"), "{error}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn notes_whose_overflow_pages_are_shared_refuse_the_collection() {
    let bytes = shared_overflow(2_000, 50);
    let error = refusal(read_with(&bytes, &Limits::default(), soon()));
    assert!(error.contains("their pages are shared"), "{error}");
}

/// A collection of `count` notes of `fields` and `tags` bytes each, beside note 10.
fn notes_of(count: u32, fields: u32, tags: u32) -> String {
    format!(
        "{}\nWITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {count}) \
         INSERT INTO notes SELECT 100 + i, 1, \
         substr(replace(hex(zeroblob({tags})), '00', ' a' || i), 1, {tags}), \
         hex(zeroblob({fields})) FROM n;",
        base(),
        fields = fields / 2,
    )
}

fn small_budget() -> Limits {
    Limits {
        notes_bytes: NonZeroU64::new(1024 * 1024).expect("1 MiB"),
        ..Limits::default()
    }
}

#[test]
fn a_note_past_its_bytes_or_past_the_notes_budget_is_left_out_with_no_tags() {
    let half = Limits::default().note_bytes.get() / 2 + 1;
    let script = format!(
        "{}\nINSERT INTO notes VALUES (11, 1, 'big', hex(zeroblob({half})));",
        notes_of(20, 51_200, 100_000)
    );
    let collection = read_with(&database(&script), &small_budget(), soon()).expect("read");
    let large = collection.notes[&11]
        .fields
        .as_ref()
        .expect_err("too large");
    assert!(large.contains("larger than"), "{large}");
    let (kept, past): (Vec<_>, Vec<_>) = (101..=120)
        .map(|id| &collection.notes[&id])
        .partition(|note| note.fields.is_ok());
    assert!(!kept.is_empty() && !past.is_empty(), "{} kept", kept.len());
    assert!(
        past.iter().all(|note| note.tags.is_empty()
            && note
                .fields
                .as_ref()
                .is_err_and(|why| why.contains("past the"))),
        "a note left out keeps no tags"
    );
    let held: usize = kept
        .iter()
        .map(|note| {
            let fields = note.fields.as_ref().expect("kept");
            fields.iter().map(|side| side.text.len()).sum::<usize>()
                + note.tags.iter().map(String::len).sum::<usize>()
        })
        .sum();
    assert!(held <= 1024 * 1024, "{held} bytes held");
    assert!(
        kept.iter()
            .all(|note| note.tags.len() <= 20 && note.tags.iter().all(|t| t.len() <= 64)),
        "the tags a card keeps"
    );
}

#[test]
fn a_note_left_out_for_its_fields_or_for_what_the_parent_holds_keeps_no_tags() {
    // CodeRabbit on #322: a note whose fields were refused kept its tags. Fields that
    // are not text leave a note out, and so does what the parent would hold of it past
    // what is left; either way with no tags, as the parent asks of a note left out.
    let script = format!(
        "{}\nINSERT INTO notes VALUES (11, 1, 'kept away', X'FF');",
        base()
    );
    let collection = read(&script).expect("read");
    let note = &collection.notes[&11];
    assert!(
        note.fields
            .as_ref()
            .is_err_and(|why| why.contains("not UTF-8")),
        "{:?}",
        note.fields
    );
    assert!(note.tags.is_empty(), "{:?}", note.tags);
    let bytes = database(&base());
    let limits = Limits::default();
    let length = u64::try_from(bytes.len()).expect("a length");
    let Ok(Ok(mut conn)) = take_collection(&mut &bytes[..], length) else {
        panic!("the collection is held");
    };
    settle(&mut conn, &limits, soon()).expect("settled");
    let mut reading = Reading {
        limits: &limits,
        output: Vec::new(),
        collection_bytes: length,
        read: 0,
        notes_left: limits.notes_bytes.get(),
        // What the parent holds of the notes is spent: note 10's fields and tags fit
        // what SQLite hands over, not what is left of it.
        kept_left: 1,
    };
    assert!(reading.read(&conn).is_ok(), "read");
    let mut answer = crate::wire::REPLY_MAGIC.to_vec();
    answer.extend(reading.output);
    crate::wire::Body::default()
        .write(&mut answer, crate::wire::tag::END)
        .expect("its end");
    let collection = decode(&answer, &limits).expect("read");
    let note = &collection.notes[&10];
    assert!(
        note.fields
            .as_ref()
            .is_err_and(|why| why.contains("past the")),
        "{:?}",
        note.fields
    );
    assert!(note.tags.is_empty(), "{:?}", note.tags);
}

#[test]
fn sqlite_hands_over_no_more_bytes_of_notes_than_their_budget() {
    // R3: 40 notes of 150 KiB each, under the 256 KiB of a note: their budget of 1 MiB
    // holds six, and SQLite handed over every one of them before, some 6 MiB, to have
    // all but six left out.
    let bytes = database(&notes_of(40, 51_200, 100_000));
    let limits = small_budget();
    let length = u64::try_from(bytes.len()).expect("a length");
    let Ok(Ok(mut conn)) = take_collection(&mut &bytes[..], length) else {
        panic!("the collection is held");
    };
    settle(&mut conn, &limits, soon()).expect("settled");
    let budget = limits.notes_bytes.get();
    let mut reading = Reading {
        limits: &limits,
        output: Vec::new(),
        collection_bytes: length,
        read: 0,
        notes_left: budget,
        kept_left: budget,
    };
    assert!(reading.read(&conn).is_ok(), "read");
    assert!(
        reading.read <= budget && reading.read > budget / 2,
        "{} bytes of notes handed over, of a budget of {budget}",
        reading.read
    );
    let mut answer = crate::wire::REPLY_MAGIC.to_vec();
    answer.extend(reading.output);
    crate::wire::Body::default()
        .write(&mut answer, crate::wire::tag::END)
        .expect("its end");
    let collection = decode(&answer, &limits).expect("read");
    let kept = (101..=140)
        .filter(|id| collection.notes[id].fields.is_ok())
        .count();
    assert_eq!(kept, 6, "as many kept as before");
}

#[test]
fn an_index_that_lies_about_the_notes_bytes_is_not_believed() {
    // R2 N2b: an index on the reader's own expression, written by a SQLite whose
    // `octet_length` answers 0; a reader that let it stand in would charge nothing.
    let mut conn = Connection::open_in_memory().expect("a database");
    conn.create_scalar_function(
        "octet_length",
        1,
        FunctionFlags::SQLITE_DETERMINISTIC,
        |_| Ok(0_i64),
    )
    .expect("the lying function");
    let anki_notes = "CREATE TABLE notes (id integer primary key, guid text, mid integer, \
         mod integer, usn integer, tags text, flds text, sfld integer, csum integer, \
         flags integer, data text);";
    let script = tables().replace(
        "CREATE TABLE notes (id integer primary key, mid integer, tags text, flds text);",
        anki_notes,
    );
    conn.execute_batch(&format!(
        "{script}
         CREATE INDEX lie ON notes (mid, (octet_length(flds) + coalesce(octet_length(tags), 0)), flds, tags);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 30) \
         INSERT INTO notes SELECT i, '', 1, 0, 0, '', hex(zeroblob(30000)), 0, 0, 0, '' FROM n;"
    ))
    .expect("the lying collection");
    let bytes = conn
        .serialize(rusqlite::MAIN_DB)
        .expect("its bytes")
        .to_vec();
    let collection = read_with(&bytes, &small_budget(), soon()).expect("read");
    let past = collection
        .notes
        .values()
        .filter(|note| note.fields.is_err())
        .count();
    assert!(past > 0 && past < 30, "{past} of 30 notes past the budget");
}

#[test]
fn a_card_a_value_of_which_is_not_an_integer_is_left_out_and_counted() {
    let collection = read(&format!(
        "{}
         INSERT INTO cards VALUES (101, 10, 1, 0, 0, 0, 'soon', 0, 0, 0, 0);
         INSERT INTO cards VALUES (102, 10, 1, 0, 0, 0, 0, 1.5, 0, 0, 0);",
        base()
    ))
    .expect("read, the two cards left out");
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
fn no_statement_of_the_reader_sorts_counts_a_table_or_reads_an_index() {
    // Not one id is a rowid here, and every column is indexed: an ORDER BY or GROUP BY
    // would sort, and a scan could use an index.
    let mut conn = Connection::open_in_memory().expect("a database");
    conn.execute_batch(&format!(
        "{}
         CREATE INDEX n_all ON notes (id, mid, tags, flds);
         CREATE INDEX c_all ON cards (id, nid, did, ord, type, queue, due, ivl, factor, reps, lapses);
         CREATE INDEX r_all ON revlog (cid, id);",
        tables()
    ))
    .expect("the schema");
    settle(&mut conn, &Limits::default(), soon()).expect("settled");
    for sql in [
        NOT_PLAIN_SQL,
        KIND_SQL,
        HIDDEN_SQL,
        COL_SQL,
        NOTES_SQL,
        CARDS_SQL,
        REVLOG_SQL,
    ] {
        let mut explained = conn.prepare(&format!("EXPLAIN {sql}")).expect("explained");
        let unbound = std::iter::repeat_n(rusqlite::types::Null, explained.parameter_count());
        let program: Vec<(String, String)> = explained
            .query_map(rusqlite::params_from_iter(unbound), |row| {
                let p4 = row.get_ref(5)?.as_str().map_or_default(str::to_owned);
                Ok((row.get(1)?, p4))
            })
            .expect("the program")
            .collect::<Result<_, _>>()
            .expect("its opcodes");
        for kept_aside in ["SorterOpen", "OpenEphemeral", "OpenAutoindex", "Count"] {
            assert!(
                !program.iter().any(|(op, _)| op == kept_aside),
                "{sql} has {kept_aside}"
            );
        }
        for index in ["n_all", "c_all", "r_all"] {
            assert!(
                !program.iter().any(|(_, p4)| p4.contains(index)),
                "{sql} reads {index}"
            );
        }
    }
}
