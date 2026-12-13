//! The member's own data download holds their records in the trash too, each marked as
//! in the trash, in `trash/` and in the manifest's `trash`: the cards, pages, entries,
//! notes and comments they wrote that are in the trash, the containers they made that
//! are, the trips among them, and their own course records of a course in the trash.
//! What another member wrote is in no archive but theirs, in a container in the trash
//! the member made too; what the trash was emptied of for good is in none.

mod r1;

use std::collections::BTreeMap;

use fvoci_model::BlockType;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WS};
use crate::personal_export_kinds::{archive, doc, id_of, journal_with, json_entry, made};
use crate::personal_export_own::{everything, holds_only, let_edit, page_in, record_in_course};
use crate::trash_valve_feedback::confirm_password;

/// What the archive holds in `trash/` of the folder `name` under the folder of `kind`,
/// in whichever workspace's folder: each entry by its path within that folder.
fn in_trash(
    entries: &BTreeMap<String, String>,
    kind: &str,
    name: &str,
) -> BTreeMap<String, String> {
    entries
        .iter()
        .filter_map(|(path, text)| {
            let mut parts = path.splitn(5, '/');
            let found = parts.next() == Some("trash")
                && parts.next() == Some(kind)
                && parts.next().is_some()
                && parts.next() == Some(name);
            let rest = parts.next().filter(|_| found)?;
            Some((rest.to_owned(), text.clone()))
        })
        .collect()
}

/// `trashed.json` of the folder `name` of `kind` in `trash/`, which the archive holds.
fn trashed(entries: &BTreeMap<String, String>, kind: &str, name: &str) -> Value {
    let held = in_trash(entries, kind, name);
    assert!(
        held.contains_key("trashed.json"),
        "trash/{kind}/…/{name}: {:?}",
        entries.keys().collect::<Vec<_>>()
    );
    json_entry(&held, "trashed.json")
}

/// The titles of the blocks of `trashed` (a `trashed.json`), each checked to be marked
/// as in the trash.
fn titles(trashed: &Value) -> Vec<String> {
    let blocks = trashed["blocks"].as_array().expect("a list of blocks");
    blocks
        .iter()
        .map(|block| {
            assert_eq!(block["inTrash"], true, "marked as in the trash: {block}");
            block["title"].as_str().expect("a title").to_owned()
        })
        .collect()
}

/// The manifest's count of `count` in what the archive holds in the trash.
fn trash_counted(entries: &BTreeMap<String, String>, count: &str) -> Value {
    json_entry(entries, "manifest.json")["trash"]["counts"][count].clone()
}

/// Whether the manifest lists a folder of `trash/` ending in `/{name}`.
fn trash_lists(entries: &BTreeMap<String, String>, name: &str) -> bool {
    let manifest = json_entry(entries, "manifest.json");
    let suffix = format!("/{name}");
    manifest["trash"]["folders"]
        .as_array()
        .expect("the folders of the trash")
        .iter()
        .any(|folder| {
            folder
                .as_str()
                .is_some_and(|folder| folder.ends_with(&suffix))
        })
}

/// Deletes as `client` the cards `cards` of the board `board`: they go to the trash.
async fn trash_cards(client: &Client, board: &str, cards: &[&str]) {
    let path = format!("{TEST_WS}/boards/{board}/cards/batch-delete");
    let deleted = client.post(&path, &json!({"cardIds": cards})).await;
    assert!(deleted.status.is_success(), "{}", deleted.text());
}

/// Deletes as `client` what is at `path`: it goes to the trash.
async fn trash_at(client: &Client, path: &str) {
    let deleted = client.delete(path).await;
    assert!(deleted.status.is_success(), "{path}: {}", deleted.text());
}

/// Trashes the container `container_id` as `client`, who may.
async fn trash_container(client: &Client, container_id: &str) {
    trash_at(client, &format!("{TEST_WS}/containers/{container_id}")).await;
}

/// A card, a page, a journal entry and a comment each of the two members wrote, in
/// live containers, deleted by their writers: each one's archive holds theirs, marked
/// as in the trash, under the live container's title, and none of the other's.
#[tokio::test]
async fn blocks_in_the_trash_are_in_their_writers_archive_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);
    let board = json!({"title": "Shared Board", "visibility": "open"});
    let board = id_of(&made(b, &format!("{TEST_WS}/boards"), &board).await);
    let_edit(b, &board, &a_id).await;
    let cards = format!("{TEST_WS}/boards/{board}/cards");
    let live = id_of(&made(b, &cards, &json!({"title": "Live card"})).await);
    let comments = format!("{cards}/{live}/comments");
    let mut remarks = Vec::new();
    for (client, text) in [(a, "Remark by A"), (b, "Remark by B")] {
        let remark = made(client, &comments, &json!({"body": doc(text)})).await;
        remarks.push((client, id_of(&remark)));
    }
    for (client, title) in [(a, "Card by A"), (b, "Card by B")] {
        let card = id_of(&made(client, &cards, &json!({"title": title})).await);
        trash_cards(client, &board, &[&card]).await;
    }
    for (client, remark) in &remarks {
        trash_at(client, &format!("{comments}/{remark}")).await;
    }
    let wiki = json!({"title": "Shared Wiki", "visibility": "open"});
    let wiki = id_of(&made(a, &format!("{TEST_WS}/wikis"), &wiki).await);
    let_edit(a, &wiki, &b_id).await;
    for (client, title) in [(a, "Page by A"), (b, "Page by B")] {
        let page = page_in(client, &wiki, title).await;
        trash_at(client, &format!("{TEST_WS}/wikis/{wiki}/pages/{page}")).await;
    }
    let journal = journal_with(a, TEST_WS, "Team Log", &[]).await;
    let_edit(a, &journal, &b_id).await;
    let entries = format!("{TEST_WS}/journals/{journal}/entries");
    for (client, title) in [(a, "Entry by A"), (b, "Entry by B")] {
        let entry = json!({"title": title, "body": doc(title)});
        let entry = id_of(&made(client, &entries, &entry).await);
        trash_at(client, &format!("{entries}/{entry}")).await;
    }

    for (client, who, other) in [(a, "A", "B"), (b, "B", "A")] {
        let of = archive(client).await;
        let own =
            ["Card by", "Remark by", "Page by", "Entry by"].map(|what| format!("{what} {who}"));
        let theirs =
            ["Card by", "Remark by", "Page by", "Entry by"].map(|what| format!("{what} {other}"));
        holds_only(
            &of,
            who,
            &own.each_ref().map(String::as_str),
            &theirs.each_ref().map(String::as_str),
        );
        let held = trashed(&of, "boards", "Shared Board");
        assert_eq!(held["container"]["inTrash"], false, "a live board: {held}");
        assert_eq!(held["container"]["title"], "Shared Board", "{held}");
        assert_eq!(
            titles(&held),
            [format!("Card by {who}"), String::new()],
            "{held}"
        );
        assert_eq!(
            titles(&trashed(&of, "wikis", "Shared Wiki")),
            [format!("Page by {who}")]
        );
        assert_eq!(
            titles(&trashed(&of, "journals", "Team Log")),
            [format!("Entry by {who}")]
        );
        for (count, expected) in [
            ("cards", 1),
            ("wikiPages", 1),
            ("journalEntries", 1),
            ("comments", 1),
        ] {
            assert_eq!(
                trash_counted(&of, count),
                expected,
                "{who}'s {count} in the trash"
            );
        }
        assert!(trash_lists(&of, "Shared Board"), "{who}");
    }
    ts.teardown().await;
}

/// A board A made, with a card each member wrote and a card A wrote that B renamed, goes
/// to the trash: A's archive holds the board, its title and A's own card, marked as in
/// the trash, and neither B's card nor the card B wrote last; B's archive holds B's card
/// under the board's identifier, and nothing of the board's or A's.
#[tokio::test]
async fn a_container_in_the_trash_holds_its_makers_writing_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let b_id = b.me().await.id;
    let board = json!({"title": "Board of A", "visibility": "open"});
    let board = id_of(&made(a, &format!("{TEST_WS}/boards"), &board).await);
    let_edit(a, &board, &b_id).await;
    let cards = format!("{TEST_WS}/boards/{board}/cards");
    made(a, &cards, &json!({"title": "Card by A"})).await;
    made(b, &cards, &json!({"title": "Card by B"})).await;
    let renamed = id_of(&made(a, &cards, &json!({"title": "Card by A again"})).await);
    b.patch(
        &format!("{TEST_WS}/cards/{renamed}"),
        &json!({"title": "Renamed by B"}),
    )
    .await
    .check_ok();
    trash_container(a, &board).await;

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["Board of A", "Card by A"],
        &["Card by B", "Renamed by B"],
    );
    let held = trashed(&of_a, "boards", "Board of A");
    let board_head = &held["container"];
    assert_eq!(
        (
            &board_head["title"],
            &board_head["made"],
            &board_head["inTrash"]
        ),
        (&json!("Board of A"), &json!(true), &json!(true)),
        "{held}"
    );
    assert!(board_head["deletedAt"].is_i64(), "{held}");
    assert_eq!(titles(&held), ["Card by A"], "{held}");
    assert_eq!(trash_counted(&of_a, "containers"), 1);
    assert_eq!(trash_counted(&of_a, "cards"), 1);
    assert_eq!(
        json_entry(&of_a, "manifest.json")["leftOut"]["lastWrittenByOthers"],
        1,
        "A's card B wrote last, counted"
    );

    let of_b = archive(b).await;
    holds_only(&of_b, "B", &["Card by B"], &["Board of A", "Card by A"]);
    let held = trashed(&of_b, "boards", &board);
    assert_eq!(
        held["container"],
        json!({"id": board, "kind": "board", "made": false,
            "deletedAt": held["container"]["deletedAt"], "inTrash": true}),
        "{held}"
    );
    assert_eq!(trash_counted(&of_b, "containers"), 0);
    ts.teardown().await;
}

/// A course B made, with what each member recorded in it, goes to the trash: each
/// one's archive holds their own attendance, score and note of it in `trash/study/`,
/// marked as in the trash and named by identifiers alone, and none of the other's.
#[tokio::test]
async fn course_records_of_a_course_in_the_trash_are_their_recorders_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);
    let course = json!({"title": "Course of B", "visibility": "open"});
    let course = id_of(&made(b, &format!("{TEST_WS}/courses"), &course).await);
    let_edit(b, &course, &a_id).await;
    let base = format!("{TEST_WS}/courses/{course}");
    let unit = id_of(&made(b, &format!("{base}/units"), &json!({"title": "Unit by B"})).await);
    record_in_course((a, &a_id), (b, &b_id), &base, &unit).await;
    trash_container(b, &course).await;

    for (client, who, other, status) in [(a, "A", "B", "present"), (b, "B", "A", "late")] {
        let of = archive(client).await;
        holds_only(
            &of,
            who,
            &[
                &format!("Score note by {who}"),
                &format!("Question by {who}"),
            ],
            &[
                &format!("Score note by {other}"),
                &format!("Question by {other}"),
            ],
        );
        for (file, expected) in [
            ("attendance.json", json!(status)),
            ("exam-scores.json", json!(format!("Score note by {who}"))),
            ("unit-notes.json", json!(format!("Question by {who}"))),
        ] {
            let rows = trashed_rows(&of, file);
            assert_eq!(rows.len(), 1, "{who}'s {file}: {rows:?}");
            let row = &rows[0];
            assert_eq!(row["inTrash"], true, "{row}");
            assert_eq!(row["containerId"], course.as_str(), "{row}");
            let said = &row[match file {
                "attendance.json" => "status",
                "exam-scores.json" => "note",
                _ => "content",
            }];
            assert_eq!(said, &expected, "{row}");
            for frame in ["courseTitle", "title", "startsAt", "examTitle", "maxScore"] {
                assert!(
                    row.get(frame).is_none(),
                    "named by identifiers alone: {row}"
                );
            }
        }
        assert!(
            !everything(&of).contains("Session one"),
            "{who}: no meeting's title"
        );
        for count in ["attendance", "examScores", "unitNotes"] {
            assert_eq!(trash_counted(&of, count), 1, "{who}'s {count}");
            assert_eq!(json_entry(&of, "manifest.json")["counts"][count], 0, "live");
        }
    }
    ts.teardown().await;
}

/// The rows of every `trash/study/<organization>/<file>` of `entries`.
fn trashed_rows(entries: &BTreeMap<String, String>, file: &str) -> Vec<Value> {
    entries
        .iter()
        .filter(|(path, _)| path.starts_with("trash/study/") && path.ends_with(&format!("/{file}")))
        .flat_map(|(path, text)| {
            let rows: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("{path}: {e}"));
            rows.as_array().cloned().unwrap_or_default()
        })
        .collect()
}

/// A trip A made, with a traveler and a note each member wrote, goes to the trash: A's
/// archive holds the trip and A's note, marked as in the trash, and neither B's note nor
/// the travelers; B's archive holds B's note alone.
#[tokio::test]
async fn a_trip_in_the_trash_is_in_the_archive_of_who_made_it() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let b_id = b.me().await.id;
    let trip = json!({"title": "Trip of A", "visibility": "open"});
    let trip = id_of(&made(a, &format!("{TEST_WS}/trips"), &trip).await);
    let_edit(a, &trip, &b_id).await;
    let base = format!("{TEST_WS}/trips/{trip}");
    made(
        b,
        &format!("{base}/travelers"),
        &json!({"name": "Traveler B added"}),
    )
    .await;
    for (client, title, day) in [(a, "Day by A", "2026-12-20"), (b, "Day by B", "2026-12-21")] {
        let note = json!({"title": title, "sectionKind": "day", "dayDate": day});
        made(client, &format!("{base}/notes"), &note).await;
    }
    trash_container(a, &trip).await;

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["Trip of A", "Day by A"],
        &["Day by B", "Traveler B added"],
    );
    let held = trashed(&of_a, "trips", "Trip of A");
    assert_eq!(held["container"]["inTrash"], true, "{held}");
    assert!(titles(&held).contains(&"Day by A".to_owned()), "{held}");
    assert_eq!(trash_counted(&of_a, "trips"), 1);
    assert!(
        trash_counted(&of_a, "tripNotes").as_u64() >= Some(1),
        "A's notes"
    );

    let of_b = archive(b).await;
    holds_only(&of_b, "B", &["Day by B"], &["Trip of A", "Day by A"]);
    assert_eq!(titles(&trashed(&of_b, "trips", &trip)), ["Day by B"]);
    assert_eq!(trash_counted(&of_b, "trips"), 0);
    ts.teardown().await;
}

/// What the trash was emptied of for good is in no archive: a board removed from the
/// trash, and a card whose time in the trash ran out.
#[tokio::test]
async fn what_the_trash_was_emptied_of_is_in_no_archive() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let gone = json!({"title": "Board gone for good", "visibility": "open"});
    let gone = id_of(&made(a, &format!("{TEST_WS}/boards"), &gone).await);
    made(
        a,
        &format!("{TEST_WS}/boards/{gone}/cards"),
        &json!({"title": "Card gone"}),
    )
    .await;
    trash_container(a, &gone).await;
    let kept = json!({"title": "Kept Board", "visibility": "open"});
    let kept = id_of(&made(a, &format!("{TEST_WS}/boards"), &kept).await);
    let card = made(
        a,
        &format!("{TEST_WS}/boards/{kept}/cards"),
        &json!({"title": "Card emptied"}),
    )
    .await;
    trash_cards(a, &kept, &[&id_of(&card)]).await;
    assert!(
        everything(&archive(a).await).contains("Card emptied"),
        "in the trash, in the archive"
    );
    trash_at(a, &format!("{TEST_WS}/trash/containers/{gone}")).await;
    // The card's time in the trash runs out: the trash's sweep removes it for good.
    ts.app
        .store()
        .purge_trash(i64::MAX)
        .await
        .expect("the trash is swept");

    let of_a = archive(a).await;
    let all = everything(&of_a);
    for word in ["Board gone for good", "Card gone", "Card emptied"] {
        assert!(!all.contains(word), "{word:?} is gone for good");
    }
    assert!(
        !of_a.keys().any(|path| path.starts_with("trash/")),
        "{:?}",
        of_a.keys()
    );
    assert_eq!(trash_counted(&of_a, "containers"), 0);
    assert_eq!(trash_counted(&of_a, "cards"), 0);
    ts.teardown().await;
}

/// A board removed from the trash for good while the download writes it is read no
/// further, and its folder is listed as held in part.
#[tokio::test]
async fn a_container_removed_from_the_trash_while_it_is_written_is_held_in_part() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = confirm_password(&ts, &ts.client).await;
    let board = json!({"title": "Board purged midway", "visibility": "open"});
    let board = id_of(&made(&a, &format!("{TEST_WS}/boards"), &board).await);
    made(
        &a,
        &format!("{TEST_WS}/boards/{board}/cards"),
        &json!({"title": "Card purged"}),
    )
    .await;
    trash_container(&a, &board).await;

    let (waiting, go) = ts.app.pause_personal_export(&board, BlockType::Card, 1);
    let client = a.clone();
    let download = tokio::spawn(async move { archive(&client).await });
    waiting.notified().await;
    trash_at(&a, &format!("{TEST_WS}/trash/containers/{board}")).await;
    go.notify_one();
    let of_a = download.await.expect("the download ends");

    let held = trashed(&of_a, "boards", "Board purged midway");
    assert_eq!(titles(&held), Vec::<String>::new(), "{held}");
    assert!(!everything(&of_a).contains("Card purged"));
    let partial = json_entry(&of_a, "manifest.json")["partial"].clone();
    assert!(
        partial
            .as_array()
            .is_some_and(|folders| folders.iter().any(|folder| folder
                .as_str()
                .is_some_and(|folder| folder.ends_with("/Board purged midway")))),
        "{partial}"
    );
    ts.teardown().await;
}

/// Inline comments on a trashed page (in a live wiki) and inside a trashed wiki stay in
/// their writer's archive alone under `trash/`, marked `inTrash: true`, without the
/// quoted anchor text or the other member's messages.
#[tokio::test]
async fn trashed_inline_comments_stay_with_their_writer_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let b_id = b.me().await.id;
    let wiki = json!({"title": "Inline Wiki", "visibility": "open"});
    let wiki = id_of(&made(a, &format!("{TEST_WS}/wikis"), &wiki).await);
    let_edit(a, &wiki, &b_id).await;
    let page = page_in(a, &wiki, "Page with inline").await;
    let threads = format!("{TEST_WS}/blocks/{page}/inline-threads");
    let thread = made(
        b,
        &threads,
        &json!({"anchorQuote": "Secret quoted text", "body": "Trashed inline by B"}),
    )
    .await;
    made(
        a,
        &format!("{threads}/{}/messages", id_of(&thread)),
        &json!({"body": "Trashed inline by A"}),
    )
    .await;
    trash_at(a, &format!("{TEST_WS}/wikis/{wiki}/pages/{page}")).await;

    for (client, who, other) in [(a, "A", "B"), (b, "B", "A")] {
        let of = archive(client).await;
        holds_only(
            &of,
            who,
            &[&format!("Trashed inline by {who}")],
            &[&format!("Trashed inline by {other}"), "Secret quoted text"],
        );
        let held = in_trash(&of, "wikis", "Inline Wiki");
        let inline = json_entry(&held, "inline-comments.json");
        assert_eq!(inline.as_array().map(Vec::len), Some(1), "{inline}");
        assert_eq!(inline[0]["body"], format!("Trashed inline by {who}"));
        assert_eq!(inline[0]["inTrash"], true, "{inline}");
        assert!(inline[0].get("anchorQuote").is_none(), "{inline}");
        assert_eq!(trash_counted(&of, "inlineComments"), 1, "{who}");
    }

    // Trashing the wiki itself keeps B's inline comment in B's archive under the wiki's
    // identifier without leaking A's title or A's inline comment.
    trash_container(a, &wiki).await;
    let of_b = archive(b).await;
    holds_only(
        &of_b,
        "B",
        &["Trashed inline by B"],
        &["Trashed inline by A", "Inline Wiki", "Secret quoted text"],
    );
    let held_b = in_trash(&of_b, "wikis", &wiki);
    let inline_b = json_entry(&held_b, "inline-comments.json");
    assert_eq!(inline_b[0]["inTrash"], true, "{inline_b}");
    assert!(
        !held_b.contains_key("trashed.json"),
        "B wrote no blocks: {held_b:?}"
    );
    ts.teardown().await;
}

/// A trashed board B made where A's only card was edited last by B produces no
/// `trash/` entry in A's archive (naming neither B's board nor its deletion time), only
/// counting the withheld card under `leftOut.lastWrittenByOthers`.
#[tokio::test]
async fn a_withheld_trashed_board_of_another_leaves_no_empty_entry() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let a_id = a.me().await.id;
    let board = json!({"title": "Private Board of B", "visibility": "open"});
    let board = id_of(&made(b, &format!("{TEST_WS}/boards"), &board).await);
    let_edit(b, &board, &a_id).await;
    let card = id_of(
        &made(
            a,
            &format!("{TEST_WS}/boards/{board}/cards"),
            &json!({"title": "Card by A"}),
        )
        .await,
    );
    b.patch(
        &format!("{TEST_WS}/cards/{card}"),
        &json!({"title": "Rewritten by B"}),
    )
    .await
    .check_ok();
    trash_container(b, &board).await;

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &[],
        &["Private Board of B", "Rewritten by B", &board],
    );
    assert!(
        !of_a.keys().any(|path| path.starts_with("trash/")),
        "no empty trash folder for a withheld board: {:?}",
        of_a.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        json_entry(&of_a, "manifest.json")["leftOut"]["lastWrittenByOthers"],
        1
    );
    ts.teardown().await;
}

/// Creates a trip with a traveler, an expense and a day note in `own`, then trashes it.
async fn make_trashed_personal_trip(a: &Client, own: &str) {
    let trip = id_of(
        &made(
            a,
            &format!("{own}/trips"),
            &json!({"title": "Solo Busan", "visibility": "private"}),
        )
        .await,
    );
    let trip_base = format!("{own}/trips/{trip}");
    let traveler = made(
        a,
        &format!("{trip_base}/travelers"),
        &json!({"name": "Solo Me"}),
    )
    .await;
    made(
        a,
        &format!("{trip_base}/expenses"),
        &json!({
            "expenseDate": "2026-12-20",
            "title": "KTX ticket",
            "category": "transport",
            "paidByTravelerId": traveler["id"],
            "amountMinor": 59800,
            "currency": "KRW",
        }),
    )
    .await;
    made(
        a,
        &format!("{trip_base}/notes"),
        &json!({"title": "Train plan", "sectionKind": "day", "dayDate": "2026-12-20"}),
    )
    .await;
    trash_at(a, &format!("{own}/containers/{trip}")).await;
}

/// In the requester's own personal space (where no other member can exist), a trashed
/// trip keeps its snapshot (`trip.json`, marked `inTrash: true`, with settings,
/// travelers and expenses) and its notes, and a trashed diary keeps its entries; neither
/// appears in another user's archive.
#[tokio::test]
async fn a_personal_space_trashed_trip_and_diary_keep_their_own_records() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let own = format!("/w/{}", crate::own_space::own_workspace(a).await.id);
    make_trashed_personal_trip(a, &own).await;

    let diary = crate::diaries::a_diary(a, &own).await;
    let diary_id = crate::diaries::last_of(&diary).to_owned();
    let entry = crate::diaries::written(
        a,
        &diary,
        &json!({"date": "2024-06-15", "place": "Private reflection"}),
    )
    .await;
    let entry_id = crate::diaries::text_of(&entry, "id");
    crate::diaries::write_body(
        a,
        &format!("{diary}/entries/{entry_id}"),
        &entry,
        "Quiet day",
    )
    .await;
    trash_at(a, &format!("{own}/containers/{diary_id}")).await;

    let of_a = archive(a).await;
    let trip_files = in_trash(&of_a, "trips", "Solo Busan");
    let trip_json = json_entry(&trip_files, "trip.json");
    assert_eq!(trip_json["inTrash"], true, "{trip_json}");
    assert_eq!(trip_json["travelers"][0]["name"], "Solo Me", "{trip_json}");
    assert_eq!(
        trip_json["expenses"][0]["title"], "KTX ticket",
        "{trip_json}"
    );
    assert!(
        titles(&json_entry(&trip_files, "trashed.json")).contains(&"Train plan".to_owned()),
        "{trip_files:?}"
    );
    assert_eq!(trash_counted(&of_a, "trips"), 1);
    assert_eq!(trash_counted(&of_a, "tripTravelers"), 1);
    assert_eq!(trash_counted(&of_a, "tripExpenses"), 1);
    assert_eq!(trash_counted(&of_a, "diaryEntries"), 1);
    let diary_text = of_a
        .iter()
        .find(|(path, _)| path.starts_with("trash/diary/") && path.ends_with("/trashed.json"))
        .map_or_else(
            || {
                panic!(
                    "trashed diary missing: {:?}",
                    of_a.keys().collect::<Vec<_>>()
                )
            },
            |(_, text)| text.as_str(),
        );
    assert!(
        diary_text.contains("Private reflection") && diary_text.contains("\"inTrash\":true"),
        "{diary_text}"
    );

    let of_b = archive(b).await;
    holds_only(
        &of_b,
        "B",
        &[],
        &[
            "Solo Busan",
            "Solo Me",
            "KTX ticket",
            "Train plan",
            "Private reflection",
        ],
    );
    ts.teardown().await;
}
