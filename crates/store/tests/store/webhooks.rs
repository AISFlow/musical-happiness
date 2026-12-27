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

use std::time::Duration;

use fvoci_model::{
    Block, BlockPatch, BlockPatchBatch, BlockType, Container, ContainerVisibility, DuplicateAs,
    OrgRole, TEMPLATE_FIELD, WebhookDelivery, WebhookDeliveryError, WebhookDeliveryState,
    WebhookEventType, WebhookPayload, WebhookPayloadFormat, new_id,
};
use fvoci_store::{
    Attempt, ClaimLimits, ClaimedDelivery, CopyChanges, CopyTitles, DeliveryLimits, EndpointChange,
    EndpointMade, Erasing, ErasureEnd, ErasureStart, MemberRemoval, NewEndpointRow, Paging,
    Redelivery, Settled, Store, StoreError,
};

use crate::account_erasure::{erase, erase_from_organizations};
use crate::calls::{read, run};
use crate::common::{self, TestStore, connect_past_the_store};
use crate::rows::new_block;

const T0: i64 = 1_800_000_000_000;

/// When most tests claim: every row they note is due.
const NOW: i64 = T0 * 2;

const DAY: i64 = 24 * 60 * 60 * 1000;

const CREATED: &[WebhookEventType] = &[WebhookEventType::CardCreated];
const UPDATED: &[WebhookEventType] = &[WebhookEventType::CardUpdated];

/// An administrator of the test's organization.
pub(crate) async fn admin(test: &TestStore, username: &str) -> String {
    let user_id = common::user(test, username).await;
    set_org_role(test, &user_id, OrgRole::Admin).await;
    user_id
}

async fn set_org_role(store: &Store, user_id: &str, role: OrgRole) {
    let role = role.as_str();
    run(
        store,
        format!("UPDATE organization_members SET role = '{role}' WHERE user_id = '{user_id}'"),
    )
    .await;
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
        payload_format: WebhookPayloadFormat::Fvoci,
        secret_sealed: "sealed",
    };
    let made = store.create_webhook_endpoint(row, actor).await;
    assert!(matches!(made, Ok(EndpointMade::Made(_))), "registered");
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
    let stored = store.insert_container(&mut board, actor).await;
    stored.expect("the board is stored");
    board.id
}

/// A card of `board_id` titled `title`, to store.
pub(crate) fn card(board_id: &str, title: &str) -> Block {
    Block {
        title: title.to_owned(),
        ..new_block(board_id, "", BlockType::Card)
    }
}

/// How many deliveries there are, of every organization.
pub(crate) async fn rows(store: &Store) -> i64 {
    let rows = store.system().count_rows("webhook_deliveries").await;
    rows.expect("counted")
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

/// Room for every row the tests note, where how many are under way is not what is tried.
const OPEN: ClaimLimits = ClaimLimits {
    rows: 10,
    per_endpoint: 10,
    per_org: 10,
};

async fn claim_as(store: &Store, now: i64, limits: ClaimLimits) -> Vec<ClaimedDelivery> {
    let system = store.system();
    let claimed = system.claim_webhook_deliveries(now, now + 60_000, limits);
    claimed.await.expect("claimed")
}

async fn claim(store: &Store, now: i64) -> Vec<ClaimedDelivery> {
    claim_as(store, now, OPEN).await
}

/// Settles the attempt, one that failed to be tried again a second after it.
async fn settle(store: &Store, claimed: &ClaimedDelivery, attempt: Attempt) -> Settled {
    let (system, retry_at) = (store.system(), attempt.at + 1000);
    let settled = system.settle_webhook_delivery(claimed, attempt, retry_at, LIMITS);
    settled.await.expect("settled")
}

/// Removes what settled before `cutoff`.
async fn purge(store: &Store, cutoff: i64) -> u64 {
    let purged = store.system().purge_webhook_deliveries(cutoff).await;
    purged.expect("purged")
}

/// Whether an endpoint is turned on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turned {
    On,
    Off,
}

/// An organization's administrator, an endpoint and a board of theirs.
struct Hooked {
    test: TestStore,
    alice: String,
    endpoint: String,
    board: String,
}

impl std::ops::Deref for Hooked {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Hooked {
    /// The endpoint hears of `events`.
    async fn hearing(events: &[WebhookEventType]) -> Self {
        let test = common::setup().await;
        let alice = admin(&test, "alice").await;
        let endpoint = endpoint(&test, &alice, events).await;
        let board = board(&test, &test.workspace_id, &alice).await;
        Self {
            test,
            alice,
            endpoint,
            board,
        }
    }

    /// The endpoint is owed a delivery, of one card.
    async fn owed_one() -> Self {
        let hooked = Self::hearing(CREATED).await;
        hooked.write(&["c"]).await;
        hooked
    }

    /// Stores a card of each title, together.
    async fn write(&self, titles: &[&str]) -> Vec<Block> {
        let cards = titles.iter().map(|title| card(&self.board, title));
        let mut cards: Vec<Block> = cards.collect();
        let stored = self.insert_blocks(&mut cards, &self.alice).await;
        stored.expect("stored");
        cards
    }

    /// Asks again for a delivery to the endpoint, of `most` the organization may ask for.
    async fn ask_again(&self, event_id: &str, most: i64) -> Redelivery {
        let asked = self.redeliver_webhook(&self.endpoint, event_id, most, &self.alice);
        asked.await.expect("asked")
    }

    async fn turn(&self, to: Turned) {
        let change = EndpointChange {
            enabled: Some(to == Turned::On),
            ..EndpointChange::default()
        };
        let changed = self.change_webhook_endpoint(&self.endpoint, change, &self.alice);
        changed.await.expect("changed").expect("there");
    }

    /// The log of the endpoint's deliveries.
    async fn log(&self) -> Vec<WebhookDelivery> {
        let paging = Paging {
            page: 0,
            per_page: std::num::NonZeroU32::new(10).expect("ten"),
        };
        let log = self.webhook_deliveries(&self.endpoint, paging).await;
        log.expect("the log reads rows due at no time too")
    }

    /// How many rows still to be posted are due at no time.
    async fn due_at_no_time(&self) -> usize {
        let parked = "SELECT state FROM webhook_deliveries \
                      WHERE state = 'pending' AND due_at IS NULL";
        read(self, parked).await.len()
    }

    /// Alice runs the server too, for when another administrator is erased.
    async fn alice_runs_the_server(&self) {
        let alice = &self.alice;
        let instance = format!("UPDATE users SET is_admin = true WHERE id = '{alice}'");
        run(self, instance).await;
    }

    /// Begins the erasure of `carol`, once her organizations are left.
    async fn begin_erasing(&self, carol: &str) {
        self.alice_runs_the_server().await;
        let begun = self.begin_account_erasure(carol, T0, Erasing::AtOnce).await;
        assert!(matches!(begun, Ok(ErasureStart::Begun(_))), "{begun:?}");
        erase_from_organizations(self, carol, Erasing::AtOnce).await;
    }
}

/// Another organization, reached by its handle, with its workspace and an administrator
/// of it, `name`.
async fn another(test: &TestStore, name: &str) -> (Store, String, String) {
    let system = test.system();
    let (org_id, workspace_id) = common::organization(&system, name).await;
    let org = test.for_org(&org_id).expect("a handle");
    let user_id = common::user(&org, &format!("admin-{name}")).await;
    set_org_role(&org, &user_id, OrgRole::Admin).await;
    (org, workspace_id, user_id)
}

fn retitled(title: &str) -> BlockPatch {
    BlockPatch {
        title: Some(title.to_owned()),
        ..BlockPatch::default()
    }
}

/// Holds the statements that write `webhook_deliveries`, until [`Gate::open`]: a trigger of
/// the test's, installed as the owner of the tables, waits for an advisory lock the gate
/// holds.
struct Gate {
    conn: sqlx::PgConnection,
    key: i64,
}

impl Gate {
    /// Holds every statement that writes `event` (`INSERT`, `UPDATE`) to the outbox at its
    /// end, with what it holds.
    async fn close(test: &TestStore, event: &str) -> Self {
        Self::with_seam(test, &format!("AFTER {event}"), "STATEMENT").await
    }

    /// Holds the statement that writes a row of the card `card_id` to the outbox before
    /// the row is written, with what the statement holds by then.
    async fn before_the_row_of(test: &TestStore, card_id: &str) -> Self {
        let row = format!("ROW WHEN (NEW.card_id = '{card_id}'::uuid)");
        Self::with_seam(test, "BEFORE INSERT", &row).await
    }

    /// Holds the statement that notes a change again under the endpoint `endpoint_id`
    /// once it holds the row, before the row is written, with what it holds by then.
    async fn before_the_change_under(test: &TestStore, endpoint_id: &str) -> Self {
        let row = format!("ROW WHEN (OLD.endpoint_id = '{endpoint_id}'::uuid)");
        Self::with_seam(test, "BEFORE UPDATE", &row).await
    }

    /// A gate the test holds, with its trigger at `time` of each `each`.
    async fn with_seam(test: &TestStore, time: &str, each: &str) -> Self {
        let mut conn = connect_past_the_store(&test.administrator_database_connection()).await;
        let key = sqlx::query_scalar("SELECT pg_backend_pid()::bigint").fetch_one(&mut conn);
        let key: i64 = key.await.expect("the connection has an identifier");
        let seam = format!(
            "SELECT pg_advisory_lock({key}::bigint); \
             CREATE FUNCTION hold_outbox() RETURNS trigger LANGUAGE plpgsql AS $$ \
             BEGIN PERFORM pg_advisory_xact_lock({key}::bigint); RETURN NEW; END $$; \
             CREATE TRIGGER hold_outbox {time} ON webhook_deliveries \
             FOR EACH {each} EXECUTE FUNCTION hold_outbox()"
        );
        let seam = sqlx::raw_sql(sqlx::AssertSqlSafe(seam));
        let installed = seam.execute(&mut conn).await;
        installed.expect("the gate is closed, and its test-only seam installed");
        Self { conn, key }
    }

    /// Waits until `count` connections to the test's database wait for a lock: those
    /// the gate holds, and those that wait for them.
    async fn wait_for_waiting(&mut self, count: i64) {
        let waiting = async {
            while self.waiting().await < count {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let waiting = tokio::time::timeout(Duration::from_secs(10), waiting);
        waiting.await.expect("the writes wait");
    }

    /// How many connections to the test's database wait for a lock now.
    async fn waiting(&mut self) -> i64 {
        let waiting = sqlx::query_scalar(
            "SELECT count(*) FROM pg_locks AS l JOIN pg_stat_activity AS a \
             ON a.pid = l.pid WHERE NOT l.granted AND a.datname = current_database()",
        );
        let waiting = waiting.fetch_one(&mut self.conn).await;
        waiting.expect("the waiting can be observed")
    }

    /// Lets the statements held go on.
    async fn open(mut self) {
        let unlock = sqlx::query("SELECT pg_advisory_unlock($1)").bind(self.key);
        let unlocked = unlock.execute(&mut self.conn).await;
        unlocked.expect("the writes can finish");
    }
}

/// Runs `first` until the gate stops it, then `second` until it waits too, for the first,
/// and opens the gate: what the two answered.
fn meet<A, B>(
    mut gate: Gate,
    first: impl Future<Output = A>,
    second: impl Future<Output = B>,
) -> impl Future<Output = (A, B)> {
    let (first, second) = (Box::pin(first), Box::pin(second));
    async move {
        tokio::join!(first, async {
            gate.wait_for_waiting(1).await;
            let (second, ()) = tokio::join!(second, async {
                gate.wait_for_waiting(2).await;
                gate.open().await;
            });
            second
        })
    }
}

#[tokio::test]
async fn an_event_is_noted_with_its_write_and_goes_with_it() {
    let test = Hooked::hearing(CREATED).await;
    let made = test.write(&["Secret title"]).await.remove(0);
    assert_eq!(rows(&test).await, 1);

    // The first card is written and noted before the second is refused, for a parent
    // that is not there: neither stays.
    let mut both = [card(&test.board, "one"), card(&test.board, "two")];
    both[1].parent_id = new_id();
    assert!(test.insert_blocks(&mut both, &test.alice).await.is_err());
    assert_eq!(rows(&test).await, 1, "the rolled back write left nothing");

    let claimed = claim(&test, NOW).await;
    assert_eq!(claimed.len(), 1);
    let event = &claimed[0].event;
    assert_eq!(event.organization_id, test.org_id);
    assert_eq!(event.actor_id.as_ref(), Some(&test.alice));
    let WebhookPayload::CardCreated(told) = &event.payload else {
        panic!("{event:?}");
    };
    assert_eq!((&told.board_id, &told.card_id), (&test.board, &made.id));
    let body = serde_json::to_string(event).expect("JSON");
    assert!(!body.contains("Secret title"), "identifiers alone: {body}");
}

/// A claim never settled comes back under the same event, and what settles after its
/// lease ended settles nothing: it leaves the lease of the post after it as it is.
#[tokio::test]
async fn a_claim_never_settled_comes_back_under_the_same_event() {
    let test = Hooked::owed_one().await;
    let first = claim(&test, NOW).await;
    assert_eq!(first.len(), 1);
    let held = claim(&test, NOW + 59_000).await;
    assert!(held.is_empty(), "held by its lease");
    // The server that claimed it stopped: past the lease it is due again.
    let again = claim(&test, NOW + 60_001).await;
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].event.id, first[0].event.id, "the same event");
    assert_eq!(again[0].attempt, 2);
    // The first claim settles nothing: it is not the latest attempt.
    for late in [failed(NOW + 60_002), delivered(NOW + 60_002)] {
        assert_eq!(settle(&test, &first[0], late).await, Settled::Stale);
    }
    let leased = "SELECT state FROM webhook_deliveries WHERE leased_until IS NOT NULL";
    assert_eq!(read(&test, leased).await, ["pending"], "the lease stays");
}

#[tokio::test]
async fn failures_are_retried_then_failed_and_a_failing_endpoint_is_turned_off() {
    let test = Hooked::hearing(CREATED).await;
    test.write(&["a"]).await;
    test.write(&["b"]).await;
    let mut outcomes = Vec::new();
    // Two events, three attempts each: the fourth failure in a row turns it off.
    for now in [NOW, NOW + 2000, NOW + 4000] {
        for claimed in claim(&test, now).await {
            outcomes.push(settle(&test, &claimed, failed(now)).await);
        }
    }
    let [done, off] = [Settled::Done, Settled::EndpointDisabled];
    assert_eq!(outcomes, [done, done, done, off]);
    let endpoint = test.webhook_endpoint(&test.endpoint).await.expect("read");
    let endpoint = endpoint.expect("there");
    assert_eq!((endpoint.enabled, endpoint.failures), (false, 4));
    let told = format!(
        "SELECT recipient_id::text FROM notification_outbox \
         WHERE kind = 'webhook_disabled' AND block_id = '{}'",
        test.endpoint
    );
    let told = read(&test, told).await;
    assert_eq!(told, [&*test.alice], "its administrator is to be told");
    let later = NOW + 10_000_000;
    assert!(claim(&test, later).await.is_empty(), "nothing is posted");
    let states = "SELECT state FROM webhook_deliveries ORDER BY state";
    let kept = read(&test, states).await;
    assert_eq!(kept, ["pending", "pending"], "kept until it is on again");
    // The log tells how the latest attempt went.
    let log = test.log().await;
    assert_eq!(log.len(), 2);
    for delivery in &log {
        assert_eq!(delivery.state, WebhookDeliveryState::Pending);
        assert_eq!(delivery.attempts, 2, "{delivery:?}");
        assert_eq!(delivery.last_status, Some(500));
        assert_eq!(delivery.last_latency_ms, Some(5));
        assert_eq!(delivery.last_error, Some(WebhookDeliveryError::Status));
        assert_eq!(delivery.next_attempt_at, None, "{delivery:?}");
    }

    // Turned on again, with its failures forgotten, what it was owed is posted.
    test.turn(Turned::On).await;
    let claimed = claim(&test, later).await;
    assert_eq!(claimed.len(), 2);
    for claimed in claimed {
        assert_eq!(settle(&test, &claimed, failed(later)).await, Settled::Done);
    }
    let ended = read(&test, states).await;
    assert_eq!(ended, ["failed", "failed"], "past the most attempts");
}

#[tokio::test]
async fn nothing_crosses_organizations_and_an_own_space_has_no_endpoint() {
    let test = Hooked::hearing(&WebhookEventType::ALL).await;
    let (other, workspace_id, bob) = another(&test, "other").await;
    let other_board = board(&other, &workspace_id, &bob).await;
    let stored = other.insert_block(&mut card(&other_board, "x"), &bob).await;
    stored.expect("stored");
    assert_eq!(rows(&test).await, 0, "the other one has no endpoint");

    let (alice, system) = (&test.alice, test.system());
    let own = format!("SELECT id::text FROM organizations WHERE owner_id = '{alice}'");
    let own = read(&system, own).await.remove(0);
    let refused = format!(
        "INSERT INTO webhook_endpoints (id, org_id, url, events, secret_sealed, \
         created_at, updated_at, secret_rotated_at) VALUES ('{}', '{own}', \
         'https://hooks.example.com/in', '[\"card.created\"]', 's', now(), now(), now())",
        new_id()
    );
    let refused = system.execute_unchecked(&refused).await;
    assert!(refused.is_err(), "an own space has no endpoint");
}

/// A delivery asked for again while its post is under way waits for that post, and what
/// that settles is the request before: it is posted again, with every attempt again.
#[tokio::test]
async fn a_delivery_asked_for_again_while_it_is_posted_is_posted_again() {
    let test = Hooked::owed_one().await;
    let first = claim(&test, NOW).await;
    assert_eq!(first.len(), 1);
    let asked = test.ask_again(&first[0].event.id, 100).await;
    assert_eq!(asked, Redelivery::Queued);
    let beside = claim(&test, NOW + 50).await;
    assert!(beside.is_empty(), "its post is under way");
    let late = settle(&test, &first[0], delivered(NOW + 100)).await;
    assert_eq!(late, Settled::Stale);
    let again = claim(&test, NOW + 200).await;
    assert_eq!(again.len(), 1, "due again at once");
    assert_eq!(again[0].attempt, 1, "with every attempt again");
    let settled = settle(&test, &again[0], delivered(NOW + 300)).await;
    assert_eq!(settled, Settled::Done);
    assert!(claim(&test, NOW + 400).await.is_empty(), "delivered");
}

#[tokio::test]
async fn a_settled_delivery_is_kept_from_when_it_settled() {
    let test = Hooked::owed_one().await;
    // Noted now and tried for a day before it went through.
    let claimed = claim(&test, NOW).await;
    let at = NOW + DAY;
    let settled = settle(&test, &claimed[0], delivered(at)).await;
    assert_eq!(settled, Settled::Done);
    assert_eq!((purge(&test, at).await, rows(&test).await), (0, 1), "kept");
    assert_eq!((purge(&test, at + 1).await, rows(&test).await), (1, 0));
}

#[tokio::test]
async fn settling_and_deleting_an_endpoint_wait_for_each_other() {
    let mut test = Hooked::hearing(CREATED).await;
    for round in 0..4 {
        test.write(&["0", "1", "2", "3", "4", "5", "6", "7"]).await;
        let claimed = claim(&test, NOW + round).await;
        assert_eq!(claimed.len(), 8);
        let settling = async {
            for one in &claimed {
                // Settled, or left for the endpoint gone.
                settle(&test, one, failed(NOW)).await;
            }
        };
        let deleting = test.delete_webhook_endpoint(&test.endpoint, &test.alice);
        let ((), deleted) = tokio::join!(settling, deleting);
        deleted.expect("deleted");
        assert_eq!(rows(&test).await, 0, "its deliveries went with it");
        test.endpoint = endpoint(&test, &test.alice, CREATED).await;
    }
}

#[tokio::test]
async fn an_erased_account_registered_no_endpoint() {
    let test = Hooked::hearing(CREATED).await;
    let carol = admin(&test, "carol").await;
    let hers = endpoint(&test, &carol, CREATED).await;
    test.alice_runs_the_server().await;
    erase(&test, &carol, Erasing::AtOnce, T0).await;
    let kept = test.webhook_endpoint(&hers).await.expect("read");
    assert_eq!(kept.expect("the endpoint stays").created_by, None);
}

#[tokio::test]
async fn a_board_copied_whole_posts_none_of_its_cards() {
    const TITLES: CopyTitles = CopyTitles {
        copy_of: |title| format!("{title} copy"),
        new_template: "New board template",
    };
    let test = Hooked::hearing(&WebhookEventType::ALL).await;
    let cards = test.write(&["one", "two"]).await;
    assert_eq!(rows(&test).await, 2, "the cards made");

    let copied = test.duplicate_container(
        &test.board,
        &test.alice,
        Some(&test.workspace_id),
        DuplicateAs::Copy,
        &TITLES,
        CopyChanges::default(),
    );
    let (copy, _) = copied.await.expect("the board is copied");
    assert_eq!(rows(&test).await, 2, "no card of the copy");
    // The bodies a copy is given once its files are copied are the rest of it.
    let mut blocks = copy.blocks.iter();
    let a_card = blocks.find(|block| block.block_type == BlockType::Card);
    let bodies = vec![(a_card.expect("a card").id.clone(), None)];
    let given = test.replace_bodies_as_written(&copy.containers[0].id, bodies);
    given.await.expect("given");
    assert_eq!(rows(&test).await, 2, "no change of the copy");

    let (board, alice) = (&test.board, &test.alice);
    let alone = common::duplicate_card(&test, board, &cards[0].id, alice, DuplicateAs::Copy);
    alone.await.expect("the card is copied");
    assert_eq!(rows(&test).await, 3, "copied alone, on a board there is");
}

/// A change noted twice before it is tried is one. A change of a card whose earlier change
/// is still to be posted holds that row until its write commits: a claim made meanwhile
/// passes it by, and it is posted after the write, when what it tells of is there to be
/// read.
#[tokio::test]
async fn a_change_noted_while_a_claim_is_made_is_posted_after_its_write() {
    let test = Hooked::hearing(UPDATED).await;
    let mut made = test.write(&["a"]).await.remove(0);
    for title in ["b", "c"] {
        made.title = title.to_owned();
        let changed = test.insert_block(&mut made, &test.alice).await;
        changed.expect("changed");
    }
    assert_eq!(rows(&test).await, 1, "a change still to be posted");

    // The next change's write stops once its outbox statement is done, until let go.
    let mut gate = Gate::close(&test, "INSERT").await;
    made.title = "d".to_owned();
    let (written, ()) = tokio::join!(test.insert_block(&mut made, &test.alice), async {
        gate.wait_for_waiting(1).await;
        assert!(claim(&test, NOW).await.is_empty(), "the held row");
        gate.open().await;
    });
    written.expect("the change is stored");
    let claimed = claim(&test, NOW + 1).await;
    assert_eq!(claimed.len(), 1, "posted after the write");
    let payload = &claimed[0].event.payload;
    assert!(matches!(payload, WebhookPayload::CardUpdated(_)));
}

/// How many of the claimed rows are the endpoint's.
fn of(claimed: &[ClaimedDelivery], endpoint_id: &str) -> usize {
    let of_it = claimed.iter().filter(|one| one.endpoint_id == endpoint_id);
    of_it.count()
}

/// The limits a server claims with, but for how many of an organization.
const fn limits(per_org: i64) -> ClaimLimits {
    ClaimLimits {
        rows: 16,
        per_endpoint: 2,
        per_org,
    }
}

/// A claim goes from endpoint to endpoint: each organization's first row before any
/// one's second, no more of one endpoint than [`ClaimLimits::per_endpoint`] under way,
/// nor of one organization than [`ClaimLimits::per_org`], whatever its backlog.
#[tokio::test]
async fn a_claim_takes_no_more_of_an_endpoint_or_an_organization_than_may_be_under_way() {
    let test = Hooked::hearing(CREATED).await;
    let busy = &test.endpoint;
    let quiet = endpoint(&test, &test.alice, &[WebhookEventType::CardDeleted]).await;
    let backlog = test.write(&["0", "1", "2", "3", "4", "5"]).await;
    // Due after the whole backlog of the other endpoint.
    let trashed = test.delete_block(&backlog[5].id, &test.alice).await;
    trashed.expect("trashed");
    let (other, workspace_id, bob) = another(&test, "other").await;
    let theirs = endpoint(&other, &bob, CREATED).await;
    let their_board = board(&other, &workspace_id, &bob).await;
    let stored = other.insert_block(&mut card(&their_board, "x"), &bob).await;
    stored.expect("stored");

    let first = claim_as(&test, NOW, limits(2)).await;
    assert_eq!(
        (of(&first, busy), of(&first, &quiet), of(&first, &theirs)),
        (1, 1, 1),
        "two of the organization's: the busy endpoint's first, then the other's"
    );
    let second = claim_as(&test, NOW + 1, limits(10)).await;
    let taken = (second.len(), of(&second, busy));
    assert_eq!(taken, (1, 1), "two of the busy endpoint's under way");
    let none = claim_as(&test, NOW + 2, limits(10)).await;
    assert!(none.is_empty(), "two under way, no more");
    let settled = settle(&test, &second[0], delivered(NOW + 3)).await;
    assert_eq!(settled, Settled::Done);
    let third = claim_as(&test, NOW + 4, limits(10)).await;
    let taken = (third.len(), of(&third, busy));
    assert_eq!(taken, (1, 1), "one ended, one more");
    // A lease that ran out is a post under way no more: a server that stopped holds
    // up nothing past it.
    let later = claim_as(&test, NOW + 120_000, limits(10)).await;
    assert_eq!((of(&later, busy), of(&later, &quiet)), (2, 1), "{later:?}");
}

/// More organizations owe rows than a claim takes: the one served the longest ago has
/// its turn first, so the newest of seventeen is posted in the second claim, not after
/// the older backlogs of the sixteen.
#[tokio::test]
async fn an_organization_has_its_turn_past_the_backlogs_of_sixteen_others() {
    let test = common::setup().await;
    let mut newest = String::new();
    for n in 0..17 {
        let (org, workspace_id, user_id) = another(&test, &format!("org{n}")).await;
        newest = endpoint(&org, &user_id, CREATED).await;
        let board_id = board(&org, &workspace_id, &user_id).await;
        let backlog = if n < 16 { 4 } else { 1 };
        let cards = (0..backlog).map(|k| card(&board_id, &k.to_string()));
        let mut cards: Vec<Block> = cards.collect();
        let stored = org.insert_blocks(&mut cards, &user_id).await;
        stored.expect("stored");
    }
    // The sixteen backlogs are due before the newest row, by an hour.
    let older = format!(
        "UPDATE webhook_deliveries SET due_at = due_at - interval '1 hour' \
         WHERE endpoint_id <> '{newest}'"
    );
    run(&test.system(), older).await;

    let first = claim_as(&test, NOW, limits(4)).await;
    let taken = (first.len(), of(&first, &newest));
    assert_eq!(taken, (16, 0), "the sixteen older first, one each");
    for claimed in &first {
        let settled = settle(&test, claimed, delivered(NOW)).await;
        assert_eq!(settled, Settled::Done);
    }
    let second = claim_as(&test, NOW + 1, limits(4)).await;
    assert_eq!(of(&second, &newest), 1, "before the sixteen's second rows");
}

/// An endpoint turned off has the rows still to be posted to it due at no time, but a
/// post under way, which settles as it goes; turned on again, they are due at once.
#[tokio::test]
async fn an_endpoint_that_is_off_has_its_rows_due_at_no_time_until_it_is_on() {
    let test = Hooked::hearing(CREATED).await;
    test.write(&["0", "1", "2", "3"]).await;
    let two = ClaimLimits { rows: 2, ..OPEN };
    let under_way = claim_as(&test, NOW, two).await;
    assert_eq!(under_way.len(), 2);

    test.turn(Turned::Off).await;
    assert_eq!(test.due_at_no_time().await, 2, "but the posts under way");
    let made_due = test.system().make_webhook_deliveries_due(NOW).await;
    made_due.expect("made due");
    assert!(claim(&test, NOW + 1).await.is_empty(), "nothing is posted");
    // The posts under way settle: one goes through, one waits with the rest.
    for (one, attempt) in under_way.iter().zip([delivered(NOW + 2), failed(NOW + 2)]) {
        assert_eq!(settle(&test, one, attempt).await, Settled::Done);
    }
    assert_eq!(test.due_at_no_time().await, 3);
    let mut log = test.log().await;
    log.retain(|one| one.state == WebhookDeliveryState::Pending);
    assert_eq!(log.len(), 3);
    for waiting in &log {
        assert_eq!(waiting.next_attempt_at, None, "{waiting:?}");
    }

    test.turn(Turned::On).await;
    assert_eq!(test.due_at_no_time().await, 0);
    assert_eq!(claim(&test, NOW + 3).await.len(), 3, "due at once");
}

/// An endpoint has one test at most still to be posted: asked for another, that one
/// is answered, due now unless its post is under way.
#[tokio::test]
async fn an_endpoint_has_one_test_still_to_be_posted() {
    let test = Hooked::hearing(CREATED).await;
    let ask = async || {
        let event_id = new_id();
        let noted = test.note_webhook_test(&test.endpoint, &event_id, &test.alice);
        noted.await.expect("noted").expect("the endpoint is on")
    };
    let first = ask().await;
    assert_eq!(ask().await, first, "the same test");
    assert_eq!(rows(&test).await, 1);

    let tried = claim(&test, NOW).await;
    let system = test.system();
    let backed_off = system.settle_webhook_delivery(&tried[0], failed(NOW), T0 * 3, LIMITS);
    assert_eq!(backed_off.await.expect("settled"), Settled::Done);
    let waiting = claim(&test, NOW + 1).await;
    assert!(waiting.is_empty(), "waiting to be tried again");
    assert_eq!(ask().await.event_id, first.event_id);
    let again = claim(&test, NOW + 2).await;
    assert_eq!(again.len(), 1, "due now, asked for again");
    assert_eq!(ask().await.event_id, first.event_id);
    let beside = claim(&test, NOW + 3).await;
    assert!(beside.is_empty(), "its post under way, it is left to it");
    let went = settle(&test, &again[0], delivered(NOW + 4)).await;
    assert_eq!(went, Settled::Done);
    let second = ask().await.event_id;
    assert_ne!(second, first.event_id, "a new test once it went");
    assert_eq!(rows(&test).await, 2);
}

impl Hooked {
    /// Posts what is owed, every post going through, and says which events those were.
    async fn deliver(&self, now: i64) -> Vec<String> {
        let mut events = Vec::new();
        for claimed in claim(self, now).await {
            let went = settle(self, &claimed, delivered(now)).await;
            assert_eq!(went, Settled::Done, "the post went through");
            events.push(claimed.event.id);
        }
        events
    }
}

/// An organization has no more deliveries asked for again and not yet settled than it
/// may: one asked for again twice counts once, and one that settles makes room.
#[tokio::test]
async fn an_organization_asks_again_for_so_many_deliveries_at_once() {
    let test = Hooked::hearing(CREATED).await;
    test.write(&["0", "1", "2"]).await;
    let events = test.deliver(NOW).await;
    let ask = async |event: &str| test.ask_again(event, 2).await;
    assert_eq!(ask(&events[0]).await, Redelivery::Queued);
    assert_eq!(ask(&events[1]).await, Redelivery::Queued);
    assert_eq!(ask(&events[2]).await, Redelivery::TooMany);
    assert_eq!(ask(&events[0]).await, Redelivery::Queued, "counted once");
    let mut again = claim(&test, NOW + 1).await;
    again.retain(|one| one.event.id == events[0]);
    let went = settle(&test, &again[0], delivered(NOW + 2)).await;
    assert_eq!(went, Settled::Done);
    assert_eq!(ask(&events[2]).await, Redelivery::Queued, "one settled");
}

/// For a day after a rotation the secret it replaced is claimed with the new one, to
/// sign beside it; then it is not, and the drain's retention forgets it.
#[tokio::test]
async fn a_rotated_secret_signs_beside_the_new_one_for_a_day() {
    let test = Hooked::owed_one().await;
    let rotate = async |sealed: &str| {
        let change = EndpointChange {
            secret_sealed: Some(sealed),
            ..EndpointChange::default()
        };
        let rotated = test.change_webhook_endpoint(&test.endpoint, change, &test.alice);
        let rotated = rotated.await.expect("rotated").expect("there");
        rotated.secret_rotated_at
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
    let previous = "SELECT COALESCE(previous_secret_sealed, 'none') FROM webhook_endpoints";
    assert_eq!(read(&test, previous).await, ["sealed again"]);
    purge(&test, 0).await;
    assert_eq!(read(&test, previous).await, ["sealed again"], "kept a day");
    let a_day_ago = "UPDATE webhook_endpoints SET secret_rotated_at = now() - interval '25 hours'";
    run(&test, a_day_ago).await;
    purge(&test, 0).await;
    assert_eq!(read(&test, previous).await, ["none"], "forgotten");
}

/// A settled delivery asked for again while the retention's purge picks it stays: the
/// purge deletes the row as the request left it, settled no more.
#[tokio::test]
async fn a_delivery_asked_for_again_while_the_purge_picks_it_stays() {
    let test = Hooked::owed_one().await;
    let event = test.deliver(NOW).await.remove(0);
    // The request's write stops once done, until let go; the purge waits for its row.
    let gate = Gate::close(&test, "UPDATE").await;
    let met = meet(gate, test.ask_again(&event, 100), purge(&test, NOW + 1)).await;
    assert_eq!(met, (Redelivery::Queued, 0), "settled no more");
    assert_eq!(claim(&test, NOW + 2).await.len(), 1, "posted again");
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
    let test = Hooked::owed_one().await;
    assert_eq!(claim(&test, NOW).await.len(), 1, "under way");
    test.turn(Turned::Off).await;
    assert_eq!(purge(&test, NOW).await, 0, "under way still");
    run(&test, LEASE_PAST).await;
    assert_eq!(purge(&test, NOW).await, 1, "its lease past");
    assert_eq!(rows(&test).await, 0);
}

/// Rows of an endpoint that is off, past the retention, stay when the endpoint is
/// turned on while the purge picks them: one due at no time, and one whose post was
/// under way and never settled. Due again, with no lease, they are the purge's no more.
#[tokio::test]
async fn rows_of_an_endpoint_turned_on_while_the_purge_picks_them_stay() {
    let test = Hooked::owed_one().await;
    assert_eq!(claim(&test, NOW).await.len(), 1, "under way");
    test.write(&["d"]).await;
    test.turn(Turned::Off).await;
    run(&test, LEASE_PAST).await;

    let gate = Gate::close(&test, "UPDATE").await;
    let ((), purged) = meet(gate, test.turn(Turned::On), purge(&test, NOW)).await;
    assert_eq!(purged, 0, "due again");
    assert_eq!(claim(&test, NOW).await.len(), 2, "posted");
}

/// A test asked for again while a new one is being noted waits for it, then is refused
/// (`webhook_deliveries_pending_test_key`): an endpoint has one test still to be posted.
#[tokio::test]
async fn a_test_asked_for_again_while_another_is_noted_waits_and_is_refused() {
    let test = Hooked::hearing(CREATED).await;
    let note = async || {
        let event_id = new_id();
        let noted = test.note_webhook_test(&test.endpoint, &event_id, &test.alice);
        let noted = noted.await.expect("noted").expect("the endpoint is on");
        noted.event_id
    };
    let first = note().await;
    test.deliver(NOW).await;

    let gate = Gate::close(&test, "INSERT").await;
    let (second, asked) = meet(gate, note(), test.ask_again(&first, 100)).await;
    assert_ne!(second, first);
    assert_eq!(asked, Redelivery::TestPending, "not refused by the index");

    // Once the other went, the first is asked for again.
    assert_eq!(test.deliver(NOW + 1).await, [second]);
    assert_eq!(test.ask_again(&first, 100).await, Redelivery::Queued);
}

/// Two deliveries asked for again at once, where the organization may ask for one more,
/// are answered one after the other: the second finds the first, and is refused.
#[tokio::test]
async fn two_deliveries_asked_for_again_at_once_take_the_last_place_in_turn() {
    let test = Hooked::hearing(CREATED).await;
    test.write(&["0", "1"]).await;
    let events = test.deliver(NOW).await;
    let gate = Gate::close(&test, "UPDATE").await;
    let [first, second] = [&events[0], &events[1]].map(|event| test.ask_again(event, 1));
    let met = meet(gate, first, second).await;
    assert_eq!(met, (Redelivery::Queued, Redelivery::TooMany));
}

/// A receiver may answer with any status of three digits, not only those HTTP names:
/// one past 599 is kept as it came, a failure like any other.
#[tokio::test]
async fn a_status_past_599_is_kept_as_a_failure() {
    let test = Hooked::owed_one().await;
    let tried = claim(&test, NOW).await;
    let odd = Attempt {
        status: Some(999),
        ..failed(NOW)
    };
    assert_eq!(settle(&test, &tried[0], odd).await, Settled::Done);
    let kept = "SELECT last_status::text FROM webhook_deliveries";
    assert_eq!(read(&test, kept).await, ["999"]);
}

/// A delivery asked for again while its post is under way keeps no lease of that
/// post: settling late, the post leaves no place of its endpoint taken.
#[tokio::test]
async fn a_delivery_asked_for_again_frees_the_place_of_the_post_before() {
    let test = Hooked::hearing(CREATED).await;
    test.write(&["0", "1"]).await;
    let first = claim_as(&test, NOW, limits(4)).await;
    assert_eq!(first.len(), 2);
    for claimed in &first {
        let asked = test.ask_again(&claimed.event.id, 100).await;
        assert_eq!(asked, Redelivery::Queued);
        let late = settle(&test, claimed, delivered(NOW + 100)).await;
        assert_eq!(late, Settled::Stale);
    }
    let again = claim_as(&test, NOW + 200, limits(4)).await;
    assert_eq!(again.len(), 2, "due again, the places before free");
}

/// A delivery asked for again while its post is under way is parked as any other once
/// its endpoint is turned off: what it waits for is no lease, and it is due at no time.
#[tokio::test]
async fn a_delivery_asked_for_again_is_parked_when_its_endpoint_turns_off() {
    let test = Hooked::owed_one().await;
    let first = claim(&test, NOW).await;
    let asked = test.ask_again(&first[0].event.id, 100).await;
    assert_eq!(asked, Redelivery::Queued);
    test.turn(Turned::Off).await;
    let late = settle(&test, &first[0], delivered(NOW + 100)).await;
    assert_eq!(late, Settled::Stale);
    assert_eq!(test.due_at_no_time().await, 1, "parked");
}

/// A change noted as its endpoint is turned off is not left due: the turning off waits
/// for the write, which holds the endpoint, and parks the row it noted with the rest;
/// the retention takes it as it takes them.
#[tokio::test]
async fn a_change_noted_as_its_endpoint_turns_off_goes_with_the_retention() {
    let test = Hooked::hearing(CREATED).await;
    let gate = Gate::close(&test, "INSERT").await;
    meet(gate, test.write(&["c"]), test.turn(Turned::Off)).await;
    assert_eq!(test.due_at_no_time().await, 1, "parked by the turning off");
    assert!(claim(&test, NOW).await.is_empty(), "posted at no time");
    assert_eq!((purge(&test, NOW).await, rows(&test).await), (1, 0));
}

/// One who is an administrator no more, though they were when they asked, has no test
/// noted and no delivery asked for again: the organization is not there for them.
#[tokio::test]
async fn an_administrator_no_more_asks_for_no_post() {
    let test = Hooked::owed_one().await;
    let event = claim(&test, NOW).await.remove(0).event.id;
    set_org_role(&test, &test.alice, OrgRole::Member).await;
    let (endpoint, alice, another) = (&test.endpoint, &test.alice, new_id());
    let tested = test.note_webhook_test(endpoint, &another, alice).await;
    assert!(matches!(tested, Err(StoreError::NotFound(_))), "{tested:?}");
    let asked = test.redeliver_webhook(endpoint, &event, 100, alice).await;
    assert!(matches!(asked, Err(StoreError::NotFound(_))), "{asked:?}");
    assert_eq!(rows(&test).await, 1, "nothing noted");
}

/// Whose act each delivery tells of, or `nobody`.
const ACTORS: &str = "SELECT coalesce(actor_id::text, 'nobody') FROM webhook_deliveries";

/// An account erased while a delivery it made is settled: the erasing holds the
/// endpoint's row before the delivery's, as the settling does, so the two wait for
/// each other in turn rather than in a circle.
#[tokio::test]
async fn an_account_erased_while_its_delivery_settles_waits_its_turn() {
    let mut test = Hooked::hearing(UPDATED).await;
    let carol = admin(&test, "carol").await;
    test.endpoint = endpoint(&test, &carol, CREATED).await;
    let board_id = board(&test, &test.workspace_id, &carol).await;
    let stored = test.insert_block(&mut card(&board_id, "c"), &carol).await;
    stored.expect("stored");
    let claimed = claim(&test, NOW).await.remove(0);
    test.begin_erasing(&carol).await;
    assert_eq!(read(&test, ACTORS).await, [&*carol], "hers until erased");

    let gate = Gate::close(&test, "UPDATE").await;
    let erasing = test.finish_account_erasure(&carol, T0);
    let met = meet(gate, erasing, settle(&test, &claimed, failed(NOW))).await;
    assert!(
        matches!(met, (Ok(ErasureEnd::Erased), Settled::Done)),
        "{met:?}"
    );
}

/// A comment on a template of a board's cards is posted no more than the template is.
#[tokio::test]
async fn a_comment_on_a_template_card_is_posted_to_no_endpoint() {
    let test = Hooked::hearing(&WebhookEventType::ALL).await;
    let mut template = card(&test.board, "template");
    let is_template = (TEMPLATE_FIELD.to_owned(), true.into());
    template.fields.extend([is_template]);
    for (mut card, noted) in [(template, 0), (card(&test.board, "told"), 2)] {
        let stored = test.insert_block(&mut card, &test.alice).await;
        stored.expect("stored");
        let mut comment = new_block(&test.board, &card.id, BlockType::Comment);
        let stored = test.insert_block(&mut comment, &test.alice).await;
        stored.expect("stored");
        assert_eq!(rows(&test).await, noted, "{} and its comment", card.title);
    }
}

/// An organization served last by an endpoint that owes nothing now is served still:
/// one never served has its turn before the other endpoint of the first.
#[tokio::test]
async fn an_organization_is_served_by_every_endpoint_of_it_not_only_those_that_owe() {
    let test = Hooked::owed_one().await;
    assert_eq!(test.deliver(NOW).await.len(), 1);
    test.turn(Turned::Off).await;
    let second = endpoint(&test, &test.alice, CREATED).await;
    test.write(&["b"]).await;

    let (other, workspace_id, bob) = another(&test, "other").await;
    let never_served = endpoint(&other, &bob, CREATED).await;
    let other_board = board(&other, &workspace_id, &bob).await;
    let stored = other.insert_block(&mut card(&other_board, "c"), &bob).await;
    stored.expect("stored");
    // The first organization's row is due the longest ago.
    let older = format!(
        "UPDATE webhook_deliveries SET due_at = due_at - interval '1 hour' \
         WHERE endpoint_id = '{second}'"
    );
    run(&test.system(), older).await;
    let one = ClaimLimits {
        rows: 1,
        ..limits(4)
    };
    let next = claim_as(&test, NOW + 1, one).await;
    let taken = (next.len(), of(&next, &never_served));
    assert_eq!(taken, (1, 1), "the organization never served");
}

/// A delivery asked for again whose endpoint is turned off before it is posted waits
/// for no post: it takes no place of those the organization asked for again.
#[tokio::test]
async fn a_delivery_asked_for_again_and_parked_takes_no_place_of_those_asked_again() {
    let mut test = Hooked::hearing(CREATED).await;
    let other = endpoint(&test, &test.alice, CREATED).await;
    test.write(&["c"]).await;
    let events = test.deliver(NOW).await;
    assert_eq!(events.len(), 2, "one post to each endpoint");
    assert_eq!(test.ask_again(&events[0], 1).await, Redelivery::Queued);
    test.turn(Turned::Off).await;
    assert_eq!(test.due_at_no_time().await, 1, "parked");
    test.endpoint = other;
    let asked = test.ask_again(&events[0], 1).await;
    assert_eq!(asked, Redelivery::Queued, "the parked one is not counted");
}

/// A batch that meets a change still owed of one card and notes another's, as the
/// endpoint they go to is deleted: the two wait for each other, and neither fails. The
/// batch holds the endpoint before the change it meets, as the deletion does.
#[tokio::test]
async fn a_batch_and_a_deletion_of_its_endpoint_wait_for_each_other() {
    let test = Hooked::hearing(UPDATED).await;
    let cards = test.write(&["a", "b"]).await;
    let again = retitled("a again");
    let owed = test.patch_block(&cards[0].id, &again, &test.alice).await;
    owed.expect("a change of a is owed");
    let batch = BlockPatchBatch {
        block_ids: cards.iter().map(|card| card.id.clone()).collect(),
        block_patches: vec![retitled("a once more"), retitled("b again")],
    };
    let gate = Gate::before_the_row_of(&test, &cards[1].id).await;
    let deleting = test.delete_webhook_endpoint(&test.endpoint, &test.alice);
    let met = meet(gate, test.patch_blocks(&batch, &test.alice), deleting).await;
    assert!(matches!(met, (Ok(()), Ok(true))), "{met:?}");
    assert_eq!(rows(&test).await, 0, "the endpoint went with its rows");
}

/// A member an administrator takes out of the organization left by that
/// administrator's hand.
#[tokio::test]
async fn a_member_taken_out_left_by_the_hand_of_the_administrator() {
    let test = Hooked::hearing(&[WebhookEventType::MemberLeft]).await;
    let bob = common::user(&test, "bob").await;
    let removed = test.remove_org_member(&bob, &test.alice).await;
    let removed = removed.expect("taken out");
    assert!(matches!(removed, MemberRemoval::Removed(_)), "{removed:?}");
    let left = format!("{ACTORS} WHERE event_type = 'member.left'");
    assert_eq!(read(&test, left).await, [&*test.alice]);
}

/// An account erased while a write notes again a change it made, under endpoints it
/// registered and others, waits for the write, and the write for nothing the erasure
/// holds: both hold the endpoints before the rows, in one order.
#[tokio::test]
async fn an_account_erased_while_a_change_it_made_is_noted_again_waits_its_turn() {
    let test = Hooked::hearing(UPDATED).await;
    let carol = admin(&test, "carol").await;
    let second = endpoint(&test, &carol, UPDATED).await;
    assert!(test.endpoint < second, "held in this order");
    let one = test.write(&["c"]).await.remove(0);
    let by_carol = retitled("by carol");
    let owed = test.patch_block(&one.id, &by_carol, &carol).await;
    owed.expect("a change of carol's is owed to both");
    test.begin_erasing(&carol).await;

    let gate = Gate::before_the_change_under(&test, &test.endpoint).await;
    let by_alice = retitled("by alice");
    let patching = test.patch_block(&one.id, &by_alice, &test.alice);
    let met = meet(gate, patching, test.finish_account_erasure(&carol, T0)).await;
    assert!(matches!(met, (Ok(_), Ok(ErasureEnd::Erased))), "{met:?}");
    let actors = read(&test, ACTORS).await;
    assert_eq!(actors, ["nobody", "nobody"], "forgotten");
}

/// A change noted as its endpoint is deleted is no error for want of the endpoint: the
/// deletion waits for the write, which holds the endpoint, and takes the row along.
#[tokio::test]
async fn a_change_noted_as_its_endpoint_is_deleted_goes_with_it() {
    let test = Hooked::hearing(UPDATED).await;
    let one = test.write(&["c"]).await.remove(0);
    assert_eq!(rows(&test).await, 0, "nothing owed");
    let gate = Gate::before_the_row_of(&test, &one.id).await;
    let changed = retitled("c again");
    let patching = test.patch_block(&one.id, &changed, &test.alice);
    let deleting = test.delete_webhook_endpoint(&test.endpoint, &test.alice);
    let met = meet(gate, patching, deleting).await;
    assert!(matches!(met, (Ok(_), Ok(true))), "{met:?}");
    assert_eq!(rows(&test).await, 0, "the endpoint went with its rows");
}
