//! The webhooks of an organization: an event is noted in the transaction of its write
//! and goes with it; a claim holds its row for a lease, and one never settled comes
//! back under the same event; failures are retried, then failed for good; an endpoint
//! that keeps failing is turned off and its administrators noted to be told; an
//! account's own space has no endpoint; nothing crosses from one organization to
//! another.

use fvoci_model::{
    Block, BlockType, Container, ContainerVisibility, OrgRole, WebhookDeliveryError,
    WebhookEventType, WebhookPayload, new_id,
};
use fvoci_store::{
    Attempt, ClaimedDelivery, DeliveryLimits, EndpointMade, NewEndpointRow, Settled, Store,
};

use crate::common::{self, TestStore};

const T0: i64 = 1_800_000_000_000;

/// An administrator of the test's organization.
async fn admin(test: &TestStore, username: &str) -> String {
    let user_id = common::user(test, username).await;
    test.execute_unchecked(&format!(
        "UPDATE organization_members SET role = '{}' WHERE user_id = '{user_id}'",
        OrgRole::Admin.as_str()
    ))
    .await
    .expect("the user administers the organization");
    user_id
}

/// Registers an endpoint of `store`'s organization hearing of `events`.
async fn endpoint(store: &Store, actor: &str, events: &[WebhookEventType]) -> String {
    let id = new_id();
    let made = store
        .create_webhook_endpoint(
            NewEndpointRow {
                id: &id,
                workspace_id: None,
                url: "https://hooks.example.com/in",
                description: "",
                events,
                secret_sealed: "sealed",
            },
            actor,
        )
        .await
        .expect("registered");
    assert!(matches!(made, EndpointMade::Made(_)), "{made:?}");
    id
}

async fn board(store: &Store, workspace_id: &str, actor: &str) -> String {
    common::works_in(store, workspace_id, actor).await;
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Open,
        title: "board".to_owned(),
        ..Container::default()
    };
    store
        .insert_container(&mut board, actor)
        .await
        .expect("the board is stored");
    board.id
}

fn card(board_id: &str, title: &str) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: title.to_owned(),
        ..Block::default()
    }
}

async fn rows(store: &Store) -> i64 {
    store
        .system()
        .count_rows("webhook_deliveries")
        .await
        .expect("counted")
}

const LIMITS: DeliveryLimits = DeliveryLimits {
    max_attempts: 3,
    disable_after: 4,
};

fn failed(at: i64) -> Attempt {
    Attempt {
        at,
        latency_ms: 5,
        status: Some(500),
        error: Some(WebhookDeliveryError::Status),
    }
}

async fn claim(store: &Store, now: i64) -> Vec<ClaimedDelivery> {
    store
        .system()
        .claim_webhook_deliveries(now, now + 60_000, 10)
        .await
        .expect("claimed")
}

#[tokio::test]
async fn an_event_is_noted_with_its_write_and_goes_with_it() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;

    let mut made = card(&board_id, "Secret title");
    test.insert_block(&mut made, &alice).await.expect("stored");
    assert_eq!(rows(&test).await, 1);

    // The first card is written and noted before the second is refused, for a parent
    // that is not there: neither stays.
    let mut both = [card(&board_id, "one"), card(&board_id, "two")];
    both[1].parent_id = new_id();
    assert!(test.insert_blocks(&mut both, &alice).await.is_err());
    assert_eq!(rows(&test).await, 1, "the rolled back write left nothing");

    let claimed = claim(&test, T0 * 2).await;
    assert_eq!(claimed.len(), 1);
    let event = &claimed[0].event;
    assert_eq!(event.organization_id, test.org_id);
    assert_eq!(event.actor_id.as_deref(), Some(alice.as_str()));
    let WebhookPayload::CardCreated(told) = &event.payload else {
        panic!("{event:?}");
    };
    assert_eq!(
        (told.board_id.as_str(), told.card_id.as_str()),
        (board_id.as_str(), made.id.as_str())
    );
    let body = serde_json::to_string(event).expect("JSON");
    assert!(!body.contains("Secret title"), "identifiers alone: {body}");
}

#[tokio::test]
async fn a_claim_never_settled_comes_back_under_the_same_event() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    test.insert_block(&mut card(&board_id, "c"), &alice)
        .await
        .expect("stored");

    let now = T0 * 2;
    let first = test
        .system()
        .claim_webhook_deliveries(now, now + 1000, 10)
        .await
        .expect("claimed");
    assert_eq!(first.len(), 1);
    assert!(
        claim(&test, now + 500).await.is_empty(),
        "held by its lease"
    );
    // The server that claimed it stopped: past the lease it is due again.
    let again = claim(&test, now + 2000).await;
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].event.id, first[0].event.id, "the same event");
    assert_eq!(again[0].attempt, 2);
    // The first claim settles nothing: it is not the latest attempt.
    let late = test
        .system()
        .settle_webhook_delivery(&first[0], failed(now + 2500), now + 9000, LIMITS)
        .await
        .expect("asked");
    assert_eq!(late, Settled::Stale);
}

#[tokio::test]
async fn failures_are_retried_then_failed_and_a_failing_endpoint_is_turned_off() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    for title in ["a", "b"] {
        test.insert_block(&mut card(&board_id, title), &alice)
            .await
            .expect("stored");
    }
    let mut now = T0 * 2;
    let mut outcomes = Vec::new();
    // Two events, three attempts each: the fourth failure in a row turns it off.
    for _ in 0..3 {
        for claimed in claim(&test, now).await {
            let settled = test
                .system()
                .settle_webhook_delivery(&claimed, failed(now), now + 1000, LIMITS)
                .await
                .expect("settled");
            outcomes.push(settled);
        }
        now += 2000;
    }
    assert_eq!(
        outcomes,
        [
            Settled::Done,
            Settled::Done,
            Settled::Done,
            Settled::EndpointDisabled
        ]
    );
    let endpoint = test
        .webhook_endpoint(&endpoint_id)
        .await
        .expect("read")
        .expect("there");
    assert!(!endpoint.enabled);
    assert_eq!(endpoint.failures, 4);
    let told = test
        .texts_unchecked(&format!(
            "SELECT CAST(recipient_id AS TEXT) FROM notification_outbox \
             WHERE kind = 'webhook_disabled' AND block_id = '{endpoint_id}'"
        ))
        .await
        .expect("read");
    assert_eq!(
        told,
        std::slice::from_ref(&alice),
        "its administrator is to be told"
    );
    assert!(
        claim(&test, now + 10_000_000).await.is_empty(),
        "nothing is posted to it"
    );
    let states = test
        .texts_unchecked("SELECT state FROM webhook_deliveries ORDER BY state")
        .await
        .expect("read");
    assert_eq!(states, ["pending", "pending"], "kept until it is on again");
    // The log tells how the latest attempt went.
    let paging = fvoci_store::Paging {
        page: 0,
        per_page: std::num::NonZeroU32::new(10).expect("ten"),
    };
    let log = test
        .webhook_deliveries(&endpoint_id, paging)
        .await
        .expect("the log");
    assert_eq!(log.len(), 2);
    for delivery in &log {
        assert_eq!(delivery.state, fvoci_model::WebhookDeliveryState::Pending);
        assert_eq!(delivery.attempts, 2, "{delivery:?}");
        assert_eq!(delivery.last_status, Some(500));
        assert_eq!(delivery.last_latency_ms, Some(5));
        assert_eq!(delivery.last_error, Some(WebhookDeliveryError::Status));
        assert!(delivery.next_attempt_at.is_some(), "{delivery:?}");
    }

    // Turned on again, with its failures forgotten, what it was owed is posted.
    let change = fvoci_store::EndpointChange {
        enabled: Some(true),
        ..fvoci_store::EndpointChange::default()
    };
    test.change_webhook_endpoint(&endpoint_id, change, &alice)
        .await
        .expect("changed");
    let claimed = claim(&test, now + 10_000_000).await;
    assert_eq!(claimed.len(), 2);
    for claimed in claimed {
        let at = now + 10_000_000;
        let settled = test
            .system()
            .settle_webhook_delivery(&claimed, failed(at), at, LIMITS)
            .await
            .expect("settled");
        assert_eq!(settled, Settled::Done);
    }
    let states = test
        .texts_unchecked("SELECT state FROM webhook_deliveries ORDER BY state")
        .await
        .expect("read");
    assert_eq!(states, ["failed", "failed"], "past the most attempts");
}

#[tokio::test]
async fn a_change_noted_twice_before_it_is_tried_is_one() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &[WebhookEventType::CardUpdated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut made = card(&board_id, "a");
    test.insert_block(&mut made, &alice).await.expect("stored");
    for title in ["b", "c"] {
        made.title = title.to_owned();
        test.insert_block(&mut made, &alice).await.expect("changed");
    }
    assert_eq!(rows(&test).await, 1);
}

#[tokio::test]
async fn nothing_crosses_organizations_and_an_own_space_has_no_endpoint() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &fvoci_model::WebhookEventType::ALL).await;

    let (other_org, other_workspace) = common::organization(&test.system(), "other").await;
    let other = test.for_org(&other_org).expect("a handle");
    let bob = common::user(&other, "bob").await;
    let other_board = board(&other, &other_workspace, &bob).await;
    other
        .insert_block(&mut card(&other_board, "x"), &bob)
        .await
        .expect("stored");
    assert_eq!(
        rows(&test).await,
        0,
        "the other organization has no endpoint"
    );

    let own_org = test
        .system()
        .texts_unchecked(&format!(
            "SELECT CAST(id AS TEXT) FROM organizations WHERE owner_id = '{alice}'"
        ))
        .await
        .expect("her own space")[0]
        .clone();
    let refused = test
        .system()
        .execute_unchecked(&format!(
            "INSERT INTO webhook_endpoints (id, org_id, url, events, secret_sealed, \
             created_at, updated_at, secret_rotated_at) VALUES ('{}', '{own_org}', \
             'https://hooks.example.com/in', '[\"card.created\"]', 's', now(), now(), now())",
            new_id()
        ))
        .await;
    assert!(refused.is_err(), "an own space has no endpoint");
}
