//! The member's own data download (`GET /users/me/personal-data/export`) while what it
//! reads changes under it: a container that goes to the trash is read no further and
//! one stopped partway is listed as held in part, while one the member stops reading
//! is still read, a course's outline and a trip's notes
//! in their JSON tell of the very units and notes their Markdown holds, what was typed
//! is in it, a session that ends or that the organization no longer takes stops it, and
//! a run that takes longer than an export may is given up and gives its export slots
//! back. A run given up at its time is counted; one that failed otherwise is not. A run
//! cut off or dropped while its archive is made, written or opened again leaves no file,
//! and holds its slots until the step under way has ended and the file is removed.

mod trip_days;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use fvoci_model::{
    Block, BlockType, Body, ContainerMember, ContainerRole, JsonMap, UserWorkspace, new_id,
};
use fvoci_server::app::{App, ArchiveStep, Release};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use crate::collab::{editing_app, joined};
use crate::common::{
    ApiResponse, Client, PASSWORD, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, USER1_USERNAME,
};
use crate::fake_oidc::FakeProvider;
use crate::oidc::{org_of, server_for, set_provider};
use crate::personal_export_kinds::{
    EXPORT, archive, course_with_units, doc, held_in, id_of, journal_with, json_entry, made,
    trip_with_a_day,
};
use crate::sso::{Passwords, admin_through_provider, require_sso};
use crate::trash_valve_feedback::confirm_password;

/// The download `client` asks for, in a task of its own while the test changes what it
/// reads.
fn downloading(client: &Client) -> JoinHandle<BTreeMap<String, String>> {
    let client = client.clone();
    tokio::spawn(async move { archive(&client).await })
}

/// The download `client` asks for while the test changes what it reads, as it answers.
fn answered(client: &Client) -> JoinHandle<ApiResponse> {
    let client = client.clone();
    tokio::spawn(async move { client.get(EXPORT).await })
}

/// The temporary files of the exports of `app` being written.
pub(crate) fn exports_being_written(app: &App) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(app.config().tmp_dir().join("exports")) else {
        return Vec::new();
    };
    read.map(|entry| {
        entry
            .expect("an entry")
            .file_name()
            .to_string_lossy()
            .into_owned()
    })
    .collect()
}

/// Checks that the export of the member `user_id` and those of the server are free: a
/// run that ended holds neither.
pub(crate) fn check_slots_free(ts: &TestServer, user_id: &str, other_id: &str) {
    let mine = ts
        .app
        .start_export(user_id)
        .expect("the member's export is free");
    let theirs = ts
        .app
        .start_export(other_id)
        .expect("the server's exports are free");
    drop((mine, theirs));
}

/// The identifier in the front matter of the Markdown file `text`.
fn front_id(text: &str) -> String {
    let quoted = text
        .lines()
        .find_map(|line| line.strip_prefix("id: "))
        .unwrap_or_else(|| panic!("a front matter with an identifier: {text}"));
    serde_json::from_str(quoted).expect("a quoted identifier")
}

/// The identifiers of the Markdown files of `held` (a container's folder) in `folder`.
fn markdown_ids(held: &BTreeMap<String, String>, folder: &str) -> BTreeSet<String> {
    held.iter()
        .filter(|(path, _)| {
            path.starts_with(folder)
                && Path::new(path.as_str())
                    .extension()
                    .is_some_and(|extension| extension == "md")
        })
        .map(|(_, text)| front_id(text))
        .collect()
}

/// The identifiers of the items of the list `list` of the JSON entry `path` of `held`
/// that `keep` keeps.
fn json_ids(
    held: &BTreeMap<String, String>,
    path: &str,
    list: &str,
    keep: impl Fn(&Value) -> bool,
) -> BTreeSet<String> {
    json_entry(held, path)[list]
        .as_array()
        .unwrap_or_else(|| panic!("{path} has a list {list}"))
        .iter()
        .filter(|item| keep(item))
        .map(id_of)
        .collect()
}

/// Trashes the container `container_id` as `client`, who may.
async fn trash(client: &Client, container_id: &str) {
    client
        .delete(&format!("{TEST_WS}/containers/{container_id}"))
        .await
        .check_no_content();
}

/// A container that goes to the trash while the download writes is read no further
/// from then on, and one that went before the download came to it is not in the
/// archive at all: whether it is live is asked before each read, not once when the
/// download begins. Who may read it is not asked of what the member wrote: a journal
/// they are shut out of meanwhile still gives the entries they wrote there, under its
/// identifier, as its title is no longer theirs to read.
#[tokio::test]
async fn a_container_that_goes_to_the_trash_is_read_no_further() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let second = &ts.client2;
    let shared = journal_with(&first, TEST_WS, "Shared Log", &["Shared words"]).await;
    let later = journal_with(&first, TEST_WS, "Later Log", &["Later words"]).await;
    journal_with(&first, TEST_WS, "Own Log", &["Own words"]).await;
    let theirs = journal_with(second, TEST_WS, "Their Log", &["Their words"]).await;
    let first_id = first.me().await.id;
    second
        .add_member(&ContainerMember::new(
            &theirs,
            &first_id,
            ContainerRole::Editor,
        ))
        .await
        .check_ok();
    let entry = json!({"title": "Mine in theirs", "body": doc("Mine in theirs")});
    made(
        &first,
        &format!("{TEST_WS}/journals/{theirs}/entries"),
        &entry,
    )
    .await;

    let (waiting, go) = ts
        .app
        .pause_personal_export(&shared, BlockType::JournalEntry, 1);
    let download = downloading(&first);
    waiting.notified().await;
    for journal in [&shared, &later] {
        trash(&first, journal).await;
    }
    second
        .patch(
            &format!("{TEST_WS}/containers/{theirs}"),
            &json!({"visibility": "private"}),
        )
        .await
        .check_ok();
    second
        .delete(&format!("{TEST_WS}/containers/{theirs}/members/{first_id}"))
        .await
        .check_no_content();
    go.notify_one();
    let entries = download.await.expect("the download ends");

    let paths: Vec<&String> = entries.keys().collect();
    assert!(
        held_in(&entries, "journals", "Shared Log").is_empty(),
        "the entries of the journal trashed as the download came to them: {paths:?}"
    );
    assert!(
        held_in(&entries, "journals", "Later Log").is_empty(),
        "the journal trashed before the download came to it: {paths:?}"
    );
    assert!(
        !entries
            .iter()
            .any(|(path, text)| !path.starts_with("trash/")
                && (text.contains("Shared words") || text.contains("Later words"))),
        "nothing of either journal but in trash/: {paths:?}"
    );
    for (journal, words) in [("Shared Log", "Shared words"), ("Later Log", "Later words")] {
        let held = entries
            .iter()
            .find(|(path, _)| path.starts_with("trash/journals/") && path.contains(journal))
            .map(|(_, text)| text);
        assert!(
            held.is_some_and(|text| text.contains(words) && text.contains("\"inTrash\":true")),
            "{journal} in trash/, marked: {paths:?}"
        );
    }
    assert!(
        !held_in(&entries, "journals", "Own Log").is_empty(),
        "what is still live is there: {paths:?}"
    );
    assert_eq!(
        held_in(&entries, "journals", &theirs).len(),
        1,
        "the member's entry in the journal they were shut out of: {paths:?}"
    );
    assert!(
        !paths.iter().any(|path| path.contains("Their Log")),
        "nothing of that journal's title: {paths:?}"
    );
    let manifest = json_entry(&entries, "manifest.json");
    assert_eq!(
        manifest["counts"]["journals"], 2,
        "the live journals alone: {manifest}"
    );
    assert_eq!(
        manifest["partial"],
        json!([]),
        "nothing of either was written: {manifest}"
    );
    ts.teardown().await;
}

/// A container that goes to the trash partway through is held in part: the files
/// written of it before stay and are counted, the container is not, and its folder is
/// listed under `partial` in the manifest.
#[tokio::test]
async fn a_container_stopped_partway_is_listed_as_held_in_part() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let titles: Vec<String> = (0..17).map(|index| format!("Entry {index:02}")).collect();
    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
    let shared = journal_with(&first, TEST_WS, "Shared Log", &titles).await;

    // The first page looks at 16 entries: the second read is of the 17th.
    let (waiting, go) = ts
        .app
        .pause_personal_export(&shared, BlockType::JournalEntry, 2);
    let download = downloading(&first);
    waiting.notified().await;
    trash(&first, &shared).await;
    go.notify_one();
    let entries = download.await.expect("the download ends");

    let held = held_in(&entries, "journals", "Shared Log");
    assert_eq!(held.len(), 16, "the first page's: {:?}", held.keys());
    let folder = entries
        .keys()
        .find(|path| path.contains("/Shared Log/"))
        .and_then(|path| path.rsplit_once('/'))
        .map(|(folder, _)| folder)
        .expect("the journal's folder");
    let manifest = json_entry(&entries, "manifest.json");
    assert_eq!(manifest["partial"], json!([folder]), "{manifest}");
    assert_eq!(manifest["counts"]["journals"], 0, "{manifest}");
    assert_eq!(manifest["counts"]["journalEntries"], 16, "{manifest}");
    ts.teardown().await;
}

/// Whether a container is live is asked again before anything of it is written, also
/// of one the download comes to after others: a board trashed while the download
/// writes a journal listed before it has no `cards.json`, which would name it.
#[tokio::test]
async fn a_container_is_asked_for_again_before_anything_of_it_is_written() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let journal = journal_with(&first, TEST_WS, "Early Log", &["Early words"]).await;
    let board = json!({"title": "Later Board", "visibility": "open"});
    let board = id_of(&made(&first, &format!("{TEST_WS}/boards"), &board).await);

    let (waiting, go) = ts
        .app
        .pause_personal_export(&journal, BlockType::JournalEntry, 1);
    let download = downloading(&first);
    waiting.notified().await;
    trash(&first, &board).await;
    go.notify_one();
    let entries = download.await.expect("the download ends");

    let paths: Vec<&String> = entries.keys().collect();
    assert!(
        held_in(&entries, "boards", "Later Board").is_empty()
            && !entries
                .iter()
                .filter(|(path, _)| !path.starts_with("trash/") && *path != "manifest.json")
                .any(|(_, text)| text.contains("Later Board")),
        "nothing of the trashed board but in trash/ and its list: {paths:?}"
    );
    assert!(
        !held_in(&entries, "journals", "Early Log").is_empty(),
        "the journal listed before it: {paths:?}"
    );
    ts.teardown().await;
}

/// The moment the bodies of the heavy pages are said to be made at.
const HEAVY_AT: i64 = 1_796_722_200_000;

/// A page of the download holds what the weight of its bodies allows: three bodies of
/// 3 MiB, more than a page's 8 MiB together, are read over two pages, and every one is
/// in the archive.
#[tokio::test]
async fn bodies_heavier_together_than_a_page_are_read_over_more_pages() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = confirm_password(&ts, &ts.client).await;
    let wiki = json!({"title": "Heavy Wiki", "visibility": "open"});
    let wiki = id_of(&made(&client, &format!("{TEST_WS}/wikis"), &wiki).await);
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    let org_id = workspaces
        .iter()
        .find(|ws| ws.id == TEST_WORKSPACE_ID)
        .map(|ws| ws.org_id.clone())
        .expect("the test workspace's organization");
    let mut pages: Vec<Block> = (0..3)
        .map(|index| Block {
            id: new_id(),
            container_id: wiki.clone(),
            block_type: BlockType::Page,
            title: format!("Heavy {index}"),
            fields: JsonMap::new(),
            body: Some(Body::from_stored(doc(&"a".repeat(3 << 20)))),
            created_at: HEAVY_AT + index,
            updated_at: HEAVY_AT + index,
            ..Block::default()
        })
        .collect();
    ts.app
        .store()
        .for_org(&org_id)
        .expect("the organization")
        .insert_blocks(&mut pages, &client.me().await.id)
        .await
        .expect("the pages are stored");

    let (waiting, go) = ts.app.pause_personal_export(&wiki, BlockType::Page, 2);
    let mut download = downloading(&client);
    tokio::select! {
        () = waiting.notified() => go.notify_one(),
        done = &mut download => panic!(
            "the three bodies were read in one page: {:?}",
            done.map(|entries| entries.len())
        ),
    }
    let entries = download.await.expect("the download ends");
    let held = held_in(&entries, "wikis", "Heavy Wiki");
    assert_eq!(held.len(), 3, "{:?}", held.keys());
    ts.teardown().await;
}

/// A run of the download that takes longer than an export may is given up wherever it
/// waits, with 503 (`personal_export_too_long`): the archive it has open is removed, and
/// the member's export and the server's are free again. A run within its time writes
/// its archive.
#[tokio::test]
async fn a_run_past_its_time_is_given_up_and_gives_its_slots_back() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let me = first.me().await.id;
    let other = ts.client2.me().await.id;
    let journal = journal_with(&first, TEST_WS, "Long Log", &["Many words"]).await;

    // The run waits at the journal's first read, its archive open, and is never let go.
    ts.app.set_personal_export_run_time(Duration::from_secs(6));
    let (waiting, _never) = ts
        .app
        .pause_personal_export(&journal, BlockType::JournalEntry, 1);
    let mut download = answered(&first);
    tokio::select! {
        () = waiting.notified() => {}
        done = &mut download => panic!(
            "the run ended before the journal's first read: {:?}",
            done.map(|answer| answer.status)
        ),
    }
    assert_eq!(
        exports_being_written(&ts.app).len(),
        1,
        "the archive is open"
    );
    let given_up = tokio::time::timeout(Duration::from_mins(1), download)
        .await
        .expect("the run is given up at its time")
        .expect("the download ends");
    assert_eq!(
        given_up.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        given_up.text()
    );
    assert_eq!(
        given_up.error_reason(),
        "personal_export_too_long",
        "{}",
        given_up.text()
    );
    assert_eq!(
        exports_being_written(&ts.app),
        Vec::<String>::new(),
        "the archive written so far is removed"
    );
    check_slots_free(&ts, &me, &other);

    ts.app.set_personal_export_run_time(Duration::from_mins(10));
    let entries = archive(&first).await;
    assert!(
        !held_in(&entries, "journals", "Long Log").is_empty(),
        "{:?}",
        entries.keys().collect::<Vec<_>>()
    );
    ts.teardown().await;
}

/// The answer of the member's next download, which must be refused as too many (429
/// `personal_export_rate_limited`).
async fn check_too_many(client: &Client, path: &str) {
    let refused = client.get(path).await;
    assert_eq!(
        refused.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        refused.text()
    );
    assert_eq!(
        refused.error_reason(),
        "personal_export_rate_limited",
        "{}",
        refused.text()
    );
}

/// A run given up at its time is counted against the member's five exports an hour, as
/// it held one of the server's export slots all that time: after five such runs (503)
/// the sixth is refused as too many, whatever its time.
#[tokio::test]
async fn a_run_given_up_at_its_time_is_counted_against_the_member() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    ts.app.set_personal_export_run_time(Duration::ZERO);
    for run in 1..=5 {
        let failed = first.get(EXPORT).await;
        assert_eq!(
            (run, failed.status),
            (run, StatusCode::SERVICE_UNAVAILABLE),
            "{}",
            failed.text()
        );
    }
    ts.app.set_personal_export_run_time(Duration::from_mins(10));
    check_too_many(&first, EXPORT).await;
    ts.teardown().await;
}

/// A run that fails for another reason than its time is not counted: after four
/// downloads, a fifth whose session ends while it writes (401) leaves the member one
/// more, and only the one after it is refused as too many.
#[tokio::test]
async fn a_run_whose_session_ended_is_not_counted_against_the_member() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let journal = journal_with(&first, TEST_WS, "Counted Log", &["Counted words"]).await;
    for _ in 0..4 {
        archive(&first).await;
    }
    let (waiting, go) = ts
        .app
        .pause_personal_export(&journal, BlockType::JournalEntry, 1);
    let download = answered(&first);
    waiting.notified().await;
    first.post_empty("/logout").await.check_no_content();
    go.notify_one();
    let ended = download.await.expect("the download ends");
    assert_eq!(ended.status, StatusCode::UNAUTHORIZED, "{}", ended.text());

    let again = confirm_password(&ts, &ts.login(USER1_USERNAME, PASSWORD).await).await;
    archive(&again).await;
    check_too_many(&again, EXPORT).await;
    ts.teardown().await;
}

/// A session that ends while the download writes stops it: the member signs out with
/// it as the archive is written, and nothing is sent (401); the archive is removed and
/// the slots are free again.
#[tokio::test]
async fn a_session_that_ends_while_the_archive_is_written_stops_it() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let me = first.me().await.id;
    let other = ts.client2.me().await.id;
    let journal = journal_with(&first, TEST_WS, "Signed Log", &["Signed words"]).await;

    let (waiting, go) = ts
        .app
        .pause_personal_export(&journal, BlockType::JournalEntry, 1);
    let download = answered(&first);
    waiting.notified().await;
    first.post_empty("/logout").await.check_no_content();
    go.notify_one();
    let stopped = download.await.expect("the download ends");
    assert_eq!(
        stopped.status,
        StatusCode::UNAUTHORIZED,
        "{}",
        stopped.text()
    );
    assert_eq!(exports_being_written(&ts.app), Vec::<String>::new());
    check_slots_free(&ts, &me, &other);
    ts.teardown().await;
}

/// A session the workspace's organization no longer takes stops the download: the
/// organization comes to take only sessions made through its provider while a password
/// session's download writes, and nothing is sent (401 `sso_required`).
#[tokio::test]
async fn a_session_the_organization_no_longer_takes_stops_the_run() {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let org_id = workspaces
        .iter()
        .find(|ws| ws.id == TEST_WORKSPACE_ID)
        .map(|ws| ws.org_id.clone())
        .expect("the test workspace's organization");
    assert_eq!(
        org_id,
        org_of(&ts).await,
        "the organization of the provider"
    );
    set_provider(&ts, &org_id, &fake).await;
    let admin = admin_through_provider(&ts, &fake, &org_id).await;
    let first = confirm_password(&ts, &ts.client).await;
    let journal = journal_with(&first, TEST_WS, "Walled Log", &["Walled words"]).await;

    let (waiting, go) = ts
        .app
        .pause_personal_export(&journal, BlockType::JournalEntry, 1);
    let download = answered(&first);
    waiting.notified().await;
    require_sso(&admin, &org_id, &fake, Passwords::Refused)
        .await
        .check_ok();
    go.notify_one();
    let stopped = download.await.expect("the download ends");
    assert_eq!(
        stopped.status,
        StatusCode::UNAUTHORIZED,
        "{}",
        stopped.text()
    );
    assert_eq!(stopped.error_reason(), "sso_required", "{}", stopped.text());
    ts.teardown().await;
}

/// What a page's writers typed and the store does not hold yet is in the archive, also
/// for a page past the first page of the download: it is stored a page at a time, as
/// the pages are read.
#[tokio::test]
async fn what_was_typed_past_the_first_page_is_in_the_archive() {
    let ts = Setup::native().start().await.init_basic().await;
    // Before the password is confirmed, which gives the client a new session.
    let e = editing_app(&ts).await;
    let client = confirm_password(&ts, &ts.client).await;
    let wiki = json!({"title": "Typed Wiki", "visibility": "open"});
    let wiki = id_of(&made(&client, &format!("{TEST_WS}/wikis"), &wiki).await);
    let pages = format!("{TEST_WS}/wikis/{wiki}/pages");
    let mut last = String::new();
    for index in 0..17 {
        last = id_of(
            &made(
                &client,
                &pages,
                &json!({"title": format!("Page {index:02}")}),
            )
            .await,
        );
    }
    let (editor, epoch) = joined(e.app.collab(), &e.app, &last, 101).await;
    e.app
        .collab()
        .take(
            &e.app,
            &last,
            epoch,
            &e.user1,
            &editor.append_paragraph("Typed and not stored"),
        )
        .await
        .expect("taken");

    let entries = archive(&client).await;
    let held = held_in(&entries, "wikis", "Typed Wiki");
    let page = held.get("Page 16.md").expect("the 17th page");
    assert!(page.contains("Typed and not stored"), "{page}");
    ts.teardown().await;
}

/// The first page of a wiki's pages, one of them typed in and not stored yet, goes to
/// the trash while what was typed is stored: the run reads on from where that page
/// started, and the pages past it are in the archive.
#[tokio::test]
async fn pages_past_a_first_page_gone_while_its_typing_was_stored_are_in_the_archive() {
    let ts = Setup::native().start().await.init_basic().await;
    // Before the password is confirmed, which gives the client a new session.
    let e = editing_app(&ts).await;
    let client = confirm_password(&ts, &ts.client).await;
    let wiki = json!({"title": "Gone Wiki", "visibility": "open"});
    let wiki = id_of(&made(&client, &format!("{TEST_WS}/wikis"), &wiki).await);
    let pages = format!("{TEST_WS}/wikis/{wiki}/pages");
    let mut made_pages = Vec::new();
    for index in 0..17 {
        let page = json!({"title": format!("Page {index:02}")});
        made_pages.push(id_of(&made(&client, &pages, &page).await));
    }
    let typed = &made_pages[0];
    let (editor, epoch) = joined(e.app.collab(), &e.app, typed, 101).await;
    e.app
        .collab()
        .take(
            &e.app,
            typed,
            epoch,
            &e.user1,
            &editor.append_paragraph("Typed and not stored"),
        )
        .await
        .expect("taken");

    // The first page's read again, once what was typed in it is stored: its 16 go.
    let (waiting, go) = ts.app.pause_personal_export(&wiki, BlockType::Page, 2);
    let download = downloading(&client);
    waiting.notified().await;
    for page in &made_pages[..16] {
        client
            .delete(&format!("{pages}/{page}"))
            .await
            .check_no_content();
    }
    go.notify_one();
    let entries = download.await.expect("the download ends");
    let held = held_in(&entries, "wikis", "Gone Wiki");
    assert!(held.contains_key("Page 16.md"), "{:?}", held.keys());
    ts.teardown().await;
}

/// A unit made while the download writes a course is in both the course's outline and
/// its Markdown, or in neither: both are made of the same rows.
#[tokio::test]
async fn a_unit_made_while_the_course_is_written_is_in_its_outline_and_its_markdown() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = confirm_password(&ts, &ts.client).await;
    let course = course_with_units(&client).await;

    let (waiting, go) = ts.app.pause_personal_export(&course, BlockType::Unit, 1);
    let download = downloading(&client);
    waiting.notified().await;
    let late = made(
        &client,
        &format!("{TEST_WS}/courses/{course}/units"),
        &json!({"title": "Late unit"}),
    )
    .await;
    go.notify_one();
    let entries = download.await.expect("the download ends");

    let held = held_in(&entries, "courses", "Rust Course");
    let outline = json_ids(&held, "course.json", "outline", |node| {
        node["kind"] == "unit"
    });
    assert_eq!(
        outline,
        markdown_ids(&held, ""),
        "the outline's units are the Markdown's: {:?}",
        held.keys().collect::<Vec<_>>()
    );
    assert!(outline.contains(&id_of(&late)), "{outline:?}");
    ts.teardown().await;
}

/// A note made while the download writes a trip is in both `trip.json` and the trip's
/// Markdown, or in neither: the notes are read once, and each note's line in
/// `trip.json` is made of the row its Markdown is made of.
#[tokio::test]
async fn a_note_made_while_the_trip_is_written_is_in_its_json_and_its_markdown() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = confirm_password(&ts, &ts.client).await;
    let (trip, _) = trip_with_a_day(&client).await;

    // Before the notes are read: a read of them made before this one (as `getTrip`
    // makes) would leave the late note out of one of the two.
    let (waiting, go) = ts.app.pause_personal_export(&trip, BlockType::Page, 1);
    let download = downloading(&client);
    waiting.notified().await;
    let late = json!({"title": "Late note", "sectionKind": "day", "dayDate": "2026-12-21"});
    let late = made(&client, &format!("{TEST_WS}/trips/{trip}/notes"), &late).await;
    go.notify_one();
    let entries = download.await.expect("the download ends");

    let held = held_in(&entries, "trips", "Seoul Walk");
    let lines = json_ids(&held, "trip.json", "notes", |_| true);
    assert_eq!(
        lines,
        markdown_ids(&held, "notes/"),
        "trip.json's notes are the Markdown's: {:?}",
        held.keys().collect::<Vec<_>>()
    );
    assert!(lines.contains(&id_of(&late)), "the late note: {lines:?}");
    ts.teardown().await;
}

/// The stored session of `client`, as a route of the server would find it.
async fn stored_session(ts: &TestServer, client: &Client) -> fvoci_model::Session {
    ts.app
        .store()
        .get_session(
            &fvoci_server::auth::secret::token_digest(&client.token),
            0,
            i64::MIN,
        )
        .await
        .expect("the session is stored")
}

/// Waits until no export of `app` has a file being written: what removes a file runs
/// off the runtime's workers.
pub(crate) async fn no_exports_left(app: &App) {
    for _ in 0..1000 {
        if exports_being_written(app).is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "a file of an export is left: {:?}",
        exports_being_written(app)
    );
}

/// Waits until the slots of a dropped run are free: its writer lets them go once its
/// file is gone, on a task of its own.
pub(crate) async fn slots_come_back(ts: &TestServer, user_id: &str, other_id: &str) {
    for _ in 0..500 {
        if ts.app.start_export(user_id).is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    check_slots_free(ts, user_id, other_id);
}

/// A run dropped while its archive's file is being made, as when its client goes away,
/// leaves no file: the step that makes it removes it when it ends. Before, the file was
/// made after what was to remove it had gone, and stayed until the server started again.
#[tokio::test]
async fn a_run_dropped_while_its_archive_is_made_leaves_no_file() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let me = first.me().await.id;
    let other = ts.client2.me().await.id;
    let session = stored_session(&ts, &first).await;

    let (reached, go) = ts.app.pause_export_archive(ArchiveStep::Create);
    let app = ts.app.clone();
    let run =
        tokio::spawn(async move { app.export_my_personal_data(&session, None).await.map(drop) });
    reached
        .await
        .expect("the archive's file is about to be made");
    run.abort();
    assert!(
        run.await.expect_err("the run is dropped").is_cancelled(),
        "the run was dropped where it waited"
    );
    go.send(Release::Go).expect("the file is made");
    no_exports_left(&ts.app).await;
    slots_come_back(&ts, &me, &other).await;
    ts.teardown().await;
}

/// A run dropped while a write to its archive is blocked, as when its client goes away,
/// leaves its file and its export slots to the write until it ends, and then lets both
/// go. Before, the file was removed under the write and the slots were free at once.
#[tokio::test]
async fn a_run_dropped_during_a_blocked_write_holds_its_file_and_slots_until_it_ended() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let me = first.me().await.id;
    let other = ts.client2.me().await.id;
    let session = stored_session(&ts, &first).await;

    let (reached, go) = ts.app.pause_export_archive(ArchiveStep::Write);
    let app = ts.app.clone();
    let run =
        tokio::spawn(async move { app.export_my_personal_data(&session, None).await.map(drop) });
    reached.await.expect("the first write is reached");
    run.abort();
    assert!(
        run.await.expect_err("the run is dropped").is_cancelled(),
        "the run was dropped where it waited"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        exports_being_written(&ts.app).len(),
        1,
        "the file stays while the write is blocked"
    );
    assert!(
        ts.app.start_export(&me).is_err(),
        "the member's export slot is held while the write is blocked"
    );
    go.send(Release::Go).expect("the write goes on");
    no_exports_left(&ts.app).await;
    slots_come_back(&ts, &me, &other).await;
    ts.teardown().await;
}

/// A run given up at its time while a write to its archive is blocked answers only once
/// the write has ended and the file is removed, holding its export slots until then.
/// Before, it answered at once, and the write went on into a file already let go of.
#[tokio::test]
async fn a_run_given_up_during_a_blocked_write_answers_once_the_write_ended() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let me = first.me().await.id;
    let other = ts.client2.me().await.id;

    ts.app.set_personal_export_run_time(Duration::from_secs(3));
    let (mut reached, go) = ts.app.pause_export_archive(ArchiveStep::Write);
    let mut download = answered(&first);
    tokio::select! {
        here = &mut reached => here.expect("the first write is reached"),
        done = &mut download => panic!(
            "the run ended before its first write: {:?}",
            done.map(|answer| answer.status)
        ),
    }
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        !download.is_finished(),
        "the run answered while its write was blocked"
    );
    assert!(
        ts.app.start_export(&me).is_err(),
        "the member's export slot is held while the write is blocked"
    );
    go.send(Release::Go).expect("the write goes on");
    let given_up = tokio::time::timeout(Duration::from_mins(1), download)
        .await
        .expect("the run answers once the write ended")
        .expect("the download ends");
    assert_eq!(
        given_up.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        given_up.text()
    );
    assert_eq!(given_up.error_reason(), "personal_export_too_long");
    assert_eq!(exports_being_written(&ts.app), Vec::<String>::new());
    check_slots_free(&ts, &me, &other);
    ts.teardown().await;
}

/// The run's time bounds the archive's opening again once it is written: a run whose
/// opening outlasts it is given up (503), and its file is removed. Before, the opening
/// was past the bound, and the run answered 200 however late.
#[tokio::test]
async fn a_run_past_its_time_while_its_archive_is_opened_again_is_given_up() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let me = first.me().await.id;
    let other = ts.client2.me().await.id;

    ts.app.set_personal_export_run_time(Duration::from_secs(3));
    let (mut reached, go) = ts.app.pause_export_archive(ArchiveStep::Open);
    let mut download = answered(&first);
    tokio::select! {
        here = &mut reached => here.expect("the opening is reached"),
        done = &mut download => panic!(
            "the run ended before the archive was opened again: {:?}",
            done.map(|answer| answer.status)
        ),
    }
    tokio::time::sleep(Duration::from_secs(4)).await;
    go.send(Release::Go).expect("the opening goes on");
    let given_up = tokio::time::timeout(Duration::from_mins(1), download)
        .await
        .expect("the run answers")
        .expect("the download ends");
    assert_eq!(
        given_up.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        given_up.text()
    );
    assert_eq!(given_up.error_reason(), "personal_export_too_long");
    assert_eq!(exports_being_written(&ts.app), Vec::<String>::new());
    check_slots_free(&ts, &me, &other);
    ts.teardown().await;
}

/// An archive written whole that cannot be opened again is removed before the run
/// answers (500), as one that fails to be written is. Before, its removal was only
/// started when the run answered.
#[tokio::test]
async fn a_run_whose_archive_cannot_be_opened_again_removes_it_before_it_answers() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = confirm_password(&ts, &ts.client).await;
    let me = first.me().await.id;
    let other = ts.client2.me().await.id;

    let (mut reached, go) = ts.app.pause_export_archive(ArchiveStep::Open);
    let mut download = answered(&first);
    tokio::select! {
        here = &mut reached => here.expect("the opening is reached"),
        done = &mut download => panic!(
            "the run ended before the archive was opened again: {:?}",
            done.map(|answer| answer.status)
        ),
    }
    go.send(Release::Fail).expect("the opening fails");
    let failed = download.await.expect("the download ends");
    assert_eq!(
        failed.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        failed.text()
    );
    assert_eq!(
        exports_being_written(&ts.app),
        Vec::<String>::new(),
        "the archive is removed before the answer"
    );
    check_slots_free(&ts, &me, &other);
    ts.teardown().await;
}
