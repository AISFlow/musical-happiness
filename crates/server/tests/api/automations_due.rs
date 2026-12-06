//! The sweep of deadlines through the server: what the rules of `dueReached` change is
//! told through the handle of the organization of its board, to the listeners of the
//! board's workspace alone, and to the organization's webhooks, as a person's write is.

use fvoci_model::{
    AutomationSettings, Block, BlockType, CardPropertyDefinition, Container, ContainerVisibility,
    PropertyType, User, Workspace, new_id, utc_date,
};
use fvoci_server::app::App;
use fvoci_store::Tenant;
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::webhook_sink::{WebhookSink, deliver, hear_everything, with_webhooks};

/// The application as the server's upkeep sweeps with it: of no organization, as the
/// handle a test works through is of its own.
fn upkeep(ts: &TestServer) -> App {
    ts.app.scoped(Tenant::Unset)
}

fn now() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after the epoch")
            .as_millis(),
    )
    .expect("a time")
}

/// A rule that comments on a card whose deadline is reached.
fn late() -> Value {
    json!({
        "name": "Late",
        "trigger": {"type": "dueReached"},
        "actions": [{"type": "addComment", "text": "Late."}],
    })
}

/// A board of another organization, of the member of its workspace who administers it,
/// with the rule [`late`] and a card due on `day`: the card's identifier.
async fn theirs_due(ts: &TestServer, day: &str) -> String {
    let workspace = Workspace {
        id: new_id(),
        title: "theirs".to_owned(),
        ..Workspace::default()
    };
    let store = ts.app.store();
    let org_id = store
        .create_organization("another", &workspace)
        .await
        .expect("a second organization is made");
    let theirs = store.for_org(&org_id).expect("an identifier");
    let mut owner = User {
        id: new_id(),
        username: "owner.elsewhere".to_owned(),
        email: "owner.elsewhere@sample.com".to_owned(),
        ..User::default()
    };
    // Made in the one workspace of their organization, where they work.
    theirs.create_user(&mut owner).await.expect("their user");
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace.id.clone(),
        visibility: ContainerVisibility::Open,
        title: "theirs".to_owned(),
        card_properties: vec![CardPropertyDefinition::new(
            "due",
            "Due",
            PropertyType::Date,
        )],
        due_date_property_id: Some("due".to_owned()),
        ..Container::default()
    };
    theirs
        .insert_container_with_admin(&mut board, &owner.id)
        .await
        .expect("their board");
    let settings: AutomationSettings = serde_json::from_value(late()).expect("settings");
    theirs
        .create_board_automation(&board.id, &new_id(), &settings, &owner.id)
        .await
        .expect("their rule");
    let mut card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Theirs".to_owned(),
        fields: serde_json::from_value(json!({"properties": {"due": {"from": day}}}))
            .expect("fields"),
        ..Block::default()
    };
    theirs
        .insert_block(&mut card, &owner.id)
        .await
        .expect("their card");
    card.id
}

/// A board of the test's workspace with the rule [`late`] and a card due yesterday, and
/// such a card of another organization: the cards' identifiers and the time of a sweep
/// that reaches both.
async fn both_due(ts: &TestServer) -> (String, String, i64) {
    let now = now();
    let yesterday = utc_date(now - 24 * 60 * 60 * 1000).expect("a day");
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "open",
                "title": "Deadlines",
                "cardProperties": [{"id": "due", "name": "Due", "type": "date", "options": []}],
            }),
        )
        .await
        .created_json();
    let rules = format!("{TEST_WS}/boards/{}/automations", board.id);
    ts.client.post(&rules, &late()).await.check_created();
    let ours: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "Ours", "properties": {"due": {"from": yesterday}}}),
        )
        .await
        .created_json();
    let ours = ours["id"].as_str().expect("an id").to_owned();
    let theirs = theirs_due(ts, &yesterday).await;
    (ours, theirs, now)
}

#[tokio::test]
async fn a_deadline_the_rules_settle_is_told_in_its_organization_alone() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let (ours, theirs, now) = both_due(&ts).await;
    let me = ts.client.me().await;
    let mut socket = WorkspaceSocket::subscribe(&ts, &ts.client, TEST_WORKSPACE_ID, &me.id).await;
    socket.drain().await;

    let changed = upkeep(&ts).fire_due_automations(now).await.expect("swept");
    assert_eq!(changed, 2, "a card of each organization");
    let mut told = Vec::new();
    for _ in 0..10 {
        told.extend(socket.drain().await);
        if told
            .iter()
            .any(|message| message["block"]["parentId"] == json!(ours))
        {
            break;
        }
    }
    let comment = told.iter().find(|message| {
        message["type"] == json!("blockChanged")
            && message["block"]["type"] == json!("comment")
            && message["block"]["parentId"] == json!(ours)
    });
    assert!(comment.is_some(), "the rule's comment is told: {told:?}");
    let heard = serde_json::to_string(&told).expect("JSON");
    assert!(!heard.contains(&theirs), "nothing of theirs: {heard}");
    ts.teardown().await;
}

/// An organization's webhooks hear of what the rules of a deadline wrote in its
/// organization, and nothing of another organization's deadlines.
#[tokio::test]
async fn a_deadline_the_rules_settle_is_posted_to_the_webhooks() {
    let sink = WebhookSink::start().await;
    let ts = Setup::local_mode()
        .configure(with_webhooks)
        .start()
        .await
        .init_basic()
        .await;
    hear_everything(&ts, &sink.url).await;
    let (ours, theirs, now) = both_due(&ts).await;
    deliver(&ts).await;
    sink.clear();

    assert_eq!(
        upkeep(&ts).fire_due_automations(now).await.expect("swept"),
        2
    );
    deliver(&ts).await;
    let comments: Vec<String> = sink
        .heard()
        .into_iter()
        .filter(|heard| heard.kind() == "comment.added")
        .filter_map(|heard| heard.body()["data"]["cardId"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(comments, [ours]);
    let heard = serde_json::to_string(
        &sink
            .heard()
            .iter()
            .map(crate::webhook_sink::Heard::body)
            .collect::<Vec<_>>(),
    )
    .expect("JSON");
    assert!(!heard.contains(&theirs), "nothing of theirs: {heard}");
    ts.teardown().await;
}
