//! The webhooks of an organization: an event is noted in the transaction of its write
//! and goes with it; a change noted while a claim is made is posted after its write; a
//! claim holds its row for a lease, and one never settled comes back under the same
//! event; a claim takes no more of an endpoint or an organization than may be under way;
//! failures are retried, then failed for good; an endpoint that keeps failing is turned
//! off and its administrators noted to be told; an endpoint that is off has its rows due
//! at no time; a board copied whole posts none of its cards, which a card copied alone
//! does; a delivery asked for again while it is posted is posted again, and an
//! organization asks again for so many at once; an endpoint has one test still to be
//! posted; a rotated secret signs beside the new one for a day; a settled delivery is
//! kept from when it settled; settling and deleting an endpoint wait for each other; an
//! erased account registered no endpoint; an account's own space has no endpoint;
//! nothing crosses from one organization to another.

use fvoci_model::{
    Block, BlockPatch, BlockPatchBatch, BlockType, Container, ContainerVisibility, DuplicateAs,
    OrgRole, TEMPLATE_FIELD, WebhookDeliveryError, WebhookEventType, WebhookPayload, new_id,
};
use fvoci_store::{
    Attempt, ClaimLimits, ClaimedDelivery, CopyChanges, CopyTitles, DeliveryLimits, EndpointChange,
    EndpointMade, Erasing, ErasureEnd, ErasureStart, MemberRemoval, NewEndpointRow, Redelivery,
    Settled, Store, StoreError,
};

use crate::common::{self, TestStore, connect_past_the_store};

const T0: i64 = 1_800_000_000_000;

/// An administrator of the test's organization.
pub(crate) async fn admin(test: &TestStore, username: &str) -> String {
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
pub(crate) async fn endpoint(store: &Store, actor: &str, events: &[WebhookEventType]) -> String {
    let id = new_id();
    let row = NewEndpointRow {
        id: &id,
        workspace_id: None,
        url: "https://hooks.example.com/in",
        description: "",
        events,
        payload_format: fvoci_model::WebhookPayloadFormat::Fvoci,
        secret_sealed: "sealed",
    };
    let made = store
        .create_webhook_endpoint(row, actor)
        .await
        .expect("registered");
    assert!(matches!(made, EndpointMade::Made(_)), "{made:?}");
    id
}

/// A board of `workspace_id`, open to who works in it, made by `actor`.
pub(crate) async fn board(store: &Store, workspace_id: &str, actor: &str) -> String {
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

/// A card of `board_id` titled `title`, to store.
pub(crate) fn card(board_id: &str, title: &str) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: title.to_owned(),
        ..Block::default()
    }
}

/// How many deliveries there are, of every organization.
pub(crate) async fn rows(store: &Store) -> i64 {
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

/// Room for every row the tests note, where how many are under way is not what is tried.
const OPEN: ClaimLimits = ClaimLimits {
    rows: 10,
    per_endpoint: 10,
    per_org: 10,
};

async fn claim_as(store: &Store, now: i64, limits: ClaimLimits) -> Vec<ClaimedDelivery> {
    store
        .system()
        .claim_webhook_deliveries(now, now + 60_000, limits)
        .await
        .expect("claimed")
}

async fn claim(store: &Store, now: i64) -> Vec<ClaimedDelivery> {
    claim_as(store, now, OPEN).await
}

/// Whether an endpoint is turned on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turned {
    On,
    Off,
}

/// Turns the endpoint `endpoint_id` on or off, as `actor`.
async fn turn(store: &Store, endpoint_id: &str, to: Turned, actor: &str) {
    let change = EndpointChange {
        enabled: Some(to == Turned::On),
        ..EndpointChange::default()
    };
    store
        .change_webhook_endpoint(endpoint_id, change, actor)
        .await
        .expect("changed")
        .expect("there");
}

/// Holds every statement that writes `webhook_deliveries` by `event` (`INSERT`,
/// `UPDATE`) once it is done, until [`Gate::open`]: a trigger of the test's, installed as
/// the owner of the tables, waits for an advisory lock the gate holds.
struct Gate {
    conn: sqlx::PgConnection,
    key: i64,
}

impl Gate {
    /// Holds every statement that writes `event` to the outbox at its end, with what it
    /// holds.
    async fn close(test: &TestStore, event: &str) -> Self {
        Self::with_seam(test, |key| {
            format!(
                "CREATE FUNCTION hold_outbox() RETURNS trigger LANGUAGE plpgsql AS $$ \
                 BEGIN PERFORM pg_advisory_xact_lock({key}::bigint); RETURN NULL; END $$; \
                 CREATE TRIGGER hold_outbox AFTER {event} ON webhook_deliveries \
                 FOR EACH STATEMENT EXECUTE FUNCTION hold_outbox()"
            )
        })
        .await
    }

    /// Holds the statement that writes a row of the card `card_id` to the outbox before
    /// the row is written, with what the statement holds by then.
    async fn before_the_row_of(test: &TestStore, card_id: &str) -> Self {
        Self::with_seam(test, |key| {
            format!(
                "CREATE FUNCTION hold_outbox() RETURNS trigger LANGUAGE plpgsql AS $$ \
                 BEGIN PERFORM pg_advisory_xact_lock({key}::bigint); RETURN NEW; END $$; \
                 CREATE TRIGGER hold_outbox BEFORE INSERT ON webhook_deliveries \
                 FOR EACH ROW WHEN (NEW.card_id = '{card_id}'::uuid) \
                 EXECUTE FUNCTION hold_outbox()"
            )
        })
        .await
    }

    /// Holds the statement that notes a change again under the endpoint `endpoint_id`
    /// once it holds the row, before the row is written, with what it holds by then.
    async fn before_the_change_under(test: &TestStore, endpoint_id: &str) -> Self {
        Self::with_seam(test, |key| {
            format!(
                "CREATE FUNCTION hold_outbox() RETURNS trigger LANGUAGE plpgsql AS $$ \
                 BEGIN PERFORM pg_advisory_xact_lock({key}::bigint); RETURN NEW; END $$; \
                 CREATE TRIGGER hold_outbox BEFORE UPDATE ON webhook_deliveries \
                 FOR EACH ROW WHEN (OLD.endpoint_id = '{endpoint_id}'::uuid) \
                 EXECUTE FUNCTION hold_outbox()"
            )
        })
        .await
    }

    /// A gate the test holds, and the seam `seam` makes of its key.
    async fn with_seam(test: &TestStore, seam: impl FnOnce(i64) -> String) -> Self {
        let mut conn = connect_past_the_store(&test.administrator_database_connection()).await;
        let key: i64 = sqlx::query_scalar("SELECT pg_backend_pid()::bigint")
            .fetch_one(&mut conn)
            .await
            .expect("the connection has an identifier");
        sqlx::query("SELECT pg_advisory_lock($1)")
            .bind(key)
            .execute(&mut conn)
            .await
            .expect("the test closes the gate");
        sqlx::raw_sql(sqlx::AssertSqlSafe(seam(key)))
            .execute(&mut conn)
            .await
            .expect("the test-only seam is installed");
        Self { conn, key }
    }

    /// Waits until `count` connections to the test's database wait for a lock: those
    /// the gate holds, and those that wait for them.
    async fn wait_for_waiting(&mut self, count: i64) {
        let waiting = async {
            while self.waiting().await < count {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), waiting)
            .await
            .expect("the writes wait");
    }

    /// How many connections to the test's database wait for a lock now.
    async fn waiting(&mut self) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM pg_locks AS l JOIN pg_stat_activity AS a \
             ON a.pid = l.pid WHERE NOT l.granted AND a.datname = current_database()",
        )
        .fetch_one(&mut self.conn)
        .await
        .expect("the waiting can be observed")
    }

    /// Lets the statements held go on.
    async fn open(mut self) {
        sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(self.key)
            .execute(&mut self.conn)
            .await
            .expect("the writes can finish");
    }
}

/// How many rows still to be posted are due at no time.
async fn due_at_no_time(test: &TestStore) -> Vec<String> {
    test.texts_unchecked(
        "SELECT CAST(count(*) AS TEXT) FROM webhook_deliveries \
         WHERE state = 'pending' AND due_at IS NULL",
    )
    .await
    .expect("read")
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
        .claim_webhook_deliveries(now, now + 1000, OPEN)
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
        assert_eq!(
            delivery.next_attempt_at, None,
            "due at no time: {delivery:?}"
        );
    }

    // Turned on again, with its failures forgotten, what it was owed is posted.
    turn(&test, &endpoint_id, Turned::On, &alice).await;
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
    let (alice, endpoint_id) = one_delivery(&test).await;
    let now = T0 * 2;
    let first = claim(&test, now).await;
    assert_eq!(first.len(), 1);
    // Asked for again while its post is under way, which then goes through: what that
    // settles is the request before.
    let asked = test
        .redeliver_webhook(&endpoint_id, &first[0].event.id, 100, &alice)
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

/// A change of a card whose earlier change is still to be posted holds that row until
/// its write commits: a claim made meanwhile passes it by, and it is posted after the
/// write, when what it tells of is there to be read.
#[tokio::test]
async fn a_change_noted_while_a_claim_is_made_is_posted_after_its_write() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &[WebhookEventType::CardUpdated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut made = card(&board_id, "a");
    test.insert_block(&mut made, &alice).await.expect("stored");
    made.title = "b".to_owned();
    test.insert_block(&mut made, &alice).await.expect("changed");
    assert_eq!(rows(&test).await, 1, "a change still to be posted");

    // The next change's write stops once its outbox statement is done, until let go.
    let mut gate = Gate::close(&test, "INSERT").await;
    let writer = test.store.clone();
    let (mut changed, by) = (made.clone(), alice.clone());
    changed.title = "c".to_owned();
    let write = tokio::spawn(async move { writer.insert_block(&mut changed, &by).await });
    gate.wait_for_waiting(1).await;

    let now = T0 * 2;
    assert!(
        claim(&test, now).await.is_empty(),
        "the row the open write holds is passed by"
    );
    gate.open().await;
    write
        .await
        .expect("the write task ends")
        .expect("the change is stored");
    let claimed = claim(&test, now + 1).await;
    assert_eq!(claimed.len(), 1, "posted after the write");
    assert!(matches!(
        claimed[0].event.payload,
        WebhookPayload::CardUpdated(_)
    ));
}

/// A claim goes from endpoint to endpoint: each organization's first row before any
/// one's second, no more of one endpoint than [`ClaimLimits::per_endpoint`] under way,
/// nor of one organization than [`ClaimLimits::per_org`], whatever its backlog.
#[tokio::test]
async fn a_claim_takes_no_more_of_an_endpoint_or_an_organization_than_may_be_under_way() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let busy = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let quiet = endpoint(&test, &alice, &[WebhookEventType::CardDeleted]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut backlog: Vec<Block> = (0..6).map(|n| card(&board_id, &n.to_string())).collect();
    test.insert_blocks(&mut backlog, &alice)
        .await
        .expect("stored");
    // Due after the whole backlog of the other endpoint.
    test.delete_block(&backlog[5].id, &alice)
        .await
        .expect("trashed");
    let (other_org, other_workspace) = common::organization(&test.system(), "other").await;
    let other = test.for_org(&other_org).expect("a handle");
    let bob = common::user(&other, "bob").await;
    let admin_bob =
        format!("UPDATE organization_members SET role = 'admin' WHERE user_id = '{bob}'");
    test.system()
        .execute_unchecked(&admin_bob)
        .await
        .expect("bob administers the other organization");
    let theirs = endpoint(&other, &bob, &[WebhookEventType::CardCreated]).await;
    let their_board = board(&other, &other_workspace, &bob).await;
    other
        .insert_block(&mut card(&their_board, "x"), &bob)
        .await
        .expect("stored");
    let of = |claimed: &[ClaimedDelivery], endpoint_id: &str| {
        claimed
            .iter()
            .filter(|one| one.endpoint_id == endpoint_id)
            .count()
    };
    let limits = |per_org| ClaimLimits {
        rows: 16,
        per_endpoint: 2,
        per_org,
    };
    let now = T0 * 2;

    let first = claim_as(&test, now, limits(2)).await;
    assert_eq!(
        (of(&first, &busy), of(&first, &quiet), of(&first, &theirs)),
        (1, 1, 1),
        "two of the organization's: the busy endpoint's first, then the other's"
    );
    let second = claim_as(&test, now + 1, limits(10)).await;
    assert_eq!(
        (second.len(), of(&second, &busy)),
        (1, 1),
        "two of the busy endpoint's under way"
    );
    assert!(
        claim_as(&test, now + 2, limits(10)).await.is_empty(),
        "two under way, no more"
    );
    let system = test.system();
    let settled = system.settle_webhook_delivery(&second[0], delivered(now + 3), now, LIMITS);
    assert_eq!(settled.await.expect("settled"), Settled::Done);
    let third = claim_as(&test, now + 4, limits(10)).await;
    assert_eq!(
        (third.len(), of(&third, &busy)),
        (1, 1),
        "one ended, one more"
    );
    // A lease that ran out is a post under way no more: a server that stopped holds
    // up nothing past it.
    let later = claim_as(&test, now + 120_000, limits(10)).await;
    assert_eq!((of(&later, &busy), of(&later, &quiet)), (2, 1), "{later:?}");
}

/// More organizations owe rows than a claim takes: the one served the longest ago has
/// its turn first, so the newest of seventeen is posted in the second claim, not after
/// the older backlogs of the sixteen.
#[tokio::test]
async fn an_organization_has_its_turn_past_the_backlogs_of_sixteen_others() {
    let test = common::setup().await;
    let system = test.system();
    let mut endpoints = Vec::new();
    for n in 0..17 {
        let (org_id, workspace_id) = common::organization(&system, &format!("org{n}")).await;
        let org = test.for_org(&org_id).expect("a handle");
        let user_id = common::user(&org, &format!("admin{n}")).await;
        let made_admin =
            format!("UPDATE organization_members SET role = 'admin' WHERE user_id = '{user_id}'");
        system
            .execute_unchecked(&made_admin)
            .await
            .expect("the user administers the organization");
        endpoints.push(endpoint(&org, &user_id, &[WebhookEventType::CardCreated]).await);
        let board_id = board(&org, &workspace_id, &user_id).await;
        let backlog = if n < 16 { 4 } else { 1 };
        let mut cards: Vec<Block> = (0..backlog)
            .map(|k| card(&board_id, &k.to_string()))
            .collect();
        org.insert_blocks(&mut cards, &user_id)
            .await
            .expect("stored");
    }
    let newest = endpoints.pop().expect("the seventeenth");
    // The sixteen backlogs are due before the newest row, by an hour.
    let older = format!(
        "UPDATE webhook_deliveries SET due_at = due_at - interval '1 hour' \
         WHERE endpoint_id <> '{newest}'"
    );
    system.execute_unchecked(&older).await.expect("set");
    let limits = ClaimLimits {
        rows: 16,
        per_endpoint: 2,
        per_org: 4,
    };
    let now = T0 * 2;

    let first = claim_as(&test, now, limits).await;
    assert_eq!(first.len(), 16);
    assert!(
        first.iter().all(|one| one.endpoint_id != newest),
        "the sixteen older first, one each"
    );
    for claimed in &first {
        let went = system.settle_webhook_delivery(claimed, delivered(now), now, LIMITS);
        assert_eq!(went.await.expect("settled"), Settled::Done);
    }
    let second = claim_as(&test, now + 1, limits).await;
    assert!(
        second.iter().any(|one| one.endpoint_id == newest),
        "its turn before the sixteen's second rows"
    );
}

/// An endpoint turned off has the rows still to be posted to it due at no time, but a
/// post under way, which settles as it goes; turned on again, they are due at once.
#[tokio::test]
async fn an_endpoint_that_is_off_has_its_rows_due_at_no_time_until_it_is_on() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut cards: Vec<Block> = (0..4).map(|n| card(&board_id, &n.to_string())).collect();
    test.insert_blocks(&mut cards, &alice)
        .await
        .expect("stored");
    let now = T0 * 2;
    let two = ClaimLimits { rows: 2, ..OPEN };
    let under_way = claim_as(&test, now, two).await;
    assert_eq!(under_way.len(), 2);

    turn(&test, &endpoint_id, Turned::Off, &alice).await;
    assert_eq!(
        due_at_no_time(&test).await,
        ["2"],
        "but the posts under way"
    );
    let system = test.system();
    system
        .make_webhook_deliveries_due(now)
        .await
        .expect("made due");
    assert!(
        claim(&test, now + 1).await.is_empty(),
        "nothing is posted to it"
    );
    // The posts under way settle: one goes through, one waits with the rest.
    let went = system.settle_webhook_delivery(&under_way[0], delivered(now + 2), now, LIMITS);
    assert_eq!(went.await.expect("settled"), Settled::Done);
    let failed_one = system.settle_webhook_delivery(&under_way[1], failed(now + 2), now, LIMITS);
    assert_eq!(failed_one.await.expect("settled"), Settled::Done);
    assert_eq!(due_at_no_time(&test).await, ["3"]);
    let paging = fvoci_store::Paging {
        page: 0,
        per_page: std::num::NonZeroU32::new(10).expect("ten"),
    };
    let log = test
        .webhook_deliveries(&endpoint_id, paging)
        .await
        .expect("the log reads rows due at no time");
    let waiting = log
        .iter()
        .filter(|one| one.state == fvoci_model::WebhookDeliveryState::Pending);
    assert!(
        waiting.clone().all(|one| one.next_attempt_at.is_none()),
        "{log:?}"
    );
    assert_eq!(waiting.count(), 3);

    turn(&test, &endpoint_id, Turned::On, &alice).await;
    assert_eq!(due_at_no_time(&test).await, ["0"]);
    assert_eq!(claim(&test, now + 3).await.len(), 3, "due at once");
}

/// An endpoint has one test at most still to be posted: asked for another, that one
/// is answered, due now unless its post is under way.
#[tokio::test]
async fn an_endpoint_has_one_test_still_to_be_posted() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let ask = || async {
        test.note_webhook_test(&endpoint_id, &new_id(), &alice)
            .await
            .expect("noted")
            .expect("the endpoint is on")
    };
    let first = ask().await;
    assert_eq!(ask().await, first, "the same test");
    assert_eq!(rows(&test).await, 1);

    let now = T0 * 2;
    let system = test.system();
    let tried = claim(&test, now).await;
    let backed_off = system.settle_webhook_delivery(&tried[0], failed(now), T0 * 3, LIMITS);
    assert_eq!(backed_off.await.expect("settled"), Settled::Done);
    assert!(
        claim(&test, now + 1).await.is_empty(),
        "waiting to be tried again"
    );
    assert_eq!(ask().await.event_id, first.event_id);
    let again = claim(&test, now + 2).await;
    assert_eq!(again.len(), 1, "due now, asked for again");
    assert_eq!(ask().await.event_id, first.event_id);
    assert!(
        claim(&test, now + 3).await.is_empty(),
        "its post under way, it is left to it"
    );
    let went = system.settle_webhook_delivery(&again[0], delivered(now + 4), now, LIMITS);
    assert_eq!(went.await.expect("settled"), Settled::Done);
    assert_ne!(
        ask().await.event_id,
        first.event_id,
        "a new test once it went"
    );
    assert_eq!(rows(&test).await, 2);
}

/// An organization has no more deliveries asked for again and not yet settled than it
/// may: one asked for again twice counts once, and one that settles makes room.
#[tokio::test]
async fn an_organization_asks_again_for_so_many_deliveries_at_once() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut cards: Vec<Block> = (0..3).map(|n| card(&board_id, &n.to_string())).collect();
    test.insert_blocks(&mut cards, &alice)
        .await
        .expect("stored");
    let now = T0 * 2;
    let system = test.system();
    let mut events = Vec::new();
    for claimed in claim(&test, now).await {
        let went = system.settle_webhook_delivery(&claimed, delivered(now), now, LIMITS);
        assert_eq!(went.await.expect("settled"), Settled::Done);
        events.push(claimed.event.id);
    }
    let ask = async |event: &str| {
        test.redeliver_webhook(&endpoint_id, event, 2, &alice)
            .await
            .expect("asked")
    };
    assert_eq!(ask(&events[0]).await, Redelivery::Queued);
    assert_eq!(ask(&events[1]).await, Redelivery::Queued);
    assert_eq!(ask(&events[2]).await, Redelivery::TooMany);
    assert_eq!(ask(&events[0]).await, Redelivery::Queued, "counted once");
    let again = claim(&test, now + 1).await;
    let first = again
        .iter()
        .find(|one| one.event.id == events[0])
        .expect("asked for again");
    let went = system.settle_webhook_delivery(first, delivered(now + 2), now, LIMITS);
    assert_eq!(went.await.expect("settled"), Settled::Done);
    assert_eq!(
        ask(&events[2]).await,
        Redelivery::Queued,
        "room once one settled"
    );
}

/// For a day after a rotation the secret it replaced is claimed with the new one, to
/// sign beside it; then it is not, and the drain's retention forgets it.
#[tokio::test]
async fn a_rotated_secret_signs_beside_the_new_one_for_a_day() {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let test = common::setup().await;
    let (alice, endpoint_id) = one_delivery(&test).await;
    let rotate = async |sealed: &str| {
        let change = EndpointChange {
            secret_sealed: Some(sealed),
            ..EndpointChange::default()
        };
        test.change_webhook_endpoint(&endpoint_id, change, &alice)
            .await
            .expect("rotated")
            .expect("there")
            .secret_rotated_at
    };
    let rotated_at = rotate("sealed again").await;
    let system = test.system();
    let within = claim(&test, rotated_at + 1000).await;
    assert_eq!(within[0].secret_sealed, "sealed again");
    assert_eq!(within[0].previous_secret_sealed.as_deref(), Some("sealed"));
    let retry_at = rotated_at + DAY + 2000;
    let failing = system.settle_webhook_delivery(&within[0], failed(rotated_at), retry_at, LIMITS);
    assert_eq!(failing.await.expect("settled"), Settled::Done);
    let past = claim(&test, retry_at).await;
    assert_eq!(past[0].previous_secret_sealed, None, "a day on");

    rotate("sealed a third time").await;
    let kept = "SELECT COALESCE(previous_secret_sealed, 'none') FROM webhook_endpoints";
    let previous = async || test.texts_unchecked(kept).await.expect("read");
    assert_eq!(previous().await, ["sealed again"]);
    system.purge_webhook_deliveries(0).await.expect("purged");
    assert_eq!(previous().await, ["sealed again"], "kept a day");
    let a_day_ago = "UPDATE webhook_endpoints SET secret_rotated_at = now() - interval '25 hours'";
    test.execute_unchecked(a_day_ago).await.expect("set");
    system.purge_webhook_deliveries(0).await.expect("purged");
    assert_eq!(previous().await, ["none"], "forgotten");
}

/// A settled delivery asked for again while the retention's purge picks it stays: the
/// purge deletes the row as the request left it, settled no more.
#[tokio::test]
async fn a_delivery_asked_for_again_while_the_purge_picks_it_stays() {
    let test = common::setup().await;
    let (alice, _) = one_delivery(&test).await;
    let now = T0 * 2;
    let claimed = claim(&test, now).await;
    let system = test.system();
    let settled = system.settle_webhook_delivery(&claimed[0], delivered(now), now, LIMITS);
    assert_eq!(settled.await.expect("settled"), Settled::Done);

    // The request's write stops once done, until let go; the purge waits for its row.
    let mut gate = Gate::close(&test, "UPDATE").await;
    let (store, endpoint) = (test.store.clone(), claimed[0].endpoint_id.clone());
    let event = claimed[0].event.id.clone();
    let asking = tokio::spawn(async move {
        store
            .redeliver_webhook(&endpoint, &event, 100, &alice)
            .await
    });
    gate.wait_for_waiting(1).await;
    let purging = tokio::spawn(async move { system.purge_webhook_deliveries(now + 1).await });
    gate.wait_for_waiting(2).await;
    gate.open().await;
    let asked = asking.await.expect("ends").expect("asked");
    assert_eq!(asked, Redelivery::Queued);
    let purged = purging.await.expect("ends").expect("purged");
    assert_eq!(purged, 0, "settled no more");
    let again = claim(&test, now + 2).await;
    assert_eq!(again.len(), 1, "posted again");
}

/// The row whose post was under way when its endpoint was turned off, and never settled
/// (a server stopped), as if its lease were past.
const LEASE_PAST: &str = "UPDATE webhook_deliveries SET leased_until = now() - interval '1 minute', \
     due_at = now() - interval '1 minute' WHERE leased_until IS NOT NULL";

/// A row of an endpoint that is off whose post was under way and never settled is
/// purged past the retention once its lease is past, as a row due at no time is: nothing
/// settles it.
#[tokio::test]
async fn a_row_of_an_endpoint_that_is_off_whose_post_never_settled_is_purged() {
    let test = common::setup().await;
    let (alice, endpoint_id) = one_delivery(&test).await;
    let past = T0 * 2;
    assert_eq!(claim(&test, past).await.len(), 1, "under way");
    turn(&test, &endpoint_id, Turned::Off, &alice).await;
    let system = test.system();
    let purged = system.purge_webhook_deliveries(past).await.expect("purged");
    assert_eq!(purged, 0, "under way still");
    test.execute_unchecked(LEASE_PAST).await.expect("set");
    let purged = system.purge_webhook_deliveries(past).await.expect("purged");
    assert_eq!(purged, 1, "its lease past");
    assert_eq!(rows(&test).await, 0);
}

/// Rows of an endpoint that is off, past the retention, stay when the endpoint is
/// turned on while the purge picks them: one due at no time, and one whose post was
/// under way and never settled. Due again, with no lease, they are the purge's no more.
#[tokio::test]
async fn rows_of_an_endpoint_turned_on_while_the_purge_picks_them_stay() {
    let test = common::setup().await;
    let (alice, endpoint_id) = one_delivery(&test).await;
    let past = T0 * 2;
    assert_eq!(claim(&test, past).await.len(), 1, "under way");
    let boards = test.texts_unchecked("SELECT board_id::text FROM webhook_deliveries");
    let board_id = boards.await.expect("read").remove(0);
    test.insert_block(&mut card(&board_id, "d"), &alice)
        .await
        .expect("stored");
    turn(&test, &endpoint_id, Turned::Off, &alice).await;
    test.execute_unchecked(LEASE_PAST).await.expect("set");

    let mut gate = Gate::close(&test, "UPDATE").await;
    let (store, endpoint) = (test.store.clone(), endpoint_id.clone());
    let turning = tokio::spawn(async move { turn(&store, &endpoint, Turned::On, &alice).await });
    gate.wait_for_waiting(1).await;
    let system = test.system();
    let purging = tokio::spawn(async move { system.purge_webhook_deliveries(past).await });
    gate.wait_for_waiting(2).await;
    gate.open().await;
    turning.await.expect("turned on");
    let purged = purging.await.expect("ends").expect("purged");
    assert_eq!(purged, 0, "due again");
    assert_eq!(claim(&test, past).await.len(), 2, "posted");
}

/// A test asked for again while a new one is being noted waits for it, then is refused
/// (`webhook_deliveries_pending_test_key`): an endpoint has one test still to be posted.
#[tokio::test]
async fn a_test_asked_for_again_while_another_is_noted_waits_and_is_refused() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let first = test
        .note_webhook_test(&endpoint_id, &new_id(), &alice)
        .await;
    let first = first.expect("noted").expect("the endpoint is on");
    let now = T0 * 2;
    let system = test.system();
    let tried = claim(&test, now).await;
    let went = system.settle_webhook_delivery(&tried[0], delivered(now), now, LIMITS);
    assert_eq!(went.await.expect("settled"), Settled::Done);

    let mut gate = Gate::close(&test, "INSERT").await;
    let (store, endpoint, by) = (test.store.clone(), endpoint_id.clone(), alice.clone());
    let noting =
        tokio::spawn(async move { store.note_webhook_test(&endpoint, &new_id(), &by).await });
    gate.wait_for_waiting(1).await;
    let (store, endpoint, event, by) = (
        test.store.clone(),
        endpoint_id.clone(),
        first.event_id.clone(),
        alice.clone(),
    );
    let asking =
        tokio::spawn(async move { store.redeliver_webhook(&endpoint, &event, 100, &by).await });
    gate.wait_for_waiting(2).await;
    gate.open().await;
    let second = noting.await.expect("ends").expect("noted").expect("on");
    assert_ne!(second.event_id, first.event_id);
    let asked = asking
        .await
        .expect("ends")
        .expect("answered, not refused by the index");
    assert_eq!(asked, Redelivery::TestPending);

    // Once the other went, the first is asked for again.
    let tried = claim(&test, now + 1).await;
    let went = system.settle_webhook_delivery(&tried[0], delivered(now + 1), now, LIMITS);
    assert_eq!(went.await.expect("settled"), Settled::Done);
    let again = test.redeliver_webhook(&endpoint_id, &first.event_id, 100, &alice);
    assert_eq!(again.await.expect("asked"), Redelivery::Queued);
}

/// Two deliveries asked for again at once, where the organization may ask for one more,
/// are answered one after the other: the second finds the first, and is refused.
#[tokio::test]
async fn two_deliveries_asked_for_again_at_once_take_the_last_place_in_turn() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut cards: Vec<Block> = (0..2).map(|n| card(&board_id, &n.to_string())).collect();
    test.insert_blocks(&mut cards, &alice)
        .await
        .expect("stored");
    let now = T0 * 2;
    let system = test.system();
    let mut events = Vec::new();
    for claimed in claim(&test, now).await {
        let went = system.settle_webhook_delivery(&claimed, delivered(now), now, LIMITS);
        assert_eq!(went.await.expect("settled"), Settled::Done);
        events.push(claimed.event.id);
    }
    let ask = |event: &str| {
        let (store, endpoint, event) = (test.store.clone(), endpoint_id.clone(), event.to_owned());
        let by = alice.clone();
        tokio::spawn(async move { store.redeliver_webhook(&endpoint, &event, 1, &by).await })
    };

    let mut gate = Gate::close(&test, "UPDATE").await;
    let first = ask(&events[0]);
    gate.wait_for_waiting(1).await;
    let second = ask(&events[1]);
    gate.wait_for_waiting(2).await;
    gate.open().await;
    let first = first.await.expect("ends").expect("asked");
    let second = second.await.expect("ends").expect("asked");
    assert_eq!((first, second), (Redelivery::Queued, Redelivery::TooMany));
}

/// A receiver may answer with any status of three digits, not only those HTTP names:
/// one past 599 is kept as it came, a failure like any other.
#[tokio::test]
async fn a_status_past_599_is_kept_as_a_failure() {
    let test = common::setup().await;
    one_delivery(&test).await;
    let now = T0 * 2;
    let tried = claim(&test, now).await;
    let odd = Attempt {
        status: Some(999),
        ..failed(now)
    };
    let system = test.system();
    let went = system.settle_webhook_delivery(&tried[0], odd, now + 1_000, LIMITS);
    assert_eq!(went.await.expect("settled"), Settled::Done);
    let kept = test.texts_unchecked("SELECT last_status::text FROM webhook_deliveries");
    assert_eq!(kept.await.expect("read"), ["999"]);
}

/// A delivery asked for again while its post is under way keeps no lease of that
/// post: settling late, the post leaves no place of its endpoint taken.
#[tokio::test]
async fn a_delivery_asked_for_again_frees_the_place_of_the_post_before() {
    const TWO: ClaimLimits = ClaimLimits {
        rows: 16,
        per_endpoint: 2,
        per_org: 4,
    };
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut cards: Vec<Block> = (0..2).map(|n| card(&board_id, &n.to_string())).collect();
    test.insert_blocks(&mut cards, &alice)
        .await
        .expect("stored");
    let now = T0 * 2;
    let first = claim_as(&test, now, TWO).await;
    assert_eq!(first.len(), 2);
    let system = test.system();
    for claimed in &first {
        let asked = test.redeliver_webhook(&endpoint_id, &claimed.event.id, 100, &alice);
        assert_eq!(asked.await.expect("asked"), Redelivery::Queued);
        let late = system.settle_webhook_delivery(claimed, delivered(now + 100), now, LIMITS);
        assert_eq!(late.await.expect("settled"), Settled::Stale);
    }
    assert_eq!(
        claim_as(&test, now + 200, TWO).await.len(),
        2,
        "both due again, the places of the posts before free"
    );
}

/// A delivery asked for again while its post is under way is parked as any other once
/// its endpoint is turned off: what it waits for is no lease, and it is due at no time.
#[tokio::test]
async fn a_delivery_asked_for_again_is_parked_when_its_endpoint_turns_off() {
    let test = common::setup().await;
    let (alice, endpoint_id) = one_delivery(&test).await;
    let now = T0 * 2;
    let first = claim(&test, now).await;
    let asked = test.redeliver_webhook(&endpoint_id, &first[0].event.id, 100, &alice);
    assert_eq!(asked.await.expect("asked"), Redelivery::Queued);
    turn(&test, &endpoint_id, Turned::Off, &alice).await;
    let system = test.system();
    let late = system.settle_webhook_delivery(&first[0], delivered(now + 100), now, LIMITS);
    assert_eq!(late.await.expect("settled"), Settled::Stale);
    assert_eq!(due_at_no_time(&test).await, ["1"], "parked");
}

/// A change noted as its endpoint is turned off is not left due: the turning off waits
/// for the write, which holds the endpoint, and parks the row it noted with the rest;
/// the retention takes it as it takes them.
#[tokio::test]
async fn a_change_noted_as_its_endpoint_turns_off_goes_with_the_retention() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut gate = Gate::close(&test, "INSERT").await;
    let (store, actor, board) = (test.store.clone(), alice.clone(), board_id.clone());
    let writing =
        tokio::spawn(async move { store.insert_block(&mut card(&board, "c"), &actor).await });
    gate.wait_for_waiting(1).await;
    let (store, actor) = (test.store.clone(), alice.clone());
    let off = tokio::spawn(async move { turn(&store, &endpoint_id, Turned::Off, &actor).await });
    gate.wait_for_waiting(2).await;
    gate.open().await;
    writing.await.expect("ends").expect("stored");
    off.await.expect("turned off");
    assert_eq!(
        due_at_no_time(&test).await,
        ["1"],
        "parked by the turning off"
    );
    assert!(claim(&test, T0 * 2).await.is_empty(), "posted at no time");
    let purged = test.system().purge_webhook_deliveries(T0 * 2).await;
    assert_eq!((purged.expect("purged"), rows(&test).await), (1, 0));
}

/// One who is an administrator no more, though they were when they asked, has no test
/// noted and no delivery asked for again: the organization is not there for them.
#[tokio::test]
async fn an_administrator_no_more_asks_for_no_post() {
    let test = common::setup().await;
    let (alice, endpoint_id) = one_delivery(&test).await;
    let event = claim(&test, T0 * 2).await.remove(0).event.id;
    test.execute_unchecked(&format!(
        "UPDATE organization_members SET role = '{}' WHERE user_id = '{alice}'",
        OrgRole::Member.as_str()
    ))
    .await
    .expect("an administrator no more");
    let tested = test
        .note_webhook_test(&endpoint_id, &new_id(), &alice)
        .await;
    assert!(matches!(tested, Err(StoreError::NotFound(_))), "{tested:?}");
    let asked = test
        .redeliver_webhook(&endpoint_id, &event, 100, &alice)
        .await;
    assert!(matches!(asked, Err(StoreError::NotFound(_))), "{asked:?}");
    assert_eq!(rows(&test).await, 1, "nothing noted");
}

/// An account erased while a delivery it made is settled: the erasing holds the
/// endpoint's row before the delivery's, as the settling does, so the two wait for
/// each other in turn rather than in a circle.
#[tokio::test]
async fn an_account_erased_while_its_delivery_settles_waits_its_turn() {
    let test = common::setup().await;
    let carol = admin(&test, "carol").await;
    endpoint(&test, &carol, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &carol).await;
    test.insert_block(&mut card(&board_id, "c"), &carol)
        .await
        .expect("stored");
    let bob = admin(&test, "bob").await;
    let instance = format!("UPDATE users SET is_admin = true WHERE id = '{bob}'");
    test.execute_unchecked(&instance).await.expect("set");
    let now = T0 * 2;
    let claimed = claim(&test, now).await.remove(0);
    let begun = test.begin_account_erasure(&carol, T0, Erasing::AtOnce);
    assert!(matches!(
        begun.await.expect("begun"),
        ErasureStart::Begun(_)
    ));
    crate::account_erasure::erase_from_organizations(&test, &carol, Erasing::AtOnce).await;
    let actors = test.texts_unchecked("SELECT actor_id::text FROM webhook_deliveries");
    assert_eq!(
        actors.await.expect("read"),
        [carol.as_str()],
        "hers until erased"
    );

    let mut gate = Gate::close(&test, "UPDATE").await;
    let (store, user) = (test.store.clone(), carol.clone());
    let erasing = tokio::spawn(async move { store.finish_account_erasure(&user, T0).await });
    gate.wait_for_waiting(1).await;
    let system = test.system();
    let settling = tokio::spawn(async move {
        system
            .settle_webhook_delivery(&claimed, failed(now), now + 1_000, LIMITS)
            .await
    });
    gate.wait_for_waiting(2).await;
    gate.open().await;
    let erased = erasing.await.expect("ends");
    let settled = settling.await.expect("ends");
    assert!(
        matches!(
            (&erased, &settled),
            (Ok(ErasureEnd::Erased), Ok(Settled::Done))
        ),
        "{erased:?} {settled:?}"
    );
}

/// A comment on a template of a board's cards is posted no more than the template is.
#[tokio::test]
async fn a_comment_on_a_template_card_is_posted_to_no_endpoint() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &WebhookEventType::ALL).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut template = card(&board_id, "template");
    template
        .fields
        .insert(TEMPLATE_FIELD.to_owned(), serde_json::Value::Bool(true));
    test.insert_block(&mut template, &alice)
        .await
        .expect("stored");
    let mut comment = Block {
        id: new_id(),
        container_id: board_id.clone(),
        parent_id: template.id.clone(),
        block_type: BlockType::Comment,
        title: "a note".to_owned(),
        ..Block::default()
    };
    test.insert_block(&mut comment, &alice)
        .await
        .expect("stored");
    assert_eq!(rows(&test).await, 0, "neither the template nor its comment");
    let mut told = card(&board_id, "told");
    test.insert_block(&mut told, &alice).await.expect("stored");
    let mut comment = Block {
        id: new_id(),
        container_id: board_id,
        parent_id: told.id.clone(),
        block_type: BlockType::Comment,
        title: "a note".to_owned(),
        ..Block::default()
    };
    test.insert_block(&mut comment, &alice)
        .await
        .expect("stored");
    assert_eq!(rows(&test).await, 2, "a card and its comment");
}

/// A delivery asked for again while its post is under way waits for that post: it is
/// claimed again once the post settles, not beside it.
#[tokio::test]
async fn a_delivery_asked_for_again_waits_for_the_post_under_way() {
    let test = common::setup().await;
    let (alice, endpoint_id) = one_delivery(&test).await;
    let now = T0 * 2;
    let first = claim(&test, now).await;
    let asked = test.redeliver_webhook(&endpoint_id, &first[0].event.id, 100, &alice);
    assert_eq!(asked.await.expect("asked"), Redelivery::Queued);
    assert!(
        claim(&test, now + 100).await.is_empty(),
        "its post is under way"
    );
    let system = test.system();
    let late = system.settle_webhook_delivery(&first[0], delivered(now + 200), now, LIMITS);
    assert_eq!(late.await.expect("settled"), Settled::Stale);
    assert_eq!(claim(&test, now + 300).await.len(), 1, "then due again");
}

/// A post that settles after its lease ended, and its row was claimed again, leaves
/// the lease of the post after it as it is.
#[tokio::test]
async fn a_post_settled_past_its_lease_frees_no_lease_of_the_next() {
    let test = common::setup().await;
    one_delivery(&test).await;
    let now = T0 * 2;
    let first = claim(&test, now).await;
    let again = claim(&test, now + 60_001).await;
    assert_eq!(again.len(), 1, "claimed again once the lease ended");
    let system = test.system();
    let late = system.settle_webhook_delivery(&first[0], delivered(now + 60_002), now, LIMITS);
    assert_eq!(late.await.expect("settled"), Settled::Stale);
    let leased = test.texts_unchecked(
        "SELECT CAST(count(*) AS TEXT) FROM webhook_deliveries WHERE leased_until IS NOT NULL",
    );
    assert_eq!(
        leased.await.expect("read"),
        ["1"],
        "the next post's lease stays"
    );
}

/// An organization served last by an endpoint that owes nothing now is served still:
/// one never served has its turn before the other endpoint of the first.
#[tokio::test]
async fn an_organization_is_served_by_every_endpoint_of_it_not_only_those_that_owe() {
    let test = common::setup().await;
    let system = test.system();
    let alice = admin(&test, "alice").await;
    let served = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    test.insert_block(&mut card(&board_id, "a"), &alice)
        .await
        .expect("stored");
    let now = T0 * 2;
    let first = claim(&test, now).await;
    let went = system.settle_webhook_delivery(&first[0], delivered(now), now, LIMITS);
    assert_eq!(went.await.expect("settled"), Settled::Done);
    turn(&test, &served, Turned::Off, &alice).await;
    let second = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    test.insert_block(&mut card(&board_id, "b"), &alice)
        .await
        .expect("stored");

    let (other_org, other_workspace) = common::organization(&system, "other").await;
    let other = test.for_org(&other_org).expect("a handle");
    let bob = common::user(&other, "bob").await;
    let made_admin =
        format!("UPDATE organization_members SET role = 'admin' WHERE user_id = '{bob}'");
    system.execute_unchecked(&made_admin).await.expect("set");
    let never_served = endpoint(&other, &bob, &[WebhookEventType::CardCreated]).await;
    let other_board = board(&other, &other_workspace, &bob).await;
    other
        .insert_block(&mut card(&other_board, "c"), &bob)
        .await
        .expect("stored");
    // The first organization's row is due the longest ago.
    let older = format!(
        "UPDATE webhook_deliveries SET due_at = due_at - interval '1 hour' \
         WHERE endpoint_id = '{second}'"
    );
    system.execute_unchecked(&older).await.expect("set");
    let one = ClaimLimits {
        rows: 1,
        per_endpoint: 2,
        per_org: 4,
    };
    let next = claim_as(&test, now + 1, one).await;
    assert_eq!(next.len(), 1);
    assert_eq!(
        next[0].endpoint_id, never_served,
        "the organization never served"
    );
}

/// A delivery asked for again whose endpoint is turned off before it is posted waits
/// for no post: it takes no place of those the organization asked for again.
#[tokio::test]
async fn a_delivery_asked_for_again_and_parked_takes_no_place_of_those_asked_again() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let parked = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let other = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    test.insert_block(&mut card(&board_id, "c"), &alice)
        .await
        .expect("stored");
    let now = T0 * 2;
    let system = test.system();
    let claimed = claim(&test, now).await;
    assert_eq!(claimed.len(), 2, "one post to each endpoint");
    for one in &claimed {
        let went = system.settle_webhook_delivery(one, delivered(now), now, LIMITS);
        assert_eq!(went.await.expect("settled"), Settled::Done);
    }
    let event = claimed[0].event.id.clone();
    let ask = async |endpoint_id: &str| {
        test.redeliver_webhook(endpoint_id, &event, 1, &alice)
            .await
            .expect("asked")
    };
    assert_eq!(ask(&parked).await, Redelivery::Queued);
    turn(&test, &parked, Turned::Off, &alice).await;
    assert_eq!(due_at_no_time(&test).await, ["1"], "parked");
    assert_eq!(
        ask(&other).await,
        Redelivery::Queued,
        "the parked one is not counted"
    );
}

/// A batch that meets a change still owed of one card and notes another's, as the
/// endpoint they go to is deleted: the two wait for each other, and neither fails. The
/// batch holds the endpoint before the change it meets, as the deletion does.
#[tokio::test]
async fn a_batch_and_a_deletion_of_its_endpoint_wait_for_each_other() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardUpdated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut cards = vec![card(&board_id, "a"), card(&board_id, "b")];
    test.insert_blocks(&mut cards, &alice)
        .await
        .expect("stored");
    let again = |title: &str| BlockPatch {
        title: Some(format!("{title} again")),
        ..BlockPatch::default()
    };
    test.patch_block(&cards[0].id, &again("a"), &alice)
        .await
        .expect("a change of a is owed");
    let batch = BlockPatchBatch {
        block_ids: vec![cards[0].id.clone(), cards[1].id.clone()],
        block_patches: vec![again("a once more"), again("b")],
    };

    let mut gate = Gate::before_the_row_of(&test, &cards[1].id).await;
    let (store, user) = (test.store.clone(), alice.clone());
    let patching = tokio::spawn(async move { store.patch_blocks(&batch, &user).await });
    gate.wait_for_waiting(1).await;
    let (store, user) = (test.store.clone(), alice.clone());
    let deleting =
        tokio::spawn(async move { store.delete_webhook_endpoint(&endpoint_id, &user).await });
    gate.wait_for_waiting(2).await;
    gate.open().await;
    let patched = patching.await.expect("ends");
    let deleted = deleting.await.expect("ends");
    assert!(
        matches!((&patched, &deleted), (Ok(()), Ok(true))),
        "{patched:?} {deleted:?}"
    );
    assert_eq!(rows(&test).await, 0, "the endpoint went with its rows");
}

/// A member an administrator takes out of the organization left by that
/// administrator's hand.
#[tokio::test]
async fn a_member_taken_out_left_by_the_hand_of_the_administrator() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &[WebhookEventType::MemberLeft]).await;
    let bob = common::user(&test, "bob").await;
    let removed = test
        .remove_org_member(&bob, &alice)
        .await
        .expect("taken out");
    assert!(matches!(removed, MemberRemoval::Removed(_)), "{removed:?}");
    let actors = test.texts_unchecked(
        "SELECT coalesce(actor_id::text, 'nobody') FROM webhook_deliveries \
         WHERE event_type = 'member.left'",
    );
    assert_eq!(actors.await.expect("read"), [alice.as_str()]);
}

/// An account erased while a write notes again a change it made, under endpoints it
/// registered and others, waits for the write, and the write for nothing the erasure
/// holds: both hold the endpoints before the rows, in one order.
#[tokio::test]
async fn an_account_erased_while_a_change_it_made_is_noted_again_waits_its_turn() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let instance = format!("UPDATE users SET is_admin = true WHERE id = '{alice}'");
    test.execute_unchecked(&instance).await.expect("set");
    let first = endpoint(&test, &alice, &[WebhookEventType::CardUpdated]).await;
    let carol = admin(&test, "carol").await;
    let second = endpoint(&test, &carol, &[WebhookEventType::CardUpdated]).await;
    assert!(first < second, "held in this order");
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut one = card(&board_id, "c");
    test.insert_block(&mut one, &alice).await.expect("stored");
    let titled = |title: &str| BlockPatch {
        title: Some(title.to_owned()),
        ..BlockPatch::default()
    };
    test.patch_block(&one.id, &titled("by carol"), &carol)
        .await
        .expect("a change of carol's is owed to both");
    let begun = test.begin_account_erasure(&carol, T0, Erasing::AtOnce);
    assert!(matches!(
        begun.await.expect("begun"),
        ErasureStart::Begun(_)
    ));
    crate::account_erasure::erase_from_organizations(&test, &carol, Erasing::AtOnce).await;

    let mut gate = Gate::before_the_change_under(&test, &first).await;
    let (store, user, card_id) = (test.store.clone(), alice.clone(), one.id.clone());
    let patching = tokio::spawn(async move {
        store
            .patch_block(&card_id, &titled("by alice"), &user)
            .await
    });
    gate.wait_for_waiting(1).await;
    let (store, user) = (test.store.clone(), carol.clone());
    let erasing = tokio::spawn(async move { store.finish_account_erasure(&user, T0).await });
    gate.wait_for_waiting(2).await;
    gate.open().await;
    let patched = patching.await.expect("ends");
    let erased = erasing.await.expect("ends");
    assert!(
        matches!((&patched, &erased), (Ok(_), Ok(ErasureEnd::Erased))),
        "{patched:?} {erased:?}"
    );
    let actors =
        test.texts_unchecked("SELECT coalesce(actor_id::text, 'nobody') FROM webhook_deliveries");
    assert_eq!(
        actors.await.expect("read"),
        ["nobody", "nobody"],
        "forgotten"
    );
}

/// A change noted as its endpoint is deleted is no error for want of the endpoint: the
/// deletion waits for the write, which holds the endpoint, and takes the row along.
#[tokio::test]
async fn a_change_noted_as_its_endpoint_is_deleted_goes_with_it() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    let endpoint_id = endpoint(&test, &alice, &[WebhookEventType::CardUpdated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut one = card(&board_id, "c");
    test.insert_block(&mut one, &alice).await.expect("stored");
    assert_eq!(rows(&test).await, 0, "nothing owed");
    let changed = BlockPatch {
        title: Some("c again".to_owned()),
        ..BlockPatch::default()
    };

    let mut gate = Gate::before_the_row_of(&test, &one.id).await;
    let (store, user, card_id) = (test.store.clone(), alice.clone(), one.id.clone());
    let patching = tokio::spawn(async move { store.patch_block(&card_id, &changed, &user).await });
    gate.wait_for_waiting(1).await;
    let (store, user) = (test.store.clone(), alice.clone());
    let deleting =
        tokio::spawn(async move { store.delete_webhook_endpoint(&endpoint_id, &user).await });
    // The deletion ends, or waits for the write.
    let met = async {
        while !deleting.is_finished() && gate.waiting().await < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), met)
        .await
        .expect("the deletion ends or waits");
    gate.open().await;
    let patched = patching.await.expect("ends");
    let deleted = deleting.await.expect("ends");
    assert!(
        matches!((&patched, &deleted), (Ok(_), Ok(true))),
        "{patched:?} {deleted:?}"
    );
    assert_eq!(rows(&test).await, 0, "the endpoint went with its rows");
}
