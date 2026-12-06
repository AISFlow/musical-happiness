//! Cross-organization boundary guarantees for OIDC verified domains and Slack/Discord
//! webhook presets: one organization's administrator cannot read, verify, or delete
//! another organization's verified domains, cannot hijack an already-verified domain,
//! and Slack/Discord webhook presets deliver only their own organization's IDs.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use fvoci_model::{Block, BlockType, OrgRole, new_id};
use fvoci_server::app::ChangeNotification;
use fvoci_server::auth::sealed::SecretKey;
use fvoci_server::config::Configuration;
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::media::Scene;

const SECRET_TITLE: &str = "Cross-org secret card title 27C";

fn with_webhooks(config: &mut Configuration) {
    use base64::Engine as _;
    config.secret_key = Some(
        SecretKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([9_u8; 32]))
            .expect("a key"),
    );
    config.webhooks.webhook_allow_private_addresses = true;
}

async fn start_receiver() -> (String, Arc<Mutex<Vec<String>>>) {
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let router = Router::new().route(
        "/hook",
        axum::routing::post({
            let heard = Arc::clone(&heard);
            move |body: axum::body::Bytes| async move {
                heard
                    .lock()
                    .expect("receiver lock")
                    .push(String::from_utf8_lossy(&body).into_owned());
                axum::http::StatusCode::NO_CONTENT
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind receiver");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, router).await });
    (format!("http://{addr}/hook"), heard)
}

async fn verify_domain_isolation(scene: &Scene, alpha_org: &str) {
    let claimed: Value = scene
        .ts
        .client
        .post(
            &format!("/org/{alpha_org}/oidc/domains"),
            &json!({"domain": "boundary.example"}),
        )
        .await
        .created_json();
    let domain_id = claimed["id"].as_str().expect("domain id");
    let token = claimed["verificationToken"]
        .as_str()
        .expect("verification token")
        .to_owned();
    scene
        .ts
        .app
        .set_dns_txt_records("_fvoci-sso.boundary.example", vec![token]);
    scene
        .ts
        .client
        .post(
            &format!("/org/{alpha_org}/oidc/domains/{domain_id}/verify"),
            &json!({"method": "dns_txt"}),
        )
        .await
        .check_ok();

    scene
        .ts
        .client2
        .get(&format!("/org/{alpha_org}/oidc/domains"))
        .await
        .check_not_found();
    scene
        .ts
        .client2
        .delete(&format!("/org/{}/oidc/domains/{domain_id}", scene.b_org))
        .await
        .check_not_found();
    let hijack = scene
        .ts
        .client2
        .post(
            &format!("/org/{}/oidc/domains", scene.b_org),
            &json!({"domain": "boundary.example"}),
        )
        .await;
    assert_eq!(hijack.status, StatusCode::CONFLICT, "hijack refused");
    assert_eq!(
        hijack.value()["reason"],
        json!("domain_claimed"),
        "hijack reason"
    );
}

async fn verify_formatted_webhook_isolation(scene: &Scene, alpha_org: &str, beta_user: &str) {
    let (slack_url, slack_heard) = start_receiver().await;
    let (discord_url, discord_heard) = start_receiver().await;
    scene
        .ts
        .client
        .post(
            &format!("/org/{alpha_org}/webhooks"),
            &json!({"url": slack_url, "events": ["card.created"], "payloadFormat": "slack"}),
        )
        .await
        .check_created();
    scene
        .ts
        .client2
        .post(
            &format!("/org/{}/webhooks", scene.b_org),
            &json!({"url": discord_url, "events": ["card.created"], "payloadFormat": "discord"}),
        )
        .await
        .check_created();

    for (app, board, actor) in [
        (&scene.ts.app, &scene.a, &scene.user),
        (&scene.b_app, &scene.b, &beta_user.to_owned()),
    ] {
        let mut card = Block {
            id: new_id(),
            container_id: board.id.clone(),
            block_type: BlockType::Card,
            title: SECRET_TITLE.to_owned(),
            ..Block::default()
        };
        app.insert_block_unchecked(&mut card, actor, ChangeNotification::Suppress)
            .await
            .expect("insert card");
    }
    assert!(
        scene.ts.app.finish_background(Duration::from_secs(5)).await,
        "background writes finished"
    );
    assert!(
        fvoci_server::app::tend_webhooks(&scene.ts.app).await,
        "webhook drain completed"
    );

    let slack_bodies = slack_heard.lock().expect("slack lock").clone();
    let discord_bodies = discord_heard.lock().expect("discord lock").clone();
    assert_eq!(slack_bodies.len(), 1, "slack got one event");
    assert_eq!(discord_bodies.len(), 1, "discord got one event");
    assert!(
        slack_bodies[0].contains(&scene.a.id) && !slack_bodies[0].contains(&scene.b.id),
        "slack isolated to org a"
    );
    assert!(!slack_bodies[0].contains(SECRET_TITLE), "slack omits title");
    assert!(
        discord_bodies[0].contains(&scene.b.id) && !discord_bodies[0].contains(&scene.a.id),
        "discord isolated to org b"
    );
    assert!(
        !discord_bodies[0].contains(SECRET_TITLE),
        "discord omits title"
    );
}

#[tokio::test]
async fn verified_domains_and_formatted_webhooks_do_not_cross_organization_boundaries() {
    let scene = Scene::new(Some(with_webhooks)).await;
    scene.ts.app.enable_mock_dns_txt();
    let workspaces: Vec<Value> = scene.ts.client.get("/users/me/workspaces").await.ok_json();
    let alpha_org = workspaces
        .iter()
        .find(|w| w["id"] == scene.a.workspace_id.as_str())
        .and_then(|w| w["orgId"].as_str())
        .expect("org a")
        .to_owned();
    let beta_user = scene.ts.client2.me().await.id;
    scene
        .b_app
        .store()
        .execute_unchecked(&format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{}', '{beta_user}', '{}', now()) \
             ON CONFLICT (org_id, user_id) DO UPDATE SET role = excluded.role",
            scene.b_org,
            OrgRole::Admin.as_str()
        ))
        .await
        .expect("client2 administers org b");

    verify_domain_isolation(&scene, &alpha_org).await;
    verify_formatted_webhook_isolation(&scene, &alpha_org, &beta_user).await;
    scene.ts.teardown().await;
}
