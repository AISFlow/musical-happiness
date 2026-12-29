//! The automations of a board through the API: its admins make, turn off and on,
//! change, try and delete rules; a rule runs on a write of a card, in the write, and
//! what it does is answered with the write and told to whoever holds the board, as the
//! rule's doing; it pauses once its owner may no longer manage the board.

use fvoci_model::{Container, ContainerMember, ContainerRole, ContainerVisibility};
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::board_forms::select;
use crate::common::{Setup, TEST_WORKSPACE_ID, TestServer};
use crate::mcp::{agent_of, called, refused};
use crate::steps::Steps;

/// A board of the first user, who administers it, with a status, a kind and an owner.
struct Fixture {
    ts: TestServer,
    board: Container,
    /// What is asked of the server: `{board}` is the board, `{rules}` where its rules
    /// are, `{cards}` where its cards are, and `{triage}` the rule of [`triage`].
    steps: Steps,
}

impl Fixture {
    /// A socket of the first user, who is subscribed to the workspace.
    async fn socket(&self) -> WorkspaceSocket {
        let me = self.ts.client.me().await;
        WorkspaceSocket::subscribe(&self.ts, &self.ts.client, TEST_WORKSPACE_ID, &me.id).await
    }

    /// What the steps named, to hold after them.
    fn named(&self, name: &str) -> String {
        self.steps.named(name).to_owned()
    }
}

async fn fixture() -> Fixture {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let properties = json!([
        select("status", &["todo", "doing", "done"]),
        select("kind", &["bug", "idea"]),
        {"id": "owner", "name": "Owner", "type": "person", "options": []},
    ]);
    steps.name("properties", properties.to_string());
    let made = r#"POST {ws}/boards {"workspaceId": "{workspace}", "visibility": "open",
    "title": "Work", "cardProperties": {properties}} => 201 | board=/id"#;
    let board: Container = steps.run(made).await.json();
    steps.name("rules", steps.filled("{ws}/boards/{board}/automations"));
    steps.name("cards", steps.filled("{ws}/boards/{board}/cards"));
    steps.name("triage", triage().to_string());
    Fixture { ts, board, steps }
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
    let member = ContainerMember::new(board_id, user_id, role);
    let saved = ts.app.store().save_member(&member).await;
    saved.expect("the role is stored");
}

#[tokio::test]
async fn an_admin_makes_turns_off_and_on_changes_and_deletes_a_rule() {
    let mut f = fixture().await;
    f.steps.name("me", f.ts.client.me().await.id);
    let asked = r#"
# On unless told, and it runs with its maker's rights.
POST {rules} {triage} => 201 | rule=/id | made=/ | actions=/actions
    | has {"enabled": true, "ownerId": "{me}", "conditions": [], "timeZone": "auto"}
    | lacks paused
GET {rules} => 200 | is [{made}]
POST {rules}/{rule}/disable => 200 | /enabled is false
POST {rules}/{rule}/enable => 200 | /enabled is true
# The rest is kept.
PATCH {rules}/{rule} {"name": "Bugs first"} => 200 | /name is "Bugs first" | /actions is {actions}
# Turned off in one tab, renamed in another that sends no `enabled`: it stays off.
POST {rules}/{rule}/disable => 200
PATCH {rules}/{rule} {"name": "Bugs, quietly"} => 200 | /enabled is false
GET {rules}/{rule}/runs => 200 | is []
DELETE {rules}/{rule} => 204
DELETE {rules}/{rule} => 404"#;
    f.steps.run(asked).await;
    f.ts.teardown().await;
}

#[tokio::test]
async fn only_the_admins_of_the_board_manage_its_rules() {
    let mut f = fixture().await;
    let (mut wrong, mut elsewhere) = (triage(), triage());
    wrong["actions"][0]["optionId"] = json!("nowhere");
    elsewhere["timeZone"] = json!("Mars/Olympus");
    f.steps.name("wrong", wrong.to_string());
    f.steps.name("elsewhere", elsewhere.to_string());
    f.steps.name("none", fvoci_model::new_id());
    let asked = r#"
POST {rules} {triage} => 201 | rule=/id
member: POST {ws}/containers/{board}/join {} => 200
member: GET {rules} => 403
member: POST {rules} {triage} => 403
member: POST {rules}/{rule}/disable => 403
member: DELETE {rules}/{rule} => 403
member: POST {cards} {"title": "Mine", "properties": {}} => 201 | card=/id
member: POST {rules}/dry-run {"cardId": "{card}"} => 403
nobody: GET {rules} => 401
GET {ws}/boards/{none}/automations => 404
POST {rules} {wrong} => 400 | at /actions/0/optionId
# A zone the server does not know is refused by its member, made or changed to.
POST {rules} {elsewhere} => 400 | at /timeZone
PATCH {rules}/{rule} {"timeZone": "Mars/Olympus"} => 400 | at /timeZone
PATCH {rules}/{rule} {"timeZone": "Asia/Seoul"} => 200 | /timeZone is "Asia/Seoul""#;
    f.steps.run(asked).await;
    f.ts.teardown().await;
}

#[tokio::test]
async fn a_rule_runs_in_the_write_and_what_it_does_is_answered_and_told() {
    let mut f = fixture().await;
    let made = "POST {rules} {triage} => 201 | rule=/id";
    f.steps.run(made).await;
    let mut socket = f.socket().await;
    let made =
        r#"POST {cards} {"title": "Crash", "properties": {"status": "todo"}} => 201 | card=/id"#;
    f.steps.run(made).await;
    socket.drain().await;
    let card_id = f.named("card");

    let patched = r#"PATCH {ws}/cards/{card} {"updatedProperties": {"kind": "bug"}} => 200
    | /properties/status is "doing""#;
    f.steps.run(patched).await;
    let told = socket.drain().await;
    let is_comment = |message: &&Value| {
        message["type"] == json!("blockChanged") && message["block"]["type"] == json!("comment")
    };
    let comment = told.iter().find(is_comment);
    let comment = comment.unwrap_or_else(|| panic!("the rule's comment is told: {told:?}"));
    assert_eq!(comment["block"]["parentId"], json!(card_id));
    let by = json!({"id": f.named("rule"), "name": "Triage"});
    assert_eq!(comment["block"]["fields"]["automation"], by);
    let moved = told.iter().any(|message| {
        message["block"]["id"] == json!(card_id)
            && message["block"]["fields"]["properties"]["status"] == json!("doing")
    });
    assert!(moved, "the card is told as the rule left it: {told:?}");

    let activity = f.steps.run("GET {ws}/cards/{card}/activity => 200").await;
    let activity = activity.value();
    let events = activity["events"].as_array();
    let mut events = events
        .or_else(|| activity.as_array())
        .expect("events")
        .iter();
    let by_rule = events.find(|event| event["automation"]["name"] == json!("Triage"));
    let by_rule = by_rule.unwrap_or_else(|| panic!("the rule is the doer: {activity}"));
    assert_eq!(by_rule.get("actorId"), Some(&Value::Null), "{by_rule}");

    let runs = r#"GET {rules}/{rule}/runs => 200
    | len 1 | /0/outcome is "applied" | /0/cardId is "{card}""#;
    f.steps.run(runs).await;
    f.ts.teardown().await;
}

#[tokio::test]
async fn a_rule_pauses_once_its_owner_may_no_longer_manage_the_board() {
    let mut f = fixture().await;
    let second = f.ts.client2.me().await;
    f.steps.name("second", &second.id);
    set_role(&f.ts, &f.board.id, &second.id, ContainerRole::Admin).await;
    let made = r#"member: POST {rules} {triage} => 201 | rule=/id | /ownerId is "{second}""#;
    f.steps.run(made).await;
    set_role(&f.ts, &f.board.id, &second.id, ContainerRole::Editor).await;
    let asked = r#"
POST {cards} {"title": "Crash", "properties": {"status": "todo"}} => 201 | card=/id
# Nothing ran.
PATCH {ws}/cards/{card} {"updatedProperties": {"kind": "bug"}} => 200
    | /properties/status is "todo"
GET {rules} => 200 | /0/paused is "ownerLostAccess"
# Who turns it on owns it.
POST {rules}/{rule}/enable => 200 | /ownerId not "{second}" | lacks paused"#;
    f.steps.run(asked).await;
    f.ts.teardown().await;
}

#[tokio::test]
async fn a_dry_run_writes_nothing_and_reads_no_card_of_another_board() {
    let mut f = fixture().await;
    let asked = r#"
POST {rules} {triage} => 201 | rule=/id
POST {cards} {"title": "Crash", "properties": {"status": "todo"}} => 201 | card=/id
POST {rules}/dry-run {"cardId": "{card}", "properties": {"kind": "bug"}} => 200
    | /rules/0/automationId is "{rule}" | /rules/0/verdict is "fires" | /rules/0/effects len 2
# Nothing is written.
GET {ws}/cards/{card} => 200 | /properties/status is "todo""#;
    f.steps.run(asked).await;
    let other =
        f.ts.create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private);
    f.steps.name("other", other.await.id);
    let asked = r#"
POST {ws}/boards/{other}/cards {"title": "Elsewhere"} => 201 | theirs=/id
POST {rules}/dry-run {"cardId": "{theirs}"} => 404"#;
    f.steps.run(asked).await;
    f.ts.teardown().await;
}

#[tokio::test]
async fn an_agent_lists_the_rules_and_turns_one_off_for_an_admin() {
    let mut f = fixture().await;
    let rule: Value = f.steps.run("POST {rules} {triage} => 201").await.json();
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
    let mut f = fixture().await;
    let done = json!({"type": "propertyChanged", "propertyId": "status", "to": "done"});
    for rule in [
        setting(&json!({"type": "cardCreated"}), "kind", "idea"),
        setting(&done, "kind", "bug"),
        setting(&json!({"type": "commentAdded"}), "status", "doing"),
    ] {
        f.steps.name("rule", rule.to_string());
        f.steps.run("POST {rules} {rule} => 201").await;
    }
    let mut socket = f.socket().await;
    socket.drain().await;

    let made = r#"POST {cards} {"title": "Made", "properties": {"status": "todo"}} => 201
    | made=/id | /properties/kind is "idea""#;
    f.steps.run(made).await;
    let made_id = f.named("made");
    assert!(told_with(&socket.drain().await, &made_id, "kind", "idea"));

    let patched = r#"POST {cards}/batch-patch {"cardIds": ["{made}"], "updatedProperties": {"status": "done"}}
    => 200 | /0/properties/kind is "bug""#;
    f.steps.run(patched).await;
    assert!(told_with(&socket.drain().await, &made_id, "kind", "bug"));

    let commented = r#"POST {cards}/{made}/comments {"body": {says Looking}} => 201"#;
    f.steps.run(commented).await;
    // A comment tells the card the rule moved.
    assert!(told_with(
        &socket.drain().await,
        &made_id,
        "status",
        "doing"
    ));

    let asked = r#"
POST {cards} {"title": "Moving", "properties": {"status": "todo"}} => 201 | moving=/id
POST {ws}/boards/{board}/views {"title": "Kanban", "viewType": "board", "fields": {"viewType": "board"}}
    => 201 | view=/view/id"#;
    f.steps.run(asked).await;
    socket.drain().await;
    let moved = r#"POST {ws}/boards/{board}/views/{view}/card-moves
    {"cardIds": ["{moving}"], "groupPropertyId": "status", "groupValue": "done"}
    => 200 | /cards/0/properties/kind is "bug""#;
    f.steps.run(moved).await;
    let moving_id = f.named("moving");
    assert!(told_with(&socket.drain().await, &moving_id, "kind", "bug"));
    f.ts.teardown().await;
}

#[tokio::test]
async fn a_rule_with_an_unrecognized_time_zone_can_be_listed_read_disabled_and_repaired() {
    let mut f = fixture().await;
    let made = r"
POST {rules} {triage} => 201 | healthy=/id
POST {rules} {triage} => 201 | broken=/id";
    f.steps.run(made).await;
    let unknown = "UPDATE board_automations SET time_zone = 'Mars/Olympus' WHERE id = '{broken}'";
    let unknown = f.steps.filled(unknown);
    let updated = f.ts.app.store().execute_unchecked(&unknown).await;
    updated.expect("unknown zone");
    let listed = r#"GET {rules} => 200 | len 2
    | /0/id is "{healthy}" | /1/id is "{broken}" | /1/paused is "staleSettings""#;
    f.steps.run(listed).await;

    let reader = agent_of(&f.ts, &f.ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let on_board = json!({"workspaceId": TEST_WORKSPACE_ID, "boardId": f.board.id});
    let mcp_listed = called(&reader, "list_automations", &on_board).await;
    assert_eq!(mcp_listed["automations"].as_array().map(Vec::len), Some(2));

    let asked = r#"
GET {rules}/{broken}/runs => 200 | is []
POST {rules}/{broken}/disable => 200 | /enabled is false
POST {rules}/{broken}/enable => 400 | at /timeZone
PATCH {rules}/{broken} {"timeZone": "auto", "enabled": true} => 200
    | has {"enabled": true, "timeZone": "auto"} | lacks paused"#;
    f.steps.run(asked).await;
    f.ts.teardown().await;
}

#[tokio::test]
async fn disable_notify_skips_board_automations() {
    let mut f = fixture().await;
    let on_create = setting(&json!({"type": "cardCreated"}), "kind", "idea");
    f.steps.name("on create", on_create.to_string());
    let asked = r#"
POST {rules} {on create} => 201 | created=/id
POST {rules} {triage} => 201 | changed=/id
# `disableNotify=true` must not fire the rules of `cardCreated`,
POST {cards}?disableNotify=true {"title": "Quiet import", "properties": {"status": "todo"}}
    => 201 | card=/id | /properties lacks kind
# nor those of `propertyChanged`: there are no runs for quiet writes.
PATCH {ws}/cards/{card}?disableNotify=true {"updatedProperties": {"kind": "bug"}} => 200
    | /properties/status is "todo"
GET {rules}/{created}/runs => 200 | is []
GET {rules}/{changed}/runs => 200 | is []
# Without disableNotify, a normal patch fires the rule.
PATCH {ws}/cards/{card} {"updatedProperties": {"kind": "idea"}} => 200
PATCH {ws}/cards/{card} {"updatedProperties": {"kind": "bug"}} => 200
    | /properties/status is "doing""#;
    f.steps.run(asked).await;
    f.ts.teardown().await;
}

#[tokio::test]
async fn dry_run_validates_override_properties_like_a_real_patch() {
    let mut f = fixture().await;
    f.steps.name("oversized", "x".repeat(70_000));
    let asked = r#"
POST {rules} {triage} => 201
POST {cards} {"title": "Check values", "properties": {"status": "todo"}} => 201 | card=/id
POST {rules}/dry-run {"cardId": "{card}", "properties": {"kind": "not-an-option"}} => 400
POST {rules}/dry-run {"cardId": "{card}", "properties": {"owner": 123}} => 400
POST {rules}/dry-run {"cardId": "{card}", "properties": {"note": "{oversized}"}} => 400"#;
    f.steps.run(asked).await;
    f.ts.teardown().await;
}
