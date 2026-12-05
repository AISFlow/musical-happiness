//! The events of an organization that are not of a card's write: somebody joining it
//! and leaving it, and a card sent through a board's public form. Each is posted to an
//! endpoint of the whole organization by identifiers alone, and an endpoint of one
//! workspace hears of no member, nor of another workspace's cards.

use fvoci_model::{ContainerVisibility, OrgRole, WebhookEvent, WebhookPayload};
use serde_json::{Value, json};

use crate::board_forms::{agreed, select, settings};
use crate::common::{ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::oidc::org_of;
use crate::webhook_sink::{EVERY_EVENT, Heard, WebhookSink, deliver, register, with_webhooks};

/// What the form's card is called: the board's to read, and in no post.
const ANSWER: &str = "A title only the board may read";

/// A server that registers webhooks and takes cards through public forms.
fn with_webhooks_and_forms(config: &mut fvoci_server::config::Configuration) {
    with_webhooks(config);
    config.allow_public_links = true;
}

/// The token of a form, its settings the fixture's of `board_forms`, on a new open
/// board of the root workspace that has the properties they name.
async fn a_public_form(ts: &TestServer) -> (String, String) {
    let boards = format!("/w/{ROOT_WORKSPACE_ID}/boards");
    let board: Value = ts
        .client
        .post(
            &boards,
            &json!({
                "workspaceId": ROOT_WORKSPACE_ID,
                "visibility": "open",
                "title": "Board of the form",
                "cardProperties": [
                    select("kind", &["bug", "idea"]),
                    {"id": "steps", "name": "Steps", "type": "text", "options": []},
                    {"id": "urgent", "name": "Urgent", "type": "checkbox", "options": []},
                    {"id": "mail", "name": "Mail", "type": "email", "options": []},
                    select("source", &["web-intake", "paper"]),
                    select("cohort", &["group-a", "group-b"]),
                ],
            }),
        )
        .await
        .created_json();
    let board_id = board["id"].as_str().expect("a board").to_owned();
    let form: Value = ts
        .client
        .post(&format!("{boards}/{board_id}/forms"), &settings())
        .await
        .created_json();
    (
        board_id,
        form["token"].as_str().expect("a token").to_owned(),
    )
}

/// What `sink` heard of `kind`, as events.
fn of_kind(heard: &[Heard], kind: &str) -> Vec<WebhookEvent> {
    heard
        .iter()
        .filter(|one| one.kind() == kind)
        .map(Heard::event)
        .collect()
}

/// How many of `heard` are of the workspace `workspace_id`.
fn of_workspace(heard: &[Heard], workspace_id: &str) -> usize {
    heard
        .iter()
        .filter(|one| one.event().workspace_id.as_deref() == Some(workspace_id))
        .count()
}

#[tokio::test]
async fn who_joins_and_leaves_and_what_a_form_sends_are_posted_by_identifier() {
    let ts = Setup::native()
        .configure(with_webhooks_and_forms)
        .start()
        .await
        .init_basic()
        .await;
    let org = org_of(&ts).await;
    let everything = WebhookSink::start().await;
    register(&ts.client, &org, &everything.url, &EVERY_EVENT, None).await;
    let of_a_workspace = WebhookSink::start().await;
    let workspace_events = ["card.created", "form.submitted"];
    register(
        &ts.client,
        &org,
        &of_a_workspace.url,
        &workspace_events,
        Some(ROOT_WORKSPACE_ID),
    )
    .await;

    let newcomer = ts
        .register_and_login("newcomer", "newcomer@example.com", "a-long-password-1")
        .await;
    let newcomer_id = newcomer.me().await.id;
    newcomer
        .post(&format!("/org/{org}/leave"), &json!({}))
        .await
        .check_no_content();
    let (board_id, token) = a_public_form(&ts).await;
    ts.anonymous()
        .post(
            &format!("/forms/{token}/submit"),
            &json!({
                "title": ANSWER,
                "values": {"kind": "idea"},
                "consentAccepted": true,
                "consentDigest": agreed(),
            }),
        )
        .await
        .check_ok();
    // A card of another workspace, which the root workspace's endpoint does not hear of.
    let elsewhere = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    ts.client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", elsewhere.id),
            &json!({"title": "elsewhere"}),
        )
        .await
        .check_created();
    deliver(&ts).await;

    let heard = everything.heard();
    let joined = of_kind(&heard, "member.joined");
    assert_eq!(joined.len(), 1, "{heard:?}");
    assert_eq!(joined[0].organization_id, org);
    assert_eq!(joined[0].workspace_id, None, "{:?}", joined[0]);
    let WebhookPayload::MemberJoined(member) = &joined[0].payload else {
        panic!("{:?}", joined[0]);
    };
    assert_eq!(
        (member.user_id.as_str(), member.role),
        (newcomer_id.as_str(), Some(OrgRole::Member))
    );
    let left = of_kind(&heard, "member.left");
    assert_eq!(left.len(), 1, "{heard:?}");
    let WebhookPayload::MemberLeft(member) = &left[0].payload else {
        panic!("{:?}", left[0]);
    };
    assert_eq!(member.user_id, newcomer_id);
    let sent = of_kind(&heard, "form.submitted");
    assert_eq!(sent.len(), 1, "{heard:?}");
    let WebhookPayload::FormSubmitted(form) = &sent[0].payload else {
        panic!("{:?}", sent[0]);
    };
    assert_eq!(form.board_id, board_id);
    assert!(
        !form.card_id.is_empty() && !form.form_id.is_empty(),
        "{form:?}"
    );
    assert_eq!(sent[0].actor_id, None, "sent by nobody it names");
    assert_eq!(of_workspace(&heard, TEST_WORKSPACE_ID), 1, "{heard:?}");
    for one in &heard {
        let text = String::from_utf8_lossy(&one.raw);
        assert!(!text.contains(ANSWER), "identifiers alone: {text}");
        assert!(!text.contains("newcomer@example.com"), "{text}");
    }

    // The workspace's endpoint hears of the form's card, and of no member, nor of the
    // other workspace's card.
    let in_workspace: Vec<String> = of_a_workspace.heard().iter().map(Heard::kind).collect();
    assert_eq!(of_workspace(&of_a_workspace.heard(), TEST_WORKSPACE_ID), 0);
    assert!(
        in_workspace.contains(&"form.submitted".to_owned()),
        "{in_workspace:?}"
    );
    assert!(
        in_workspace.iter().all(|kind| !kind.starts_with("member.")),
        "{in_workspace:?}"
    );
    ts.teardown().await;
}
