//! The member's own data download (`GET /users/me/personal-data/export`) and what it holds
//! besides the boards, wikis and diary: the journal entries, course units and trip notes
//! the member wrote, and the courses and trips they made, live, in the workspaces the
//! download already walks; nothing another member wrote. What came before them keeps its
//! bytes.

use std::collections::BTreeMap;

use fvoci_model::{
    Block, BlockType, ContainerMember, ContainerRole, JsonMap, TripNote, TripSnapshot,
    UserWorkspace, new_id,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::diaries::{a_diary, text_of, write_body, written};
use crate::guests::guest_of_the_workspace;
use crate::own_space::own_workspace;
use crate::trash_valve_feedback::{confirm_password, read_zip_entries};

/// The path of the download.
pub(crate) const EXPORT: &str = "/users/me/personal-data/export";

/// The archive `client` downloads, entry by entry; it must have confirmed its password.
pub(crate) async fn archive(client: &Client) -> BTreeMap<String, String> {
    archive_at(client, EXPORT).await
}

/// The archive `client` downloads from `path` (the download, or a part of it), entry by
/// entry.
pub(crate) async fn archive_at(client: &Client, path: &str) -> BTreeMap<String, String> {
    let exported = client.get(path).await;
    exported.check_ok();
    read_zip_entries(&exported.body)
}

/// `millis` as the archive writes a moment: UTC to the second.
fn utc(millis: &Value) -> String {
    let millis = millis.as_i64().expect("milliseconds");
    jiff::Timestamp::from_millisecond(millis)
        .expect("a moment")
        .strftime("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

/// `text` with each value of `known` written as its name, so that what a run makes
/// anew (identifiers, moments) does not hide what the archive writes around it.
fn named(text: &str, known: &[(&str, String)]) -> String {
    known.iter().fold(text.to_owned(), |text, (name, value)| {
        text.replace(value.as_str(), &format!("{{{name}}}"))
    })
}

/// The entry at `path`, which the archive must hold.
fn entry<'a>(entries: &'a BTreeMap<String, String>, path: &str) -> &'a str {
    entries.get(path).unwrap_or_else(|| {
        panic!(
            "the archive holds {path}: {:?}",
            entries.keys().collect::<Vec<_>>()
        )
    })
}

pub(crate) fn doc(text: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]},
    ]})
}

/// A board with one card, a wiki with one written page and a diary entry with a body,
/// all of the first user, and the values a run makes anew for them, by the entry of
/// `PINNED` that holds them.
async fn what_came_before(ts: &TestServer) -> BTreeMap<&'static str, Vec<(&'static str, String)>> {
    let client = &ts.client;
    let board: Value = client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Pinned Board", "visibility": "open"}),
        )
        .await
        .created_json();
    let board_id = board["id"].as_str().expect("id").to_owned();
    let card: Value = client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({"title": "Pinned card"}),
        )
        .await
        .created_json();
    let wiki: Value = client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "Pinned Wiki", "visibility": "open"}),
        )
        .await
        .created_json();
    let wiki_id = wiki["id"].as_str().expect("id").to_owned();
    let pages = format!("{TEST_WS}/wikis/{wiki_id}/pages");
    let page: Value = client
        .post(&pages, &json!({"title": "Pinned page"}))
        .await
        .created_json();
    let page_id = page["id"].as_str().expect("id").to_owned();
    let page = client
        .patch(
            &format!("{pages}/{page_id}"),
            &json!({"readAt": page["updatedAt"], "body": doc("Wiki page body")}),
        )
        .await;
    page.check_ok();
    let page = page.value();
    let own_ws = format!("/w/{}", own_workspace(client).await.id);
    let diary = a_diary(client, &own_ws).await;
    let made = written(
        client,
        &diary,
        &json!({"date": "2026-12-08", "mood": "good"}),
    )
    .await;
    let made_id = made["id"].as_str().expect("id").to_owned();
    let entry = write_body(
        client,
        &format!("{diary}/entries/{made_id}"),
        &made,
        "Diary body text",
    )
    .await;
    let moments = |made: &Value| {
        vec![
            ("created", format!("created: {}", utc(&made["createdAt"]))),
            ("updated", format!("updated: {}", utc(&made["updatedAt"]))),
        ]
    };
    let card_known = vec![
        ("board", board_id),
        ("card", card["id"].as_str().expect("id").to_owned()),
        ("cardCreated", card["createdAt"].to_string()),
        ("cardUpdated", card["updatedAt"].to_string()),
        ("user", client.me().await.id),
    ];
    let [cards, page_path, entry_path] = PINNED.map(|(path, _)| path);
    BTreeMap::from([
        (cards, card_known),
        (page_path, moments(&page)),
        (entry_path, moments(&entry)),
    ])
}

/// The entries `what_came_before` makes as the archive wrote them before journals,
/// courses and trips joined it, with what a run makes anew written as its name.
const PINNED: [(&str, &str); 3] = [
    (
        "boards/workspace/Pinned Board/cards.json",
        concat!(
            r#"{"board":{"cardProperties":[],"id":"{board}","kind":"board","title":"Pinned Board"},"#,
            r#""cards":[{"id":"{card}","boardId":"{board}","parentId":"","number":1,"#,
            r#""createdBy":"{user}","modifiedBy":"{user}","title":"Pinned card","icon":"","#,
            r#""isTemplate":false,"order":"V","properties":{},"body":null,"hasBody":false,"#,
            r#""tasksTotal":0,"tasksDone":0,"createdAt":{cardCreated},"#,
            r#""updatedAt":{cardCreated},"lastCommentAt":0}]}"#,
            "\n"
        ),
    ),
    (
        "wikis/workspace/Pinned Wiki/Pinned page.md",
        "---\ntitle: \"Pinned page\"\n{created}\n{updated}\n---\n\n# Pinned page\n\nWiki page body\n",
    ),
    (
        "diary/diary/2026-12-08.md",
        "---\ntitle: \"2026-12-08\"\n{created}\n{updated}\ndate: \"2026-12-08\"\nmood: \"good\"\n\
         ---\n\n# 2026-12-08\n\nDiary body text\n",
    ),
];

/// What the archive held before journals, courses and trips joined it keeps its bytes
/// for the same data: a board's cards, a wiki's page, the diary's entry and the study
/// data. The manifest is the one entry that changes: its counts name the new kinds.
#[tokio::test]
async fn what_the_archive_held_before_keeps_its_bytes() {
    let ts = crate::common::Setup::native()
        .start()
        .await
        .init_basic()
        .await;
    let known = what_came_before(&ts).await;
    let confirmed = confirm_password(&ts, &ts.client).await;
    let entries = archive(&confirmed).await;

    let held: Vec<(&str, String)> = PINNED
        .iter()
        .map(|(path, _)| (*path, named(entry(&entries, path), &known[path])))
        .collect();
    let pinned: Vec<(&str, String)> = PINNED
        .iter()
        .map(|(path, text)| (*path, (*text).to_owned()))
        .collect();
    assert_eq!(held, pinned, "what the archive held before, byte for byte");
    let study: Vec<(&String, &String)> = entries
        .iter()
        .filter(|(path, _)| path.starts_with("study/"))
        .collect();
    assert!(!study.is_empty(), "the study data is in the archive");
    for (path, text) in study {
        assert_eq!(
            text, "[]\n",
            "{path} holds no rows for a member who has none"
        );
    }
    let manifest: Value = serde_json::from_str(entry(&entries, "manifest.json")).expect("json");
    for (count, expected) in [
        ("diaries", 1),
        ("diaryEntries", 1),
        ("timeEntries", 0),
        ("unitProgress", 0),
        ("unitReviews", 0),
        ("fsrsCards", 0),
    ] {
        assert_eq!(manifest["counts"][count], expected, "{count}");
    }
    assert_eq!(
        manifest["formatVersion"], 1,
        "a reader of the old archive reads it"
    );
    ts.teardown().await;
}

/// Without a confirmed password the download is refused, as it was; a member has one
/// download at a time and five an hour.
#[tokio::test]
async fn the_download_keeps_its_step_up_slot_and_limiter() {
    let ts = crate::common::Setup::native()
        .start()
        .await
        .init_basic()
        .await;
    let refused = ts.client.get(EXPORT).await;
    refused.check_forbidden();
    assert_eq!(
        refused.error_reason(),
        "password_confirmation_required",
        "{}",
        refused.text()
    );
    let confirmed = confirm_password(&ts, &ts.client).await;
    let me = confirmed.me().await.id;
    let held = ts.app.start_export(&me).expect("a place for the member");
    let busy = confirmed.get(EXPORT).await;
    assert_eq!(
        busy.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        busy.text()
    );
    assert_eq!(busy.error_reason(), "export_running", "{}", busy.text());
    drop(held);
    for _ in 0..5 {
        archive(&confirmed).await;
    }
    let limited = confirmed.get(EXPORT).await;
    assert_eq!(
        limited.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        limited.text()
    );
    assert_eq!(
        limited.error_reason(),
        "personal_export_rate_limited",
        "{}",
        limited.text()
    );
    ts.teardown().await;
}

/// 2026-12-08 09:30 UTC, when the journal entries of the tests were recorded.
const RECORDED: i64 = 1_796_722_200_000;

/// What `client` makes by posting `body` to `path`.
pub(crate) async fn made(client: &Client, path: &str, body: &Value) -> Value {
    client.post(path, body).await.created_json()
}

pub(crate) fn id_of(value: &Value) -> String {
    value["id"].as_str().expect("an id").to_owned()
}

/// The JSON entry at `path`, which the archive must hold.
pub(crate) fn json_entry(entries: &BTreeMap<String, String>, path: &str) -> Value {
    serde_json::from_str(entry(entries, path)).unwrap_or_else(|e| panic!("{path} is JSON: {e}"))
}

/// What the archive holds of the folder of `container` under the folder of `kind`, in
/// whichever workspace's folder: each entry by its path within the container's folder.
pub(crate) fn held_in(
    entries: &BTreeMap<String, String>,
    kind: &str,
    container: &str,
) -> BTreeMap<String, String> {
    entries
        .iter()
        .filter_map(|(path, text)| {
            let mut parts = path.splitn(4, '/');
            let found = parts.next() == Some(kind)
                && parts.next().is_some()
                && parts.next() == Some(container);
            let rest = parts.next().filter(|_| found)?;
            Some((rest.to_owned(), text.clone()))
        })
        .collect()
}

/// A journal titled `title` of the workspace `ws` with one entry for each title of
/// `entries`, each with a body of its title; the journal's identifier.
pub(crate) async fn journal_with(
    client: &Client,
    ws: &str,
    title: &str,
    entries: &[&str],
) -> String {
    let journal = id_of(&made(client, &format!("{ws}/journals"), &json!({"title": title})).await);
    for (minute, entry) in (0_i64..).zip(entries) {
        let body =
            json!({"title": entry, "recordedAt": RECORDED + minute * 60_000, "body": doc(entry)});
        made(client, &format!("{ws}/journals/{journal}/entries"), &body).await;
    }
    journal
}

/// A course of the test workspace with a chapter `Basics`, a unit `Ownership` below it
/// with an amount, a day and a body, and a unit `Appendix` at its top, and a shared
/// schedule; the course's identifier.
pub(crate) async fn course_with_units(client: &Client) -> String {
    let course = made(
        client,
        &format!("{TEST_WS}/courses"),
        &json!({"title": "Rust Course", "visibility": "open"}),
    )
    .await;
    let course = id_of(&course);
    let units = format!("{TEST_WS}/courses/{course}/units");
    let chapter = id_of(
        &made(
            client,
            &units,
            &json!({"kind": "chapter", "title": "Basics"}),
        )
        .await,
    );
    let unit = json!({"title": "Ownership", "parentId": chapter, "amount": 30,
                      "amountUnit": "minutes", "scheduledDate": "2026-12-14"});
    let unit = made(client, &units, &unit).await;
    let body = json!({"readAt": unit["updatedAt"], "body": doc("Each value has one owner")});
    client
        .patch(&format!("{units}/{}", id_of(&unit)), &body)
        .await
        .check_ok();
    made(client, &units, &json!({"title": "Appendix"})).await;
    let schedule = json!({"startDate": "2026-12-14", "targetDate": "2026-12-31", "studyDays": 31});
    client
        .put(&format!("{TEST_WS}/courses/{course}/schedule"), &schedule)
        .await
        .check_ok();
    course
}

/// A trip of the test workspace with a day whose note names two places, a traveler and
/// an expense; the trip's identifier and how many notes it has.
pub(crate) async fn trip_with_a_day(client: &Client) -> (String, usize) {
    let trip = id_of(
        &made(
            client,
            &format!("{TEST_WS}/trips"),
            &json!({"title": "Seoul Walk", "visibility": "open"}),
        )
        .await,
    );
    let base = format!("{TEST_WS}/trips/{trip}");
    let day = json!({"title": "Palace day", "sectionKind": "day", "dayDate": "2026-12-20"});
    let day: TripNote = client
        .post(&format!("{base}/notes"), &day)
        .await
        .created_json();
    let lines = [
        "10:00 Gyeongbokgung 37.5796, 126.9770",
        "13:00 Bukchon 37.5826, 126.9831",
    ];
    crate::trips::write_lines(client, &base, &day, &lines).await;
    let traveler = made(
        client,
        &format!("{base}/travelers"),
        &json!({"name": "Alice"}),
    )
    .await;
    let expense = json!({"expenseDate": "2026-12-20", "title": "Palace tickets", "category": "tickets",
                         "paidByTravelerId": traveler["id"], "amountMinor": 3000, "currency": "KRW"});
    made(client, &format!("{base}/expenses"), &expense).await;
    let snapshot: TripSnapshot = client.get(&base).await.ok_json();
    (trip, snapshot.notes.len())
}

/// A member with a journal in their own space and one in a shared workspace, a course
/// with a chapter and units, and a trip with a day downloads an archive that holds each
/// of them whole, and its manifest counts what it holds.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one archive read kind by kind against what was made"
)]
async fn the_archive_holds_the_journals_courses_and_trips_the_member_reads() {
    let ts = crate::common::Setup::native()
        .start()
        .await
        .init_basic()
        .await;
    let client = &ts.client;
    let own_ws = format!("/w/{}", own_workspace(client).await.id);
    let own = id_of(
        &made(
            client,
            &format!("{own_ws}/journals"),
            &json!({"title": "Own Log"}),
        )
        .await,
    );
    let bench = json!({"title": "Bench notes", "recordedAt": RECORDED + 250, "tags": ["lab", "#Bench"],
                       "body": doc("Measured twice")});
    let bench = made(client, &format!("{own_ws}/journals/{own}/entries"), &bench).await;
    let untitled = json!({"recordedAt": RECORDED + 3_600_000, "body": doc("Untitled thought")});
    made(
        client,
        &format!("{own_ws}/journals/{own}/entries"),
        &untitled,
    )
    .await;
    journal_with(client, TEST_WS, "Team Log", &["Standup"]).await;
    let course = course_with_units(client).await;
    let (trip, note_count) = trip_with_a_day(client).await;

    let confirmed = confirm_password(&ts, client).await;
    let entries = archive(&confirmed).await;

    let own_log = held_in(&entries, "journals", "Own Log");
    let bench_file = entry(&own_log, "2026-12-08-0930-Bench notes.md");
    let expected = format!(
        "---\ntitle: \"Bench notes\"\ncreated: {}\nupdated: {}\nid: \"{}\"\n\
         recordedAt: 2026-12-08T09:30:00.250Z\ntags: [\"lab\",\"bench\"]\n\
         createdBy: \"{}\"\nmodifiedBy: \"{}\"\n---\n\n# Bench notes\n\nMeasured twice\n",
        utc(&bench["createdAt"]),
        utc(&bench["updatedAt"]),
        id_of(&bench),
        text_of(&bench, "createdBy"),
        text_of(&bench, "modifiedBy"),
    );
    assert_eq!(bench_file, expected, "a journal entry as Markdown");
    assert!(
        entry(&own_log, "2026-12-08-1030.md").ends_with("Untitled thought\n"),
        "an untitled entry is named by when it was recorded"
    );
    assert!(
        entry(
            &held_in(&entries, "journals", "Team Log"),
            "2026-12-08-0930-Standup.md"
        )
        .ends_with("# Standup\n\nStandup\n"),
        "a journal of a shared workspace"
    );

    let course_files = held_in(&entries, "courses", "Rust Course");
    let outline = json_entry(&course_files, "course.json");
    assert_eq!(outline["course"]["id"], course, "{outline}");
    assert_eq!(
        outline["course"]["schedule"]["startDate"], "2026-12-14",
        "{outline}"
    );
    assert_eq!(outline["course"]["schedule"]["studyDays"], 31, "{outline}");
    let nodes = outline["outline"].as_array().expect("the outline");
    let titles: Vec<&str> = nodes
        .iter()
        .filter_map(|node| node["title"].as_str())
        .collect();
    assert_eq!(titles.len(), 3, "a chapter and two units: {titles:?}");
    let ownership = nodes
        .iter()
        .find(|node| node["title"] == "Ownership")
        .expect("Ownership");
    assert_eq!(
        (
            &ownership["amount"],
            &ownership["amountUnit"],
            &ownership["scheduledDate"]
        ),
        (&json!(30), &json!("minutes"), &json!("2026-12-14")),
        "a unit's amount and day as the contract has them"
    );
    let unit = entry(&course_files, "chapters/Basics/Ownership.md");
    for line in [
        "amount: 30\n",
        "amountUnit: \"minutes\"\n",
        "scheduledDate: \"2026-12-14\"\n",
    ] {
        assert!(unit.contains(line), "{line:?} in {unit}");
    }
    assert!(
        unit.ends_with("# Ownership\n\nEach value has one owner\n"),
        "{unit}"
    );
    assert!(
        course_files.contains_key("units/Appendix.md"),
        "a unit at the top of the course: {:?}",
        course_files.keys()
    );

    let trip_files = held_in(&entries, "trips", "Seoul Walk");
    let held = json_entry(&trip_files, "trip.json");
    assert_eq!(held["trip"]["id"], trip, "{held}");
    assert_eq!(held["settings"]["homeCurrency"], "KRW", "{held}");
    assert_eq!(held["travelers"][0]["name"], "Alice", "{held}");
    let held_notes = held["notes"].as_array().expect("the notes");
    assert_eq!(held_notes.len(), note_count, "every note: {held}");
    let day = held_notes
        .iter()
        .find(|note| note["title"] == "Palace day")
        .expect("the day");
    assert_eq!(day["places"].as_array().map(Vec::len), Some(2), "{day}");
    assert_eq!(day["places"][0]["label"], "Gyeongbokgung", "{day}");
    assert_eq!(
        day["route"]["legs"].as_array().map(Vec::len),
        Some(1),
        "{day}"
    );
    assert!(
        day.get("body").is_none(),
        "a note's body is its Markdown: {day}"
    );
    assert_eq!(held["expenses"][0]["title"], "Palace tickets", "{held}");
    assert_eq!(held["expenses"][0]["amountMinor"], 3000, "{held}");
    let day_file = entry(&trip_files, "notes/Palace day.md");
    for line in [
        "section: \"day\"\n",
        "dayDate: \"2026-12-20\"\n",
        "Gyeongbokgung 37.5796, 126.9770",
    ] {
        assert!(day_file.contains(line), "{line:?} in {day_file}");
    }
    // The day the trip was made with has no title: no reader's language names it in a
    // file, so it is named and headed by its trip and its place among the days.
    let seeded = entry(&trip_files, "notes/Seoul Walk · #1.md");
    for line in [
        "title: \"\"\n",
        "section: \"day\"\n",
        "\n# Seoul Walk · #1\n",
    ] {
        assert!(seeded.contains(line), "{line:?} in {seeded}");
    }
    assert_eq!(
        trip_files
            .keys()
            .filter(|path| path.starts_with("notes/"))
            .count(),
        note_count,
        "a file a note"
    );

    let manifest = json_entry(&entries, "manifest.json");
    let note_count = u64::try_from(note_count).expect("a count");
    for (count, expected) in [
        ("journals", 2),
        ("journalEntries", 3),
        ("courses", 1),
        ("courseChapters", 1),
        ("courseUnits", 2),
        ("trips", 1),
        ("tripNotes", note_count),
        ("tripPlaces", 2),
        ("tripTravelers", 1),
        ("tripExpenses", 1),
    ] {
        assert_eq!(manifest["counts"][count], expected, "{count}: {manifest}");
    }
    ts.teardown().await;
}

/// What another member wrote is not in the member's archive, whether the member may read
/// it or not: another member's private journal, course and trip, what is in another
/// member's own space, and their open journal. A guest's archive holds what the guest
/// wrote in what it was let into, and nothing a member wrote there.
#[tokio::test]
async fn another_members_records_are_left_out_whatever_the_member_reads() {
    let ts = crate::common::Setup::native()
        .start()
        .await
        .init_basic()
        .await;
    // Confirming the password turns the session over: the first member goes on with the
    // confirmed one.
    let first = &confirm_password(&ts, &ts.client).await;
    let second = &ts.client2;
    for kind in ["courses", "trips"] {
        let private = json!({"title": format!("Private {kind}"), "visibility": "private"});
        made(second, &format!("{TEST_WS}/{kind}"), &private).await;
    }
    let private = journal_with(second, TEST_WS, "Private journals", &["Private words"]).await;
    second
        .patch(
            &format!("{TEST_WS}/containers/{private}"),
            &json!({"visibility": "private"}),
        )
        .await
        .check_ok();
    let their_space = format!("/w/{}", own_workspace(second).await.id);
    journal_with(second, &their_space, "Their Own Log", &["Their own words"]).await;
    let open = journal_with(second, TEST_WS, "Open Journal", &["Open words"]).await;
    first
        .get(&format!("{TEST_WS}/journals/{open}/entries"))
        .await
        .check_ok();

    let entries = archive(first).await;
    let paths: Vec<&String> = entries.keys().collect();
    for hidden in [
        "Private journals",
        "Private courses",
        "Private trips",
        "Their Own Log",
        "Open Journal",
    ] {
        assert!(
            !paths.iter().any(|path| path.contains(hidden)),
            "{hidden} is the other member's: {paths:?}"
        );
    }
    for words in ["Their own words", "Private words", "Open words"] {
        assert!(
            !entries.values().any(|text| text.contains(words)),
            "nothing the other member wrote ({words}): {paths:?}"
        );
    }

    let guest = guest_of_the_workspace(&ts).await;
    let invited = journal_with(first, TEST_WS, "Invited Journal", &["For the guest"]).await;
    journal_with(first, TEST_WS, "Uninvited Journal", &["Not for the guest"]).await;
    first
        .add_member(&ContainerMember::new(
            &invited,
            &guest,
            ContainerRole::Editor,
        ))
        .await
        .check_ok();
    let second = &confirm_password(&ts, second).await;
    let words = json!({"title": "Guest words", "recordedAt": RECORDED, "body": doc("Guest words")});
    made(
        second,
        &format!("{TEST_WS}/journals/{invited}/entries"),
        &words,
    )
    .await;
    let entries = archive(second).await;
    let invited_files = held_in(&entries, "journals", "Invited Journal");
    assert_eq!(
        invited_files.len(),
        1,
        "the guest's own entry: {:?}",
        entries.keys().collect::<Vec<_>>()
    );
    assert!(
        invited_files
            .values()
            .all(|text| text.contains("Guest words")),
        "{invited_files:?}"
    );
    assert!(
        !entries
            .values()
            .any(|text| text.contains("For the guest") || text.contains("Not for the guest")),
        "nothing the member wrote where the guest was let in"
    );
    assert!(
        !held_in(&entries, "journals", "Their Own Log").is_empty(),
        "a journal of a member's own space is in that member's archive"
    );
    ts.teardown().await;
}

/// What is in the Trash is in the archive's `trash/` alone, a container or a block of
/// one, and back in its place in the next archive once it is restored.
#[tokio::test]
async fn what_is_in_the_trash_is_left_out_until_it_is_restored() {
    let ts = crate::common::Setup::native()
        .start()
        .await
        .init_basic()
        .await;
    // Confirming the password turns the session over: the member works in the confirmed
    // one throughout.
    let client = &confirm_password(&ts, &ts.client).await;
    let journal = journal_with(
        client,
        TEST_WS,
        "Kept Log",
        &["Kept entry", "Trashed entry"],
    )
    .await;
    let listed: Value = client
        .get(&format!("{TEST_WS}/journals/{journal}/entries"))
        .await
        .ok_json();
    let trashed_entry = listed["entries"]
        .as_array()
        .and_then(|all| all.iter().find(|entry| entry["title"] == "Trashed entry"))
        .map(id_of)
        .expect("the entry to trash");
    let trashed_journal = journal_with(client, TEST_WS, "Trashed Log", &["Gone a while"]).await;
    let course = course_with_units(client).await;
    let units = format!("{TEST_WS}/courses/{course}/units");
    let appendix = made(client, &units, &json!({"title": "Trashed unit"})).await;
    let (trip, _) = trip_with_a_day(client).await;
    let entry_path = format!("{TEST_WS}/journals/{journal}/entries/{trashed_entry}");
    let unit_path = format!("{units}/{}", id_of(&appendix));
    for path in [
        entry_path.clone(),
        unit_path.clone(),
        format!("{TEST_WS}/containers/{trashed_journal}"),
        format!("{TEST_WS}/containers/{trip}"),
    ] {
        client.delete(&path).await.check_no_content();
    }

    let entries = archive(client).await;
    let paths: Vec<&String> = entries.keys().collect();
    assert!(
        paths.iter().any(|path| path.contains("Kept entry")),
        "{paths:?}"
    );
    let (in_trash, live): (Vec<&String>, Vec<&String>) =
        paths.iter().partition(|path| path.starts_with("trash/"));
    for trashed in ["Trashed entry", "Trashed unit", "Trashed Log", "Seoul Walk"] {
        assert!(
            !live.iter().any(|path| path.contains(trashed)),
            "{trashed}: {paths:?}"
        );
    }
    let trash_text: String = in_trash
        .iter()
        .map(|path| entries[*path].as_str())
        .collect();
    for trashed in ["Trashed entry", "Trashed unit", "Gone a while"] {
        assert!(
            trash_text.contains(trashed),
            "{trashed} in trash/: {in_trash:?}"
        );
    }
    for container in ["Trashed Log", "Seoul Walk"] {
        assert!(
            in_trash.iter().any(|path| path.contains(container)),
            "{container} in trash/: {in_trash:?}"
        );
    }

    for path in [
        format!("{entry_path}/restore"),
        format!("{unit_path}/restore"),
        format!("{TEST_WS}/containers/{trashed_journal}/restore"),
        format!("{TEST_WS}/containers/{trip}/restore"),
    ] {
        let restored = client.post(&path, &json!({})).await;
        assert!(restored.status.is_success(), "{path}: {}", restored.text());
    }
    let entries = archive(client).await;
    let paths: Vec<&String> = entries.keys().collect();
    for restored in ["Trashed entry", "Trashed unit", "Trashed Log", "Seoul Walk"] {
        assert!(
            paths
                .iter()
                .any(|path| !path.starts_with("trash/") && path.contains(restored)),
            "{restored}: {paths:?}"
        );
    }
    assert!(
        !paths.iter().any(|path| path.starts_with("trash/")),
        "nothing left in the trash: {paths:?}"
    );
    ts.teardown().await;
}

/// A journal read over many pages of the download (of 16 entries first, twice as many
/// each page after, up to 200) is written whole, an entry a file, in the order they
/// were made, entries made at the same moment included.
#[tokio::test]
async fn a_journal_read_over_many_pages_is_written_whole() {
    /// More than two pages of the most a page holds (200).
    const ENTRIES: i64 = 2 * 200 + 37;
    let ts = crate::common::Setup::native()
        .start()
        .await
        .init_basic()
        .await;
    let client = &ts.client;
    let journal = id_of(
        &made(
            client,
            &format!("{TEST_WS}/journals"),
            &json!({"title": "Long Log"}),
        )
        .await,
    );
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    let org_id = workspaces
        .iter()
        .find(|ws| ws.id == TEST_WORKSPACE_ID)
        .map(|ws| ws.org_id.clone())
        .expect("the test workspace's organization");
    let me = client.me().await.id;
    let mut blocks: Vec<Block> = (0..ENTRIES)
        .map(|index| {
            let mut fields = JsonMap::new();
            fields.insert("recordedAt".to_owned(), json!(RECORDED + index * 60_000));
            Block {
                id: new_id(),
                container_id: journal.clone(),
                block_type: BlockType::JournalEntry,
                title: format!("Entry {index:03}"),
                fields,
                // Three entries a moment: the pages part them by identifier.
                created_at: RECORDED + index / 3,
                updated_at: RECORDED + index / 3,
                ..Block::default()
            }
        })
        .collect();
    ts.app
        .store()
        .for_org(&org_id)
        .expect("the organization")
        .insert_blocks(&mut blocks, &me)
        .await
        .expect("the entries are stored");

    let entries = archive(&confirm_password(&ts, client).await).await;
    let files = held_in(&entries, "journals", "Long Log");
    assert_eq!(
        files.len(),
        usize::try_from(ENTRIES).expect("a count"),
        "{:?}",
        files.keys()
    );
    for index in 0..ENTRIES {
        let title = format!("Entry {index:03}.md");
        assert_eq!(
            files.keys().filter(|file| file.ends_with(&title)).count(),
            1,
            "{title} once"
        );
    }
    let manifest = json_entry(&entries, "manifest.json");
    assert_eq!(manifest["counts"]["journalEntries"], ENTRIES, "{manifest}");
    ts.teardown().await;
}

/// A trip's expenses are read whole, with its settings and travelers in one statement,
/// as `getTrip` reads them: more than a page of blocks holds are written every one once,
/// in the trip's order, those of the same day included.
#[tokio::test]
async fn a_trip_of_many_expenses_is_written_whole_from_one_read() {
    /// More than a page of blocks holds (200), over three days.
    const EXPENSES: usize = 200 + 23;
    let ts = crate::common::Setup::native()
        .start()
        .await
        .init_basic()
        .await;
    let client = &confirm_password(&ts, &ts.client).await;
    let trip = json!({"title": "Long Trip", "visibility": "open"});
    let trip = id_of(&made(client, &format!("{TEST_WS}/trips"), &trip).await);
    let base = format!("{TEST_WS}/trips/{trip}");
    let traveler = made(
        client,
        &format!("{base}/travelers"),
        &json!({"name": "Alice"}),
    )
    .await;
    for index in 0..EXPENSES {
        let expense = json!({"expenseDate": format!("2026-12-2{}", index % 3),
                             "title": format!("Expense {index:03}"), "category": "tickets",
                             "paidByTravelerId": traveler["id"], "amountMinor": 1000,
                             "currency": "KRW"});
        made(client, &format!("{base}/expenses"), &expense).await;
    }
    let snapshot: TripSnapshot = client.get(&base).await.ok_json();
    let in_order: Vec<&str> = snapshot.expenses.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(in_order.len(), EXPENSES, "the trip holds them all");

    let entries = archive(client).await;
    let held = json_entry(&held_in(&entries, "trips", "Long Trip"), "trip.json");
    let written: Vec<&str> = held["expenses"]
        .as_array()
        .expect("the expenses")
        .iter()
        .filter_map(|expense| expense["id"].as_str())
        .collect();
    assert_eq!(written, in_order, "every expense once, in the trip's order");
    let manifest = json_entry(&entries, "manifest.json");
    assert_eq!(manifest["counts"]["tripExpenses"], EXPENSES, "{manifest}");
    ts.teardown().await;
}

/// `trip.json` lists a trip's notes in the trip's order, as `getTrip` lists them: a note
/// moved to the top is first, whenever it was made.
#[tokio::test]
async fn a_trip_lists_its_notes_in_the_trips_order() {
    let ts = crate::common::Setup::native()
        .start()
        .await
        .init_basic()
        .await;
    let client = &confirm_password(&ts, &ts.client).await;
    let trip = json!({"title": "Ordered Trip", "visibility": "open"});
    let trip = id_of(&made(client, &format!("{TEST_WS}/trips"), &trip).await);
    let base = format!("{TEST_WS}/trips/{trip}");
    let mut made_notes = Vec::new();
    for day in ["2026-12-20", "2026-12-21", "2026-12-22"] {
        let note = json!({"title": format!("Day {day}"), "sectionKind": "day", "dayDate": day});
        made_notes.push(id_of(&made(client, &format!("{base}/notes"), &note).await));
    }
    let moved = &made_notes[2];
    client
        .patch(&format!("{base}/notes/{moved}"), &json!({"after": ""}))
        .await
        .check_ok();
    let snapshot: TripSnapshot = client.get(&base).await.ok_json();
    let in_order: Vec<String> = snapshot.notes.iter().map(|note| note.id.clone()).collect();
    assert_eq!(
        in_order.first(),
        Some(moved),
        "the trip's order: {in_order:?}"
    );

    let entries = archive(client).await;
    let held = json_entry(&held_in(&entries, "trips", "Ordered Trip"), "trip.json");
    let written: Vec<String> = held["notes"]
        .as_array()
        .expect("the notes")
        .iter()
        .map(id_of)
        .collect();
    assert_eq!(written, in_order, "the notes in the trip's order");
    ts.teardown().await;
}
