//! API integration tests for Wave 29N:
//! - Database card templates CRUD, instantiation (`{{date}}`/`{{week}}`), Diary 404, visibility parity
//! - Recurring card template sweep through `App::sweep_due_card_templates`
//! - Two-way board relations permission checks (Edit on BOTH boards), reciprocal sync & public-link redaction
//! - Project unique card IDs (`PREFIX-123`) across Card DTOs, `#LAB-42` references, and workspace search

use fvoci_model::board_template::render_title_pattern;
use fvoci_model::{
    Container, ContainerRole, ContainerVisibility, OrgKind, PublicContainers, UserWorkspace, new_id,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS};

#[path = "board_templates/failed_runs.rs"]
mod failed_runs;
#[path = "board_templates/pairs.rs"]
mod pairs;

/// A day, in milliseconds.
const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

#[tokio::test]
async fn card_templates_crud_instantiate_diary_rejection_and_visibility() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let status_id = new_id();
    let open_opt = new_id();
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "title": "Product Ops",
                "visibility": "private",
                "cardIdPrefix": "LAB",
                "cardProperties": [{
                    "id": status_id,
                    "name": "Status",
                    "type": "select",
                    "options": [{"id": open_opt, "label": "Open", "color": "green"}]
                }]
            }),
        )
        .await
        .created_json();
    assert_eq!(board.card_id_prefix.as_deref(), Some("LAB"));

    // Create a card template with title pattern, default properties, markdown body, and weekly recurrence.
    let base = format!("{TEST_WS}/boards/{}/card-templates", board.id);
    let created: Value = ts
        .client
        .post(
            &base,
            &json!({
                "name": "주간 회의록 틀",
                "icon": "📝",
                "titlePattern": "주간 회의록 {{date}} ({{week}})",
                "defaultProperties": { &status_id: &open_opt },
                "bodyMarkdown": "## 안건\n- [ ] 배포 점검",
                "isDefault": true,
                "recurrence": {
                    "kind": "weekly",
                    "day": 1,
                    "time": "09:00",
                    "tz": "Asia/Seoul"
                }
            }),
        )
        .await
        .created_json();
    let tpl_id = created["id"].as_str().expect("template id").to_owned();
    assert_eq!(created["isDefault"], json!(true));
    assert!(created["nextRunAt"].is_i64());

    // List, Get, Outsider visibility parity, and Viewer permissions.
    assert_template_list_and_access(&ts, &board.id, &base, &tpl_id).await;

    // Owner instantiates template -> card gets cardKey "LAB-1", properties, and parsed body.
    let card: Value = ts
        .client
        .post(
            &format!("{base}/{tpl_id}/instantiate"),
            &json!({"timeZone": "Asia/Seoul"}),
        )
        .await
        .created_json();
    assert_eq!(card["number"], json!(1));
    assert_eq!(card["cardKey"], json!("LAB-1"));
    assert!(
        card["title"]
            .as_str()
            .expect("title")
            .starts_with("주간 회의록 ")
    );
    assert_eq!(card["properties"][&status_id], json!(open_opt));
    assert!(card["body"].is_object());

    // Patch template, clear recurrence, and delete.
    let patched: Value = ts
        .client
        .patch(
            &format!("{base}/{tpl_id}"),
            &json!({"name": "스탠드업 틀", "recurrence": null}),
        )
        .await
        .ok_json();
    assert_eq!(patched["name"], json!("스탠드업 틀"));
    assert!(patched.get("recurrence").is_none());
    assert!(patched.get("nextRunAt").is_none());

    ts.client
        .delete(&format!("{base}/{tpl_id}"))
        .await
        .check_no_content();
    assert_eq!(
        ts.client.get(&format!("{base}/{tpl_id}")).await.status,
        StatusCode::NOT_FOUND
    );

    assert_diary_rejects_card_templates(&ts).await;
    ts.teardown().await;
}

async fn assert_template_list_and_access(
    ts: &crate::common::TestServer,
    board_id: &str,
    base: &str,
    tpl_id: &str,
) {
    let listed: Vec<Value> = ts.client.get(base).await.ok_json();
    assert_eq!(listed.len(), 1, "one template created");
    assert_eq!(listed[0]["id"], json!(tpl_id), "listed id matches");
    let fetched: Value = ts.client.get(&format!("{base}/{tpl_id}")).await.ok_json();
    assert_eq!(
        fetched["name"],
        json!("주간 회의록 틀"),
        "fetched name matches"
    );

    let hidden_resp = ts.client2.get(base).await;
    let unknown_resp = ts
        .client2
        .get(&format!("{TEST_WS}/boards/{}/card-templates", new_id()))
        .await;
    let bad_resp = ts
        .client2
        .get(&format!("{TEST_WS}/boards/not-a-uuid/card-templates"))
        .await;
    assert_eq!(
        hidden_resp.status,
        StatusCode::NOT_FOUND,
        "outsider gets 404"
    );
    assert_eq!(
        hidden_resp.status, unknown_resp.status,
        "hidden matches unknown"
    );
    assert_eq!(
        hidden_resp.status, bad_resp.status,
        "hidden matches malformed"
    );

    let user2 = ts.client2.me().await;
    ts.client
        .post(
            &format!("{TEST_WS}/containers/{board_id}/members"),
            &json!({"userId": user2.id, "role": ContainerRole::Viewer}),
        )
        .await
        .check_ok();
    ts.client2.get(base).await.check_ok();
    assert_eq!(
        ts.client2
            .post(base, &json!({"name": "Viewer denied"}))
            .await
            .status,
        StatusCode::FORBIDDEN,
        "viewer cannot create template"
    );
    assert_eq!(
        ts.client2
            .post(&format!("{base}/{tpl_id}/instantiate"), &json!({}))
            .await
            .status,
        StatusCode::FORBIDDEN,
        "viewer cannot instantiate template"
    );
}

async fn assert_diary_rejects_card_templates(ts: &crate::common::TestServer) {
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let own_ws = workspaces
        .iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("personal workspace");
    let diary: Container = ts
        .client
        .post(
            &format!("/w/{}/diaries", own_ws.id),
            &json!({"title": "My Diary"}),
        )
        .await
        .created_json();
    assert_eq!(
        ts.client
            .get(&format!(
                "/w/{}/boards/{}/card-templates",
                own_ws.id, diary.id
            ))
            .await
            .status,
        StatusCode::NOT_FOUND,
        "diary rejects GET card-templates"
    );
    assert_eq!(
        ts.client
            .post(
                &format!("/w/{}/boards/{}/card-templates", own_ws.id, diary.id),
                &json!({"name": "Illegal"})
            )
            .await
            .status,
        StatusCode::NOT_FOUND,
        "diary rejects POST card-templates"
    );
}

#[tokio::test]
async fn recurring_template_sweep_through_app_creates_card_once() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Ops", "visibility": "private", "cardIdPrefix": "OPS"}),
        )
        .await
        .created_json();
    let base = format!("{TEST_WS}/boards/{}/card-templates", board.id);
    let created: Value = ts
        .client
        .post(
            &base,
            &json!({
                "name": "일간 점검",
                "titlePattern": "점검 {{date}}",
                "bodyMarkdown": "- [ ] 상태 확인",
                "recurrence": {
                    "kind": "daily",
                    "time": "09:00",
                    "tz": "Asia/Seoul"
                }
            }),
        )
        .await
        .created_json();
    let due_at = created["nextRunAt"].as_i64().expect("nextRunAt");
    // The server was down for two days: the card it makes late is of the day it was due.
    let late = due_at + 2 * DAY_MILLIS;

    assert_eq!(
        ts.app
            .sweep_due_card_templates(due_at - 1000)
            .await
            .expect("sweep before"),
        0
    );
    assert_eq!(
        ts.app
            .sweep_due_card_templates(late)
            .await
            .expect("sweep due"),
        1
    );
    assert_eq!(
        ts.app
            .sweep_due_card_templates(late)
            .await
            .expect("idempotent retry"),
        0
    );

    let cards: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/boards/{}/cards", board.id))
        .await
        .ok_json();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["cardKey"], json!("OPS-1"));
    assert_eq!(
        cards[0]["title"],
        json!(render_title_pattern(
            "점검 {{date}}",
            "",
            due_at,
            Some("Asia/Seoul")
        )),
        "titled with the day it was due, not the day the sweep ran"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn two_way_relations_permissions_reciprocal_sync_and_public_link_redaction() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user2 = ts.client2.me().await;

    let board_a: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Epics", "visibility": "private", "cardIdPrefix": "EPC"}),
        )
        .await
        .created_json();
    let board_b: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Issues", "visibility": "private", "cardIdPrefix": "ISS"}),
        )
        .await
        .created_json();

    let prop_ab = new_id();
    let prop_ba = new_id();
    assert_pairing_permissions(&ts, &board_a.id, &board_b.id, &user2.id, &prop_ab, &prop_ba).await;

    // Owner has Edit on BOTH boards -> pairing succeeds and creates reciprocal on Board B.
    ts.client
        .patch(
            &format!("{TEST_WS}/containers/{}", board_a.id),
            &json!({
                "updatedCardProperties": [{
                    "id": prop_ab,
                    "name": "Issues",
                    "type": "relation",
                    "pairedBoardId": board_b.id,
                    "pairedPropertyId": prop_ba,
                }],
                "pairedPropertyNames": { &prop_ab: "Parent Epic" }
            }),
        )
        .await
        .check_ok();
    let reloaded_b: Container = ts
        .client
        .get(&format!("{TEST_WS}/containers/{}", board_b.id))
        .await
        .ok_json();
    assert_eq!(reloaded_b.card_properties.len(), 1);
    assert_eq!(reloaded_b.card_properties[0].id, prop_ba);
    assert_eq!(reloaded_b.card_properties[0].name, "Parent Epic");

    assert_reciprocal_card_link_and_permission(&ts, &board_a.id, &board_b.id, &prop_ab, &prop_ba)
        .await;

    // Shared public link of Board A must NOT leak Board B's UUID in cardProperties!
    assert_public_link_strips_pairing(&ts, &board_a.id).await;
    ts.teardown().await;
}

async fn assert_pairing_permissions(
    ts: &crate::common::TestServer,
    source_board: &str,
    target_board: &str,
    user2_id: &str,
    prop_ab: &str,
    prop_ba: &str,
) {
    let bad_create = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "title": "Bad",
                "visibility": "private",
                "cardProperties": [{
                    "id": new_id(),
                    "name": "Rel",
                    "type": "relation",
                    "pairedBoardId": target_board,
                    "pairedPropertyId": new_id(),
                }]
            }),
        )
        .await;
    assert_eq!(
        bad_create.status,
        StatusCode::BAD_REQUEST,
        "create board refuses pairing"
    );

    ts.client
        .post(
            &format!("{TEST_WS}/containers/{source_board}/members"),
            &json!({"userId": user2_id, "role": ContainerRole::Editor}),
        )
        .await
        .check_ok();
    ts.client
        .post(
            &format!("{TEST_WS}/containers/{target_board}/members"),
            &json!({"userId": user2_id, "role": ContainerRole::Viewer}),
        )
        .await
        .check_ok();

    let viewer_pair = ts
        .client2
        .patch(
            &format!("{TEST_WS}/containers/{source_board}"),
            &json!({
                "updatedCardProperties": [{
                    "id": prop_ab,
                    "name": "Issues",
                    "type": "relation",
                    "pairedBoardId": target_board,
                    "pairedPropertyId": prop_ba,
                }],
                "pairedPropertyNames": { prop_ab: "Parent Epic" }
            }),
        )
        .await;
    assert_eq!(
        viewer_pair.status,
        StatusCode::FORBIDDEN,
        "viewer on target board gets 403"
    );

    let hidden_board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Hidden", "visibility": "private"}),
        )
        .await
        .created_json();
    let unseen_pair = ts
        .client2
        .patch(
            &format!("{TEST_WS}/containers/{source_board}"),
            &json!({
                "updatedCardProperties": [{
                    "id": prop_ab,
                    "name": "Secret",
                    "type": "relation",
                    "pairedBoardId": hidden_board.id,
                    "pairedPropertyId": new_id(),
                }]
            }),
        )
        .await;
    assert_eq!(
        unseen_pair.status,
        StatusCode::NOT_FOUND,
        "hidden board returns 404"
    );
}

async fn assert_reciprocal_card_link_and_permission(
    ts: &crate::common::TestServer,
    source_board: &str,
    target_board: &str,
    prop_ab: &str,
    prop_ba: &str,
) {
    let epic_card: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{source_board}/cards"),
            &json!({"title": "Epic One"}),
        )
        .await
        .created_json();
    let issue_card: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{target_board}/cards"),
            &json!({"title": "Issue One"}),
        )
        .await
        .created_json();
    let epic_id = epic_card["id"].as_str().expect("epic id");
    let issue_id = issue_card["id"].as_str().expect("issue id");

    let viewer_link = ts
        .client2
        .patch(
            &format!("{TEST_WS}/cards/{epic_id}"),
            &json!({"updatedProperties": { prop_ab: [{"card": issue_id}] }}),
        )
        .await;
    assert_eq!(
        viewer_link.status,
        StatusCode::FORBIDDEN,
        "viewer on paired board cannot write two-way link"
    );

    ts.client
        .patch(
            &format!("{TEST_WS}/cards/{epic_id}"),
            &json!({"updatedProperties": { prop_ab: [{"card": issue_id}] }}),
        )
        .await
        .check_ok();
    let issue_after: Value = ts
        .client
        .get(&format!("{TEST_WS}/cards/{issue_id}"))
        .await
        .ok_json();
    assert_eq!(
        issue_after["properties"][prop_ba][0]["card"],
        json!(epic_id),
        "reciprocal link synced to issue card"
    );
}

async fn assert_public_link_strips_pairing(ts: &crate::common::TestServer, board_id: &str) {
    let shared: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/containers/{board_id}/public-link"),
            &json!({"enabled": true}),
        )
        .await
        .ok_json();
    let token = shared["token"].as_str().expect("token");
    let public_board: Value = ts
        .anonymous()
        .get(&format!("/shared/{board_id}?readToken={token}"))
        .await
        .ok_json();
    assert!(
        public_board["cardProperties"][0]
            .get("pairedBoardId")
            .is_none(),
        "public link must strip cross-board pairedBoardId"
    );
}

#[tokio::test]
async fn project_unique_card_ids_in_cards_snapshot_references_and_search() {
    let ts = Setup::local_mode().start().await.init_basic().await;

    // Invalid prefixes are rejected with 400.
    for bad in ["lab", "1AB", "A", "TOOLONG99", "LA-B"] {
        let res = ts
            .client
            .post(
                &format!("{TEST_WS}/boards"),
                &json!({"title": "Bad", "visibility": "open", "cardIdPrefix": bad}),
            )
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "prefix {bad:?}");
    }

    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "title": "Design Lab",
                "visibility": ContainerVisibility::Open,
                "cardIdPrefix": "LAB"
            }),
        )
        .await
        .created_json();

    let c1: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "Typography Audit"}),
        )
        .await
        .created_json();
    let c2: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "Token Spacing"}),
        )
        .await
        .created_json();
    assert_eq!(c1["cardKey"], json!("LAB-1"));
    assert_eq!(c2["cardKey"], json!("LAB-2"));

    // Compact list & board snapshot include cardKey.
    let compact: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/boards/{}/cards?compact=true", board.id))
        .await
        .ok_json();
    assert_eq!(compact[1]["cardKey"], json!("LAB-2"));

    let snapshot: Value = ts
        .client
        .get(&format!("{TEST_WS}/boards/{}/snapshot", board.id))
        .await
        .ok_json();
    assert_eq!(snapshot["board"]["cardIdPrefix"], json!("LAB"));
    assert_eq!(snapshot["cards"][0]["cardKey"], json!("LAB-1"));

    assert_card_key_queries_and_rename(&ts, &board.id, c2["id"].as_str().expect("c2 id")).await;
    assert_eq!(TEST_WORKSPACE_ID, board.workspace_id);
    ts.teardown().await;
}

/// A card ID prefix names one board of a workspace: a board made with one another board
/// has, or changed to it, is refused (409), and so is a board brought back from the trash
/// after another took its prefix, which keeps it.
#[tokio::test]
async fn a_card_id_prefix_names_one_board_of_a_workspace() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let make = |title: &str, prefix: &str| json!({"title": title, "visibility": "private", "cardIdPrefix": prefix});
    let boards = format!("{TEST_WS}/boards");
    let first: Container = ts
        .client
        .post(&boards, &make("First", "OPS"))
        .await
        .created_json();
    let taken = ts.client.post(&boards, &make("Second", "OPS")).await;
    taken.check_status(StatusCode::CONFLICT);
    let second: Container = ts
        .client
        .post(&boards, &make("Second", "DEV"))
        .await
        .created_json();
    let to_ops = json!({"cardIdPrefix": "OPS"});
    let second_path = format!("{TEST_WS}/containers/{}", second.id);
    let renamed = ts.client.patch(&second_path, &to_ops).await;
    renamed.check_status(StatusCode::CONFLICT);

    ts.client
        .delete(&format!("{TEST_WS}/containers/{}", first.id))
        .await
        .check_no_content();
    ts.client.patch(&second_path, &to_ops).await.check_ok();
    let restore = format!("{TEST_WS}/containers/{}/restore", first.id);
    let back = ts.client.post(&restore, &json!({})).await;
    back.check_status(StatusCode::CONFLICT);
    let kept: Container = ts.client.get(&second_path).await.ok_json();
    assert_eq!(kept.card_id_prefix.as_deref(), Some("OPS"));
    ts.teardown().await;
}

/// A board imported into a workspace keeps its card ID prefix, unless a board there has
/// it: then it comes without one, as a copy does, and the import is not refused for it.
#[tokio::test]
async fn an_imported_board_leaves_a_taken_card_id_prefix_behind() {
    let ts = Setup::native().start().await.init_basic().await;
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Ops", "visibility": "private", "cardIdPrefix": "OPS"}),
        )
        .await
        .created_json();
    let exported = crate::export::export_board(&ts.client, &board).await;
    exported.check_ok();
    let user_id = ts.client.me().await.id;
    for (workspace_id, kept) in [(TEST_WORKSPACE_ID, None), (ROOT_WORKSPACE_ID, Some("OPS"))] {
        crate::export::import(&ts.client, workspace_id, &exported.body)
            .await
            .check_ok();
        let boards = ts
            .app
            .containers_for_user_and_workspace(&user_id, workspace_id, PublicContainers::Include)
            .await
            .expect("the boards");
        let imported: Vec<Option<&str>> = boards
            .iter()
            .filter(|made| made.id != board.id && made.title.starts_with("Ops"))
            .map(|made| made.card_id_prefix.as_deref())
            .collect();
        assert_eq!(imported, [kept], "imported into {workspace_id}");
    }
    let original: Container = ts
        .client
        .get(&format!("{TEST_WS}/containers/{}", board.id))
        .await
        .ok_json();
    assert_eq!(original.card_id_prefix.as_deref(), Some("OPS"));
    ts.teardown().await;
}

/// The card templates of a board go to the trash with it and come back with it: as they
/// were, and a recurring one due next after the board is back, where its card is made.
#[tokio::test]
async fn a_boards_card_templates_come_back_from_the_trash_with_it() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "Ops", "visibility": "private"}),
        )
        .await
        .created_json();
    let base = format!("{TEST_WS}/boards/{}/card-templates", board.id);
    let daily: Value = ts
        .client
        .post(
            &base,
            &json!({
                "name": "Daily",
                "titlePattern": "Daily {{date}}",
                "isDefault": true,
                "recurrence": {"kind": "daily", "time": "09:00", "tz": "Asia/Seoul"},
            }),
        )
        .await
        .created_json();
    let plain: Value = ts
        .client
        .post(
            &base,
            &json!({"name": "Plain", "bodyMarkdown": "- [ ] one"}),
        )
        .await
        .created_json();
    let board_path = format!("{TEST_WS}/containers/{}", board.id);

    ts.client.delete(&board_path).await.check_no_content();
    ts.client
        .post(&format!("{board_path}/restore"), &json!({}))
        .await
        .check_ok();

    let listed: Vec<Value> = ts.client.get(&base).await.ok_json();
    assert_eq!(listed.len(), 2, "both templates are back: {listed:?}");
    for kept in [&daily, &plain] {
        let back = listed
            .iter()
            .find(|template| template["id"] == kept["id"])
            .expect("the template is back under its identifier");
        for member in [
            "name",
            "titlePattern",
            "bodyMarkdown",
            "isDefault",
            "recurrence",
        ] {
            assert_eq!(back[member], kept[member], "{member} is as it was");
        }
    }
    let back = listed
        .iter()
        .find(|template| template["id"] == daily["id"])
        .expect("the daily template");
    let due_at = back["nextRunAt"].as_i64().expect("due again");
    let first = daily["nextRunAt"].as_i64().expect("first due");
    assert!(
        (first..=first + DAY_MILLIS).contains(&due_at),
        "next due after the board is back ({due_at}), not before {first}"
    );
    assert_eq!(
        ts.app
            .sweep_due_card_templates(due_at)
            .await
            .expect("the sweep runs"),
        1,
        "the board back, its template makes its card"
    );
    ts.teardown().await;
}

async fn assert_card_key_queries_and_rename(
    ts: &crate::common::TestServer,
    board_id: &str,
    c2_id: &str,
) {
    let by_hash: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/boards/{board_id}/cards?q=%23LAB-2"))
        .await
        .ok_json();
    assert_eq!(by_hash.len(), 1, "hash query matches one card");
    assert_eq!(by_hash[0]["id"], json!(c2_id), "hash query matches c2");

    let refs: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/references/search?q=%23LAB-2"))
        .await
        .ok_json();
    assert_eq!(refs.len(), 1, "reference search finds LAB-2");
    assert_eq!(refs[0]["id"], json!(c2_id), "reference id matches c2");
    assert_eq!(
        refs[0]["cardKey"],
        json!("LAB-2"),
        "reference carries cardKey"
    );

    let prefix_refs: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/references/search?q=%23LAB-"))
        .await
        .ok_json();
    assert_eq!(prefix_refs.len(), 2, "prefix search lists both LAB cards");

    let hash_hits: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/search?q=%23LAB-2"))
        .await
        .ok_json();
    assert_eq!(hash_hits.len(), 1, "workspace #LAB-2 search finds c2");
    assert_eq!(
        hash_hits[0]["id"],
        json!(c2_id),
        "hash search id matches c2"
    );
    assert_eq!(
        hash_hits[0]["cardKey"],
        json!("LAB-2"),
        "hash hit carries cardKey"
    );

    let bare_hits: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/search?q=LAB-2"))
        .await
        .ok_json();
    assert_eq!(bare_hits.len(), 1, "workspace bare LAB-2 search finds c2");
    assert_eq!(
        bare_hits[0]["id"],
        json!(c2_id),
        "bare search id matches c2"
    );
    assert_eq!(
        bare_hits[0]["cardKey"],
        json!("LAB-2"),
        "bare hit carries cardKey"
    );

    ts.client
        .patch(
            &format!("{TEST_WS}/containers/{board_id}"),
            &json!({"cardIdPrefix": "DEV"}),
        )
        .await
        .check_ok();
    let renamed: Value = ts
        .client
        .get(&format!("{TEST_WS}/cards/{c2_id}"))
        .await
        .ok_json();
    assert_eq!(
        renamed["cardKey"],
        json!("DEV-2"),
        "prefix update changes cardKey"
    );
}
