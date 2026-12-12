//! An Anki deck through the hub: the importer's own FSRS cards with their schedules, the
//! media in a private course and a card's medium its source; a second import skipping
//! what is held; and, refused before anything is stored, a plan without FSRS, a view in a
//! table's place, Anki 2.1.50's own format, and collections whose b-trees share their
//! pages, which the reader's child refuses while the server goes on.

use std::io::{Cursor, Write as _};

use fvoci_anki_collection::fixtures::{database, quoted, shared_btree, shared_overflow};
use fvoci_model::fsrs::{FsrsCardList, FsrsSourceJump};
use fvoci_model::new_id;
use serde_json::json;

use super::{commit, count_rows, inspect, upload, zip_of};
use crate::common::{Setup, TEST_WS};
use crate::plans::{check_plan_limit, on as entitlements_on};

const NOW_SECS: i64 = 1_765_000_000;
const CREATED: i64 = 1_700_000_000;

const SCHEMA: &str = "
CREATE TABLE col (id integer primary key, crt integer not null, mod integer not null, scm integer not null, ver integer not null, dty integer not null, usn integer not null, ls integer not null, conf text not null, models text not null, decks text not null, dconf text not null, tags text not null);
CREATE TABLE notes (id integer primary key, guid text not null, mid integer not null, mod integer not null, usn integer not null, tags text not null, flds text not null, sfld integer not null, csum integer not null, flags integer not null, data text not null);
CREATE TABLE cards (id integer primary key, nid integer not null, did integer not null, ord integer not null, mod integer not null, usn integer not null, type integer not null, queue integer not null, due integer not null, ivl integer not null, factor integer not null, reps integer not null, lapses integer not null, left integer not null, odue integer not null, odid integer not null, flags integer not null, data text not null);
CREATE TABLE revlog (id integer primary key, cid integer not null, usn integer not null, ease integer not null, ivl integer not null, lastIvl integer not null, factor integer not null, time integer not null, type integer not null);
";
const MODELS: &str = r#"{"1":{"type":0,"flds":[{"name":"Front","ord":0},{"name":"Back","ord":1}],"tmpls":[{"qfmt":"{{Front}}","afmt":"{{FrontSide}}<hr id=answer>{{Back}}","ord":0}]},"2":{"type":1,"flds":[{"name":"Text","ord":0},{"name":"Back Extra","ord":1}],"tmpls":[{"qfmt":"{{cloze:Text}}","afmt":"{{cloze:Text}}<br>{{Back Extra}}","ord":0}]}}"#;
const DECKS: &str = r#"{"1":{"name":"Default"},"10":{"name":"한국어 어휘"}}"#;

/// A collection written as `schema` (Anki's own unless a test gives another): a basic
/// note reviewed far into the future with an image, and a cloze note of two new cards.
fn collection(schema: &str) -> Vec<u8> {
    if schema != SCHEMA {
        return database(schema);
    }
    let due_day = (NOW_SECS - CREATED) / 86_400 + 3_000;
    database(&format!(
        "{SCHEMA}
         INSERT INTO col VALUES (1, {CREATED}, 0, 0, 11, 0, 0, 0, '{{}}', {models}, {decks}, '{{}}', '{{}}');
         INSERT INTO notes VALUES (100, 'g1', 1, 0, 0, 'vocab', '고양이<img src=\"cat.jpg\">' || char(31) || 'cat', 0, 0, 0, '');
             INSERT INTO notes VALUES (200, 'g2', 2, 0, 0, '', '{{{{c1::서울}}}}은 {{{{c2::한국}}}}의 수도' || char(31) || '', 0, 0, 0, '');
             INSERT INTO cards VALUES (1000, 100, 10, 0, 0, 0, 2, 2, {due_day}, 120, 2300, 12, 1, 0, 0, 0, 0, '');
             INSERT INTO cards VALUES (2000, 200, 10, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, '');
             INSERT INTO cards VALUES (2001, 200, 10, 1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, '');",
        models = quoted(MODELS),
        decks = quoted(DECKS),
    ))
}

pub(crate) fn sample_apkg() -> Vec<u8> {
    let db = collection(SCHEMA);
    zip_of(&[
        ("collection.anki2", &db),
        ("media", br#"{"0": "cat.jpg"}"#),
        ("0", b"\xFF\xD8\xFFjpeg"),
    ])
}

async fn my_cards(client: &crate::common::Client) -> FsrsCardList {
    client
        .get(&format!("{TEST_WS}/learning/fsrs/cards?limit=500"))
        .await
        .json()
}

#[tokio::test]
async fn a_deck_becomes_my_cards_with_their_schedules_and_its_media_a_private_course() {
    let ts = Setup::native().start().await.init_basic().await;
    let upload_id = upload(&ts.client, "vocab.apkg", &sample_apkg()).await;
    let inspected = inspect(&ts.client, &upload_id).await.value();
    assert_eq!(inspected["sourceProduct"], "Anki");
    assert_eq!(inspected["targetModules"], json!(["flashcards", "course"]));
    assert_eq!(
        (&inspected["estimatedItems"], &inspected["attachmentCount"]),
        (&json!(3), &json!(1))
    );

    let committed = commit(&ts.client, &json!({ "uploadId": upload_id }))
        .await
        .value();
    let imported = &committed["summary"]["imported"];
    assert_eq!(
        (
            &imported["flashcards"],
            &imported["courses"],
            &imported["files"]
        ),
        (&json!(3), &json!(1), &json!(1)),
        "{committed}"
    );
    let course = committed["createdContainers"][0]["id"]
        .as_str()
        .expect("the media course")
        .to_owned();

    let cards = my_cards(&ts.client).await;
    assert_eq!(cards.total_count, 3);
    let reviewed = cards
        .cards
        .iter()
        .find(|c| c.card.front.starts_with("고양이"))
        .expect("the basic card");
    assert_eq!(reviewed.card.reps, 12);
    assert!(
        (reviewed.card.stability - 120.0).abs() < 1e-9,
        "the interval is its stability"
    );
    assert!(
        reviewed.card.due_at > NOW_SECS * 1_000,
        "due when Anki had it due"
    );
    // Its deck is a tag; its medium, in the media course, is its source.
    assert_eq!(reviewed.card.deck_container_id, None);
    let source = reviewed.card.source.as_ref().expect("a source");
    assert_eq!(source.container_id.as_deref(), Some(course.as_str()));
    let jump: FsrsSourceJump = ts
        .client
        .get(&format!(
            "{TEST_WS}/learning/fsrs/cards/{}/source",
            reviewed.card.id
        ))
        .await
        .json();
    assert!(jump.available, "the card's medium is its source: {jump:?}");
    assert_eq!(jump.target_title.as_deref(), Some("cat.jpg"));
    let cloze: Vec<_> = cards
        .cards
        .iter()
        .filter(|c| c.card.front.contains("{{c1::서울}}"))
        .collect();
    assert_eq!(cloze.len(), 2);
    assert!(
        cloze.iter().all(|c| c.card.reps == 0),
        "new cards start new"
    );

    // The same deck again, skipping duplicates, adds nothing.
    let again = upload(&ts.client, "vocab.apkg", &sample_apkg()).await;
    let committed = commit(
        &ts.client,
        &json!({ "uploadId": again, "skipDuplicates": true, "keepScheduling": false }),
    )
    .await
    .value();
    assert_eq!(
        committed["summary"]["imported"]["flashcards"], 0,
        "{committed}"
    );
    assert_eq!(my_cards(&ts.client).await.total_count, 3);

    // Another member's cards are theirs alone.
    let peer = ts.add_user("peer").await;
    assert_eq!(my_cards(&peer).await.total_count, 0);
    ts.teardown().await;
}

/// Cards that cannot be stored once the deck's media course is made: the course is
/// deleted and purged, so that the failed import leaves no course, no file and nothing
/// in the Trash. The owner of the tables makes every card's insert fail.
#[tokio::test]
async fn a_deck_whose_cards_cannot_be_stored_leaves_no_media_course() {
    let ts = Setup::native().start().await.init_basic().await;
    for statement in [
        "CREATE FUNCTION test_no_card() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
         RAISE EXCEPTION 'no card is stored'; END $$",
        "CREATE TRIGGER test_no_card BEFORE INSERT ON fsrs_cards \
         FOR EACH ROW EXECUTE FUNCTION test_no_card()",
    ] {
        ts.execute_as_administrator(statement).await;
    }
    let containers = count_rows(&ts, "containers").await;
    let files = count_rows(&ts, "files").await;
    let upload_id = upload(&ts.client, "vocab.apkg", &sample_apkg()).await;
    let failed = commit(&ts.client, &json!({ "uploadId": upload_id })).await;
    assert!(failed.status.is_server_error(), "{}", failed.status);
    assert_eq!(
        count_rows(&ts, "containers").await,
        containers,
        "the media course is purged, not left in the Trash"
    );
    assert_eq!(
        count_rows(&ts, "files").await,
        files,
        "and its medium with it"
    );
    assert_eq!(count_rows(&ts, "fsrs_cards").await, 0);
    ts.teardown().await;
}

#[tokio::test]
async fn a_plan_without_fsrs_refuses_the_deck_before_anything_is_stored() {
    let ts = Setup::native()
        .configure(entitlements_on)
        .start()
        .await
        .init_basic()
        .await;
    let containers = count_rows(&ts, "containers").await;
    let upload_id = upload(&ts.client, "vocab.apkg", &sample_apkg()).await;
    let refused = commit(&ts.client, &json!({ "uploadId": upload_id })).await;
    check_plan_limit(&refused, "can_use_fsrs");
    assert_eq!(
        count_rows(&ts, "containers").await,
        containers,
        "no media course is left"
    );
    assert_eq!(count_rows(&ts, "fsrs_cards").await, 0);
    ts.teardown().await;
}

#[tokio::test]
async fn a_view_in_a_tables_place_and_anki_2_1_50s_format_are_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let hostile = collection(
        "CREATE TABLE col (crt integer, models text, decks text);
         CREATE TABLE cards (id integer, nid integer, did integer, ord integer, type integer, queue integer, due integer, ivl integer, factor integer, reps integer, lapses integer);
         CREATE VIEW notes AS WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM r) SELECT x AS id, 1 AS mid, '' AS tags, '' AS flds FROM r;",
    );
    let upload_id = upload(
        &ts.client,
        "view.apkg",
        &zip_of(&[("collection.anki2", &hostile)]),
    )
    .await;
    let refused = inspect(&ts.client, &upload_id).await;
    refused.check_bad_request();
    assert!(
        refused.error_message().contains("notes is not a table"),
        "{}",
        refused.error_message()
    );

    let modern = zip_of(&[
        ("collection.anki2", b"stub"),
        ("collection.anki21b", b"zstd"),
        ("meta", b"\x08\x03"),
    ]);
    let upload_id = upload(&ts.client, "modern.apkg", &modern).await;
    let refused = inspect(&ts.client, &upload_id).await;
    refused.check_bad_request();
    assert!(
        refused
            .error_message()
            .contains("Support older Anki versions")
    );
    assert_eq!(count_rows(&ts, "fsrs_cards").await, 0);
    ts.teardown().await;
}

async fn source_open(client: &crate::common::Client, card: &str) -> bool {
    let jump: FsrsSourceJump = client
        .get(&format!("{TEST_WS}/learning/fsrs/cards/{card}/source"))
        .await
        .json();
    jump.available
}

#[tokio::test]
async fn the_media_course_goes_to_the_trash_and_back_and_is_purged_without_the_cards() {
    let ts = Setup::native().start().await.init_basic().await;
    let upload_id = upload(&ts.client, "vocab.apkg", &sample_apkg()).await;
    let committed = commit(&ts.client, &json!({ "uploadId": upload_id }))
        .await
        .value();
    let course = committed["createdContainers"][0]["id"]
        .as_str()
        .expect("the media course")
        .to_owned();
    let card = my_cards(&ts.client)
        .await
        .cards
        .into_iter()
        .find(|c| c.card.front.starts_with("고양이"))
        .expect("the basic card")
        .card
        .id;
    assert!(source_open(&ts.client, &card).await);

    ts.client
        .delete(&format!("{TEST_WS}/containers/{course}"))
        .await
        .check_no_content();
    assert_eq!(my_cards(&ts.client).await.total_count, 3, "the cards stay");
    assert!(
        !source_open(&ts.client, &card).await,
        "its medium is in the Trash"
    );

    ts.client
        .post_empty(&format!("{TEST_WS}/containers/{course}/restore"))
        .await
        .check_ok();
    assert!(
        source_open(&ts.client, &card).await,
        "and back with the course"
    );

    ts.client
        .delete(&format!("{TEST_WS}/containers/{course}"))
        .await
        .check_no_content();
    ts.client
        .delete(&format!("{TEST_WS}/trash/containers/{course}"))
        .await
        .check_no_content();
    assert_eq!(
        my_cards(&ts.client).await.total_count,
        3,
        "a purge keeps them too"
    );
    assert!(!source_open(&ts.client, &card).await);
    ts.teardown().await;
}

/// A package of `collection` stored, not deflated: the ratio of a crafted file's pages
/// would trip the archive's guard first.
fn stored_package(collection: &[u8]) -> Vec<u8> {
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file("collection.anki2", options)
        .expect("the entry");
    writer.write_all(collection).expect("its bytes");
    writer.finish().expect("a package").into_inner()
}

/// The copies of collections left in the server's temporary directory.
fn copies_left(ts: &crate::common::TestServer) -> usize {
    std::fs::read_dir(ts.app.config().tmp_dir()).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("anki-"))
            .count()
    })
}

/// R2 N1 and R1's shared overflow pages: read in the server, the first held a core and
/// an import slot for days, the second some 10 GiB. Read in the child, each is refused
/// at once, as its inspection and as its commit; the member is told the deck could not
/// be read, the slot is free for the member's next import (one at a time), and no copy
/// is left.
#[tokio::test]
async fn collections_whose_pages_are_shared_are_refused_by_the_child_and_the_server_goes_on() {
    let ts = Setup::native().start().await.init_basic().await;
    for (name, collection, said) in [
        (
            "shared-btree.apkg",
            shared_btree(5),
            "cards table is damaged",
        ),
        (
            "shared-overflow.apkg",
            shared_overflow(2_000, 50),
            "pages are shared",
        ),
    ] {
        let upload_id = upload(&ts.client, name, &stored_package(&collection)).await;
        let inspected = inspect(&ts.client, &upload_id).await;
        let committed = commit(&ts.client, &json!({ "uploadId": upload_id })).await;
        for refused in [inspected, committed] {
            refused.check_bad_request();
            let message = refused.error_message();
            assert!(
                message.contains("could not be read") && message.contains(said),
                "{message}"
            );
        }
    }
    let upload_id = upload(&ts.client, "vocab.apkg", &sample_apkg()).await;
    inspect(&ts.client, &upload_id).await.check_ok();
    assert_eq!(copies_left(&ts), 0, "no copy of a collection is left");
    assert_eq!(count_rows(&ts, "fsrs_cards").await, 0);
    ts.teardown().await;
}

/// A copy of a collection an import under way left behind when the server stopped (up to
/// 256 MiB) is removed as the next one starts; what else the directory holds stays.
#[tokio::test]
async fn a_collections_copy_a_stopped_import_left_is_swept_at_the_start() {
    let ts = Setup::native().start().await.init_basic().await;
    let tmp = ts.app.config().tmp_dir();
    let left = tmp.join(format!("anki-{}", new_id()));
    tokio::fs::create_dir_all(&left)
        .await
        .expect("a work directory");
    tokio::fs::write(left.join("collection.sqlite"), b"SQLite format 3\0")
        .await
        .expect("a copy");
    let other = tmp.join(format!("notes-anki-{}", new_id()));
    tokio::fs::write(&other, b"not the import's")
        .await
        .expect("another file");
    let removed = ts
        .app
        .housekeeping()
        .sweep_temporary_files()
        .await
        .expect("swept");
    assert!(removed >= 1, "{removed}");
    assert!(!left.exists(), "the copy is gone");
    assert!(other.exists(), "what is not an import's stays");
    tokio::fs::remove_file(&other).await.expect("cleaned up");
    ts.teardown().await;
}
