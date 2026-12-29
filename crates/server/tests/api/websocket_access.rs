//! Revocation reaches open sockets, including a subscription not registered yet: it
//! ends what the connection followed, and tells it, and leaves the connection.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ContainerVisibility::{Open, Private};
use WorkspaceRole::{Guest, Member};
use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_model::{Block, BlockType, ContainerVisibility, OrgRole, WorkspaceRole, new_id};
use fvoci_server::realtime::SubscriptionPause;
use fvoci_server::scheduler;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::common::{ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer, WebSocket as Socket};
use crate::org_admin::{make_workspace, org_of};
use crate::steps::Steps;

/// How long a test waits for what is to come. Every wait ends once it comes, so this
/// costs only a failing test its time; a machine running the whole suite at once can
/// take seconds to come to a socket.
const WAIT: Duration = Duration::from_secs(30);

/// What is to come, which `what` names, waited for no longer than [`WAIT`].
async fn within<T>(what: &str, coming: impl Future<Output = T>) -> T {
    let came = tokio::time::timeout(WAIT, coming).await;
    came.unwrap_or_else(|late| panic!("{what}: {late}"))
}

#[derive(Clone, Copy, Debug)]
enum Moment {
    Registered,
    Validated,
}

/// The command that follows a workspace.
fn workspace(id: &str) -> Value {
    json!({"type": "subscribeWorkspace", "workspaceId": id})
}

/// The command that follows a block of a workspace by the token of its board's link.
fn shared(workspace: &str, block: &Block, token: &str) -> Value {
    json!({"type": "subscribeBlocks", "workspaceId": workspace, "blockIds": [block.id], "readToken": token})
}

async fn subscribe(
    ts: &TestServer,
    socket: &mut Socket,
    command: Value,
    moment: Moment,
) -> Option<SubscriptionPause> {
    let pause = match moment {
        Moment::Registered => None,
        Moment::Validated => Some(ts.app.ws().pause_next_subscription()),
    };
    let sent = Message::Text(command.to_string().into());
    socket.send(sent).await.expect("subscription sent");
    if let Some(pause) = &pause {
        let seam = "the subscription reaches the registration seam";
        within(seam, pause.reached()).await;
    } else {
        let came = crate::common::carried_out(ts.app.ws(), socket).await;
        acknowledged(socket, &came, &command).await;
    }
    pause
}

/// The next text the server sends, as JSON. A connection that is closed or ends before
/// it fails the test.
async fn next_text(socket: &mut Socket) -> Value {
    while let Some(frame) = socket.next().await {
        match frame.expect("a protocol frame") {
            Message::Text(text) => return serde_json::from_str(&text).expect("JSON"),
            Message::Close(frame) => panic!("the connection was closed: {frame:?}"),
            _ => {}
        }
    }
    panic!("the connection ended without telling the peer why");
}

/// Reads up to the answer that says the subscription `command` is registered, among
/// what `came` before a barrier and then from `socket`. The server queues that answer
/// before it is done with the command, but its writer may put it on the wire after the
/// barrier's Pong: left there, it would be the first thing a test reads next.
async fn acknowledged(socket: &mut Socket, came: &[Message], command: &Value) {
    let answer = match command["type"].as_str() {
        Some("subscribeWorkspace") => "workspaceSubscribed",
        Some("subscribeBlocks") => "blocksSubscribed",
        other => panic!("no subscription answers {other:?}"),
    };
    let answers = |frame: &Message| {
        let Message::Text(text) = frame else {
            return false;
        };
        serde_json::from_str::<Value>(text).is_ok_and(|message| message["type"] == answer)
    };
    if came.iter().any(answers) {
        return;
    }
    let answered = format!("the subscription is answered with {answer}");
    within(&answered, async {
        while next_text(socket).await["type"] != answer {}
    })
    .await;
}

/// Waits until the server has carried out what `socket` sent before.
async fn barrier(ts: &TestServer, socket: &mut Socket) {
    crate::common::carried_out(ts.app.ws(), socket).await;
}

/// Shows the connection is open: the server answers its Ping.
async fn still_open(socket: &mut Socket) {
    let ping = Message::Ping(vec![9].into());
    socket.send(ping).await.expect("the Ping is sent");
    within("the server answers a Ping", async {
        while let Some(message) = socket.next().await {
            if matches!(message.expect("a frame"), Message::Pong(_)) {
                return;
            }
        }
        panic!("the connection ended");
    })
    .await;
}

/// Reads until the server says it stopped what the connection followed
/// (`workspaceUnsubscribed`, `blocksUnsubscribed`), and shows the connection is still
/// open: access that ends takes the subscription, not the connection. No message of
/// the type `never` comes before that one.
async fn ended_without(socket: &mut Socket, never: &str) -> Value {
    let told = within("revocation promptly tells the connection", async {
        loop {
            let message = next_text(socket).await;
            assert_ne!(message["type"], never, "what is stale was not queued");
            let kind = message["type"].as_str();
            if matches!(kind, Some("workspaceUnsubscribed" | "blocksUnsubscribed")) {
                return message;
            }
        }
    })
    .await;
    let reason = told["reason"].as_str();
    let explained = reason.is_some_and(|reason| !reason.is_empty());
    assert!(explained, "the message explains revocation: {told}");
    still_open(socket).await;
    told
}

/// As [`ended_without`], whatever comes before.
async fn ended(socket: &mut Socket) -> Value {
    ended_without(socket, "").await
}

/// As [`ended`], of what followed a block by a link, when nothing may come before the
/// end: the change checked before the link closed is not queued after it.
async fn ended_untold(socket: &mut Socket) {
    let told = ended_without(socket, "blockChanged").await;
    assert_eq!(told["type"], "blocksUnsubscribed", "{told}");
}

/// Reads up to the change of a block that the server tells.
async fn updated(socket: &mut Socket, phase: &str) {
    let arrives = format!("{phase}: an authorized update arrives");
    let message = within(&arrives, async {
        loop {
            let message = next_text(socket).await;
            // A user who renamed themselves is told too, as is a subscription ACK.
            let kind = message["type"].as_str();
            if !matches!(
                kind,
                Some("userChanged" | "blocksSubscribed" | "workspaceSubscribed")
            ) {
                return message;
            }
        }
    })
    .await;
    assert_eq!(message["type"], "blockChanged", "{phase}: a block update");
}

/// The code and reason the server closes the socket with.
async fn close_frame(socket: &mut Socket) -> (u16, String) {
    let frame = within("the connection is closed", async {
        while let Some(message) = socket.next().await {
            if let Message::Close(frame) = message.expect("the close is a protocol frame") {
                return frame;
            }
        }
        None
    })
    .await;
    let frame = frame.expect("the page is told why");
    (u16::from(frame.code), frame.reason.to_string())
}

/// A card of the board, stored past the routes.
async fn stored_card(ts: &TestServer, board: &str, user: &str) -> Block {
    let mut block = Block {
        id: new_id(),
        container_id: board.to_owned(),
        block_type: BlockType::Card,
        ..Block::default()
    };
    let stored = ts.app.store().insert_block(&mut block, user).await;
    stored.expect("a card is stored");
    block
}

/// Tells those who follow the workspace, or the block, that the block changed.
async fn changed(ts: &TestServer, workspace: &str, block: &Block) {
    let hub = ts.app.ws();
    hub.broadcast_block_change(workspace, block).await;
}

/// A write of a board that is not there: it changes nothing, and moves the revision of
/// the organization that the store it is given to is of.
fn touch() -> String {
    let nothing = new_id();
    format!("UPDATE containers SET title = title WHERE id = '{nothing}'")
}

#[derive(Clone, Copy, Debug)]
enum EndShare {
    Off,
    Rotate,
    BoardTrash,
    WorkspaceTrash,
    OrganizationOff,
}

impl EndShare {
    const ALL: [Self; 5] = [
        Self::Off,
        Self::Rotate,
        Self::BoardTrash,
        Self::WorkspaceTrash,
        Self::OrganizationOff,
    ];

    /// Ends what the link of a board of the second workspace lets in, as the first user.
    async fn apply(self, ts: &TestServer, board: &str) {
        let mut steps = Steps::of(ts);
        steps.name("link", format!("/w/{TEST_WORKSPACE_ID}/containers/{board}"));
        let asked = match self {
            Self::Off => r#"POST {link}/public-link {"enabled": false} => 200"#,
            Self::Rotate => {
                r#"POST {link}/public-link {"enabled": true, "regenerate": true} => 200"#
            }
            Self::BoardTrash => "DELETE {link} => 204",
            Self::WorkspaceTrash => "DELETE /org/{org}/workspaces/{workspace} => 204",
            Self::OrganizationOff => r#"PATCH /org/{org} {"publicLinks": false} => 200"#,
        };
        if asked.contains("{org}") {
            steps.name("org", org_of(ts).await);
        }
        steps.run(asked).await;
    }
}

async fn public_subscription_ends(ending: EndShare, moment: Moment) {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user = ts.client.me().await.id;
    let board = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    let card = stored_card(&ts, &board.id, &user).await;
    let token = ts.share(&board.id).await;
    let mut socket = ts.anonymous().as_browser().connect_websocket().await;
    let command = shared(TEST_WORKSPACE_ID, &card, &token);
    let pause = subscribe(&ts, &mut socket, command, moment).await;
    ending.apply(&ts, &board.id).await;
    if let Some(pause) = &pause {
        pause.resume();
    }
    let told = ended(&mut socket).await;
    assert_eq!(told["type"], "blocksUnsubscribed", "{ending:?}");
    assert_eq!(told["workspaceId"], TEST_WORKSPACE_ID, "{ending:?}");
    assert_eq!(told["blockIds"], json!([card.id]), "the blocks it followed");
    ts.teardown().await;
}

#[tokio::test]
async fn public_subscriptions_end_when_their_access_ends() {
    for ending in EndShare::ALL {
        public_subscription_ends(ending, Moment::Registered).await;
    }
}

#[tokio::test]
async fn public_access_ending_between_validation_and_registration_cannot_be_missed() {
    for ending in EndShare::ALL {
        public_subscription_ends(ending, Moment::Validated).await;
    }
}

#[derive(Clone, Copy)]
enum EndMembership {
    Guest,
    Remove,
}

async fn workspace_subscription_ends(ending: EndMembership, moment: Moment) {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("user", ts.client2.me().await.id);
    let mut socket = ts.client2.connect_websocket().await;
    let command = workspace(ROOT_WORKSPACE_ID);
    let pause = subscribe(&ts, &mut socket, command, moment).await;
    let asked = match ending {
        EndMembership::Guest => r#"PUT {root}/members/{user} {"role": "guest"} => 200"#,
        EndMembership::Remove => "DELETE {root}/members/{user} => 204",
    };
    steps.run(asked).await;
    if let Some(pause) = &pause {
        pause.resume();
    }
    let told = ended(&mut socket).await;
    assert_eq!(told["type"], "workspaceUnsubscribed", "{told}");
    assert_eq!(told["workspaceId"], ROOT_WORKSPACE_ID, "{told}");
    ts.teardown().await;
}

#[tokio::test]
async fn removed_and_demoted_members_are_told_their_subscription_ended() {
    for ending in [EndMembership::Guest, EndMembership::Remove] {
        for moment in [Moment::Registered, Moment::Validated] {
            workspace_subscription_ends(ending, moment).await;
        }
    }
}

/// A server with a workspace of its organization that the first user made by `name`,
/// and is `prior` in if anything. Its steps name the organization, `{org}`, the
/// workspace under it, `{joined}`, and the first user, `{admin}`; the workspace's
/// identifier is returned too.
async fn made_workspace(prior: Option<WorkspaceRole>, name: &str) -> (TestServer, Steps, String) {
    let ts = Setup::native().start().await.init_basic().await;
    let org = org_of(&ts).await;
    let made = make_workspace(&ts, &org, name).await;
    let mut steps = Steps::of(&ts);
    steps.name("joined", format!("/org/{org}/workspaces/{made}"));
    steps.name("org", org);
    steps.name("admin", ts.client.me().await.id);
    if let Some(role) = prior {
        let (store, admin) = (ts.app.store(), steps.named("admin"));
        let let_in = store.add_workspace_member(&made, admin, role).await;
        let_in.expect("prior membership");
    }
    (ts, steps, made)
}

#[tokio::test]
async fn withdrawing_an_administrators_joining_ends_the_subscription() {
    for prior in [None, Some(Member), Some(Guest)] {
        let (ts, mut steps, joined) = made_workspace(prior, "Joined workspace").await;
        steps.run("POST {joined}/join => 200").await;
        let mut socket = ts.client.connect_websocket().await;
        subscribe(&ts, &mut socket, workspace(&joined), Moment::Registered).await;
        steps.run("POST {joined}/leave => 200").await;
        ended(&mut socket).await;
        ts.teardown().await;
    }
}

#[tokio::test]
async fn demoting_an_organization_administrator_ends_the_joined_subscription() {
    for prior in [None, Some(Member), Some(Guest)] {
        let (ts, mut steps, joined) = made_workspace(prior, "Joined workspace").await;
        steps.name("other", ts.client2.me().await.id);
        let asked = r#"
POST {joined}/join => 200
PUT /org/{org}/members/{other}/role {"role": "admin"} => 204"#;
        steps.run(asked).await;
        let mut socket = ts.client.connect_websocket().await;
        subscribe(&ts, &mut socket, workspace(&joined), Moment::Registered).await;
        let asked = r#"member: PUT /org/{org}/members/{admin}/role {"role": "member"} => 204"#;
        steps.run(asked).await;
        ended(&mut socket).await;
        ts.teardown().await;
    }
}

#[tokio::test]
async fn an_unrelated_revocation_does_not_end_a_validating_subscription() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user = ts.client.me().await.id;
    let board = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    let unrelated = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    ts.share(&unrelated.id).await;
    let card = stored_card(&ts, &board.id, &user).await;
    let token = ts.share(&board.id).await;
    let mut socket = ts.anonymous().as_browser().connect_websocket().await;
    let command = shared(TEST_WORKSPACE_ID, &card, &token);
    let pause = subscribe(&ts, &mut socket, command.clone(), Moment::Validated).await;
    let pause = pause.expect("the seam is installed");
    EndShare::Off.apply(&ts, &unrelated.id).await;
    pause.resume();
    let came = crate::common::carried_out(ts.app.ws(), &mut socket).await;
    acknowledged(&mut socket, &came, &command).await;
    changed(&ts, TEST_WORKSPACE_ID, &card).await;
    let message = within("valid subscription receives its change", socket.next()).await;
    let message = message.expect("socket stays open").expect("a frame");
    let Message::Text(text) = message else {
        panic!("expected a change, got {message:?}");
    };
    let value: Value = serde_json::from_str(&text).expect("JSON update");
    let told = &value["block"]["id"];
    assert_eq!(
        *told, card.id,
        "unrelated revocation preserves the subscription"
    );
    ts.teardown().await;
}

/// What the barrier of these tests waits for. A connection reads on while it carries
/// a command out, so the Pong to a Ping comes while the subscription sent before it
/// is still held short of its registration; the barrier returns only once the
/// subscription is registered, and a change told right after it arrives.
#[tokio::test]
async fn the_barrier_waits_for_a_subscription_that_a_pong_does_not() {
    let ts = Setup::native().start().await.init_basic().await;
    let user = ts.client.me().await.id;
    let board = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    let card = stored_card(&ts, &board.id, &user).await;
    let mut socket = ts.client.connect_websocket().await;
    let command = workspace(TEST_WORKSPACE_ID);
    let pause = subscribe(&ts, &mut socket, command, Moment::Validated).await;
    let pause = pause.expect("the seam is installed");
    // Held: the server answers a Ping all the same, and is told of no change yet.
    still_open(&mut socket).await;
    let hub = ts.app.ws();
    let held = tokio::time::timeout(Duration::from_millis(200), hub.carried_out()).await;
    assert!(held.is_err(), "the hub waits for the held subscription");
    pause.resume();
    barrier(&ts, &mut socket).await;
    changed(&ts, TEST_WORKSPACE_ID, &card).await;
    updated(&mut socket, "after the barrier").await;
    ts.teardown().await;
}

#[tokio::test]
async fn trashing_a_workspace_tells_its_subscribed_members() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut socket = ts.client2.connect_websocket().await;
    let command = workspace(TEST_WORKSPACE_ID);
    subscribe(&ts, &mut socket, command, Moment::Registered).await;
    let mut steps = Steps::of(&ts);
    steps.name("org", org_of(&ts).await);
    steps
        .run("DELETE /org/{org}/workspaces/{workspace} => 204")
        .await;
    ended(&mut socket).await;
    ts.teardown().await;
}

#[tokio::test]
async fn joining_as_an_administrator_ends_a_subscription_made_under_the_prior_role() {
    for role in [Member, Guest] {
        let name = "Joined after subscribing";
        let (ts, mut steps, joined) = made_workspace(Some(role), name).await;
        let mut socket = ts.client.connect_websocket().await;
        subscribe(&ts, &mut socket, workspace(&joined), Moment::Registered).await;
        steps.run("POST {joined}/join => 200").await;
        ended(&mut socket).await;
        ts.teardown().await;
    }
}

#[derive(Debug, Clone, Default)]
struct Reads(Arc<AtomicUsize>);

impl fvoci_store::Observer for Reads {
    fn called(&self, call: fvoci_store::Call) {
        if call.access == fvoci_store::Access::Read && !scheduler::in_background_upkeep() {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn waited_for_connection(&self, _: Duration) {}
}

/// Two hundred dispatches with the cache warm read nothing of the store; how long they
/// take is printed for the report.
#[expect(clippy::print_stdout, reason = "the measurement is for the report")]
async fn warm_dispatch_reads_nothing(
    ts: &TestServer,
    reads: &Reads,
    block: &Block,
    [member, reader]: [&mut Socket; 2],
) {
    reads.0.store(0, Ordering::Relaxed);
    let started = std::time::Instant::now();
    let mut dispatch_time = Duration::ZERO;
    for _ in 0..200 {
        let dispatch = std::time::Instant::now();
        changed(ts, ROOT_WORKSPACE_ID, block).await;
        dispatch_time += dispatch.elapsed();
        updated(member, "member").await;
        updated(reader, "reader").await;
    }
    let count = reads.0.load(Ordering::Relaxed);
    println!(
        "dispatch measurement: messages=200, recipients=2, reads={count}, dispatch_us={}, elapsed_us={}",
        dispatch_time.as_micros(),
        started.elapsed().as_micros()
    );
    assert_eq!(count, 0, "warm dispatch performs no database round trips");
}

/// Another organization's authorization write, and a user renaming themselves, leave
/// this organization's revision, and a dispatch after them reads nothing of the store.
async fn writes_elsewhere_read_nothing(
    ts: &TestServer,
    revision: fvoci_store::VisibilityVersion,
    reads: &Reads,
    block: &Block,
    [member, reader]: [&mut Socket; 2],
) {
    let store = ts.app.store();
    let elsewhere = store.for_org(&new_id()).expect("an identifier");
    let written = elsewhere.execute_unchecked(&touch()).await;
    written.expect("a write of another organization");
    let now = store.visibility_version().await;
    assert_eq!(revision, now, "another organization's write is not ours");
    let renamed = json!({"customName": "renamed"});
    ts.client.patch("/users/me", &renamed).await.check_ok();
    let now = store.visibility_version().await;
    assert_eq!(revision, now, "a user's own row is no authorization");
    // What the rename tells, in the background, reads whom each follower sees.
    let told = ts.app.finish_background(WAIT).await;
    assert!(told, "the rename is told in time");
    reads.0.store(0, Ordering::Relaxed);
    changed(ts, ROOT_WORKSPACE_ID, block).await;
    updated(member, "member").await;
    updated(reader, "reader").await;
    let count = reads.0.load(Ordering::Relaxed);
    assert_eq!(
        count, 0,
        "nothing is read after another organization's write"
    );
}

#[tokio::test]
async fn dispatch_reuses_authorization_reads_until_visibility_changes() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user = ts.client.me().await.id;
    let board = ts.create_board(ROOT_WORKSPACE_ID, Private).await;
    let announced = ts.app.finish_background(WAIT).await;
    assert!(announced, "fixture announcements finish before subscribing");
    let block = stored_card(&ts, &board.id, &user).await;
    let token = ts.share(&board.id).await;
    let mut member = ts.client.connect_websocket().await;
    let mut reader = ts.anonymous().as_browser().connect_websocket().await;
    let command = workspace(ROOT_WORKSPACE_ID);
    subscribe(&ts, &mut member, command, Moment::Registered).await;
    let command = shared(ROOT_WORKSPACE_ID, &block, &token);
    subscribe(&ts, &mut reader, command, Moment::Registered).await;
    let (store, reads) = (ts.app.store(), Reads::default());
    let observed = store.observe(Box::new(reads.clone()));
    assert!(observed, "observer installed once");
    changed(&ts, ROOT_WORKSPACE_ID, &block).await;
    updated(&mut member, "member").await;
    updated(&mut reader, "reader").await;
    let cold = reads.0.load(Ordering::Relaxed);
    assert!(cold > 0, "cold dispatch reads permissions");
    let revision = store.visibility_version().await;
    let cacheable = revision.cacheable();
    assert!(cacheable, "normal setup leaves a cacheable revision");
    // A real card write, including its history, must not flush permission caches.
    let _next = stored_card(&ts, &board.id, &user).await;
    assert_eq!(revision, store.visibility_version().await);
    warm_dispatch_reads_nothing(&ts, &reads, &block, [&mut member, &mut reader]).await;
    writes_elsewhere_read_nothing(&ts, revision, &reads, &block, [&mut member, &mut reader]).await;
    let leave = format!(
        "DELETE FROM workspace_members WHERE user_id = '{user}' AND workspace_id = '{ROOT_WORKSPACE_ID}'"
    );
    let left = store.execute_unchecked(&leave).await;
    left.expect("membership revoked below app hooks");
    assert_ne!(revision, store.visibility_version().await);
    // User-directed messages must also recheck, not only board updates.
    let hub = ts.app.ws();
    hub.broadcast_category_reorder(ROOT_WORKSPACE_ID, &user, &[])
        .await;
    ended(&mut member).await;
    changed(&ts, ROOT_WORKSPACE_ID, &block).await;
    updated(&mut reader, "reader").await;
    let off = fvoci_model::PublicLinkChange::Off;
    let unshared = store.set_public_link(&board.id, off, "", &user).await;
    unshared.expect("sharing revoked below app hooks");
    changed(&ts, ROOT_WORKSPACE_ID, &block).await;
    ended(&mut reader).await;
    ts.teardown().await;
}

#[tokio::test]
async fn revocation_between_dispatch_check_and_queue_is_rechecked() {
    for public in [false, true] {
        let ts = Setup::local_mode().start().await.init_basic().await;
        let user = ts.client.me().await.id;
        let board = ts.create_board(ROOT_WORKSPACE_ID, Private).await;
        let announced = ts.app.finish_background(WAIT).await;
        assert!(announced, "fixture announcements finish before subscribing");
        let block = stored_card(&ts, &board.id, &user).await;
        let mut socket = if public {
            ts.anonymous().as_browser().connect_websocket().await
        } else {
            ts.client.connect_websocket().await
        };
        let command = if public {
            shared(ROOT_WORKSPACE_ID, &block, &ts.share(&board.id).await)
        } else {
            workspace(ROOT_WORKSPACE_ID)
        };
        subscribe(&ts, &mut socket, command, Moment::Registered).await;
        let (hub, store) = (ts.app.ws(), ts.app.store());
        let pause = hub.pause_next_dispatch();
        let app = ts.app.clone();
        let sending = tokio::spawn(async move {
            let hub = app.ws();
            hub.broadcast_block_change(ROOT_WORKSPACE_ID, &block).await;
        });
        within("dispatch passed authorization", pause.reached()).await;
        if public {
            let off = fvoci_model::PublicLinkChange::Off;
            let unshared = store.set_public_link(&board.id, off, "", &user).await;
            unshared.expect("sharing ends without connection hook");
        } else {
            let leave = format!(
                "DELETE FROM container_members WHERE container_id = '{}' AND user_id = '{user}'",
                board.id
            );
            let left = store.execute_unchecked(&leave).await;
            left.expect("board membership ends without connection hook");
        }
        pause.resume();
        sending.await.expect("dispatch ends");
        if public {
            ended_untold(&mut socket).await;
        } else {
            hub.broadcast_category_reorder(ROOT_WORKSPACE_ID, &user, &[])
                .await;
            let message = within("category barrier", next_text(&mut socket)).await;
            let kind = &message["type"];
            assert_eq!(
                *kind, "categoriesReordered",
                "the stale private block was not queued"
            );
        }
        ts.teardown().await;
    }
}

/// The answer to a subscription that the server writes after the Pong of the barrier
/// is read as the answer, not taken for what comes next. The Pong is made to come first
/// here, as a machine under load can have it.
#[tokio::test]
async fn an_answer_written_after_the_barrier_is_read_as_the_subscriptions() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user = ts.client.me().await.id;
    let mut socket = ts.client.connect_websocket().await;
    let command = workspace(ROOT_WORKSPACE_ID);
    let pause = subscribe(&ts, &mut socket, command.clone(), Moment::Validated).await;
    let pause = pause.expect("the subscription is held");
    // The barrier's Pong, while the subscription waits to be registered and answered.
    still_open(&mut socket).await;
    pause.resume();
    let hub = ts.app.ws();
    within("the subscription completes promptly", hub.carried_out()).await;
    acknowledged(&mut socket, &[], &command).await;
    hub.broadcast_category_reorder(ROOT_WORKSPACE_ID, &user, &[])
        .await;
    let next = within("the reorder is told", next_text(&mut socket)).await;
    assert_eq!(next["type"], "categoriesReordered", "{next}");
    ts.teardown().await;
}

/// What is left of a user's subscriptions after their roles change is asked of the
/// store as it is now, also of a workspace of another organization than the one whose
/// change asks: a membership that ended there is not answered from what this
/// organization's revision keeps.
#[tokio::test]
async fn a_role_change_asks_another_organizations_workspace_anew() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user = ts.client.me().await.id;
    let (theirs, their_workspace, _board) = crate::workspaces::another_organization(&ts).await;
    let joined = theirs.add_organization_member(&user, OrgRole::Member).await;
    joined.expect("the user joins their organization");
    let let_in = theirs.add_workspace_member(&their_workspace, &user, Member);
    let_in.await.expect("the user is let into their workspace");
    let mut socket = ts.client.connect_websocket().await;
    let command = workspace(&their_workspace);
    subscribe(&ts, &mut socket, command, Moment::Registered).await;
    // Asked from this organization while the user is still in their workspace.
    ts.app.ws().follow_only_own_workspaces(&user).await;
    barrier(&ts, &mut socket).await;
    let leave = format!(
        "DELETE FROM workspace_members WHERE user_id = '{user}' AND workspace_id = '{their_workspace}'"
    );
    let left = theirs.execute_unchecked(&leave).await;
    left.expect("the membership ends there, below the app's hooks");
    ts.app.ws().follow_only_own_workspaces(&user).await;
    ended(&mut socket).await;
    ts.teardown().await;
}

/// A subscription checked again as often as its user's access is taken back elsewhere
/// is given up after a bound, and the page is told to connect again (1013), not that its
/// access ended.
#[tokio::test]
async fn a_subscription_checked_too_often_is_given_up_as_retryable() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user = ts.client.me().await.id;
    let mut socket = ts.client.connect_websocket().await;
    let command = workspace(ROOT_WORKSPACE_ID);
    let pause = subscribe(&ts, &mut socket, command, Moment::Validated).await;
    let mut pause = pause.expect("the first check is paused");
    // Eight checks in all, each overtaken by this user's role in this workspace being
    // changed, which ends nothing the connection follows yet.
    let hub = ts.app.ws();
    for _ in 1..8 {
        let next = hub.pause_next_subscription();
        hub.workspace_role_changed(ROOT_WORKSPACE_ID, &user);
        pause.resume();
        within("the subscription is checked again", next.reached()).await;
        pause = next;
    }
    hub.workspace_role_changed(ROOT_WORKSPACE_ID, &user);
    pause.resume();
    let closed = close_frame(&mut socket).await;
    assert_eq!(closed, (1013, "try again".to_owned()), "a retryable close");
    ts.teardown().await;
}

/// A store that cannot be read closes the connections it could not check as
/// retryable (1013 "try again", counted as `store_unavailable`), not as access ended:
/// a recipient of a change, and a subscription.
#[tokio::test]
async fn a_store_that_cannot_be_read_closes_as_retryable() {
    use crate::metrics::{sample, scrape_until};

    let setup = Setup::local_mode().metrics_at("127.0.0.1:0");
    let ts = setup.start().await.init_basic().await;
    let board = ts.create_board(ROOT_WORKSPACE_ID, Open).await;
    let subscription = workspace(ROOT_WORKSPACE_ID);
    let mut following = ts.client.connect_websocket().await;
    let command = subscription.clone();
    subscribe(&ts, &mut following, command, Moment::Registered).await;
    let mut asking = ts.client.connect_websocket().await;
    barrier(&ts, &mut asking).await;
    // Nothing is left cached: the change is checked against the store.
    let written = ts.app.store().execute_unchecked(&touch()).await;
    written.expect("a write that moves the revision");
    ts.app.store().close().await;

    let hub = ts.app.ws();
    hub.broadcast_container_change(ROOT_WORKSPACE_ID, &board)
        .await;
    let try_again = (1013, "try again".to_owned());
    assert_eq!(close_frame(&mut following).await, try_again, "a recipient");
    let sent = Message::Text(subscription.to_string().into());
    asking.send(sent).await.expect("subscription sent");
    assert_eq!(close_frame(&mut asking).await, try_again, "a subscription");
    let reason = [("reason", "store_unavailable")];
    let closed = |body: &str| sample(body, "fvoci_websocket_disconnections_total", &reason);
    let body = scrape_until(&ts, |body| closed(body) == Some(2.0)).await;
    assert_eq!(closed(&body), Some(2.0), "both, and for that: {body}");
}

/// A change whose check is overtaken by a permission write of its organization every
/// time ends only the affected workspace subscription (`workspaceUnsubscribed`) so the
/// page re-subscribes and reads anew without dropping the WebSocket connection (`H-3`).
#[tokio::test]
async fn a_change_checked_too_often_is_given_up_as_retryable() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board = ts.create_board(ROOT_WORKSPACE_ID, Open).await;
    let mut socket = ts.client.connect_websocket().await;
    let command = workspace(ROOT_WORKSPACE_ID);
    subscribe(&ts, &mut socket, command, Moment::Registered).await;
    let mut pause = ts.app.ws().pause_next_dispatch();
    let app = ts.app.clone();
    let sending = tokio::spawn(async move {
        let hub = app.ws();
        hub.broadcast_container_change(ROOT_WORKSPACE_ID, &board)
            .await;
    });
    // Eight checks in all, each overtaken by a write that moves the revision.
    for check in 1..=8 {
        within("the change is checked", pause.reached()).await;
        let next = (check < 8).then(|| ts.app.ws().pause_next_dispatch());
        let written = ts.app.store().execute_unchecked(&touch()).await;
        written.expect("a write that moves the revision");
        pause.resume();
        if let Some(next) = next {
            pause = next;
        }
    }
    let sent = within("the change ends", sending).await;
    sent.expect("the change does not panic");
    let told = ended(&mut socket).await;
    assert_eq!(
        (told["type"].as_str(), told["workspaceId"].as_str()),
        (Some("workspaceUnsubscribed"), Some(ROOT_WORKSPACE_ID)),
        "the overtaken workspace subscription ends while keeping the socket alive: {told}"
    );
}
