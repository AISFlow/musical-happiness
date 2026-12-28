//! HTTP API tests for personal time tracking (`/users/me/time/*`): active timer
//! lifecycle, atomic cross-org switching, card/unit/targetless linking, target validation,
//! survival across target deletion, filtering, pagination, summaries, and manual edits.

use fvoci_model::{TIME_ENTRY_NOTE_MAX_CHARS, new_id};

use crate::common::{Setup, TestServer};
use crate::own_space::own_workspace;
use crate::steps::Steps;

/// The first user, who has a private board (`board`) with a card (`card`), a private course
/// (`course`) with a chapter (`chapter`) and a unit in it (`unit`), and their own space,
/// whose path is `own-path`.
async fn with_targets(th: &TestServer) -> Steps {
    let mut steps = Steps::of(th);
    let own = own_workspace(&th.client).await.id;
    steps.name("own-path", format!("/w/{own}"));
    steps.name("own", own);
    let asked = r#"
POST {ws}/boards {"visibility": "private", "title": "Shared Board"} => 201 | board=/id
POST {ws}/boards/{board}/cards {"title": "Implement T2"} => 201 | card=/id
POST {ws}/courses {"visibility": "private", "title": "Rust Course"} => 201 | course=/id
POST {ws}/courses/{course}/units {"kind": "chapter", "title": "Chapter 1"} => 201 | chapter=/id
POST {ws}/courses/{course}/units {"kind": "unit", "parentId": "{chapter}", "title": "Lesson 1"} => 201 | unit=/id"#;
    steps.run(asked).await;
    steps
}

/// Full timer lifecycle: start on a board card, atomically switch to a course unit,
/// switch across organizations (shared org <-> personal space), stop, and verify 404 when
/// no timer is running.
#[tokio::test]
async fn timer_lifecycle_and_cross_org_atomic_switch() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_targets(&th).await;
    let asked = r#"
GET /users/me/time/active => 200 | /entry is null
POST /users/me/time/stop => 404
POST {own-path}/boards {"visibility": "private", "title": "Personal"} => 201 | own-board=/id
POST {own-path}/boards/{own-board}/cards {"title": "Own Task"} => 201 | own-card=/id
# On a card of the asker's own space.
POST /users/me/time/start {"workspaceId": "{own}", "containerId": "{own-board}", "blockId": "{own-card}",
  "kind": "study", "note": "personal study"} => 201 | /stopped is null | first=/entry/id | /entry/endedAt is null
  | /entry has {"targetKind": "card", "targetTitle": "Own Task", "blockId": "{own-card}"}
GET /users/me/time/active => 200 | /entry/id is "{first}"
# Switched to a card of the shared workspace, whose board and workspace are found.
POST /users/me/time/start {"blockId": "{card}", "kind": "work", "note": "shared card"} => 201 | second=/entry/id
  | /stopped/id is "{first}" | /stopped/endedAt >= /stopped/startedAt
  | /entry has {"workspaceId": "{workspace}", "containerId": "{board}", "blockId": "{card}", "targetKind": "card",
  "targetTitle": "Implement T2"}
# Then to a unit of a course, and to nothing.
POST /users/me/time/start {"workspaceId": "{workspace}", "containerId": "{course}", "blockId": "{unit}",
  "kind": "lecture"} => 201 | /stopped/id is "{second}" | third=/entry/id
  | /entry has {"targetKind": "unit", "targetTitle": "Lesson 1"}
POST /users/me/time/start {"kind": "other", "note": "free focus"} => 201 | /stopped/id is "{third}" | last=/entry/id
  | /entry has {"workspaceId": null, "containerId": null, "blockId": null, "targetKind": null, "targetTitle": null}
POST /users/me/time/stop => 200 | /id is "{last}" | /endedAt >= /startedAt
GET /users/me/time/active => 200 | /entry is null
POST /users/me/time/stop => 404"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Invalid targets (chapter, comment, view, template card, template board, wiki page,
/// diary entry, mismatched containerId, nonexistent ID) all return 404.
#[tokio::test]
async fn invalid_target_types_are_rejected_with_not_found() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_targets(&th).await;
    let asked = r#"
POST {ws}/boards/{board}/cards {"title": "Card Template", "isTemplate": true} => 201 | template-card=/id
POST {ws}/boards/{board}/cards/{card}/comments {"body": {says a comment}} => 201 | comment=/id
POST {ws}/boards/{board}/views {"title": "Board view", "viewType": "board"} => 201 | view=/view/id
POST {ws}/boards {"visibility": "private", "title": "Board Template", "isTemplate": true} => 201 | template=/id
POST {ws}/boards/{template}/cards {"title": "Inside Template"} => 201 | inside-template=/id
POST {ws}/wikis {"visibility": "private", "title": "Wiki"} => 201 | wiki=/id
POST {ws}/wikis/{wiki}/pages {"title": "Wiki Page"} => 201 | page=/id
POST {own-path}/diaries {"title": "Diary"} => 201 | diary=/id
POST {own-path}/diaries/{diary}/entries {"date": "2026-11-23"} => 201 | diary-entry=/id"#;
    steps.run(asked).await;
    steps.name("nothing", new_id());
    for target in [
        r#""workspaceId": "{workspace}", "blockId": "{template-card}""#,
        r#""workspaceId": "{workspace}", "blockId": "{comment}""#,
        r#""workspaceId": "{workspace}", "blockId": "{view}""#,
        r#""workspaceId": "{workspace}", "blockId": "{inside-template}""#,
        r#""workspaceId": "{workspace}", "containerId": "{template}""#,
        r#""workspaceId": "{workspace}", "containerId": "{course}", "blockId": "{chapter}""#,
        r#""workspaceId": "{workspace}", "blockId": "{page}""#,
        r#""workspaceId": "{workspace}", "containerId": "{wiki}""#,
        r#""workspaceId": "{own}", "blockId": "{diary-entry}""#,
        r#""workspaceId": "{workspace}", "containerId": "{course}", "blockId": "{card}""#,
        r#""workspaceId": "{workspace}", "blockId": "{nothing}""#,
        r#""workspaceId": "{nothing}", "blockId": "{card}""#,
    ] {
        steps.name("target", steps.filled(target));
        let asked = r#"
POST /users/me/time/start {{target}, "kind": "work"} => 404
POST /users/me/time/entries {{target}, "kind": "work", "startedAt": 1000, "endedAt": 2000} => 404
"#;
        steps.run(asked).await;
    }
    th.teardown().await;
}

/// Time entries survive when their target card or course unit is moved to the trash or
/// permanently purged (no `ON DELETE CASCADE`).
#[tokio::test]
async fn time_entries_survive_target_trash_and_permanent_purge() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_targets(&th).await;
    let asked = r#"
POST /users/me/time/entries {"workspaceId": "{workspace}", "blockId": "{card}", "kind": "work",
  "startedAt": 10000, "endedAt": 20000, "note": "card work"} => 201 | of-card=/id
POST /users/me/time/entries {"workspaceId": "{workspace}", "blockId": "{unit}", "kind": "lecture",
  "startedAt": 30000, "endedAt": 55000, "note": "unit lecture"} => 201 | of-unit=/id
POST {ws}/boards/{board}/cards/batch-delete {"cardIds": ["{card}"]} => 204
DELETE {ws}/courses/{course}/units/{unit} => 204"#;
    steps.run(asked).await;
    let purged = th.app.store().system().purge_trash(i64::MAX).await;
    purged.expect("purge trash");
    let asked = r#"
GET /users/me/time/entries => 200 | /entries/*/id is ["{of-unit}", "{of-card}"]
  | /entries/*/targetTitle is ["Lesson 1", "Implement T2"] | /summary/totalMs is 35000
  | /summary/byKind has {"work": 10000, "lecture": 25000}
PATCH /users/me/time/entries/{of-card} {"note": "still editable"} => 200 | /note is "still editable"
DELETE /users/me/time/entries/{of-unit} => 204"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Manual logging, filtering (`from`, `to`, `kind`, `blockId`, `containerId`), pagination
/// with full-filter summaries, unlimited duration, validation, and PATCH/DELETE semantics.
#[tokio::test]
async fn manual_entries_filters_pagination_validation_and_patch() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_targets(&th).await;
    // A hundred hours of work. A summary is of all that matches, whatever the page, and
    // counts the part of each entry in the window: 1000..=10000, then 12000..=20000, which
    // starts in both, after the work began. Manual logging stops no active timer.
    let asked = r#"
POST /users/me/time/start {"kind": "other"} => 201 | active=/entry/id | started=/entry/startedAt
POST /users/me/time/entries {"workspaceId": "{workspace}", "blockId": "{card}", "kind": "work",
  "startedAt": 1000, "endedAt": 360001000, "note": "marathon"} => 201 | long=/id
POST /users/me/time/entries {"kind": "study", "startedAt": 5000, "endedAt": 15000} => 201 | study=/id
GET /users/me/time/active => 200 | /entry/id is "{active}"
GET /users/me/time/entries?from=1000&to=10000&perPage=1&page=0 => 200 | /entries/*/id is ["{study}"]
  | /summary has {"count": 2, "totalMs": 14002} | /summary/byKind has {"work": 9001, "study": 5001}
GET /users/me/time/entries?from=12000&to=20000 => 200
  | /summary/count is 2 | /summary/byKind has {"work": 8001, "study": 3000}
GET /users/me/time/entries?blockId={card}&kind=work => 200 | /entries/*/id is ["{long}"]
  | /summary/totalMs is 360000000
GET /users/me/time/entries?containerId={board} => 200 | /entries/*/id is ["{long}"]"#;
    steps.run(asked).await;
    let started: i64 = steps.named("started").parse().expect("a time");
    steps.name("stop-at", (started + 4_000).to_string());
    steps.name("too-long", "a".repeat(TIME_ENTRY_NOTE_MAX_CHARS + 1));
    let asked = r#"
PATCH /users/me/time/entries/{active} {"endedAt": {stop-at}, "kind": "lecture", "note": "converted"} => 200
  | has {"endedAt": {stop-at}, "kind": "lecture"}
GET /users/me/time/active => 200 | /entry is null
POST /users/me/time/entries {"kind": "study", "startedAt": 500, "endedAt": 400} => 400
POST /users/me/time/start {"kind": "study", "note": "{too-long}"} => 400
GET /users/me/time/entries?kind=sleeping => 400
GET /users/me/time/entries?from=2000&to=1000 => 400
PATCH /users/me/time/entries/{study} {"endedAt": 4999} => 400
PATCH /users/me/time/entries/{study} {"endedAt": null} => 400
DELETE /users/me/time/entries/{study} => 204
DELETE /users/me/time/entries/{study} => 404"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Starting a timer on a unit of an open course works without explicitly joining the course.
#[tokio::test]
async fn workspace_member_can_track_time_on_open_course_unit() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_targets(&th).await;
    let asked = r#"
PATCH {ws}/containers/{course} {"visibility": "open"} => 200
member: POST /users/me/time/start {"blockId": "{unit}", "kind": "lecture"} => 201
  | /entry has {"blockId": "{unit}", "targetKind": "unit"}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Container-only (`board`/`course`), workspace-only targets, no-op `PATCH {}`,
/// moving `startedAt` past `endedAt` (verifying `/startedAt` pointer), and `from`/`to`
/// boundary validation.
#[tokio::test]
async fn container_workspace_targets_and_patch_boundary_cases() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_targets(&th).await;
    let asked = r#"
POST /users/me/time/entries {"containerId": "{board}", "kind": "work", "startedAt": 100, "endedAt": 300} => 201
  | of-board=/id | has {"targetKind": "board", "targetTitle": "Shared Board"} | /blockId is null
POST /users/me/time/entries {"containerId": "{course}", "kind": "lecture", "startedAt": 300, "endedAt": 500} => 201
  | of-course=/id | /targetKind is "course"
POST /users/me/time/entries {"workspaceId": "{workspace}", "kind": "other", "startedAt": 500, "endedAt": 500} => 201
  | /workspaceId is "{workspace}" | /targetKind is null
PATCH /users/me/time/entries/{of-board} {} => 200 | /startedAt is 100
PATCH /users/me/time/entries/{of-board} {"startedAt": 301} => 400 | at /startedAt
# The window's ends are in it.
GET /users/me/time/entries?from=300&to=300 => 200 | /entries/*/id is ["{of-course}"]
GET /users/me/time/entries?from=-1 => 400
GET /users/me/time/entries?to=99999999999999999999 => 400"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A running timer whose start is moved past now meets no window to come, not even one
/// around its start; a finished entry of the same start is listed and counted there.
#[tokio::test]
async fn a_timer_moved_to_start_after_now_is_in_no_window_to_come() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_targets(&th).await;
    let later = fvoci_server::auth::now_millis() + 3_600_000;
    for (name, time) in [
        ("later", later),
        ("ended", later + 500),
        ("to", later + 1000),
    ] {
        steps.name(name, time.to_string());
    }
    let asked = r#"
POST /users/me/time/start {"workspaceId": "{workspace}", "kind": "study"} => 201 | timer=/entry/id
PATCH /users/me/time/entries/{timer} {"startedAt": {later}} => 200 | /startedAt is {later} | /endedAt is null
POST /users/me/time/entries {"workspaceId": "{workspace}", "kind": "work", "startedAt": {later},
  "endedAt": {ended}} => 201 | planned=/id
GET /users/me/time/entries?from={later}&to={to} => 200 | /entries/*/id is ["{planned}"] | /summary/count is 1
  | /summary/byKind/work is 500"#;
    steps.run(asked).await;
    th.teardown().await;
}
