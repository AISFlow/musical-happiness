//! An organization's webhook endpoint hears of its own organization's boards alone,
//! each event naming its own board; a public link of a second organization still
//! follows its card.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::media::Scene;
use axum::Router;
use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_model::{Block, BlockType, OrgRole, new_id};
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

/// A receiver on a loopback port: where it listens, and the bodies it heard.
async fn receiver() -> (String, Arc<Mutex<Vec<Value>>>) {
    let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
    let router = Router::new().route(
        "/hook",
        axum::routing::post({
            let heard = Arc::clone(&heard);
            move |axum::Json(body): axum::Json<Value>| async move {
                heard.lock().expect("the receiver").push(body);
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
    scene.ts.app.finish_background(Duration::from_secs(5)).await;
    fvoci_server::app::tend_webhooks(&scene.ts.app).await;
    for ((bodies, org), board) in heard
        .iter()
        .zip([&a_org, &scene.b_org])
        .zip([&scene.a, &scene.b])
    {
        let bodies = bodies.lock().expect("the receiver").clone();
        let boards: BTreeSet<&str> = bodies
            .iter()
            .filter_map(|body| body["data"]["boardId"].as_str())
            .collect();
        assert_eq!(boards, BTreeSet::from([board.id.as_str()]), "{bodies:?}");
        assert!(
            bodies
                .iter()
                .all(|body| body["organizationId"] == org.as_str()),
            "{bodies:?}"
        );
        let text = serde_json::to_string(&bodies).expect("JSON");
        assert!(!text.contains(TITLE), "identifiers alone: {text}");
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
