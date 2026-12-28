//! API integration tests for Wave 29N:
//! - Database card templates CRUD, instantiation (`{{date}}`/`{{week}}`), Diary 404, visibility parity
//! - Recurring card template sweep through `App::sweep_due_card_templates`
//! - Two-way board relations permission checks (Edit on BOTH boards), reciprocal sync & public-link redaction
//! - Project unique card IDs (`PREFIX-123`) across Card DTOs, `#LAB-42` references, and workspace search

use fvoci_model::board_template::render_title_pattern;
use fvoci_model::{Container, PublicContainers, new_id};
use serde_json::Value;

use crate::common::{ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::own_space::own_workspace;
use crate::steps::Steps;

#[path = "board_templates/failed_runs.rs"]
mod failed_runs;
#[path = "board_templates/pairs.rs"]
mod pairs;

/// A day, in milliseconds.
const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// A server and its steps, with a new identifier for each of `ids`.
async fn started(setup: Setup, ids: &[&str]) -> (TestServer, Steps) {
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.identify("member").await;
    for id in ids {
        steps.name(id, new_id());
    }
    // The places of a title pattern, `{{date}}` and `{{week}}`, stand for themselves.
    steps.name("date", "{date}");
    steps.name("week", "{week}");
    (ts, steps)
}

/// How many cards the sweep makes at a time.
async fn swept(ts: &TestServer, at: i64) -> usize {
    let swept = ts.app.sweep_due_card_templates(at).await;
    swept.expect("the sweep runs")
}

#[tokio::test]
async fn card_templates_crud_instantiate_diary_rejection_and_visibility() {
    let (ts, mut steps) = started(Setup::local_mode(), &["status", "todo", "another"]).await;
    let asked = r###"
POST {ws}/boards {"title": "Product Ops", "visibility": "private", "cardIdPrefix": "LAB",
  "cardProperties": [{"id": "{status}", "name": "Status", "type": "select",
    "options": [{"id": "{todo}", "label": "Open", "color": "green"}]}]}
  => 201 | /cardIdPrefix is "LAB" | board=/id
# A card template with title pattern, default properties, markdown body, and weekly recurrence.
POST {ws}/boards/{board}/card-templates {"name": "주간 회의록 틀", "icon": "📝",
  "titlePattern": "주간 회의록 {{date}} ({{week}})", "defaultProperties": {"{status}": "{todo}"},
  "bodyMarkdown": "## 안건\n- [ ] 배포 점검", "isDefault": true,
  "recurrence": {"kind": "weekly", "day": 1, "time": "09:00", "tz": "Asia/Seoul"}}
  => 201 | template=/id | /isDefault is true | /nextRunAt number
GET {ws}/boards/{board}/card-templates => 200 | len 1 | /0/id is "{template}" | /0/name is "주간 회의록 틀"
# Who does not see the board is told what an unknown and a malformed one are.
member: GET {ws}/boards/{board}/card-templates => 404
member: GET {ws}/boards/{another}/card-templates => 404
member: GET {ws}/boards/not-a-uuid/card-templates => 404
POST {ws}/containers/{board}/members {"userId": "{member}", "role": "viewer"} => 200
member: GET {ws}/boards/{board}/card-templates => 200
member: POST {ws}/boards/{board}/card-templates {"name": "Viewer denied"} => 403
member: POST {ws}/boards/{board}/card-templates/{template}/instantiate {} => 403
# The owner's card gets a cardKey, the properties and the parsed body.
POST {ws}/boards/{board}/card-templates/{template}/instantiate {"timeZone": "Asia/Seoul"} => 201
  | /number is 1 | /cardKey is "LAB-1" | title=/title | /properties/{status} is "{todo}" | /body has {}
PATCH {ws}/boards/{board}/card-templates/{template} {"name": "스탠드업 틀", "recurrence": null} => 200
  | /name is "스탠드업 틀" | lacks recurrence | lacks nextRunAt
DELETE {ws}/boards/{board}/card-templates/{template} => 204
GET {ws}/boards/{board}/card-templates => 200 | is []"###;
    steps.run(asked).await;
    let title = steps.named("title");
    assert!(title.starts_with("주간 회의록 "), "{title}");

    // A diary has no card templates.
    steps.name("own", own_workspace(&ts.client).await.id);
    let asked = r#"
POST /w/{own}/diaries {"title": "My Diary"} => 201 | diary=/id
GET /w/{own}/boards/{diary}/card-templates => 404
POST /w/{own}/boards/{diary}/card-templates {"name": "Illegal"} => 404"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn recurring_template_sweep_through_app_creates_card_once() {
    let (ts, mut steps) = started(Setup::local_mode(), &[]).await;
    let asked = r#"
POST {ws}/boards {"title": "Ops", "visibility": "private", "cardIdPrefix": "OPS"} => 201 | board=/id
POST {ws}/boards/{board}/card-templates {"name": "일간 점검", "titlePattern": "점검 {{date}}",
  "bodyMarkdown": "- [ ] 상태 확인", "recurrence": {"kind": "daily", "time": "09:00", "tz": "Asia/Seoul"}} => 201"#;
    let created = steps.run(asked).await.value();
    let due_at = created["nextRunAt"].as_i64().expect("nextRunAt");
    // The server was down for two days: the card it makes late is of the day it was due.
    let late = due_at + 2 * DAY_MILLIS;
    assert_eq!(swept(&ts, due_at - 1000).await, 0, "before it is due");
    assert_eq!(swept(&ts, late).await, 1, "due");
    assert_eq!(swept(&ts, late).await, 0, "made already");
    // Titled with the day it was due, not the day the sweep ran.
    let title = render_title_pattern("점검 {{date}}", "", due_at, Some("Asia/Seoul"));
    steps.name("title", title);
    let asked = r#"
GET {ws}/boards/{board}/cards => 200 | len 1 | /0/cardKey is "OPS-1" | /0/title is "{title}""#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn two_way_relations_permissions_reciprocal_sync_and_public_link_redaction() {
    let ids = ["ab", "ba", "another"];
    let (ts, mut steps) = started(Setup::local_mode(), &ids).await;
    let asked = r#"
POST {ws}/boards {"title": "Epics", "visibility": "private", "cardIdPrefix": "EPC"} => 201 | a=/id
POST {ws}/boards {"title": "Issues", "visibility": "private", "cardIdPrefix": "ISS"} => 201 | b=/id
POST {ws}/boards {"title": "Hidden", "visibility": "private"} => 201 | hidden=/id
# A board is not created paired.
POST {ws}/boards {"title": "Bad", "visibility": "private", "cardProperties": [{"id": "{ab}", "name": "Rel",
  "type": "relation", "pairedBoardId": "{b}", "pairedPropertyId": "{another}"}]} => 400
POST {ws}/containers/{a}/members {"userId": "{member}", "role": "editor"} => 200
POST {ws}/containers/{b}/members {"userId": "{member}", "role": "viewer"} => 200"#;
    steps.run(asked).await;
    let pair = r#"{"updatedCardProperties": [{"id": "{ab}", "name": "Issues", "type": "relation",
        "pairedBoardId": "{b}", "pairedPropertyId": "{ba}"}], "pairedPropertyNames": {"{ab}": "Parent Epic"}}"#;
    steps.name("pair", steps.filled(pair).replace('\n', " "));
    let asked = r#"
# Who only views the target is refused, and a board they do not see is not there for them.
member: PATCH {ws}/containers/{a} {pair} => 403
member: PATCH {ws}/containers/{a} {"updatedCardProperties": [{"id": "{ab}", "name": "Secret", "type": "relation",
  "pairedBoardId": "{hidden}", "pairedPropertyId": "{another}"}]} => 404
# The owner edits both boards, and the pairing makes the reciprocal on the other.
PATCH {ws}/containers/{a} {pair} => 200
GET {ws}/containers/{b} => 200 | /cardProperties len 1 | /cardProperties/0/id is "{ba}"
  | /cardProperties/0/name is "Parent Epic"
POST {ws}/boards/{a}/cards {"title": "Epic One"} => 201 | epic=/id
POST {ws}/boards/{b}/cards {"title": "Issue One"} => 201 | issue=/id
# A viewer of the paired board cannot write a two-way link; the owner's is synced to the issue.
member: PATCH {ws}/cards/{epic} {"updatedProperties": {"{ab}": [{"card": "{issue}"}]}} => 403
PATCH {ws}/cards/{epic} {"updatedProperties": {"{ab}": [{"card": "{issue}"}]}} => 200
GET {ws}/cards/{issue} => 200 | /properties/{ba}/0/card is "{epic}"
# Shared public link of Board A must NOT leak Board B's UUID in cardProperties!
POST {ws}/containers/{a}/public-link {"enabled": true} => 200 | token=/token
nobody: GET /shared/{a}?readToken={token} => 200 | /cardProperties/0 lacks pairedBoardId"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn project_unique_card_ids_in_cards_snapshot_references_and_search() {
    let (ts, mut steps) = started(Setup::local_mode(), &[]).await;
    let invalid = ["lab", "1AB", "A", "TOOLONG99", "LA-B"];
    let make = r#"POST {ws}/boards {"title": "Bad", "visibility": "open", "cardIdPrefix": "{prefix}"} => 400"#;
    steps.each("prefix", &invalid, make).await;
    let asked = r#"
POST {ws}/boards {"title": "Design Lab", "visibility": "open", "cardIdPrefix": "LAB"} => 201 | board=/id
  | /workspaceId is "{workspace}"
POST {ws}/boards/{board}/cards {"title": "Typography Audit"} => 201 | /cardKey is "LAB-1"
POST {ws}/boards/{board}/cards {"title": "Token Spacing"} => 201 | /cardKey is "LAB-2" | second=/id
# Compact list & board snapshot include cardKey.
GET {ws}/boards/{board}/cards?compact=true => 200 | /1/cardKey is "LAB-2"
GET {ws}/boards/{board}/snapshot => 200 | /board/cardIdPrefix is "LAB" | /cards/0/cardKey is "LAB-1"
GET {ws}/boards/{board}/cards?q=%23LAB-2 => 200 | len 1 | /0/id is "{second}"
GET {ws}/references/search?q=%23LAB-2 => 200 | len 1 | /0/id is "{second}" | /0/cardKey is "LAB-2"
GET {ws}/references/search?q=%23LAB- => 200 | len 2
GET {ws}/search?q=%23LAB-2 => 200 | len 1 | /0/id is "{second}" | /0/cardKey is "LAB-2"
GET {ws}/search?q=LAB-2 => 200 | len 1 | /0/id is "{second}" | /0/cardKey is "LAB-2"
# Another prefix changes the cardKey.
PATCH {ws}/containers/{board} {"cardIdPrefix": "DEV"} => 200
GET {ws}/cards/{second} => 200 | /cardKey is "DEV-2""#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// A card ID prefix names one board of a workspace: a board made with one another board
/// has, or changed to it, is refused (409), and so is a board brought back from the trash
/// after another took its prefix, which keeps it.
#[tokio::test]
async fn a_card_id_prefix_names_one_board_of_a_workspace() {
    let (ts, mut steps) = started(Setup::local_mode(), &[]).await;
    let asked = r#"
POST {ws}/boards {"title": "First", "visibility": "private", "cardIdPrefix": "OPS"} => 201 | first=/id
POST {ws}/boards {"title": "Second", "visibility": "private", "cardIdPrefix": "OPS"} => 409
POST {ws}/boards {"title": "Second", "visibility": "private", "cardIdPrefix": "DEV"} => 201 | second=/id
PATCH {ws}/containers/{second} {"cardIdPrefix": "OPS"} => 409
DELETE {ws}/containers/{first} => 204
PATCH {ws}/containers/{second} {"cardIdPrefix": "OPS"} => 200
POST {ws}/containers/{first}/restore {} => 409
GET {ws}/containers/{second} => 200 | /cardIdPrefix is "OPS""#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// A board imported into a workspace keeps its card ID prefix, unless a board there has
/// it: then it comes without one, as a copy does, and the import is not refused for it.
#[tokio::test]
async fn an_imported_board_leaves_a_taken_card_id_prefix_behind() {
    let (ts, mut steps) = started(Setup::native(), &[]).await;
    let asked = r#"
POST {ws}/boards {"title": "Ops", "visibility": "private", "cardIdPrefix": "OPS"} => 201 | board=/id"#;
    let board: Container = steps.run(asked).await.created_json();
    let exported = crate::export::export_board(&ts.client, &board).await;
    exported.check_ok();
    let user_id = ts.client.me().await.id;
    for (workspace_id, kept) in [(TEST_WORKSPACE_ID, None), (ROOT_WORKSPACE_ID, Some("OPS"))] {
        let imported = crate::export::import(&ts.client, workspace_id, &exported.body).await;
        imported.check_ok();
        let all = PublicContainers::Include;
        let boards = ts
            .app
            .containers_for_user_and_workspace(&user_id, workspace_id, all);
        let mut boards = boards.await.expect("the boards");
        boards.retain(|made| made.id != board.id && made.title.starts_with("Ops"));
        let prefixes = boards.iter().map(|made| made.card_id_prefix.as_deref());
        let prefixes: Vec<Option<&str>> = prefixes.collect();
        assert_eq!(prefixes, [kept], "imported into {workspace_id}");
    }
    let asked = r#"
GET {ws}/containers/{board} => 200 | /cardIdPrefix is "OPS""#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// The card templates of a board go to the trash with it and come back with it: as they
/// were, and a recurring one due next after the board is back, where its card is made.
#[tokio::test]
async fn a_boards_card_templates_come_back_from_the_trash_with_it() {
    let (ts, mut steps) = started(Setup::local_mode(), &[]).await;
    let asked = r#"
POST {ws}/boards {"title": "Ops", "visibility": "private"} => 201 | board=/id
POST {ws}/boards/{board}/card-templates {"name": "Daily", "titlePattern": "Daily {{date}}", "isDefault": true,
  "recurrence": {"kind": "daily", "time": "09:00", "tz": "Asia/Seoul"}} => 201 | daily=/id
POST {ws}/boards/{board}/card-templates {"name": "Plain", "bodyMarkdown": "- [ ] one"} => 201 | plain=/id
GET {ws}/boards/{board}/card-templates => 200 | len 2"#;
    let made = steps.run(asked).await.value();
    let asked = r"
DELETE {ws}/containers/{board} => 204
POST {ws}/containers/{board}/restore {} => 200
GET {ws}/boards/{board}/card-templates => 200 | len 2";
    let back = steps.run(asked).await.value();
    let find = |listed: &Value, id: &str| {
        let mut listed = listed.as_array().expect("the templates").iter();
        let found = listed.find(|template| template["id"] == id);
        found.cloned().expect("the template under its identifier")
    };
    let as_it_was = [
        "name",
        "titlePattern",
        "bodyMarkdown",
        "isDefault",
        "recurrence",
    ];
    for id in ["daily", "plain"] {
        let id = steps.named(id);
        let (kept, back) = (find(&made, id), find(&back, id));
        for member in as_it_was {
            assert_eq!(back[member], kept[member], "{member} is as it was");
        }
    }
    let daily = steps.named("daily");
    let next = |listed| find(listed, daily)["nextRunAt"].as_i64().expect("due");
    let (first, due_at) = (next(&made), next(&back));
    assert!(
        (first..=first + DAY_MILLIS).contains(&due_at),
        "next due after the board is back ({due_at}), not before {first}"
    );
    let made = swept(&ts, due_at).await;
    assert_eq!(made, 1, "the board back, its template makes its card");
    ts.teardown().await;
}
