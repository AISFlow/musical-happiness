//! The sweep of deadlines through the server: what the rules of `dueReached` change is
//! told through the handle of the organization of its board, to the listeners of the
//! board's workspace alone, and to the operator's webhooks, as a person's write is.

use std::sync::OnceLock;
use std::time::Duration;

use fvoci_model::{
    AutomationSettings, Block, BlockType, CardPropertyDefinition, Container, ContainerVisibility,
    PropertyType, User, Workspace, new_id, utc_date,
};
use fvoci_server::app::App;
use fvoci_store::Tenant;
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};

/// Where the webhook of [`a_deadline_the_rules_settle_is_posted_to_the_webhooks`] is.
static WEBHOOK_URL: OnceLock<String> = OnceLock::new();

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

/// The webhooks hear of what the rules of a deadline wrote, in each organization, as
/// of a person's write: the handle that tells of it knows whose the board is.
#[tokio::test]
async fn a_deadline_the_rules_settle_is_posted_to_the_webhooks() {
    let (url, mut posted) = webhook_receiver().await;
    WEBHOOK_URL.set(url).expect("one test sets it");
    let ts = Setup::local_mode()
        .configure(|config| {
            config.block_change_webhooks = WEBHOOK_URL.get().into_iter().cloned().collect();
        })
        .start()
        .await
        .init_basic()
        .await;
    let (ours, theirs, now) = both_due(&ts).await;

    assert_eq!(
        upkeep(&ts).fire_due_automations(now).await.expect("swept"),
        2
    );
    let mut heard = Vec::new();
    while heard.len() < 2 {
        let Ok(Some(body)) = tokio::time::timeout(Duration::from_secs(10), posted.recv()).await
        else {
            panic!("both comments are posted: {heard:?}");
        };
        // The writes that made the boards and cards are posted too, before.
        let block: Value = serde_json::from_str(&body).expect("JSON");
        if block["type"] == json!("comment") {
            heard.push(block["parentId"].as_str().unwrap_or_default().to_owned());
        }
    }
    heard.sort();
    let mut both = vec![ours, theirs];
    both.sort();
    assert_eq!(heard, both);
    ts.teardown().await;
}

/// An HTTP server that passes on each body posted to it: its address, and the bodies.
async fn webhook_receiver() -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let (keep, posted) = tokio::sync::mpsc::unbounded_channel::<String>();
    let hook = axum::Router::new().route(
        "/hook",
        axum::routing::post(move |body: String| {
            let keep = keep.clone();
            async move {
                let _ = keep.send(body);
                axum::http::StatusCode::OK
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("a local port is free");
    let url = format!("http://{}/hook", listener.local_addr().expect("an address"));
    tokio::spawn(async move {
        axum::serve(listener, hook).await.expect("it serves");
    });
    (url, posted)
}
