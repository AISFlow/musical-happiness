//! An organization's webhook endpoint hears of its own organization's boards alone,
//! each event naming its own board; a public link of a second organization still
//! follows its card.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::media::Scene;
use axum::Router;
use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_model::{Block, BlockType, OrgRole, WebhookEvent, WebhookPayload, new_id};
use fvoci_server::app::ChangeNotification;
use fvoci_server::auth::sealed::SecretKey;
use fvoci_server::config::Configuration;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

/// The title of the cards, which no post tells.
const TITLE: &str = "A card title no receiver is told";

/// A key to seal the secrets with, and leave to post to a loopback receiver.
fn with_webhooks(config: &mut Configuration) {
    use base64::Engine as _;
    config.secret_key = Some(
        SecretKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([7_u8; 32]))
            .expect("a key"),
    );
    config.webhooks.webhook_allow_private_addresses = true;
}

/// One post a receiver heard: the event it is, and its body as it was sent.
#[derive(Debug, Clone)]
struct Heard {
    event: WebhookEvent,
    raw: String,
}

/// A receiver on a loopback port: where it listens, and the bodies of the posts it
/// heard, as they came, whatever they are: the test reads them ([`read`]).
async fn receiver() -> (String, Arc<Mutex<Vec<Vec<u8>>>>) {
    let heard: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let router = Router::new().route(
        "/hook",
        axum::routing::post({
            let heard = Arc::clone(&heard);
            move |body: axum::body::Bytes| async move {
                heard.lock().expect("the receiver").push(body.to_vec());
                axum::http::StatusCode::NO_CONTENT
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("a receiver's port");
    let address = listener.local_addr().expect("its address");
    tokio::spawn(async move { axum::serve(listener, router).await });
    (format!("http://{address}/hook"), heard)
}

/// The posts a receiver heard, each read as an event: one that is no event fails the
/// test, as a post of every kind is looked at.
fn read(bodies: &Mutex<Vec<Vec<u8>>>) -> Vec<Heard> {
    let bodies = bodies.lock().expect("the receiver").clone();
    bodies
        .into_iter()
        .map(|body| {
            let raw = String::from_utf8(body).expect("text");
            let event = serde_json::from_str(&raw).expect("a post is an event");
            Heard { event, raw }
        })
        .collect()
}

#[tokio::test]
async fn an_endpoint_hears_of_its_own_organizations_boards_alone() {
    let scene = Scene::new(Some(with_webhooks)).await;
    let workspaces: Vec<Value> = scene.ts.client.get("/users/me/workspaces").await.ok_json();
    let a_org = workspaces
        .iter()
        .find(|workspace| workspace["id"] == scene.a.workspace_id.as_str())
        .and_then(|workspace| workspace["orgId"].as_str())
        .expect("the first organization")
        .to_owned();
    // The same person administers the second organization too.
    scene
        .b_app
        .store()
        .execute_unchecked(&format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{}', '{}', '{}', now()) \
             ON CONFLICT (org_id, user_id) DO UPDATE SET role = excluded.role",
            scene.b_org,
            scene.user,
            OrgRole::Admin.as_str()
        ))
        .await
        .expect("an administrator of the second organization");
    let mut heard = Vec::new();
    for org in [&a_org, &scene.b_org] {
        let (url, bodies) = receiver().await;
        scene
            .ts
            .client
            .post(
                &format!("/org/{org}/webhooks"),
                &json!({"url": url, "events": ["card.created"]}),
            )
            .await
            .check_created();
        heard.push(bodies);
    }
    for (app, board) in [(&scene.ts.app, &scene.a), (&scene.b_app, &scene.b)] {
        let mut block = Block {
            id: new_id(),
            container_id: board.id.clone(),
            block_type: BlockType::Card,
            title: TITLE.to_owned(),
            ..Block::default()
        };
        app.insert_block_unchecked(&mut block, &scene.user, ChangeNotification::Suppress)
            .await
            .expect("an authorized scoped change");
    }
    let finished = scene.ts.app.finish_background(Duration::from_secs(5)).await;
    assert!(finished, "the writes in the background are done");
    assert!(
        fvoci_server::app::tend_webhooks(&scene.ts.app).await,
        "the webhook job did all its work"
    );
    for ((bodies, org), board) in heard
        .iter()
        .zip([&a_org, &scene.b_org])
        .zip([&scene.a, &scene.b])
    {
        let bodies = read(bodies);
        let boards: BTreeSet<&str> = bodies
            .iter()
            .map(|heard| match &heard.event.payload {
                WebhookPayload::CardCreated(card) => card.board_id.as_str(),
                other => panic!("only card.created: {other:?}"),
            })
            .collect();
        assert_eq!(boards, BTreeSet::from([board.id.as_str()]), "{bodies:?}");
        assert!(
            bodies
                .iter()
                .all(|heard| heard.event.organization_id == org.as_str()),
            "{bodies:?}"
        );
        for heard in &bodies {
            assert!(
                !heard.raw.contains(TITLE),
                "identifiers alone: {}",
                heard.raw
            );
        }
    }
    scene.ts.teardown().await;
}

#[tokio::test]
async fn a_second_orgs_read_token_can_subscribe_to_its_card_updates() {
    let (ts, app, user, board, card) = {
        let scene = Scene::new(None).await;
        (scene.ts, scene.b_app, scene.user, scene.b, scene.card_b)
    };
    let token = app
        .set_public_link(&board.id, fvoci_model::PublicLinkChange::On, &user)
        .await
        .expect("B is shared")
        .token;
    ts.anonymous()
        .get(&format!("/shared/{}?readToken={token}", board.id))
        .await
        .check_ok();
    let mut socket = ts.anonymous().as_browser().connect_websocket().await;
    socket
        .send(Message::Text(
            serde_json::json!({
                "type": "subscribeBlocks", "workspaceId": board.workspace_id,
                "blockIds": [card.id], "readToken": token
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("B's card subscription is sent");
    // The subscription is registered before the change it is to be told of.
    super::common::carried_out(app.ws(), &mut socket).await;
    app.ws()
        .broadcast_block_change(&board.workspace_id, &card)
        .await;
    let update = tokio::time::timeout(Duration::from_millis(500), async {
        while let Some(message) = socket.next().await {
            if let Ok(Message::Text(text)) = message {
                let value: Value = serde_json::from_str(&text).expect("a JSON update");
                if value["block"]["id"] == card.id {
                    return Some(value);
                }
            }
        }
        None
    })
    .await
    .ok()
    .flatten();
    let _ = socket.close(None).await;
    ts.teardown().await;
    assert!(
        update.is_some(),
        "B's valid public link loads over HTTP but its websocket subscription receives no update"
    );
    assert_eq!(
        update.expect("the update was checked")["block"]["createdBy"],
        "",
        "the public update hides people"
    );
}
