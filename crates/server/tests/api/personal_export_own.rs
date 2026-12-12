//! The member's own data download (`GET /users/me/personal-data/export`) holds the
//! records they wrote and made, and none of another member's: two members write in the
//! same containers of one shared workspace, and each one's archive holds their own
//! entries, cards, pages, comments, units, course records and notes, and none of the
//! other's. What they wrote in a container they no longer read is still theirs.

use std::collections::BTreeMap;

use fvoci_model::{ContainerMember, ContainerRole};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WS};
use crate::personal_export_kinds::{archive, doc, held_in, id_of, journal_with, json_entry, made};
use crate::trash_valve_feedback::confirm_password;

/// 2026-12-09 08:00 UTC, when the entries of these tests are recorded.
const RECORDED: i64 = 1_796_803_200_000;

/// Every path and every text of `entries`, one after the other: what a word of the
/// archive is looked for in.
pub(crate) fn everything(entries: &BTreeMap<String, String>) -> String {
    entries
        .iter()
        .flat_map(|(path, text)| [path.as_str(), "\n", text.as_str(), "\n"])
        .collect()
}

/// Checks that `entries`, the archive of `whose`, holds each of `own` and none of
/// `others`, anywhere in its paths or its texts.
pub(crate) fn holds_only(
    entries: &BTreeMap<String, String>,
    whose: &str,
    own: &[&str],
    others: &[&str],
) {
    let all = everything(entries);
    let paths: Vec<&String> = entries.keys().collect();
    for word in own {
        assert!(
            all.contains(word),
            "{whose}'s archive holds {word:?}: {paths:?}"
        );
    }
    for word in others {
        assert!(
            !all.contains(word),
            "{whose}'s archive holds nothing of the other member's ({word:?}): {paths:?}"
        );
    }
}

/// Lets the member `user_id` into the container `container_id` as an editor, through
/// `owner`, who may.
pub(crate) async fn let_edit(owner: &Client, container_id: &str, user_id: &str) {
    owner
        .add_member(&ContainerMember::new(
            container_id,
            user_id,
            ContainerRole::Editor,
        ))
        .await
        .check_ok();
}

/// Shuts the member `user_id` out of the container `container_id` that `owner` made:
/// the owner makes it private and takes the member off it, and the member no longer
/// reads it at `path`, a route of it.
pub(crate) async fn shut_out(
    owner: &Client,
    (container_id, user_id): (&str, &str),
    member: &Client,
    path: &str,
) {
    let container = format!("{TEST_WS}/containers/{container_id}");
    owner
        .patch(&container, &json!({"visibility": "private"}))
        .await
        .check_ok();
    owner
        .delete(&format!("{container}/members/{user_id}"))
        .await
        .check_no_content();
    let refused = member.get(path).await;
    assert!(
        matches!(
            refused.status,
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ),
        "the member no longer reads {path}: {}",
        refused.text()
    );
}

/// The entry `title` `client` writes in the journal `journal`, with a body of its title.
async fn entry_in(client: &Client, journal: &str, title: &str) -> Value {
    let body = json!({"title": title, "recordedAt": RECORDED, "body": doc(title)});
    made(
        client,
        &format!("{TEST_WS}/journals/{journal}/entries"),
        &body,
    )
    .await
}

/// The manifest's count of `count`.
pub(crate) fn counted(entries: &BTreeMap<String, String>, count: &str) -> Value {
    json_entry(entries, "manifest.json")["counts"][count].clone()
}

/// Of two members who write in one journal of their shared workspace, each one's
/// archive holds the entry they wrote and not the other's: an entry is in the archive
/// of its writer alone, whoever made the journal and whoever may read it.
#[tokio::test]
async fn a_journal_entry_is_in_its_writers_archive_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let journal = journal_with(a, TEST_WS, "Team Log", &["Written by A"]).await;
    let_edit(a, &journal, &b.me().await.id).await;
    entry_in(b, &journal, "Written by B").await;

    let of_a = archive(a).await;
    holds_only(&of_a, "A", &["Written by A"], &["Written by B"]);
    assert_eq!(
        held_in(&of_a, "journals", "Team Log").len(),
        1,
        "A's entry alone"
    );
    assert_eq!(counted(&of_a, "journalEntries"), 1);
    let of_b = archive(b).await;
    holds_only(&of_b, "B", &["Written by B"], &["Written by A"]);
    assert_eq!(
        held_in(&of_b, "journals", "Team Log").len(),
        1,
        "B's entry alone"
    );
    assert_eq!(counted(&of_b, "journalEntries"), 1);
    ts.teardown().await;
}

/// An entry the member wrote in a journal they no longer read stays in their archive:
/// it is theirs. Nothing else of the journal comes with it, not even its title: the
/// entry is in a folder named by the journal's identifier.
#[tokio::test]
async fn an_entry_in_a_journal_its_writer_no_longer_reads_stays_theirs() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let journal = journal_with(b, TEST_WS, "Closed Log", &["B kept this"]).await;
    let a_id = a.me().await.id;
    let_edit(b, &journal, &a_id).await;
    entry_in(a, &journal, "A wrote before it closed").await;
    let entries = format!("{TEST_WS}/journals/{journal}/entries");
    shut_out(b, (&journal, &a_id), a, &entries).await;

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["A wrote before it closed"],
        &["B kept this", "Closed Log"],
    );
    assert_eq!(held_in(&of_a, "journals", &journal).len(), 1);
    ts.teardown().await;
}

/// The comment `client` writes on the card `card` of the board `board`.
async fn card_comment(client: &Client, board: &str, card: &str, text: &str) {
    let path = format!("{TEST_WS}/boards/{board}/cards/{card}/comments");
    made(client, &path, &json!({"body": doc(text)})).await;
}

/// A page titled and written `title` that `client` writes in the wiki `wiki`.
pub(crate) async fn page_in(client: &Client, wiki: &str, title: &str) -> String {
    let pages = format!("{TEST_WS}/wikis/{wiki}/pages");
    let page = made(client, &pages, &json!({"title": title})).await;
    let body = json!({"readAt": page["updatedAt"], "body": doc(title)});
    client
        .patch(&format!("{pages}/{}", id_of(&page)), &body)
        .await
        .check_ok();
    id_of(&page)
}

/// Two members write cards on one board, pages in one wiki, comments on each other's
/// cards and messages in one inline thread: each one's archive holds what they wrote
/// and nothing the other wrote, not even the text the thread quotes. A board's frame,
/// its title and card properties, is with the cards that are read by it.
#[tokio::test]
async fn cards_pages_and_comments_are_in_their_writers_archive_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);
    let board = json!({"title": "Shared Board", "visibility": "open"});
    let board = id_of(&made(b, &format!("{TEST_WS}/boards"), &board).await);
    let_edit(b, &board, &a_id).await;
    let cards = format!("{TEST_WS}/boards/{board}/cards");
    let a_card = id_of(&made(a, &cards, &json!({"title": "Card by A"})).await);
    let b_card = id_of(&made(b, &cards, &json!({"title": "Card by B"})).await);
    card_comment(a, &board, &b_card, "Remark by A").await;
    card_comment(b, &board, &a_card, "Remark by B").await;
    let wiki = json!({"title": "Shared Wiki", "visibility": "open"});
    let wiki = id_of(&made(a, &format!("{TEST_WS}/wikis"), &wiki).await);
    let_edit(a, &wiki, &b_id).await;
    let a_page = page_in(a, &wiki, "Page by A").await;
    page_in(b, &wiki, "Page by B").await;
    let threads = format!("{TEST_WS}/blocks/{a_page}/inline-threads");
    let thread = json!({"anchorQuote": "Quoted words", "body": "Inline by B"});
    let thread = made(b, &threads, &thread).await;
    let reply = json!({"body": "Inline by A"});
    made(a, &format!("{threads}/{}/messages", id_of(&thread)), &reply).await;

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["Card by A", "Remark by A", "Page by A", "Inline by A"],
        &[
            "Card by B",
            "Remark by B",
            "Page by B",
            "Inline by B",
            "Quoted words",
        ],
    );
    let board_files = held_in(&of_a, "boards", "Shared Board");
    let held = json_entry(&board_files, "cards.json");
    assert_eq!(held["board"]["title"], "Shared Board", "the frame: {held}");
    assert_eq!(held["cards"].as_array().map(Vec::len), Some(1), "{held}");
    let comments = json_entry(&board_files, "comments.json");
    assert_eq!(
        comments[0]["parentId"],
        b_card.as_str(),
        "on B's card: {comments}"
    );
    assert_eq!(comments.as_array().map(Vec::len), Some(1), "{comments}");
    let wiki_files = held_in(&of_a, "wikis", "Shared Wiki");
    assert!(
        wiki_files.contains_key("Page by A.md"),
        "{:?}",
        wiki_files.keys()
    );
    let inline = json_entry(&wiki_files, "inline-comments.json");
    assert_eq!(inline[0]["body"], "Inline by A", "{inline}");
    assert_eq!(inline[0]["blockId"], a_page.as_str(), "{inline}");
    for (count, expected) in [
        ("cards", 1),
        ("wikiPages", 1),
        ("comments", 1),
        ("inlineComments", 1),
    ] {
        assert_eq!(counted(&of_a, count), expected, "A's {count}");
    }

    let of_b = archive(b).await;
    holds_only(
        &of_b,
        "B",
        &["Card by B", "Remark by B", "Page by B", "Inline by B"],
        &[
            "Card by A",
            "Remark by A",
            "Page by A",
            "Inline by A",
            "Quoted words",
        ],
    );
    let comments = json_entry(&held_in(&of_b, "boards", "Shared Board"), "comments.json");
    assert_eq!(
        comments[0]["parentId"],
        a_card.as_str(),
        "on A's card: {comments}"
    );
    ts.teardown().await;
}

/// What the members `a` and `b` record in the course at `base` that `b` made: their
/// attendance at a meeting `b` holds (A present, B late), their scores in an exam (A's
/// 87 of 100) with a note each, and a question each on the unit `unit`.
pub(crate) async fn record_in_course(
    (a, a_id): (&Client, &str),
    (b, b_id): (&Client, &str),
    base: &str,
    unit: &str,
) {
    let meeting = json!({"title": "Session one", "startsAt": RECORDED});
    let meeting = id_of(&made(b, &format!("{base}/meetings"), &meeting).await);
    for (user, status) in [(a_id, "present"), (b_id, "late")] {
        let path = format!("{base}/meetings/{meeting}/attendance/{user}");
        b.put(&path, &json!({"status": status})).await.check_ok();
    }
    let exam = json!({"title": "Midterm", "maxScore": 100});
    let exam = id_of(&made(b, &format!("{base}/exams"), &exam).await);
    for (client, score, note) in [(a, 87, "Score note by A"), (b, 55, "Score note by B")] {
        let path = format!("{base}/exams/{exam}/my-score");
        client
            .put(&path, &json!({"score": score, "note": note}))
            .await
            .check_ok();
    }
    let notes = format!("{base}/units/{unit}/notes");
    made(
        a,
        &notes,
        &json!({"kind": "question", "content": "Question by A"}),
    )
    .await;
    made(
        b,
        &notes,
        &json!({"kind": "question", "content": "Question by B"}),
    )
    .await;
}

/// A course B made, with B's chapter and unit and a unit A wrote, a meeting, an exam
/// and notes on its unit: each one's archive holds the units they wrote, their own
/// attendance, score and notes, and none of the other's; the course's schedule goes
/// with the course to the one who made it.
#[tokio::test]
async fn a_course_holds_what_each_member_wrote_and_recorded() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);
    let course = json!({"title": "Shared Course", "visibility": "open"});
    let course = id_of(&made(b, &format!("{TEST_WS}/courses"), &course).await);
    let_edit(b, &course, &a_id).await;
    let base = format!("{TEST_WS}/courses/{course}");
    let units = format!("{base}/units");
    let chapter = json!({"kind": "chapter", "title": "Chapter by B"});
    let chapter = id_of(&made(b, &units, &chapter).await);
    let b_unit = json!({"title": "Unit by B", "parentId": chapter});
    let b_unit = id_of(&made(b, &units, &b_unit).await);
    made(a, &units, &json!({"title": "Unit by A"})).await;
    let schedule = json!({"startDate": "2026-12-14", "targetDate": "2026-12-31", "studyDays": 31});
    b.put(&format!("{base}/schedule"), &schedule)
        .await
        .check_ok();
    record_in_course((a, &a_id), (b, &b_id), &base, &b_unit).await;

    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["Unit by A", "Score note by A", "Question by A"],
        &[
            "Unit by B",
            "Chapter by B",
            "Score note by B",
            "Question by B",
        ],
    );
    let course_files = held_in(&of_a, "courses", "Shared Course");
    let outline = json_entry(&course_files, "course.json");
    assert!(
        outline["course"]["schedule"].is_null(),
        "B's schedule: {outline}"
    );
    assert_eq!(outline["outline"][0]["title"], "Unit by A", "{outline}");
    assert_eq!(
        outline["outline"].as_array().map(Vec::len),
        Some(1),
        "{outline}"
    );
    let attendance = study_records(&of_a, "attendance.json");
    assert_eq!(attendance.len(), 1, "{attendance:?}");
    assert_eq!(attendance[0]["status"], "present", "{attendance:?}");
    assert_eq!(attendance[0]["title"], "Session one", "{attendance:?}");
    let scores = study_records(&of_a, "exam-scores.json");
    assert_eq!(scores.len(), 1, "{scores:?}");
    assert_eq!(
        (&scores[0]["score"], &scores[0]["maxScore"]),
        (&json!(87.0), &json!(100.0))
    );
    let notes = study_records(&of_a, "unit-notes.json");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0]["unitId"], b_unit.as_str(), "{notes:?}");
    for (count, expected) in [
        ("courseUnits", 1),
        ("courseChapters", 0),
        ("attendance", 1),
        ("examScores", 1),
        ("unitNotes", 1),
    ] {
        assert_eq!(counted(&of_a, count), expected, "A's {count}");
    }

    let of_b = archive(b).await;
    holds_only(
        &of_b,
        "B",
        &[
            "Unit by B",
            "Chapter by B",
            "Score note by B",
            "Question by B",
        ],
        &["Unit by A", "Score note by A", "Question by A"],
    );
    let outline = json_entry(&held_in(&of_b, "courses", "Shared Course"), "course.json");
    assert_eq!(outline["course"]["schedule"]["studyDays"], 31, "{outline}");
    assert_eq!(counted(&of_b, "attendance"), 1);
    ts.teardown().await;
}

/// The records of every `study/<organization>/<file>` of `entries`, one organization's
/// after another's: each organization the member is in has a file of its own.
pub(crate) fn study_records(entries: &BTreeMap<String, String>, file: &str) -> Vec<Value> {
    entries
        .iter()
        .filter(|(path, _)| path.starts_with("study/") && path.ends_with(&format!("/{file}")))
        .flat_map(|(path, text)| {
            let records: Value =
                serde_json::from_str(text).unwrap_or_else(|e| panic!("{path}: {e}"));
            records
                .as_array()
                .cloned()
                .unwrap_or_else(|| panic!("{path} is no array"))
        })
        .collect()
}

/// A day note titled `title` that `client` writes in the trip `trip`.
async fn note_in(client: &Client, trip: &str, title: &str, day: &str) {
    let note = json!({"title": title, "sectionKind": "day", "dayDate": day});
    made(client, &format!("{TEST_WS}/trips/{trip}/notes"), &note).await;
}

/// Each of two members makes a trip and writes a note in the other's: a member's
/// archive holds the trip they made whole (its settings, travelers and expenses) with
/// the notes they wrote, and of the other's trip only the note they wrote there.
#[tokio::test]
async fn a_trip_is_whole_in_the_archive_of_who_made_it() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let (a_id, b_id) = (a.me().await.id, b.me().await.id);
    let mut trips = Vec::new();
    for (maker, title, other) in [(a, "Trip of A", &b_id), (b, "Trip of B", &a_id)] {
        let trip = json!({"title": title, "visibility": "open"});
        let trip = id_of(&made(maker, &format!("{TEST_WS}/trips"), &trip).await);
        let_edit(maker, &trip, other).await;
        let traveler = json!({"name": format!("Traveler of {title}")});
        made(
            maker,
            &format!("{TEST_WS}/trips/{trip}/travelers"),
            &traveler,
        )
        .await;
        trips.push(trip);
    }
    note_in(a, &trips[0], "Day by A at home", "2026-12-20").await;
    note_in(b, &trips[0], "Day by B as guest", "2026-12-21").await;
    note_in(b, &trips[1], "Day by B at home", "2026-12-22").await;
    note_in(a, &trips[1], "Day by A as guest", "2026-12-23").await;

    for (client, (who, own_id), own, other) in [
        (a, ("A", &a_id), "Trip of A", "Trip of B"),
        (b, ("B", &b_id), "Trip of B", "Trip of A"),
    ] {
        let entries = archive(client).await;
        let theirs = if who == "A" { "B" } else { "A" };
        holds_only(
            &entries,
            who,
            &[
                &format!("Day by {who} at home"),
                &format!("Day by {who} as guest"),
            ],
            &[
                &format!("Day by {theirs} at home"),
                &format!("Day by {theirs} as guest"),
            ],
        );
        let made_files = held_in(&entries, "trips", own);
        let held = json_entry(&made_files, "trip.json");
        assert_eq!(
            held["travelers"][0]["name"],
            format!("Traveler of {own}"),
            "{held}"
        );
        // The trip's own first notes are its maker's too: every note of it is theirs.
        let notes = held["notes"].as_array().cloned().unwrap_or_default();
        assert!(
            notes
                .iter()
                .all(|note| note["createdBy"] == own_id.as_str()),
            "{who}'s notes alone: {held}"
        );
        let home = format!("Day by {who} at home");
        assert!(
            notes.iter().any(|note| note["title"] == home.as_str()),
            "{held}"
        );
        let visited = held_in(&entries, "trips", other);
        assert!(
            !visited.contains_key("trip.json"),
            "nothing of the trip {who} did not make: {:?}",
            visited.keys()
        );
        assert_eq!(visited.len(), 1, "{who}'s note there: {:?}", visited.keys());
        assert!(
            !everything(&entries).contains(&format!("Traveler of {other}")),
            "{who}'s archive holds none of the other's travelers"
        );
        assert_eq!(counted(&entries, "tripTravelers"), 1, "{who}");
        let written = u64::try_from(notes.len() + 1).expect("a count");
        assert_eq!(counted(&entries, "tripNotes"), written, "{who}");
    }
    ts.teardown().await;
}

/// B's board with a select and a text property, A's card on it with a value of each:
/// while A reads the board, A's `cards.json` carries its frame (its title and card
/// properties); once A is shut out of it, A's card goes with its own title and values
/// by property identifier, in a folder named by the board's identifier, and nothing of
/// the frame: not the board's title, a property's name or an option's label.
#[tokio::test]
async fn a_board_the_member_no_longer_reads_keeps_their_card_without_its_frame() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let a_id = a.me().await.id;
    let properties = json!([
        {"id": "prop-stage", "name": "Stage Named By B", "type": "select",
            "options": [{"id": "opt-ship", "label": "Option Labelled By B"}]},
        {"id": "prop-note", "name": "Note Named By B", "type": "text"},
    ]);
    let board = json!({"title": "Board of B", "visibility": "open", "cardProperties": properties});
    let board = id_of(&made(b, &format!("{TEST_WS}/boards"), &board).await);
    let_edit(b, &board, &a_id).await;
    let cards = format!("{TEST_WS}/boards/{board}/cards");
    let card = id_of(&made(a, &cards, &json!({"title": "Card by A"})).await);
    let values = json!({"prop-stage": "opt-ship", "prop-note": "Value by A"});
    a.patch(
        &format!("{TEST_WS}/cards/{card}"),
        &json!({"updatedProperties": values}),
    )
    .await
    .check_ok();
    made(b, &cards, &json!({"title": "Card by B"})).await;

    let read = json_entry(
        &held_in(&archive(a).await, "boards", "Board of B"),
        "cards.json",
    );
    assert_eq!(
        read["board"]["cardProperties"][0]["name"], "Stage Named By B",
        "the frame while A reads the board: {read}"
    );

    shut_out(b, (&board, &a_id), a, &format!("{TEST_WS}/boards/{board}")).await;
    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["Card by A", "Value by A"],
        &[
            "Board of B",
            "Stage Named By B",
            "Note Named By B",
            "Option Labelled By B",
            "Card by B",
        ],
    );
    let held = json_entry(&held_in(&of_a, "boards", &board), "cards.json");
    assert_eq!(
        held["board"],
        json!({"id": board, "kind": "board"}),
        "{held}"
    );
    assert_eq!(held["cards"].as_array().map(Vec::len), Some(1), "{held}");
    assert_eq!(held["cards"][0]["title"], "Card by A", "{held}");
    assert_eq!(held["cards"][0]["properties"], values, "{held}");
    ts.teardown().await;
}

/// B's wiki and course, A's page in the one and A's unit below B's chapter in the
/// other: once A is shut out of both, A's page and unit are in folders named by their
/// identifiers, with nothing of their titles or of what B wrote of them, the chapter
/// above A's unit included; the course's `course.json` holds its identifier and the
/// outline of A's unit alone.
#[tokio::test]
async fn a_wiki_and_a_course_the_member_no_longer_reads_keep_what_they_wrote_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let a = &confirm_password(&ts, &ts.client).await;
    let b = &confirm_password(&ts, &ts.client2).await;
    let a_id = a.me().await.id;
    let wiki = json!({"title": "Wiki of B", "visibility": "open"});
    let wiki = id_of(&made(b, &format!("{TEST_WS}/wikis"), &wiki).await);
    let_edit(b, &wiki, &a_id).await;
    page_in(a, &wiki, "Page by A").await;
    page_in(b, &wiki, "Page by B").await;
    let course = json!({"title": "Course of B", "visibility": "open"});
    let course = id_of(&made(b, &format!("{TEST_WS}/courses"), &course).await);
    let_edit(b, &course, &a_id).await;
    let units = format!("{TEST_WS}/courses/{course}/units");
    let chapter = json!({"kind": "chapter", "title": "Chapter by B"});
    let chapter = id_of(&made(b, &units, &chapter).await);
    let unit = json!({"title": "Unit by A", "parentId": chapter});
    let unit = id_of(&made(a, &units, &unit).await);

    shut_out(
        b,
        (&wiki, &a_id),
        a,
        &format!("{TEST_WS}/wikis/{wiki}/pages"),
    )
    .await;
    shut_out(b, (&course, &a_id), a, &units).await;
    let of_a = archive(a).await;
    holds_only(
        &of_a,
        "A",
        &["Page by A", "Unit by A"],
        &["Wiki of B", "Page by B", "Course of B", "Chapter by B"],
    );
    let pages = held_in(&of_a, "wikis", &wiki);
    assert!(pages.contains_key("Page by A.md"), "{:?}", pages.keys());
    let course_files = held_in(&of_a, "courses", &course);
    assert!(
        course_files.contains_key("units/Unit by A.md"),
        "{:?}",
        course_files.keys()
    );
    let outline = json_entry(&course_files, "course.json");
    assert_eq!(
        outline["course"],
        json!({"id": course, "kind": "course", "schedule": null}),
        "{outline}"
    );
    assert_eq!(outline["outline"][0]["id"], unit.as_str(), "{outline}");
    assert_eq!(outline["outline"][0]["parentId"], "", "{outline}");
    ts.teardown().await;
}
