//! Deck packages as Anki writes them, and as no Anki would: the cards drafted with their
//! schedules and media, a view in a table's place, a package past the cards, Anki
//! 2.1.50's own format, a field that is not UTF-8, and the temporary copy always gone.

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fvoci_model::fsrs::{FSRS_CARD_TEXT_MAX_CHARS, FsrsCardKind, FsrsState};
use fvoci_model::new_id;
use zip::write::SimpleFileOptions;

use super::collection::tests::SQLITE_HEAP;
use super::collection::{MAX_CARDS, read_collection};
use super::{
    MAX_APKG_BYTES, Scheduling, check_package_size, convert_anki, convert_capped, draft_deck,
};
use crate::app::import::bundle::SafeBundle;
use crate::app::import::summary::{BundleLimits, ImportWarningCode};

const NOW: i64 = 1_765_000_000_000;
const CREATED: i64 = 1_700_000_000;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-anki-{}", new_id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("the temp dir {} stays: {error}", self.0.display());
        }
    }
}

const SCHEMA: &str = "
CREATE TABLE col (id integer primary key, crt integer not null, mod integer not null, scm integer not null, ver integer not null, dty integer not null, usn integer not null, ls integer not null, conf text not null, models text not null, decks text not null, dconf text not null, tags text not null);
CREATE TABLE notes (id integer primary key, guid text not null, mid integer not null, mod integer not null, usn integer not null, tags text not null, flds text not null, sfld integer not null, csum integer not null, flags integer not null, data text not null);
CREATE TABLE cards (id integer primary key, nid integer not null, did integer not null, ord integer not null, mod integer not null, usn integer not null, type integer not null, queue integer not null, due integer not null, ivl integer not null, factor integer not null, reps integer not null, lapses integer not null, left integer not null, odue integer not null, odid integer not null, flags integer not null, data text not null);
CREATE TABLE revlog (id integer primary key, cid integer not null, usn integer not null, ease integer not null, ivl integer not null, lastIvl integer not null, factor integer not null, time integer not null, type integer not null);
";

const MODELS: &str = r#"{"1":{"type":0,"flds":[{"name":"Front","ord":0},{"name":"Back","ord":1}],"tmpls":[{"qfmt":"{{Front}}","afmt":"{{FrontSide}}<hr id=answer>{{Back}}","ord":0}]},"2":{"type":1,"flds":[{"name":"Text","ord":0},{"name":"Back Extra","ord":1}],"tmpls":[{"qfmt":"{{cloze:Text}}","afmt":"{{cloze:Text}}<br>{{Back Extra}}","ord":0}]}}"#;
const DECKS: &str = r#"{"1":{"name":"Default"},"10":{"name":"Japanese::Kana"}}"#;

/// A collection of a basic note (reviewed, with an image), a cloze note of two cards (one
/// new, one learning) and, when `extra` says, more statements of the test's own.
fn collection(dir: &Path, extra: &str) -> Vec<u8> {
    let path = dir.join(format!("c-{}.anki2", new_id()));
    let conn = rusqlite::Connection::open(&path).expect("a collection to write");
    conn.execute_batch(SCHEMA).expect("the schema");
    conn.execute(
        "INSERT INTO col VALUES (1, ?1, 0, 0, 11, 0, 0, 0, '{}', ?2, ?3, '{}', '{}')",
        rusqlite::params![CREATED, MODELS, DECKS],
    )
    .expect("col");
    let due_day = (NOW / 1_000 - CREATED) / 86_400 + 5;
    conn.execute_batch(&format!(
        "INSERT INTO notes VALUES (100, 'g1', 1, 0, 0, ' vocab  n5 ', '<div>猫</div><img src=\"cat.jpg\">' || char(31) || 'cat', 0, 0, 0, '');
         INSERT INTO notes VALUES (200, 'g2', 2, 0, 0, '', '{{{{c1::Seoul}}}} is the capital of {{{{c2::Korea}}}}' || char(31) || 'Asia', 0, 0, 0, '');
         INSERT INTO cards VALUES (1000, 100, 10, 0, 0, 0, 2, 2, {due_day}, 30, 2500, 9, 2, 0, 0, 0, 0, '');
         INSERT INTO cards VALUES (2000, 200, 10, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, '');
         INSERT INTO cards VALUES (2001, 200, 10, 1, 0, 0, 1, 1, {soon}, 0, 0, 1, 0, 0, 0, 0, 0, '');
         INSERT INTO revlog VALUES ({last}, 1000, 0, 3, 30, 10, 2500, 5000, 1);
         {extra}",
        soon = NOW / 1_000 + 600,
        last = NOW - 25 * 86_400_000,
    ))
    .expect("the deck's rows");
    drop(conn);
    std::fs::read(&path).expect("the collection's bytes")
}

fn package(path: &Path, entries: &[(&str, &[u8])]) {
    let deflated =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer.start_file(*name, deflated).expect("start entry");
        writer.write_all(bytes).expect("write entry");
    }
    std::fs::write(path, writer.finish().expect("finish").into_inner()).expect("write apkg");
}

async fn convert(
    dir: &TempDir,
    entries: &[(&str, &[u8])],
    scheduling: Scheduling,
    max_file: u64,
) -> Result<super::AnkiDeck, crate::error::AppError> {
    let path = dir.0.join(format!("{}.apkg", new_id()));
    package(&path, entries);
    let bundle = SafeBundle::open(&path, &dir.0, BundleLimits::default()).await?;
    let limits = BundleLimits {
        max_file_bytes: max_file,
        ..BundleLimits::default()
    };
    convert_anki(&bundle, &dir.0, &limits, scheduling, NOW).await
}

fn leftover_copies(dir: &TempDir) -> usize {
    std::fs::read_dir(&dir.0)
        .expect("the temp dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("anki-"))
        .count()
}

#[tokio::test]
async fn cards_are_drafted_with_their_schedules_media_and_tags() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    let db = collection(&dir.0, "");
    let media = br#"{"0": "cat.jpg"}"#;
    let deck = convert(
        &dir,
        &[
            ("collection.anki2", &db),
            ("media", media),
            ("0", b"\xFF\xD8\xFFjpeg"),
        ],
        Scheduling::Keep,
        1 << 20,
    )
    .await
    .expect("a deck");
    assert_eq!(deck.title, "Japanese");
    assert_eq!(deck.drafts.len(), 3);
    let basic = &deck.drafts[0];
    assert_eq!(basic.card.card_kind, FsrsCardKind::Qa);
    assert_eq!(basic.card.front, "猫\n[이미지: cat.jpg]");
    assert_eq!(basic.card.back, "cat");
    assert_eq!(basic.card.tags, ["Japanese::Kana", "vocab", "n5"]);
    assert_eq!(basic.media, ["cat.jpg"]);
    let reviewed = basic.schedule.expect("a reviewed card keeps its schedule");
    assert_eq!(reviewed.state, FsrsState::Review);
    assert!((reviewed.stability - 30.0).abs() < f64::EPSILON);
    assert_eq!(reviewed.last_review_at, Some(NOW - 25 * 86_400_000));
    let (first, second) = (&deck.drafts[1], &deck.drafts[2]);
    assert_eq!(
        (first.card.card_kind, first.card.cloze_index),
        (FsrsCardKind::Cloze, 1)
    );
    assert_eq!(second.card.cloze_index, 2);
    assert!(first.schedule.is_none(), "a new card starts new");
    assert_eq!(second.schedule.map(|s| s.state), Some(FsrsState::Learning));
    assert_eq!(deck.media.len(), 1);
    assert_eq!(deck.media[0].original_name, "cat.jpg");
    assert_eq!(leftover_copies(&dir), 0, "the collection's copy is removed");

    let reset = convert(
        &dir,
        &[("collection.anki2", &db)],
        Scheduling::Reset,
        1 << 20,
    )
    .await
    .expect("a deck");
    assert!(
        reset.drafts.iter().all(|d| d.schedule.is_none()),
        "asked to, every card starts new"
    );
    assert!(
        reset
            .summary
            .warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::MissingLocalAsset)
    );
}

#[tokio::test]
async fn a_view_in_a_tables_place_and_anki_2_1_50s_own_format_are_refused() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    let path = dir.0.join("view.anki2");
    let conn = rusqlite::Connection::open(&path).expect("a collection to write");
    conn.execute_batch(
        "CREATE TABLE col (crt integer, models text, decks text);
         CREATE TABLE real_cards (id integer);
         CREATE TABLE cards (id integer, nid integer, did integer, ord integer, type integer, queue integer, due integer, ivl integer, factor integer, reps integer, lapses integer);
         CREATE VIEW notes AS WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM r) SELECT x AS id, 1 AS mid, '' AS tags, '' AS flds FROM r;",
    )
    .expect("a hostile schema");
    drop(conn);
    let db = std::fs::read(&path).expect("bytes");
    let refused = convert(
        &dir,
        &[("collection.anki2", &db)],
        Scheduling::Keep,
        1 << 20,
    )
    .await
    .map(|d| d.drafts.len());
    let error = refused.expect_err("a view is refused");
    assert_eq!(error.status(), 400);
    assert!(
        error.to_string().contains("notes is not a table"),
        "{error}"
    );

    let modern = convert(
        &dir,
        &[
            ("collection.anki2", b"stub"),
            ("collection.anki21b", b"zstd"),
        ],
        Scheduling::Keep,
        1 << 20,
    )
    .await
    .map(|d| d.drafts.len());
    let error = modern.expect_err("anki21b is refused");
    assert!(
        error.to_string().contains("Support older Anki versions"),
        "{error}"
    );
    assert_eq!(leftover_copies(&dir), 0);
}

#[tokio::test]
async fn a_deck_past_the_cards_is_refused_before_its_rows_are_read() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    let extra = format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {MAX_CARDS}) \
         INSERT INTO cards SELECT 10000 + i, 100, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, '' FROM n;"
    );
    let db = collection(&dir.0, &extra);
    let refused = convert(
        &dir,
        &[("collection.anki2", &db)],
        Scheduling::Keep,
        1 << 20,
    )
    .await
    .map(|d| d.drafts.len());
    assert_eq!(refused.map_err(|e| e.status()), Err(413));
    assert_eq!(leftover_copies(&dir), 0);
}

#[tokio::test]
async fn a_note_not_utf8_or_holding_nul_and_a_medium_past_the_largest_file_are_counted() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    let extra = "INSERT INTO notes VALUES (300, 'g3', 1, 0, 0, '', CAST(x'ff1f41' AS TEXT), 0, 0, 0, '');
                 INSERT INTO cards VALUES (3000, 300, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, '');
                 INSERT INTO notes VALUES (400, 'g4', 1, 0, 0, '', 'a' || char(0) || 'b' || char(31) || 'c', 0, 0, 0, '');
                 INSERT INTO cards VALUES (4000, 400, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, '');";
    let db = collection(&dir.0, extra);
    let big = vec![0_u8; 4096];
    let deck = convert(
        &dir,
        &[
            ("collection.anki21", &db),
            ("media", br#"{"0": "cat.jpg"}"#),
            ("0", &big),
        ],
        Scheduling::Keep,
        1024,
    )
    .await
    .expect("a deck");
    assert_eq!(deck.drafts.len(), 3);
    assert!(
        deck.media.is_empty(),
        "a medium past the largest file is left out"
    );
    assert!(deck.drafts.iter().all(|d| d.media.is_empty()));
    let skipped = &deck.summary.skipped;
    assert!(skipped.iter().any(|w| w.item == "card 3000"), "{skipped:?}");
    assert!(
        skipped.iter().any(|w| w.item == "card 4000"),
        "U+0000: {skipped:?}"
    );
    assert!(skipped.iter().any(|w| w.item == "cat.jpg"), "{skipped:?}");
}

#[tokio::test]
async fn many_cards_of_one_large_note_read_the_note_once() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    // A 200 kB field that does not compress (the archive's ratio guard passes it), and
    // nearly every card the deck may have on its note.
    let extra = "UPDATE notes SET flds = '<b>' || hex(randomblob(100000)) || '</b>' \
                 || char(31) || 'back' WHERE id = 100;
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 4990) \
                 INSERT INTO cards SELECT 20000 + i, 100, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, \
                 0, 0, '' FROM n;";
    let db = collection(&dir.0, extra);
    let drafted = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        convert(
            &dir,
            &[("collection.anki2", &db)],
            Scheduling::Keep,
            1 << 20,
        ),
    )
    .await
    .expect("drafted in time, not once per card")
    .expect("a deck");
    assert_eq!(drafted.drafts.len(), 4993);
    assert!(
        drafted
            .drafts
            .iter()
            .all(|d| d.card.front.chars().count() <= FSRS_CARD_TEXT_MAX_CHARS)
    );
    assert_eq!(leftover_copies(&dir), 0);
}

#[tokio::test]
async fn a_deadline_that_ends_the_import_leaves_no_copy() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    let db = collection(&dir.0, "");
    let path = dir.0.join(format!("{}.apkg", new_id()));
    package(&path, &[("collection.anki2", &db)]);
    let bundle = SafeBundle::open(&path, &dir.0, BundleLimits::default())
        .await
        .expect("a bundle");
    let at_once = BundleLimits {
        parse_timeout: std::time::Duration::ZERO,
        ..BundleLimits::default()
    };
    let timed_out = convert_anki(&bundle, &dir.0, &at_once, Scheduling::Keep, NOW)
        .await
        .map(|d| d.drafts.len());
    let error = timed_out.expect_err("past its deadline");
    assert!(error.to_string().contains("parse timeout"), "{error}");
    assert_eq!(
        leftover_copies(&dir),
        0,
        "the deadline's path removes the copy"
    );
}

/// The reader's progress handler ends a read past the deadline, and the draft looks at it
/// again before each card, so that no deck read in time is drafted past it.
#[tokio::test]
async fn a_deck_read_in_time_is_not_drafted_past_its_deadline() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    let path = dir.0.join("read.anki2");
    std::fs::write(&path, collection(&dir.0, "")).expect("the collection written");
    let later = Instant::now() + Duration::from_secs(60);
    let read = read_collection(&path, later).expect("a collection read in time");
    assert!(draft_deck(&read, Scheduling::Keep, NOW, later).is_some());
    assert!(
        draft_deck(&read, Scheduling::Keep, NOW, Instant::now()).is_none(),
        "past its deadline no card is drafted"
    );
}

#[tokio::test]
async fn a_collection_past_its_copys_cap_is_refused_and_leaves_no_copy() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    let db = collection(&dir.0, "");
    let path = dir.0.join(format!("{}.apkg", new_id()));
    package(&path, &[("collection.anki2", &db)]);
    let bundle = SafeBundle::open(&path, &dir.0, BundleLimits::default())
        .await
        .expect("a bundle");
    let capped = convert_capped(
        &bundle,
        &dir.0,
        &BundleLimits::default(),
        Scheduling::Keep,
        NOW,
        4096,
    )
    .await
    .map(|d| d.drafts.len());
    assert_eq!(capped.map_err(|e| e.status()), Err(413));
    assert_eq!(leftover_copies(&dir), 0);
}

#[tokio::test]
async fn a_package_past_its_size_is_refused_by_its_size_alone() {
    let dir = TempDir::new();
    let path = dir.0.join("large.apkg");
    let file = std::fs::File::create(&path).expect("a package");
    // Sparse: nothing of it is written.
    file.set_len(MAX_APKG_BYTES + 1).expect("its size");
    let refused = check_package_size(&path).await;
    assert_eq!(refused.map_err(|e| e.status()), Err(413));
    file.set_len(MAX_APKG_BYTES).expect("its size");
    check_package_size(&path).await.expect("at the cap, read");
}

#[tokio::test]
async fn every_medium_a_card_shows_is_staged_and_a_buried_card_is_not_suspended() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    let extra = "UPDATE notes SET flds = '<img src=\"cat.jpg\">猫' || char(31) || '[sound:cat.mp3] cat' WHERE id = 100;
                 UPDATE cards SET queue = -3 WHERE id = 2000;
                 UPDATE cards SET queue = -1 WHERE id = 2001;";
    let db = collection(&dir.0, extra);
    let deck = convert(
        &dir,
        &[
            ("collection.anki2", &db),
            ("media", br#"{"0": "cat.jpg", "1": "cat.mp3"}"#),
            ("0", b"\xFF\xD8\xFFjpeg"),
            ("1", b"ID3mp3"),
        ],
        Scheduling::Keep,
        1 << 20,
    )
    .await
    .expect("a deck");
    assert_eq!(deck.drafts[0].media, ["cat.jpg", "cat.mp3"]);
    let staged: Vec<_> = deck
        .media
        .iter()
        .map(|f| f.original_name.as_str())
        .collect();
    assert_eq!(staged, ["cat.jpg", "cat.mp3"]);
    let suspended = |at: usize| {
        deck.drafts[at]
            .card
            .tags
            .iter()
            .any(|t| t == "anki-suspended")
    };
    assert!(!suspended(1), "buried for a day, not suspended");
    assert!(suspended(2));
}

#[tokio::test]
async fn a_note_type_with_a_typed_answer_keeps_it_on_the_back() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    let typed = r#"{"3":{"type":0,"flds":[{"name":"Front","ord":0},{"name":"Back","ord":1}],"tmpls":[{"qfmt":"{{Front}}\n\n{{type:Back}}","afmt":"{{Front}}\n\n<hr id=answer>\n\n{{type:Back}}","ord":0}]}}"#;
    let extra = format!(
        "UPDATE col SET models = '{typed}';
         UPDATE notes SET mid = 3 WHERE id = 100;
         DELETE FROM cards WHERE nid = 200;"
    );
    let db = collection(&dir.0, &extra);
    let deck = convert(
        &dir,
        &[("collection.anki2", &db)],
        Scheduling::Keep,
        1 << 20,
    )
    .await
    .expect("a deck");
    assert_eq!(deck.drafts.len(), 1, "{:?}", deck.summary.skipped);
    assert_eq!(deck.drafts[0].card.front, "猫\n[이미지: cat.jpg]");
    assert_eq!(deck.drafts[0].card.back, "cat");
}

#[tokio::test]
async fn the_cards_past_the_text_a_deck_is_drafted_with_are_left_out_and_counted() {
    let _shared = SQLITE_HEAP.read().await;
    let dir = TempDir::new();
    // Every card of the one note keeps two sides of 10,000 two-byte characters.
    let extra = format!(
        "UPDATE notes SET flds = replace(hex(zeroblob(10000)), '00', 'é') || char(31) \
         || replace(hex(zeroblob(10000)), '00', 'é') WHERE id = 100;
         DELETE FROM cards WHERE nid = 200;
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {}) \
         INSERT INTO cards SELECT 30000 + i, 100, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, \
         0, 0, '' FROM n;",
        MAX_CARDS - 1
    );
    let db = collection(&dir.0, &extra);
    let deck = convert(
        &dir,
        &[("collection.anki2", &db)],
        Scheduling::Keep,
        1 << 20,
    )
    .await
    .expect("a deck");
    let kept: usize = deck
        .drafts
        .iter()
        .map(|d| d.card.front.len() + d.card.back.len())
        .sum();
    assert!(kept <= 64 * 1024 * 1024, "{kept} bytes of cards kept");
    assert!(deck.drafts.len() < 5_000 && !deck.drafts.is_empty());
    assert!(
        deck.summary
            .skipped
            .iter()
            .any(|w| w.reason.contains("bytes of cards a deck is read with")),
        "{:?}",
        deck.summary.skipped.first()
    );
}
