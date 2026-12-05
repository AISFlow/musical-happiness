//! The webhooks of an organization: an event is noted in the transaction of its write
//! and goes with it; a claim holds its row for a lease, and one never settled comes
//! back under the same event; failures are retried, then failed for good; an endpoint
//! that keeps failing is turned off and its administrators noted to be told; a
//! board copied whole posts none of its cards, which a card copied alone does; a
//! delivery asked for again while it is posted is posted again; a settled delivery is
//! kept from when it settled; settling and deleting an endpoint wait for each other; an
//! erased account registered no endpoint; an account's own space has no endpoint;
//! nothing crosses from one organization to another.

use fvoci_model::{
    Block, BlockType, Container, ContainerVisibility, DuplicateAs, OrgRole, WebhookDeliveryError,
    WebhookEventType, WebhookPayload, new_id,
};
use fvoci_store::{
    Attempt, ClaimedDelivery, CopyChanges, CopyTitles, DeliveryLimits, EndpointMade, Erasing,
    NewEndpointRow, Redelivery, Settled, Store,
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

fn delivered(at: i64) -> Attempt {
    Attempt {
        at,
        latency_ms: 5,
        status: Some(204),
        error: None,
    }
}

/// An endpoint of all the events and a board of the test's organization, by its
/// administrator, with a card on the board: the delivery of the card noted.
async fn one_delivery(test: &TestStore) -> (String, String) {
    let alice = admin(test, "alice").await;
    let endpoint_id = endpoint(test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(test, &test.workspace_id, &alice).await;
    test.insert_block(&mut card(&board_id, "c"), &alice)
        .await
        .expect("stored");
    (alice, endpoint_id)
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

#[tokio::test]
async fn a_delivery_asked_for_again_while_it_is_posted_is_posted_again() {
    let test = common::setup().await;
    let (_, endpoint_id) = one_delivery(&test).await;
    let now = T0 * 2;
    let first = claim(&test, now).await;
    assert_eq!(first.len(), 1);
    // Asked for again while its post is under way, which then goes through: what that
    // settles is the request before.
    let asked = test
        .redeliver_webhook(&endpoint_id, &first[0].event.id)
        .await;
    assert_eq!(asked.expect("asked"), Redelivery::Queued);
    let system = test.system();
    let late = system.settle_webhook_delivery(&first[0], delivered(now + 100), now, LIMITS);
    assert_eq!(late.await.expect("asked"), Settled::Stale);
    let again = claim(&test, now + 200).await;
    assert_eq!(again.len(), 1, "due again at once");
    assert_eq!(again[0].attempt, 1, "with every attempt again");
    let settled = system.settle_webhook_delivery(&again[0], delivered(now + 300), now, LIMITS);
    assert_eq!(settled.await.expect("settled"), Settled::Done);
    assert!(claim(&test, now + 400).await.is_empty(), "delivered");
}

#[tokio::test]
async fn a_settled_delivery_is_kept_from_when_it_settled() {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let test = common::setup().await;
    one_delivery(&test).await;
    // Noted now and tried for a day before it went through.
    let claimed = claim(&test, T0 * 2).await;
    let at = T0 * 2 + DAY;
    let system = test.system();
    let settled = system.settle_webhook_delivery(&claimed[0], delivered(at), at, LIMITS);
    assert_eq!(settled.await.expect("settled"), Settled::Done);
    assert_eq!(
        system.purge_webhook_deliveries(at).await.expect("purged"),
        0
    );
    assert_eq!(rows(&test).await, 1, "kept to the end of its retention");
    assert_eq!(
        system
            .purge_webhook_deliveries(at + 1)
            .await
            .expect("purged"),
        1
    );
    assert_eq!(rows(&test).await, 0);
}

#[tokio::test]
async fn settling_and_deleting_an_endpoint_wait_for_each_other() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let system = test.system();
    for round in 0..4 {
        let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
        let mut cards: Vec<Block> = (0..8)
            .map(|n| card(&board_id, &format!("{round} {n}")))
            .collect();
        test.insert_blocks(&mut cards, &alice)
            .await
            .expect("stored");
        let claimed = claim(&test, T0 * 2 + round).await;
        assert_eq!(claimed.len(), 8);
        let settling = async {
            for one in &claimed {
                let settled = system.settle_webhook_delivery(one, failed(T0 * 2), T0 * 3, LIMITS);
                settled
                    .await
                    .expect("settled, or left for the endpoint gone");
            }
        };
        let ((), deleted) =
            tokio::join!(settling, test.delete_webhook_endpoint(&endpoint_id, &alice));
        deleted.expect("deleted");
        assert_eq!(rows(&test).await, 0, "its deliveries went with it");
    }
}

#[tokio::test]
async fn an_erased_account_registered_no_endpoint() {
    let test = common::setup().await;
    let carol = admin(&test, "carol").await;
    let endpoint_id = endpoint(&test, &carol, &[WebhookEventType::CardCreated]).await;
    // Another runs the organization, and the server, once she is gone.
    let bob = admin(&test, "bob").await;
    let instance = format!("UPDATE users SET is_admin = true WHERE id = '{bob}'");
    test.execute_unchecked(&instance).await.expect("set");
    crate::account_erasure::erase(&test, &carol, Erasing::AtOnce, T0).await;
    let kept = test.webhook_endpoint(&endpoint_id).await.expect("read");
    assert_eq!(kept.expect("the endpoint stays").created_by, None);
}

#[tokio::test]
async fn a_board_copied_whole_posts_none_of_its_cards() {
    const TITLES: CopyTitles = CopyTitles {
        copy_of: |title| format!("{title} copy"),
        new_template: "New board template",
    };
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &WebhookEventType::ALL).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut cards = [card(&board_id, "one"), card(&board_id, "two")];
    test.insert_blocks(&mut cards, &alice)
        .await
        .expect("stored");
    assert_eq!(rows(&test).await, 2, "the cards made");

    let workspace = Some(test.workspace_id.as_str());
    let copied = test.duplicate_container(
        &board_id,
        &alice,
        workspace,
        DuplicateAs::Copy,
        &TITLES,
        CopyChanges::default(),
    );
    let (copy, _) = copied.await.expect("the board is copied");
    assert_eq!(rows(&test).await, 2, "no card of the copy");
    // The bodies a copy is given once its files are copied are the rest of it.
    let copied_card = copy
        .blocks
        .iter()
        .find(|block| block.block_type == BlockType::Card);
    let bodies = vec![(copied_card.expect("a card").id.clone(), None)];
    let given = test.replace_bodies_as_written(&copy.containers[0].id, bodies);
    given.await.expect("given");
    assert_eq!(rows(&test).await, 2, "no change of the copy");

    common::duplicate_card(&test, &board_id, &cards[0].id, &alice, DuplicateAs::Copy)
        .await
        .expect("the card is copied");
    assert_eq!(
        rows(&test).await,
        3,
        "a card copied alone, on a board that is there"
    );
}
