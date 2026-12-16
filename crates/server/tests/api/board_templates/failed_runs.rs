//! Runs of recurring card templates that cannot make their card: one that fails is
//! skipped, never retried every minute ahead of every other template, and told on the
//! template; nothing is made in the name of an author who may no longer make it, and
//! whoever saves the template next is its author.

use fvoci_model::{Container, ContainerRole, new_id};
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::DAY_MILLIS;
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::files::{upload_in, uploaded_id};

/// The links a card's relation value holds at most ([`fvoci_model::RELATION_LIMIT`]).
const RELATION_LIMIT: usize = fvoci_model::RELATION_LIMIT;

/// A template whose card cannot be made is skipped to its next run: the sweep that
/// fails does not leave it due, where it would be the first due row of every sweep
/// after, and take the place of templates that can run.
#[tokio::test]
async fn a_template_whose_card_cannot_be_made_is_skipped_to_its_next_run() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let projects = board(&ts, "Projects").await;
    let tasks = board(&ts, "Tasks").await;
    let (prop_ab, prop_ba) = (new_id(), new_id());
    ts.client
        .patch(
            &format!("{TEST_WS}/containers/{}", projects.id),
            &json!({"updatedCardProperties": [{
                "id": prop_ab, "name": "Tasks", "type": "relation",
                "pairedBoardId": tasks.id, "pairedPropertyId": prop_ba,
            }]}),
        )
        .await
        .check_ok();
    // A task linked from as many projects as a value holds: one more cannot link it.
    let full = card(&ts, &tasks.id, "Full task").await;
    let mut projects_of_full = Vec::new();
    for index in 0..RELATION_LIMIT {
        let project = card(&ts, &projects.id, &format!("Project {index}")).await;
        projects_of_full.push(json!({"card": project}));
    }
    ts.client
        .patch(
            &format!("{TEST_WS}/cards/{full}"),
            &json!({"updatedProperties": { &prop_ba: projects_of_full }}),
        )
        .await
        .check_ok();
    let (poisoned, due_at) = recurring(
        &ts.client,
        &projects.id,
        &json!({ &prop_ab: [{"card": full}] }),
    )
    .await;

    assert_eq!(
        ts.app
            .sweep_due_card_templates(due_at)
            .await
            .expect("the sweep runs"),
        0,
        "the card cannot be made"
    );
    let after = template(&ts, &projects.id, &poisoned).await;
    let next = after["nextRunAt"].as_i64().expect("still scheduled");
    assert!(
        next > due_at,
        "the failed run is skipped to the next ({next} after {due_at})"
    );
    assert_eq!(
        ts.app
            .sweep_due_card_templates(due_at)
            .await
            .expect("the sweep runs again"),
        0,
        "nothing is due until the next run"
    );
    ts.teardown().await;
}

/// The sweep makes a card in the name of the template's author only while the author
/// may make it: one who left the board makes none, as they could make none by hand.
#[tokio::test]
async fn a_template_makes_no_card_for_an_author_who_left_the_board() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user2 = ts.client2.me().await;
    let shared = board(&ts, "Shared").await;
    ts.client
        .post(
            &format!("{TEST_WS}/containers/{}/members", shared.id),
            &json!({"userId": user2.id, "role": ContainerRole::Editor}),
        )
        .await
        .check_ok();
    let (theirs, due_at) = recurring(&ts.client2, &shared.id, &json!({})).await;
    ts.client
        .delete(&format!(
            "{TEST_WS}/containers/{}/members/{}",
            shared.id, user2.id
        ))
        .await
        .check_no_content();

    assert_eq!(
        ts.app
            .sweep_due_card_templates(due_at + DAY_MILLIS)
            .await
            .expect("the sweep runs"),
        0,
        "no card is made in the name of whoever left"
    );
    let cards: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/boards/{}/cards", shared.id))
        .await
        .ok_json();
    assert!(cards.is_empty(), "the board has no card: {cards:?}");
    let after = template(&ts, &shared.id, &theirs).await;
    assert!(
        after["nextRunAt"].as_i64().is_none_or(|next| next > due_at),
        "the run is not left due: {after}"
    );
    let reason = after["skipped"]["reason"].as_str().unwrap_or_default();
    assert!(!reason.is_empty(), "the template tells of the run: {after}");

    // Saved by an editor of the board, the template is theirs and runs in their name.
    let me = ts.client.me().await;
    let saved: Value = ts
        .client
        .patch(
            &format!("{TEST_WS}/boards/{}/card-templates/{theirs}", shared.id),
            &json!({"name": "Ours"}),
        )
        .await
        .ok_json();
    assert_eq!(saved["createdBy"], json!(me.id), "{saved}");
    assert_eq!(saved.get("skipped"), None, "{saved}");
    let next = saved["nextRunAt"].as_i64().expect("still recurring");
    assert_eq!(
        ts.app
            .sweep_due_card_templates(next)
            .await
            .expect("the sweep runs"),
        1,
        "the run makes its card in the name of whoever saved the template"
    );
    ts.teardown().await;
}

/// A template's body names only files of its board: one that names another is refused
/// when it is saved, as a card's body is, not when every card of it is made.
#[tokio::test]
async fn a_template_body_names_only_files_of_its_board() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let ops = board(&ts, "Ops").await;
    let base = format!("{TEST_WS}/boards/{}/card-templates", ops.id);
    let stranger = format!("![plan](attachments/{}.png)", new_id());
    let created = ts
        .client
        .post(&base, &json!({"name": "Plan", "bodyMarkdown": stranger}))
        .await;
    assert_eq!(
        created.status,
        StatusCode::BAD_REQUEST,
        "a body naming a file the board does not have is refused"
    );
    let plain: Value = ts
        .client
        .post(
            &base,
            &json!({"name": "Plan", "bodyMarkdown": "- [ ] plan"}),
        )
        .await
        .created_json();
    let id = plain["id"].as_str().expect("template id");
    let updated = ts
        .client
        .patch(&format!("{base}/{id}"), &json!({"bodyMarkdown": stranger}))
        .await;
    assert_eq!(
        updated.status,
        StatusCode::BAD_REQUEST,
        "nor may an update name one"
    );
    ts.teardown().await;
}

/// Creating, instantiating, and sweeping a board card template whose `bodyMarkdown`
/// references real uploaded board images and files resolves their canonical `fileId`s.
#[tokio::test]
async fn a_template_body_resolves_uploaded_board_attachments() {
    let ts = Setup::native().start().await.init_basic().await;
    let ops = board(&ts, "Ops").await;
    let image_id = uploaded_id(
        &upload_in(
            &ts.client,
            TEST_WORKSPACE_ID,
            &ops.id,
            "diagram (v1).png",
            b"png",
        )
        .await,
    );
    let doc_id = uploaded_id(
        &upload_in(
            &ts.client,
            TEST_WORKSPACE_ID,
            &ops.id,
            "checklist.pdf",
            b"pdf",
        )
        .await,
    );
    let expected = json!([
        {"type": "image", "attrs": {"fileId": image_id, "alt": "arch"}},
        {"type": "file", "attrs": {"fileId": doc_id}},
    ]);
    let markdown =
        "![arch](<attachments/diagram (v1).png>)\n\n[checklist](attachments/checklist.pdf)";
    let base = format!("{TEST_WS}/boards/{}/card-templates", ops.id);
    let created: Value = ts
        .client
        .post(
            &base,
            &json!({
                "name": "With Files",
                "titlePattern": "Run {{date}}",
                "bodyMarkdown": markdown,
                "recurrence": {"kind": "daily", "time": "09:00", "tz": "Asia/Seoul"},
            }),
        )
        .await
        .created_json();
    let tpl_id = created["id"].as_str().expect("template id");
    let due_at = created["nextRunAt"].as_i64().expect("nextRunAt");

    let instantiated: Value = ts
        .client
        .post(
            &format!("{base}/{tpl_id}/instantiate"),
            &json!({"timeZone": "Asia/Seoul"}),
        )
        .await
        .created_json();
    assert_eq!(
        instantiated["body"]["content"], expected,
        "instantiated template body resolves board attachments: {instantiated}"
    );

    assert_eq!(
        ts.app
            .sweep_due_card_templates(due_at)
            .await
            .expect("sweep runs"),
        1,
        "due template with board attachments materializes"
    );
    let cards: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/boards/{}/cards", ops.id))
        .await
        .ok_json();
    let swept = cards
        .iter()
        .find(|card| card["id"] != instantiated["id"])
        .expect("swept card");
    let swept_detail: Value = ts
        .client
        .get(&format!(
            "{TEST_WS}/cards/{}",
            swept["id"].as_str().expect("swept card id")
        ))
        .await
        .ok_json();
    assert_eq!(
        swept_detail["body"]["content"], expected,
        "swept card body resolves board attachments: {swept_detail}"
    );
    ts.teardown().await;
}

async fn board(ts: &TestServer, title: &str) -> Container {
    ts.client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": title, "visibility": "private"}),
        )
        .await
        .created_json()
}

async fn card(ts: &TestServer, board_id: &str, title: &str) -> String {
    let card: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({"title": title}),
        )
        .await
        .created_json();
    card["id"].as_str().expect("card id").to_owned()
}

/// A daily template of `board_id` made by `client`, with `defaults`: its identifier and
/// when it is first due.
async fn recurring(client: &Client, board_id: &str, defaults: &Value) -> (String, i64) {
    let created: Value = client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/card-templates"),
            &json!({
                "name": "Daily",
                "titlePattern": "Daily {{date}}",
                "defaultProperties": defaults,
                "recurrence": {"kind": "daily", "time": "09:00", "tz": "Asia/Seoul"},
            }),
        )
        .await
        .created_json();
    (
        created["id"].as_str().expect("template id").to_owned(),
        created["nextRunAt"].as_i64().expect("first due"),
    )
}

/// The template as the board lists it (`listBoardCardTemplates`).
async fn template(ts: &TestServer, board_id: &str, id: &str) -> Value {
    let listed: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/boards/{board_id}/card-templates"))
        .await
        .ok_json();
    listed
        .into_iter()
        .find(|template| template["id"] == id)
        .unwrap_or_else(|| panic!("the board lists the template {id}"))
}
