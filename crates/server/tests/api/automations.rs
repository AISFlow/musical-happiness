//! The automations of a board through the API: its admins make, turn off and on,
//! change, try and delete rules; a rule runs on a write of a card, in the write, and
//! what it does is answered with the write and told to whoever holds the board, as the
//! rule's doing; it pauses once its owner may no longer manage the board.

use fvoci_model::{Container, ContainerMember, ContainerRole};
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::board_forms::select;
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::mcp::{agent_of, called, refused};

/// A board of the first user, who administers it, with a status, a kind and an owner.
pub(crate) struct Fixture {
    pub(crate) ts: TestServer,
    pub(crate) board: Container,
}

impl Fixture {
    pub(crate) fn rules(&self) -> String {
        format!("{TEST_WS}/boards/{}/automations", self.board.id)
    }

    pub(crate) fn rule(&self, rule: &Value) -> String {
        format!("{}/{}", self.rules(), rule["id"].as_str().expect("an id"))
    }

    pub(crate) async fn card(&self, client: &Client, title: &str, properties: Value) -> Value {
        client
            .post(
                &format!("{TEST_WS}/boards/{}/cards", self.board.id),
                &json!({"title": title, "properties": properties}),
            )
            .await
            .created_json()
    }
}

pub(crate) async fn fixture() -> Fixture {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "open",
                "title": "Work",
                "cardProperties": [
                    select("status", &["todo", "doing", "done"]),
                    select("kind", &["bug", "idea"]),
                    {"id": "owner", "name": "Owner", "type": "person", "options": []},
                ],
            }),
        )
        .await
        .created_json();
    Fixture { ts, board }
}

/// A rule that moves a card to `doing` when it becomes a bug, and says so.
pub(crate) fn triage() -> Value {
    json!({
        "name": "Triage",
        "trigger": {"type": "propertyChanged", "propertyId": "kind", "to": "bug"},
        "actions": [
            {"type": "moveToColumn", "propertyId": "status", "optionId": "doing"},
            {"type": "addComment", "text": "Triaged."},
        ],
    })
}

async fn set_role(ts: &TestServer, board_id: &str, user_id: &str, role: ContainerRole) {
    ts.app
        .store()
        .save_member(&ContainerMember::new(board_id, user_id, role))
        .await
        .expect("the role is stored");
}

#[tokio::test]
async fn an_admin_makes_turns_off_and_on_changes_and_deletes_a_rule() {
    let f = fixture().await;
    let me = f.ts.client.me().await;
    let rule: Value = f.ts.client.post(&f.rules(), &triage()).await.created_json();
    assert_eq!(rule["enabled"], json!(true), "on unless told");
    assert_eq!(
        rule["ownerId"],
        json!(me.id),
        "runs with its maker's rights"
    );
    assert_eq!(rule["conditions"], json!([]));
    assert_eq!(rule["timeZone"], json!("auto"));
    assert_eq!(rule.get("paused"), None);
    let listed: Vec<Value> = f.ts.client.get(&f.rules()).await.ok_json();
    assert_eq!(listed, std::slice::from_ref(&rule));

    let off: Value =
        f.ts.client
            .post_empty(&format!("{}/disable", f.rule(&rule)))
            .await
            .ok_json();
    assert_eq!(off["enabled"], json!(false));
    let on: Value =
        f.ts.client
            .post_empty(&format!("{}/enable", f.rule(&rule)))
            .await
            .ok_json();
    assert_eq!(on["enabled"], json!(true));
    let renamed: Value =
        f.ts.client
            .patch(&f.rule(&rule), &json!({"name": "Bugs first"}))
            .await
            .ok_json();
    assert_eq!(renamed["name"], json!("Bugs first"));
    assert_eq!(renamed["actions"], rule["actions"], "the rest is kept");
    // Turned off in one tab, renamed in another that sends no `enabled`: it stays off.
    f.ts.client
        .post_empty(&format!("{}/disable", f.rule(&rule)))
        .await
        .check_ok();
    let renamed_off: Value =
        f.ts.client
            .patch(&f.rule(&rule), &json!({"name": "Bugs, quietly"}))
            .await
            .ok_json();
    assert_eq!(renamed_off["enabled"], json!(false), "{renamed_off}");

    let runs: Vec<Value> =
        f.ts.client
            .get(&format!("{}/runs", f.rule(&rule)))
            .await
            .ok_json();
    assert_eq!(runs, Vec::<Value>::new());
    f.ts.client.delete(&f.rule(&rule)).await.check_no_content();
    f.ts.client.delete(&f.rule(&rule)).await.check_not_found();
    f.ts.teardown().await;
}

#[tokio::test]
async fn only_the_admins_of_the_board_manage_its_rules() {
    let f = fixture().await;
    let rule: Value = f.ts.client.post(&f.rules(), &triage()).await.created_json();
    f.ts.client2
        .post(
            &format!("{TEST_WS}/containers/{}/join", f.board.id),
            &json!({}),
        )
        .await
        .check_ok();
    let editor = &f.ts.client2;
    editor.get(&f.rules()).await.check_forbidden();
    editor.post(&f.rules(), &triage()).await.check_forbidden();
    editor
        .post_empty(&format!("{}/disable", f.rule(&rule)))
        .await
        .check_forbidden();
    editor.delete(&f.rule(&rule)).await.check_forbidden();
    let card = f.card(editor, "Mine", json!({})).await;
    editor
        .post(
            &format!("{}/dry-run", f.rules()),
            &json!({"cardId": card["id"]}),
        )
        .await
        .check_forbidden();
    f.ts.anonymous().get(&f.rules()).await.check_unauthorized();
    let none = format!("{TEST_WS}/boards/{}/automations", fvoci_model::new_id());
    f.ts.client.get(&none).await.check_not_found();
    let mut wrong = triage();
    wrong["actions"][0]["optionId"] = json!("nowhere");
    let refused = f.ts.client.post(&f.rules(), &wrong).await;
    refused.check_bad_request();
    assert_eq!(refused.refused_places(), ["/actions/0/optionId"]);
    // A zone the server does not know is refused by its member, made or changed to.
    let mut elsewhere = triage();
    elsewhere["timeZone"] = json!("Mars/Olympus");
    let refused = f.ts.client.post(&f.rules(), &elsewhere).await;
    refused.check_bad_request();
    assert_eq!(refused.refused_places(), ["/timeZone"]);
    let zone = json!({"timeZone": "Mars/Olympus"});
    let refused = f.ts.client.patch(&f.rule(&rule), &zone).await;
    refused.check_bad_request();
    assert_eq!(refused.refused_places(), ["/timeZone"]);
    let seoul: Value =
        f.ts.client
            .patch(&f.rule(&rule), &json!({"timeZone": "Asia/Seoul"}))
            .await
            .ok_json();
    assert_eq!(seoul["timeZone"], json!("Asia/Seoul"));
    f.ts.teardown().await;
}

#[tokio::test]
async fn a_rule_runs_in_the_write_and_what_it_does_is_answered_and_told() {
    let f = fixture().await;
    let rule: Value = f.ts.client.post(&f.rules(), &triage()).await.created_json();
    let me = f.ts.client.me().await;
    let mut socket =
        WorkspaceSocket::subscribe(&f.ts, &f.ts.client, TEST_WORKSPACE_ID, &me.id).await;
    let card = f
        .card(&f.ts.client, "Crash", json!({"status": "todo"}))
        .await;
    socket.drain().await;
    let card_id = card["id"].as_str().expect("an id");

    let patched: Value =
        f.ts.client
            .patch(
                &format!("{TEST_WS}/cards/{card_id}"),
                &json!({"updatedProperties": {"kind": "bug"}}),
            )
            .await
            .ok_json();
    assert_eq!(patched["properties"]["status"], json!("doing"), "{patched}");
    let told = socket.drain().await;
    let comment = told
        .iter()
        .find(|message| {
            message["type"] == json!("blockChanged") && message["block"]["type"] == json!("comment")
        })
        .unwrap_or_else(|| panic!("the rule's comment is told: {told:?}"));
    assert_eq!(comment["block"]["parentId"], json!(card_id));
    assert_eq!(
        comment["block"]["fields"]["automation"],
        json!({"id": rule["id"], "name": "Triage"})
    );
    let moved = told.iter().any(|message| {
        message["block"]["id"] == json!(card_id)
            && message["block"]["fields"]["properties"]["status"] == json!("doing")
    });
    assert!(moved, "the card is told as the rule left it: {told:?}");

    let activity: Value =
        f.ts.client
            .get(&format!("{TEST_WS}/cards/{card_id}/activity"))
            .await
            .ok_json();
    let by_rule = activity["events"]
        .as_array()
        .or_else(|| activity.as_array())
        .expect("events")
        .iter()
        .find(|event| event["automation"]["name"] == json!("Triage"))
        .cloned()
        .unwrap_or_else(|| panic!("the rule is the doer: {activity}"));
    assert_eq!(by_rule.get("actorId"), Some(&Value::Null), "{by_rule}");

    let runs: Vec<Value> =
        f.ts.client
            .get(&format!("{}/runs", f.rule(&rule)))
            .await
            .ok_json();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["outcome"], json!("applied"));
    assert_eq!(runs[0]["cardId"], json!(card_id));
    f.ts.teardown().await;
}

#[tokio::test]
async fn a_rule_pauses_once_its_owner_may_no_longer_manage_the_board() {
    let f = fixture().await;
    let second = f.ts.client2.me().await;
    set_role(&f.ts, &f.board.id, &second.id, ContainerRole::Admin).await;
    let rule: Value =
        f.ts.client2
            .post(&f.rules(), &triage())
            .await
            .created_json();
    assert_eq!(rule["ownerId"], json!(second.id));
    set_role(&f.ts, &f.board.id, &second.id, ContainerRole::Editor).await;
    let card = f
        .card(&f.ts.client, "Crash", json!({"status": "todo"}))
        .await;
    let patched: Value =
        f.ts.client
            .patch(
                &format!("{TEST_WS}/cards/{}", card["id"].as_str().expect("an id")),
                &json!({"updatedProperties": {"kind": "bug"}}),
            )
            .await
            .ok_json();
    assert_eq!(
        patched["properties"]["status"],
        json!("todo"),
        "nothing ran"
    );
    let listed: Vec<Value> = f.ts.client.get(&f.rules()).await.ok_json();
    assert_eq!(listed[0]["paused"], json!("ownerLostAccess"), "{listed:?}");
    let saved: Value =
        f.ts.client
            .post_empty(&format!("{}/enable", f.rule(&rule)))
            .await
            .ok_json();
    assert_eq!(
        saved.get("paused"),
        None,
        "who turns it on owns it: {saved}"
    );
    assert_ne!(saved["ownerId"], json!(second.id));
    f.ts.teardown().await;
}

#[tokio::test]
async fn a_dry_run_writes_nothing_and_reads_no_card_of_another_board() {
    let f = fixture().await;
    let rule: Value = f.ts.client.post(&f.rules(), &triage()).await.created_json();
    let card = f
        .card(&f.ts.client, "Crash", json!({"status": "todo"}))
        .await;
    let dry: Value =
        f.ts.client
            .post(
                &format!("{}/dry-run", f.rules()),
                &json!({"cardId": card["id"], "properties": {"kind": "bug"}}),
            )
            .await
            .ok_json();
    assert_eq!(dry["rules"][0]["automationId"], rule["id"]);
    assert_eq!(dry["rules"][0]["verdict"], json!("fires"), "{dry}");
    assert_eq!(dry["rules"][0]["effects"].as_array().map(Vec::len), Some(2));
    let read: Value =
        f.ts.client
            .get(&format!(
                "{TEST_WS}/cards/{}",
                card["id"].as_str().expect("an id")
            ))
            .await
            .ok_json();
    assert_eq!(
        read["properties"]["status"],
        json!("todo"),
        "nothing written"
    );
    let other =
        f.ts.create_board(TEST_WORKSPACE_ID, fvoci_model::ContainerVisibility::Private)
            .await;
    let theirs =
        f.ts.client
            .post(
                &format!("{TEST_WS}/boards/{}/cards", other.id),
                &json!({"title": "Elsewhere"}),
            )
            .await
            .created_json::<Value>();
    f.ts.client
        .post(
            &format!("{}/dry-run", f.rules()),
            &json!({"cardId": theirs["id"]}),
        )
        .await
        .check_not_found();
    f.ts.teardown().await;
}

#[tokio::test]
async fn an_agent_lists_the_rules_and_turns_one_off_for_an_admin() {
    let f = fixture().await;
    let rule: Value = f.ts.client.post(&f.rules(), &triage()).await.created_json();
    let reader = agent_of(&f.ts, &f.ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let writer = agent_of(&f.ts, &f.ts.client, "write", &[TEST_WORKSPACE_ID]).await;
    let on_board = json!({"workspaceId": TEST_WORKSPACE_ID, "boardId": f.board.id});
    let listed = called(&reader, "list_automations", &on_board).await;
    assert_eq!(listed["automations"][0]["id"], rule["id"], "{listed}");
    let off = json!({"workspaceId": TEST_WORKSPACE_ID, "boardId": f.board.id,
                     "automationId": rule["id"], "enabled": false});
    let turned = called(&writer, "set_automation_enabled", &off).await;
    assert_eq!(turned["automation"]["enabled"], json!(false), "{turned}");
    let someone = agent_of(&f.ts, &f.ts.client2, "write", &[TEST_WORKSPACE_ID]).await;
    let problem = refused(&someone, "list_automations", &on_board).await;
    assert_eq!(problem["status"], 403, "{problem}");
    f.ts.teardown().await;
}

/// A rule of `trigger` that sets `property` to `option`.
fn setting(trigger: &Value, property: &str, option: &str) -> Value {
    json!({
        "name": format!("{property} to {option}"),
        "trigger": trigger,
        "actions": [{"type": "setProperty", "propertyId": property,
                     "value": {"kind": "option", "optionId": option}}],
    })
}

/// Whether `told` holds the card `card_id` with `property` at `option`.
fn told_with(told: &[Value], card_id: &str, property: &str, option: &str) -> bool {
    told.iter().any(|message| {
        message["type"] == json!("blockChanged")
            && message["block"]["id"] == json!(card_id)
            && message["block"]["fields"]["properties"][property] == json!(option)
    })
}

#[tokio::test]
async fn every_write_of_a_person_answers_and_tells_what_the_rules_did() {
    let f = fixture().await;
    for rule in [
        setting(&json!({"type": "cardCreated"}), "kind", "idea"),
        setting(
            &json!({"type": "propertyChanged", "propertyId": "status", "to": "done"}),
            "kind",
            "bug",
        ),
        setting(&json!({"type": "commentAdded"}), "status", "doing"),
    ] {
        f.ts.client.post(&f.rules(), &rule).await.check_created();
    }
    let me = f.ts.client.me().await;
    let mut socket =
        WorkspaceSocket::subscribe(&f.ts, &f.ts.client, TEST_WORKSPACE_ID, &me.id).await;
    socket.drain().await;

    let made = f
        .card(&f.ts.client, "Made", json!({"status": "todo"}))
        .await;
    let made_id = made["id"].as_str().expect("an id");
    assert_eq!(made["properties"]["kind"], json!("idea"), "{made}");
    assert!(told_with(&socket.drain().await, made_id, "kind", "idea"));

    let patched: Vec<Value> =
        f.ts.client
            .post(
                &format!("{TEST_WS}/boards/{}/cards/batch-patch", f.board.id),
                &json!({"cardIds": [made_id], "updatedProperties": {"status": "done"}}),
            )
            .await
            .ok_json();
    assert_eq!(
        patched[0]["properties"]["kind"],
        json!("bug"),
        "{patched:?}"
    );
    assert!(told_with(&socket.drain().await, made_id, "kind", "bug"));

    f.ts.client
        .post(
            &format!("{TEST_WS}/boards/{}/cards/{made_id}/comments", f.board.id),
            &json!({"body": {"type": "doc", "content": [{"type": "paragraph",
                "content": [{"type": "text", "text": "Looking"}]}]}}),
        )
        .await
        .check_created();
    assert!(
        told_with(&socket.drain().await, made_id, "status", "doing"),
        "a comment tells the card the rule moved"
    );

    let moving = f
        .card(&f.ts.client, "Moving", json!({"status": "todo"}))
        .await;
    let moving_id = moving["id"].as_str().expect("an id");
    let view: Value =
        f.ts.client
            .post(
                &format!("{TEST_WS}/boards/{}/views", f.board.id),
                &json!({"title": "Kanban", "viewType": "board", "fields": {"viewType": "board"}}),
            )
            .await
            .created_json();
    socket.drain().await;
    let moved: Value =
        f.ts.client
            .post(
                &format!(
                    "{TEST_WS}/boards/{}/views/{}/card-moves",
                    f.board.id,
                    view["view"]["id"].as_str().expect("a view")
                ),
                &json!({"cardIds": [moving_id], "groupPropertyId": "status", "groupValue": "done"}),
            )
            .await
            .ok_json();
    assert_eq!(
        moved["cards"][0]["properties"]["kind"],
        json!("bug"),
        "{moved}"
    );
    assert!(told_with(&socket.drain().await, moving_id, "kind", "bug"));
    f.ts.teardown().await;
}

#[tokio::test]
async fn a_rule_with_an_unrecognized_time_zone_can_be_listed_read_disabled_and_repaired() {
    let f = fixture().await;
    let healthy: Value = f.ts.client.post(&f.rules(), &triage()).await.created_json();
    let broken: Value = f.ts.client.post(&f.rules(), &triage()).await.created_json();
    let broken_id = broken["id"].as_str().expect("id");
    f.ts.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE board_automations SET time_zone = 'Mars/Olympus' WHERE id = '{broken_id}'"
        ))
        .await
        .expect("unknown zone");

    let listed: Vec<Value> = f.ts.client.get(&f.rules()).await.ok_json();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["id"], healthy["id"]);
    assert_eq!(listed[1]["id"], broken["id"]);
    assert_eq!(listed[1]["paused"], json!("staleSettings"));

    let reader = agent_of(&f.ts, &f.ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let mcp_listed = called(
        &reader,
        "list_automations",
        &json!({"workspaceId": TEST_WORKSPACE_ID, "boardId": f.board.id}),
    )
    .await;
    assert_eq!(mcp_listed["automations"].as_array().map(Vec::len), Some(2));

    let runs: Vec<Value> =
        f.ts.client
            .get(&format!("{}/runs", f.rule(&broken)))
            .await
            .ok_json();
    assert_eq!(runs, Vec::<Value>::new());

    let off: Value =
        f.ts.client
            .post_empty(&format!("{}/disable", f.rule(&broken)))
            .await
            .ok_json();
    assert_eq!(off["enabled"], json!(false));

    let refused =
        f.ts.client
            .post_empty(&format!("{}/enable", f.rule(&broken)))
            .await;
    refused.check_bad_request();
    assert_eq!(refused.refused_places(), ["/timeZone"]);

    let repaired: Value =
        f.ts.client
            .patch(
                &f.rule(&broken),
                &json!({"timeZone": "auto", "enabled": true}),
            )
            .await
            .ok_json();
    assert_eq!(repaired["enabled"], json!(true));
    assert_eq!(repaired["timeZone"], json!("auto"));
    assert_eq!(repaired.get("paused"), None);
    f.ts.teardown().await;
}

#[tokio::test]
async fn disable_notify_skips_board_automations() {
    let f = fixture().await;
    let on_create: Value =
        f.ts.client
            .post(
                &f.rules(),
                &setting(&json!({"type": "cardCreated"}), "kind", "idea"),
            )
            .await
            .created_json();
    let on_change: Value = f.ts.client.post(&f.rules(), &triage()).await.created_json();

    let created: Value =
        f.ts.client
            .post(
                &format!("{TEST_WS}/boards/{}/cards?disableNotify=true", f.board.id),
                &json!({"title": "Quiet import", "properties": {"status": "todo"}}),
            )
            .await
            .created_json();
    assert_eq!(
        created["properties"].get("kind"),
        None,
        "disableNotify=true must not fire cardCreated rules: {created}"
    );
    let card_id = created["id"].as_str().expect("card id");

    let patched: Value =
        f.ts.client
            .patch(
                &format!("{TEST_WS}/cards/{card_id}?disableNotify=true"),
                &json!({"updatedProperties": {"kind": "bug"}}),
            )
            .await
            .ok_json();
    assert_eq!(
        patched["properties"]["status"],
        json!("todo"),
        "disableNotify=true must not fire propertyChanged rules: {patched}"
    );
    for rule in [&on_create, &on_change] {
        let runs: Vec<Value> =
            f.ts.client
                .get(&format!("{}/runs", f.rule(rule)))
                .await
                .ok_json();
        assert!(runs.is_empty(), "no runs for quiet writes: {runs:?}");
    }

    // Without disableNotify, a normal patch fires the rule.
    f.ts.client
        .patch(
            &format!("{TEST_WS}/cards/{card_id}"),
            &json!({"updatedProperties": {"kind": "idea"}}),
        )
        .await
        .check_ok();
    let loud: Value =
        f.ts.client
            .patch(
                &format!("{TEST_WS}/cards/{card_id}"),
                &json!({"updatedProperties": {"kind": "bug"}}),
            )
            .await
            .ok_json();
    assert_eq!(loud["properties"]["status"], json!("doing"), "{loud}");
    f.ts.teardown().await;
}

#[tokio::test]
async fn dry_run_validates_override_properties_like_a_real_patch() {
    let f = fixture().await;
    f.ts.client
        .post(&f.rules(), &triage())
        .await
        .check_created();
    let card = f
        .card(&f.ts.client, "Check values", json!({"status": "todo"}))
        .await;
    let card_id = card["id"].as_str().expect("card id");

    let bad_option =
        f.ts.client
            .post(
                &format!("{}/dry-run", f.rules()),
                &json!({"cardId": card_id, "properties": {"kind": "not-an-option"}}),
            )
            .await;
    bad_option.check_bad_request();

    let bad_person =
        f.ts.client
            .post(
                &format!("{}/dry-run", f.rules()),
                &json!({"cardId": card_id, "properties": {"owner": 123}}),
            )
            .await;
    bad_person.check_bad_request();

    let oversized = "x".repeat(70_000);
    let too_large =
        f.ts.client
            .post(
                &format!("{}/dry-run", f.rules()),
                &json!({"cardId": card_id, "properties": {"note": oversized}}),
            )
            .await;
    too_large.check_bad_request();

    f.ts.teardown().await;
}
