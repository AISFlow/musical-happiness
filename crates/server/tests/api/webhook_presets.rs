//! API integration tests for Slack Block Kit and Discord Embed organization webhook
//! payload presets: registration/patching/validation, signed deliveries for card,
//! automation, comment, and test events, secret rotation dual-signatures, zero content
//! leakage, and SSRF refusal.

use aws_lc_rs::hmac;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::oidc::org_of;
use crate::webhook_sink::{Heard, WebhookSink, deliver, with_webhooks};

const SECRET_BOARD: &str = "SECRET-BOARD-TITLE-27C";
const SECRET_CARD: &str = "SECRET-CARD-TITLE-27C";
const SECRET_COMMENT: &str = "SECRET-COMMENT-BODY-27C";

fn verify_hmac(heard: &Heard, secret: &str) -> bool {
    let header = heard
        .headers
        .get("fvoci-signature")
        .and_then(|v| v.to_str().ok())
        .expect("fvoci-signature header");
    let t = header
        .strip_prefix("t=")
        .and_then(|rest| rest.split(',').next())
        .expect("timestamp prefix");
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mut signed = format!("{t}.").into_bytes();
    signed.extend_from_slice(&heard.raw);
    header.split(",v1=").skip(1).any(|hex| {
        (0..hex.len())
            .step_by(2)
            .map(|i| {
                hex.get(i..i + 2)
                    .and_then(|b| u8::from_str_radix(b, 16).ok())
            })
            .collect::<Option<Vec<u8>>>()
            .is_some_and(|tag| hmac::verify(&key, &signed, &tag).is_ok())
    })
}

async fn register_preset(
    client: &Client,
    base: &str,
    url: &str,
    format: Option<&str>,
) -> (String, String) {
    let mut body = json!({
        "url": url,
        "events": ["card.created", "card.updated", "comment.added"],
    });
    if let Some(format) = format {
        body["payloadFormat"] = json!(format);
    }
    let made: Value = client.post(base, &body).await.created_json();
    assert_eq!(
        made["endpoint"]["payloadFormat"],
        json!(format.unwrap_or("fvoci")),
        "stored payload format matches request"
    );
    (
        made["endpoint"]["id"].as_str().expect("id").to_owned(),
        made["secret"].as_str().expect("secret").to_owned(),
    )
}

async fn trigger_board_events(client: &Client) -> (String, String) {
    let board: Value = client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "open",
                "title": SECRET_BOARD,
                "cardProperties": [{
                    "id": "status",
                    "name": "Status",
                    "type": "select",
                    "options": [{"id": "triaged", "label": "Triaged", "color": "blue"}]
                }]
            }),
        )
        .await
        .created_json();
    let board_id = board["id"].as_str().expect("board id");
    client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/automations"),
            &json!({
                "name": "Auto triage",
                "enabled": true,
                "trigger": {"type": "cardCreated"},
                "conditions": [],
                "actions": [{
                    "type": "setProperty",
                    "propertyId": "status",
                    "value": {"kind": "option", "optionId": "triaged"}
                }]
            }),
        )
        .await
        .check_created();
    let card: Value = client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({"title": SECRET_CARD}),
        )
        .await
        .created_json();
    let card_id = card["id"].as_str().expect("card id").to_owned();
    let comment: Value = client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards/{card_id}/comments"),
            &json!({
                "body": {
                    "type": "doc",
                    "content": [{
                        "type": "paragraph",
                        "content": [{"type": "text", "text": SECRET_COMMENT}]
                    }]
                }
            }),
        )
        .await
        .created_json();
    let comment_id = comment["id"].as_str().expect("comment id").to_owned();
    (card_id, comment_id)
}

fn assert_no_secret_leaks(raw: &[u8]) {
    let text = String::from_utf8_lossy(raw);
    assert!(!text.contains(SECRET_BOARD), "board title leaked");
    assert!(!text.contains(SECRET_CARD), "card title leaked");
    assert!(!text.contains(SECRET_COMMENT), "comment body leaked");
}

fn assert_slack_posts(posts: &[Heard], secret: &str, comment_id: &str) {
    assert!(
        posts.len() >= 3,
        "expected >= 3 slack posts, got {}",
        posts.len()
    );
    for post in posts {
        assert!(verify_hmac(post, secret), "slack HMAC valid");
        assert!(
            post.headers.contains_key("fvoci-event-id"),
            "slack event id header"
        );
        assert_no_secret_leaks(&post.raw);
        let body: Value = serde_json::from_slice(&post.raw).expect("slack json");
        assert!(
            body["text"]
                .as_str()
                .is_some_and(|s| s.starts_with("[fvoci]")),
            "slack fallback text"
        );
        let blocks = body["blocks"].as_array().expect("slack blocks");
        assert_eq!(blocks.len(), 3, "header, section, context blocks");
        assert_eq!(
            (&blocks[0]["type"], &blocks[1]["type"], &blocks[2]["type"]),
            (&json!("header"), &json!("section"), &json!("context")),
            "slack block types"
        );
    }
    assert!(
        posts
            .iter()
            .any(|p| String::from_utf8_lossy(&p.raw).contains(comment_id)),
        "slack received comment.added event"
    );
}

fn assert_discord_posts(posts: &[Heard], secret: &str, card_id: &str) {
    assert!(
        posts.len() >= 3,
        "expected >= 3 discord posts, got {}",
        posts.len()
    );
    for post in posts {
        assert!(verify_hmac(post, secret), "discord HMAC valid");
        assert!(
            post.headers.contains_key("fvoci-event-id"),
            "discord event id header"
        );
        assert_no_secret_leaks(&post.raw);
        let body: Value = serde_json::from_slice(&post.raw).expect("discord json");
        assert_eq!(
            body["allowed_mentions"]["parse"],
            json!([]),
            "discord mentions disabled"
        );
        let embeds = body["embeds"].as_array().expect("discord embeds");
        assert_eq!(embeds.len(), 1, "one discord embed");
        assert!(
            embeds[0]["title"]
                .as_str()
                .is_some_and(|s| s.starts_with("fvoci:")),
            "discord embed title"
        );
        assert!(
            embeds[0]["timestamp"].is_string(),
            "discord embed timestamp"
        );
    }
    assert!(
        posts
            .iter()
            .any(|p| String::from_utf8_lossy(&p.raw).contains(card_id)),
        "discord received card event"
    );
}

#[tokio::test]
async fn slack_and_discord_presets_deliver_signed_formatted_events_without_content_leaks() {
    let th = Setup::local_mode()
        .configure(with_webhooks)
        .start()
        .await
        .init_basic()
        .await;
    let org = org_of(&th).await;
    let base = format!("/org/{org}/webhooks");

    let fvoci_sink = WebhookSink::start().await;
    let slack_sink = WebhookSink::start().await;
    let discord_sink = WebhookSink::start().await;

    for bad in [json!("teams"), Value::Null] {
        let resp = th
            .client
            .post(
                &base,
                &json!({"url": fvoci_sink.url, "events": ["card.created"], "payloadFormat": bad}),
            )
            .await;
        assert_eq!(resp.status, StatusCode::BAD_REQUEST, "{bad}");
    }

    register_preset(&th.client, &base, &fvoci_sink.url, None).await;
    let (slack_id, slack_secret) =
        register_preset(&th.client, &base, &slack_sink.url, Some("slack")).await;
    let (discord_id, discord_secret) =
        register_preset(&th.client, &base, &discord_sink.url, Some("discord")).await;

    let (card_id, comment_id) = trigger_board_events(&th.client).await;
    for id in [&slack_id, &discord_id] {
        th.client
            .post_empty(&format!("{base}/{id}/test"))
            .await
            .check_status(StatusCode::ACCEPTED);
    }
    deliver(&th).await;

    assert_slack_posts(&slack_sink.heard(), &slack_secret, &comment_id);
    assert_discord_posts(&discord_sink.heard(), &discord_secret, &card_id);

    slack_sink.clear();
    let patched: Value = th
        .client
        .patch(
            &format!("{base}/{slack_id}"),
            &json!({"payloadFormat": "discord"}),
        )
        .await
        .ok_json();
    assert_eq!(
        patched["payloadFormat"],
        json!("discord"),
        "patched format persisted"
    );
    let rotated: Value = th
        .client
        .post_empty(&format!("{base}/{slack_id}/rotate-secret"))
        .await
        .ok_json();
    let new_secret = rotated["secret"].as_str().expect("new secret");

    th.client
        .post_empty(&format!("{base}/{slack_id}/test"))
        .await
        .check_status(StatusCode::ACCEPTED);
    deliver(&th).await;

    let after = slack_sink.heard();
    assert_eq!(after.len(), 1, "one post after rotation");
    assert!(verify_hmac(&after[0], new_secret), "signed with new secret");
    assert!(
        verify_hmac(&after[0], &slack_secret),
        "signed with previous secret"
    );
    let body: Value = serde_json::from_slice(&after[0].raw).expect("discord json after patch");
    assert_eq!(
        body["embeds"][0]["title"],
        json!("fvoci: Webhook test"),
        "discord test embed"
    );
    th.teardown().await;
}

#[tokio::test]
async fn webhook_presets_still_enforce_ssrf_guard_on_private_addresses() {
    let th = Setup::local_mode()
        .configure(|config| {
            config.secret_key = Some(crate::oidc::secret_key());
            config.webhooks.webhook_allow_private_addresses = false;
        })
        .start()
        .await
        .init_basic()
        .await;
    let org = org_of(&th).await;
    for (format, url) in [
        ("slack", "https://127.0.0.1/services/T/B/X"),
        ("discord", "https://169.254.169.254/api/webhooks/1/2"),
    ] {
        let refused = th
            .client
            .post(
                &format!("/org/{org}/webhooks"),
                &json!({"url": url, "events": ["card.created"], "payloadFormat": format}),
            )
            .await;
        assert_eq!(
            refused.status,
            StatusCode::BAD_REQUEST,
            "private address refused for {format}"
        );
        assert_eq!(
            refused.value()["reason"],
            json!("webhook_url_refused"),
            "SSRF refusal reason for {format}"
        );
    }
    th.teardown().await;
}
