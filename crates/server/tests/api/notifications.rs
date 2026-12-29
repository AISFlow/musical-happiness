//! What a person is told inside the application: a mention in a body (typed together,
//! or written whole) and in a comment, and a card given to them; that nobody is told
//! of their own doing, nor twice of the same; and the list as its reader reads it.

use std::time::Duration;

use fvoci_model::{
    Block, BlockType, Card, Container, ContainerVisibility, Notification, NotificationKind,
    SearchKind, UnreadNotifications,
};
use fvoci_server::app::tend_notifications;
use fvoci_server::config::Configuration;
use serde_json::{Value, json};

use crate::blocks::{child_of, delete, insert_one, restore_card};
use crate::boards::{delete_member, new_board};
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::rooms::{Peer, card_holds};
use crate::steps::Steps;

/// Gives the card `{card}` to `{to}`.
const GIVEN: &str = r#"PATCH {ws}/cards/{card} {"updatedProperties": {"{owner}": "{to}"}} => 200"#;

/// Seeds a container membership directly in the store so mention/comment/assignment tests
/// measure content notifications independently of HTTP `added_to_container` alerts.
pub(crate) async fn give(th: &TestServer, container_id: &str, user_id: &str, role: &str) {
    let role = role.parse().expect("a valid role");
    let member = fvoci_model::ContainerMember::new(container_id, user_id, role);
    let saved = th.app.store().save_member(&member).await;
    saved.expect("the membership is stored");
}

pub(crate) async fn give_in(
    th: &TestServer,
    _workspace_id: &str,
    container_id: &str,
    user_id: &str,
    role: &str,
) {
    give(th, container_id, user_id, role).await;
}

/// The identifier of the person property of [`board_with_owner`].
pub(crate) const OWNER: &str = "owner";

/// A body of one paragraph that mentions each of `users`.
pub(crate) fn mentioning(users: &[&str]) -> Value {
    let mention = |user: &&str| json!({"type": "mention", "attrs": {"userId": user}});
    let mentions: Vec<Value> = users.iter().map(mention).collect();
    json!({"type": "doc", "content": [{"type": "paragraph", "content": mentions}]})
}

/// A body of one paragraph of text, which mentions nobody.
pub(crate) fn plain(text: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]},
    ]})
}

/// A board of the test workspace of `board_type`, made by the first client's user,
/// whose cards have a person property ([`OWNER`]).
pub(crate) async fn board_with_owner(
    th: &TestServer,
    board_type: ContainerVisibility,
) -> Container {
    let person = fvoci_model::PropertyType::Person;
    let owner = fvoci_model::CardPropertyDefinition::new(OWNER, "Owner", person);
    let mut board = new_board(TEST_WORKSPACE_ID, board_type, "Told");
    board.card_properties = vec![owner];
    th.client.create_board(&board).await.created_json()
}

/// A card of the board with `body`, made by `client`'s user.
pub(crate) async fn card_with(client: &Client, board_id: &str, body: &Value) -> Card {
    let card = json!({"title": "The card", "body": body});
    let cards = format!("{TEST_WS}/boards/{board_id}/cards");
    client.post(&cards, &card).await.created_json()
}

/// The block of the card `id` of a board, as far as where it is goes.
fn placed(id: &str, container_id: &str) -> Block {
    Block {
        id: id.to_owned(),
        container_id: container_id.to_owned(),
        ..Block::default()
    }
}

/// A comment on the card with `body`, made by `client`'s user.
pub(crate) async fn comment_on(client: &Client, card: &Card, body: &Value) -> Block {
    let parent = placed(&card.id, &card.board_id);
    let mut comment = child_of(&parent, BlockType::Comment, "");
    comment.body = fvoci_model::Body::parse(body.clone()).expect("a body");
    insert_one(client, &comment).await
}

/// Writes the body of a card whole, as `client`'s user.
pub(crate) async fn write_body(client: &Client, card_id: &str, body: &Value) {
    crate::rooms::write_whole(client, card_id, body).await;
}

/// Works off whom the changes so far may be told to, and answers the first page of
/// what `client`'s user was told, the newest first.
pub(crate) async fn told(th: &TestServer, client: &Client) -> Vec<Notification> {
    tend_notifications(&th.app).await;
    client.get("/notifications").await.ok_json()
}

/// How many notifications `client`'s user has not read.
pub(crate) async fn unread(client: &Client) -> i64 {
    let unread: UnreadNotifications = client.get("/notifications/unread").await.ok_json();
    unread.count
}

/// The kinds of the notifications whose subject their reader sees, sorted, and how
/// many of them have none.
pub(crate) fn kinds(told: &[Notification]) -> (Vec<&'static str>, usize) {
    let subjects = told.iter().filter_map(|told| told.subject.as_ref());
    let mut kinds: Vec<&str> = subjects.map(|subject| subject.kind.as_str()).collect();
    kinds.sort_unstable();
    let unseen = told.iter().filter(|told| told.subject.is_none()).count();
    (kinds, unseen)
}

/// Waits until the document of the card is written to it, with a body that mentions
/// `users` in this order, a paragraph each.
async fn card_mentions(th: &TestServer, card_id: &str, users: &[&str]) {
    let mention = |user: &&str| json!({"type": "mention", "attrs": {"userId": user}});
    let paragraph = |user: &&str| json!({"type": "paragraph", "content": [mention(user)]});
    let paragraphs: Vec<Value> = users.iter().map(paragraph).collect();
    let body = json!({"type": "doc", "content": paragraphs});
    card_holds(&th.client, card_id, &body).await;
}

/// How many notes of what changed wait to be worked off.
async fn waiting(th: &TestServer) -> i64 {
    let housekeeping = th.app.housekeeping();
    let waiting = housekeeping.store().waiting_notification_events().await;
    waiting.expect("counted")
}

/// Writes the document of the card to the card's body.
async fn written(th: &TestServer, card_id: &str) {
    let (collab, housekeeping) = (th.app.collab(), th.app.housekeeping());
    let written = collab.write_body(&housekeeping, card_id).await;
    written.expect("the body is written to the card");
}

/// The steps of the server about the card `{card}` of `{board}` and the second user,
/// `{b}`, whom `{naming}` is a body that mentions and whom [`GIVEN`] gives the card:
/// `{owner}` is the person property.
fn steps_of(th: &TestServer, board_id: &str, card_id: &str, b: &str) -> Steps {
    let mut steps = Steps::of(th);
    steps.name("board", board_id);
    steps.name("card", card_id);
    steps.name("b", b);
    steps.name("to", b);
    steps.name("owner", OWNER);
    steps.name("naming", mentioning(&[b]).to_string());
    steps
}

/// The end of the first slice: A mentions B in a card's body, typing it into the
/// card's document, and in a comment, and gives B the card. B is told of the three,
/// the two mentions in one line, and A of none; what is taken out and put back by
/// whoever put it there tells B nothing more; and once B is off the board, B's list
/// still has its two lines, which say nothing.
#[tokio::test]
async fn a_mention_typed_a_mention_in_a_comment_and_a_card_given_are_told_once() {
    let setup = Setup::native().metrics_at("127.0.0.1:0");
    let th = setup.start().await.init_basic().await;
    let (a, b) = (th.client.me().await, th.client2.me().await);
    let board = board_with_owner(&th, ContainerVisibility::Private).await;
    give(&th, &board.id, &b.id, "editor").await;
    let card = card_with(&th.client, &board.id, &Value::Null).await;
    let mut steps = steps_of(&th, &board.id, &card.id, &b.id);

    // Typed into the document of the card, and written to the card by the server.
    let mut one = Peer::connect(&th.client, 101).await;
    one.joined(TEST_WORKSPACE_ID, &card.id).await;
    type_mention(&mut one, &b.id).await;
    card_mentions(&th, &card.id, &[&b.id]).await;

    let comment = comment_on(&th.client, &card, &mentioning(&[&b.id])).await;
    steps.name("comment", &comment.id);
    steps.run(GIVEN).await;

    // The two mentions are of one card within the hour: one notification of them.
    let theirs = told(&th, &th.client2).await;
    let both = (vec!["assignment", "mention"], 0);
    assert_eq!(kinds(&theirs), both, "{theirs:?}");
    let ids = (board.id.as_str(), card.id.as_str());
    for line in &theirs {
        let subject = line.subject.as_ref().expect("B reads the card");
        let (by, at) = (subject.actor_id.as_str(), subject.workspace_id.as_str());
        assert_eq!((by, at), (a.id.as_str(), TEST_WORKSPACE_ID), "{line:?}");
        let (on, block) = (subject.container_id.as_str(), subject.block_id.as_str());
        assert_eq!((on, block), ids, "{line:?}");
        let said = (subject.block_kind, subject.title.as_str(), subject.people);
        assert_eq!(said, (SearchKind::Card, "The card", 1), "{line:?}");
        assert_eq!(line.read_at, 0);
    }
    let of_kind = |told: &[Notification], kind: NotificationKind| {
        let mut subjects = told.iter().filter_map(|one| one.subject.clone());
        subjects.find(|s| s.kind == kind).expect("one of the kind")
    };
    let mention = of_kind(&theirs, NotificationKind::Mention);
    let latest = (mention.times, mention.comment_id.as_str());
    assert_eq!(latest, (2, comment.id.as_str()), "twice, the comment last");
    let given = of_kind(&theirs, NotificationKind::Assignment);
    assert_eq!(given.comment_id, "", "the card given is of the card itself");
    assert_eq!(unread(&th.client2).await, 2);
    assert_eq!(told(&th, &th.client).await, [], "A did all of it");
    assert_eq!(unread(&th.client).await, 0);

    // Taken out and put back: in the document, in the comment, and in the property.
    let before = crate::metrics::scrape(&th).await;
    let update = one.editor().delete_last();
    one.send_update(&update).await;
    one.text("docAck").await;
    let emptied = tokio::time::Instant::now() + Duration::from_secs(20);
    while crate::collab::body_of(&crate::collab::card(&th.client, &card.id).await).is_some() {
        let in_time = tokio::time::Instant::now() < emptied;
        assert!(in_time, "the card keeps its body");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    type_mention(&mut one, &b.id).await;
    card_mentions(&th, &card.id, &[&b.id]).await;
    let reworded = r#"PATCH {ws}/boards/{board}/cards/{card}/comments/{comment}
    {"body": {body}, "readAt": {read}} => 200"#;
    for body in [plain("nobody"), mentioning(&[&b.id])] {
        let blocks = crate::blocks::blocks_of(&th.client, &board.id).await;
        let mut blocks = blocks.into_iter();
        let commented = blocks.find(|block| block.id == comment.id);
        let read_at = commented.expect("the comment").updated_at;
        steps.name("read", json!(read_at).to_string());
        steps.name("body", body.to_string());
        steps.run(reworded).await;
        tend_notifications(&th.app).await;
    }
    for owner in ["", b.id.as_str()] {
        steps.name("to", owner);
        steps.run(GIVEN).await;
        tend_notifications(&th.app).await;
    }
    // Each taken out and put back by whoever put it there was counted already.
    let again = told(&th, &th.client2).await;
    assert_eq!(again, theirs, "nothing more, and nothing changed");
    let after = crate::metrics::scrape(&th).await;
    let settled = |outcome: &str| {
        let labels = [("outcome", outcome)];
        let of = |body: &str| crate::metrics::sample(body, "fvoci_notifications_total", &labels);
        of(&after).unwrap_or_default() - of(&before).unwrap_or_default()
    };
    assert_eq!(
        (settled("counted"), settled("made"), settled("joined")),
        (3.0, 0.0, 0.0),
        "each put back was noted, and found counted already: {after}"
    );
    let left = waiting(&th).await;
    assert_eq!(left, 0, "what was noted again was worked off, and dropped");

    // Off the board: the two are still B's, and say nothing.
    let removed = "DELETE {ws}/containers/{board}/members/{b} => 204";
    steps.run(removed).await;
    let unseen = told(&th, &th.client2).await;
    assert_eq!(kinds(&unseen), (vec![], 2), "{unseen:?}");
    let listed = serde_json::to_value(&unseen).expect("JSON");
    for (now, before) in listed.as_array().expect("a list").iter().zip(&again) {
        let (made, changed) = (before.created_at, before.updated_at);
        let bare = json!({"id": before.id, "createdAt": made, "updatedAt": changed,
            "readAt": 0, "archivedAt": 0, "subject": null});
        assert_eq!(*now, bare, "nothing but that there was one");
    }
    assert_eq!(unread(&th.client2).await, 2, "unread until they are read");
    th.teardown().await;
}

/// Reading: one at a time and all at once, only one's own, and only what was made by
/// the time given; the list comes in pages, the newest first.
#[tokio::test]
async fn notifications_are_read_one_by_one_and_all_at_once_by_their_reader_alone() {
    let th = Setup::native().start().await.init_basic().await;
    let b = th.client2.me().await;
    let board = board_with_owner(&th, ContainerVisibility::Private).await;
    give(&th, &board.id, &b.id, "viewer").await;
    // Each of another card: what happens to one card within the hour is one.
    for _ in 0..3 {
        let card = card_with(&th.client, &board.id, &Value::Null).await;
        comment_on(&th.client, &card, &mentioning(&[&b.id])).await;
        tend_notifications(&th.app).await;
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let theirs = told(&th, &th.client2).await;
    assert_eq!(theirs.len(), 3);
    let mut pairs = theirs.windows(2);
    let newest_first = pairs.all(|pair| pair[0].updated_at > pair[1].updated_at);
    assert!(newest_first, "the newest first: {theirs:?}");
    let mut steps = Steps::of(&th);
    steps.name("oldest", &theirs[2].id);
    steps.name("second", theirs[1].created_at.to_string());
    let second_page = "member: GET /notifications?page=1&perPage=2 => 200";
    let second_page: Vec<Notification> = steps.run(second_page).await.json();
    assert_eq!(second_page, theirs[2..], "the third alone is on it");
    let closed = "
member: GET /notifications?perPage=0 => 400
nobody: GET /notifications => 401
nobody: GET /notifications/unread => 401
# Another's notification is none: A cannot read B's.
POST /notifications/{oldest}/read => 404
POST /notifications/{unknown}/read => 404
POST /notifications/no-identifier/read => 404";
    steps.run(closed).await;
    assert_eq!(unread(&th.client2).await, 3);

    let read = "member: POST /notifications/{oldest}/read => 204";
    steps.run(read).await;
    let read_at = told(&th, &th.client2).await[2].read_at;
    assert!(read_at > 0, "it is read");
    assert_eq!(unread(&th.client2).await, 2);
    // Read again: it stays read since when it was.
    tokio::time::sleep(Duration::from_millis(2)).await;
    steps.run(read).await;
    assert_eq!(told(&th, &th.client2).await[2].read_at, read_at);

    // All that were made up to the second: the newest stays unread.
    let through = "member: POST /notifications/read?through={second} => 204";
    steps.run(through).await;
    let now = told(&th, &th.client2).await;
    let read: Vec<bool> = now.iter().map(|told| told.read_at > 0).collect();
    assert_eq!(read, [false, true, true], "{now:?}");
    steps.run("POST /notifications/read => 204").await;
    let left = unread(&th.client2).await;
    assert_eq!(left, 1, "A read A's own, which are none");
    steps.run("member: POST /notifications/read => 204").await;
    assert_eq!(unread(&th.client2).await, 0);
    // The second is a number, but of a time no database holds (past 294276 AD): refused
    // as the client's mistake, not stored, and no failure of the server's.
    let mistaken = "
member: POST /notifications/read?through=soon => 400
member: POST /notifications/read?through=9000000000000000000 => 400";
    steps.run(mistaken).await;
    th.teardown().await;
}

/// Types a mention of `user` into the document the peer holds, and waits for the
/// server to have it.
async fn type_mention(peer: &mut Peer, user: &str) {
    let update = peer.editor().append_mention(user);
    peer.send_update(&update).await;
    peer.text("docAck").await;
}

/// A body typed by several is written to its card by the last of them, and each name
/// in it is the doing of whoever typed it. A names B, a third and themself, and B
/// types after: B and the third are told by A's doing, though B wrote last, and A is
/// told nothing of their own, though another typed too.
#[tokio::test]
async fn a_mention_typed_by_one_of_several_is_told_as_theirs_and_ones_own_is_not() {
    let th = Setup::native().start().await.init_basic().await;
    let (a, b) = (th.client.me().await, th.client2.me().await);
    let c = th.add_user("third").await;
    let c_id = c.me().await.id;
    let board = board_with_owner(&th, ContainerVisibility::Private).await;
    for user in [&b.id, &c_id] {
        give(&th, &board.id, user, "editor").await;
    }
    let card = card_with(&th.client, &board.id, &Value::Null).await;
    let mut one = Peer::connect(&th.client, 101).await;
    let mut two = Peer::connect(&th.client2, 102).await;
    one.joined(TEST_WORKSPACE_ID, &card.id).await;
    two.joined(TEST_WORKSPACE_ID, &card.id).await;

    for user in [&b.id, &c_id, &a.id] {
        type_mention(&mut one, user).await;
    }
    two.settle().await;
    two.write_acked("typed by B").await;
    written(&th, &card.id).await;
    let writer = crate::collab::card(&th.client, &card.id).await.modified_by;
    assert_eq!(writer, b.id, "B wrote last, and is the writer of the body");
    for (who, client) in [("B", &th.client2), ("the third", &c)] {
        let theirs = told(&th, client).await;
        assert_eq!(kinds(&theirs), (vec!["mention"], 0), "{who}: {theirs:?}");
        let by = &theirs[0].subject.as_ref().expect("seen").actor_id;
        assert_eq!(*by, a.id, "{who} was named by A, whoever typed last");
    }
    let of_a = told(&th, &th.client).await;
    assert_eq!(of_a, [], "A named A, and is told nothing");

    // B alone names B and A in another card: A is told, B is not.
    let before = told(&th, &th.client2).await;
    let alone = card_with(&th.client2, &board.id, &Value::Null).await;
    let mut two = Peer::connect(&th.client2, 103).await;
    two.joined(TEST_WORKSPACE_ID, &alone.id).await;
    for user in [&b.id, &a.id] {
        type_mention(&mut two, user).await;
    }
    written(&th, &alone.id).await;
    let after = told(&th, &th.client2).await;
    assert_eq!(after, before, "nothing of B's own doing");
    let of_a = told(&th, &th.client).await;
    assert_eq!(kinds(&of_a), (vec!["mention"], 0), "{of_a:?}");
    let subject = of_a[0].subject.as_ref().expect("seen");
    let named = (subject.actor_id.as_str(), subject.block_id.as_str());
    assert_eq!(named, (b.id.as_str(), alone.id.as_str()));
    assert_eq!(subject.kind, NotificationKind::Mention);
    th.teardown().await;
}

/// Copies `{source}`, as a board is made from a template, after a card there names
/// `{b}` in its body and is given to them; what that card noted is tended first.
async fn copy_of_a_board_naming(th: &TestServer, steps: &mut Steps) {
    let named = r#"POST {ws}/boards/{source}/cards
    {"title": "Named", "body": {naming}, "properties": {"{owner}": "{b}"}} => 201"#;
    steps.run(named).await;
    tend_notifications(&th.app).await;
    let copied = "POST {ws}/containers/{source}/duplicate => 201";
    steps.run(copied).await;
}

/// What is no person's own words tells nobody: a write that asks for it, a copy of a
/// card, a card that comes back from the trash, a version of a body brought back, and
/// a card that is a template of its board. And a write tells only whom it newly
/// names: who was named already is not told again by another change of the body.
#[tokio::test]
async fn copies_restores_and_quiet_writes_tell_nobody_and_a_body_only_whom_it_newly_names() {
    let th = Setup::native().start().await.init_basic().await;
    let b = th.client2.me().await;
    let c = th.add_user("third").await;
    let c_id = c.me().await.id;
    let board = board_with_owner(&th, ContainerVisibility::Private).await;
    for user in [&b.id, &c_id] {
        give(&th, &board.id, user, "editor").await;
    }
    let card = card_with(&th.client, &board.id, &mentioning(&[&b.id])).await;
    let mut steps = steps_of(&th, &board.id, &card.id, &b.id);
    assert_eq!(kinds(&told(&th, &th.client2).await), (vec!["mention"], 0));
    steps.run("member: POST /notifications/read => 204").await;

    // Another change of the body, with B still in it and C new: C alone is told.
    write_body(&th.client, &card.id, &mentioning(&[&b.id, &c_id])).await;
    assert_eq!(kinds(&told(&th, &c).await), (vec!["mention"], 0));
    assert_eq!(unread(&th.client2).await, 0, "B was named already");

    // A copy of the card names whom the card names, and tells nobody.
    let copied = "POST {ws}/boards/{board}/cards/{card}/duplicate => 201";
    steps.run(copied).await;
    assert_eq!(waiting(&th).await, 0, "a copy notes nothing");

    // A board made from another, as a board is from a template.
    let source = board_with_owner(&th, ContainerVisibility::Private).await;
    steps.name("source", source.id);
    copy_of_a_board_naming(&th, &mut steps).await;
    assert_eq!(waiting(&th).await, 0, "a copy of a board notes nothing");

    // Asked to tell nobody.
    let quiet = card_with(&th.client, &board.id, &Value::Null).await;
    steps.name("quiet", &quiet.id);
    steps.name("read", json!(quiet.updated_at).to_string());
    let quietly = r#"PATCH {ws}/cards/{quiet}?disableNotify=true {"body": {naming},
    "readAt": {read}, "updatedProperties": {"{owner}": "{b}"}} => 200"#;
    steps.run(quietly).await;
    assert_eq!(waiting(&th).await, 0, "a quiet write notes nothing");

    // To the trash and back.
    delete(&th.client, &placed(&card.id, &board.id)).await;
    let restored = restore_card(&th.client, &board.id, &card.id).await;
    restored.check_ok();
    assert_eq!(waiting(&th).await, 0, "what comes back notes nothing");

    // A version of the body brought back: the one before C was named and after.
    let versions = "GET {ws}/cards/{card}/body-versions => 200";
    let versions: Value = steps.run(versions).await.json();
    let listed = versions.as_array().expect("versions");
    assert!(listed.len() >= 2, "{versions}");
    write_body(&th.client, &card.id, &plain("nobody")).await;
    tend_notifications(&th.app).await;
    let newest = listed[0]["version"].as_i64().expect("a number");
    steps.name("newest", newest.to_string());
    let brought_back = "POST {ws}/cards/{card}/body-versions/{newest}/restore => 200";
    steps.run(brought_back).await;
    let left = waiting(&th).await;
    assert_eq!(left, 0, "a version brought back notes nothing");

    // A card that is a template of its board.
    let template = r#"POST {ws}/boards/{board}/cards {"title": "Template", "isTemplate": true,
    "body": {naming}, "properties": {"{owner}": "{b}"}} => 201"#;
    steps.run(template).await;
    assert_eq!(waiting(&th).await, 0, "a template notes nothing");

    assert_eq!(unread(&th.client2).await, 0, "B was told once, at first");
    assert_eq!(told(&th, &c).await.len(), 1);
    th.teardown().await;
}

/// Leaving a board and coming back: what was B's is seen again. The membership of a
/// board is asked each time the list is read, and nothing is kept of what it said.
#[tokio::test]
async fn what_cannot_be_seen_is_seen_again_once_its_reader_is_let_back() {
    let th = Setup::native().start().await.init_basic().await;
    let b = th.client2.me().await;
    let board = board_with_owner(&th, ContainerVisibility::Private).await;
    give(&th, &board.id, &b.id, "viewer").await;
    card_with(&th.client, &board.id, &mentioning(&[&b.id])).await;
    assert_eq!(kinds(&told(&th, &th.client2).await), (vec!["mention"], 0));
    let left = delete_member(&th.client, &board.id, &b.id).await;
    left.check_no_content();
    assert_eq!(kinds(&told(&th, &th.client2).await), (vec![], 1));
    give(&th, &board.id, &b.id, "commenter").await;
    assert_eq!(kinds(&told(&th, &th.client2).await), (vec!["mention"], 0));
    th.teardown().await;
}

/// A server works off whom to tell by itself, every second: the tests above say when
/// (`tend_notifications`), and this one waits for the server.
#[tokio::test]
async fn a_server_tells_people_by_itself() {
    let setup = Setup::native().configure(|config| config.notifications_by_hand = false);
    let th = setup.start().await.init_basic().await;
    let b = th.client2.me().await;
    let board = board_with_owner(&th, ContainerVisibility::Private).await;
    give(&th, &board.id, &b.id, "viewer").await;
    card_with(&th.client, &board.id, &mentioning(&[&b.id])).await;

    let told = async {
        loop {
            let theirs: Vec<Notification> = th.client2.get("/notifications").await.ok_json();
            if !theirs.is_empty() {
                return theirs;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(30), told).await;
    let theirs = waited.expect("the server told B within half a minute");
    assert_eq!(kinds(&theirs), (vec!["mention"], 0), "{theirs:?}");
    th.teardown().await;
}

/// Two who each name the other in one body, written to the card once: each is told
/// by the other, and neither of their own.
#[tokio::test]
async fn two_who_name_each_other_in_one_body_are_each_told_by_the_other() {
    let th = Setup::native().start().await.init_basic().await;
    let (a, b) = (th.client.me().await, th.client2.me().await);
    let board = board_with_owner(&th, ContainerVisibility::Private).await;
    give(&th, &board.id, &b.id, "editor").await;
    let card = card_with(&th.client, &board.id, &Value::Null).await;
    let mut one = Peer::connect(&th.client, 111).await;
    let mut two = Peer::connect(&th.client2, 112).await;
    one.joined(TEST_WORKSPACE_ID, &card.id).await;
    two.joined(TEST_WORKSPACE_ID, &card.id).await;

    type_mention(&mut one, &b.id).await;
    two.settle().await;
    type_mention(&mut two, &a.id).await;
    written(&th, &card.id).await;
    for (who, client, by) in [("A", &th.client, &b.id), ("B", &th.client2, &a.id)] {
        let theirs = told(&th, client).await;
        assert_eq!(kinds(&theirs), (vec!["mention"], 0), "{who}: {theirs:?}");
        let actor = &theirs[0].subject.as_ref().expect("seen").actor_id;
        assert_eq!(actor, by, "{who} was named by the other");
    }
    th.teardown().await;
}

/// The log of a document is folded into its state every so many updates, and with it
/// goes who sent which. The body is written to its card before that, so that a name
/// typed before the fold is still the doing of who typed it: A names B, and B types
/// on until the log is folded.
#[tokio::test]
async fn who_typed_a_name_is_known_though_the_log_was_folded_since() {
    // B types faster than a person may: the limit of frames is not what is shown.
    let fast = |config: &mut Configuration| config.collab.collab_frames_per_second = 1_000_000;
    let setup = Setup::native().configure(fast);
    let th = setup.start().await.init_basic().await;
    let (a, b) = (th.client.me().await, th.client2.me().await);
    let board = board_with_owner(&th, ContainerVisibility::Private).await;
    give(&th, &board.id, &b.id, "editor").await;
    let card = card_with(&th.client, &board.id, &Value::Null).await;
    let mut one = Peer::connect(&th.client, 121).await;
    let mut two = Peer::connect(&th.client2, 122).await;
    one.joined(TEST_WORKSPACE_ID, &card.id).await;
    two.joined(TEST_WORKSPACE_ID, &card.id).await;

    type_mention(&mut one, &b.id).await;
    two.settle().await;
    for n in 0..fvoci_server::collab::FOLD_AFTER {
        two.write_acked(&format!("{n} ")).await;
    }
    written(&th, &card.id).await;
    let writer = crate::collab::card(&th.client, &card.id).await.modified_by;
    assert_eq!(writer, b.id, "B typed last");
    let theirs = told(&th, &th.client2).await;
    assert_eq!(kinds(&theirs), (vec!["mention"], 0), "{theirs:?}");
    assert_eq!(theirs[0].subject.as_ref().expect("seen").actor_id, a.id);
    th.teardown().await;
}
