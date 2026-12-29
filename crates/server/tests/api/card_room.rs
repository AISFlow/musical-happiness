//! The room of a board for cards (10000 that are no templates, `too_many_cards`), the
//! places cards may have (`order`), and cards set back in one request (`revertCards`).

use std::collections::BTreeMap;

use fvoci_model::{
    Block, BlockPatch, BlockType, CARD_ORDER_MAX_CHARS, CARD_ORDER_STORED_MAX_CHARS, Card,
    card_order_of, new_id, order_between,
};
use fvoci_server::app::ChangeNotification;
use fvoci_server::collab::DeletionStage;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::card_recurrence::{DUE, STATUS, chores, weekly};
use crate::cards::cards_path;
use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::rooms::Peer;
use crate::steps::Steps;

/// Completes the card `{card}`, which makes its next card, `{next}`.
const DONE: &str = r#"PATCH {ws}/cards/{card} {"updatedProperties": {"status": "done"}} => 200
    | next=/recurredTo"#;

/// A server with a board of chores, the steps of its first user, and the board. In the
/// steps `{cards}` is where the board's cards are, `{revert}` where they are set back,
/// `{weekly}` how a card repeats every week, and `{chore}` what makes a card that does.
async fn started() -> (TestServer, Steps, String) {
    let th = Setup::native().start().await.init_basic().await;
    let board_id = chores(&th.client).await;
    let mut steps = Steps::of(&th);
    steps.name("cards", cards_path(&board_id));
    steps.name("revert", format!("{}/batch-revert", cards_path(&board_id)));
    steps.name("weekly", weekly().to_string());
    steps.name("chore", repeating("chore").to_string());
    (th, steps, board_id)
}

/// What makes a card of the title that is to do, due and repeats every week.
fn repeating(title: &str) -> Value {
    json!({"title": title, "recurrence": weekly(),
        "properties": {STATUS: "todo", DUE: {"from": "2099-01-15"}}})
}

/// What sets a completed card back and takes back the next card it made.
fn set_back(card_id: &str, next_id: &str) -> Value {
    json!({"cards": [{"cardId": card_id, "updatedProperties": {STATUS: "todo"},
        "takeBackNext": {"nextId": next_id, "recurrence": weekly()}}]})
}

/// The card that the last of the steps is answered with.
async fn card(steps: &mut Steps, asked: &str) -> Card {
    steps.run(asked).await.json()
}

/// Makes a card of the board with the title, which names it in the steps: the card.
async fn titled(steps: &mut Steps, title: &str) -> Card {
    steps.name("title", title);
    let card = card(steps, r#"POST {cards} {"title": "{title}"} => 201"#).await;
    steps.name(title, &card.id);
    card
}

/// Makes the card of `{chore}`, which is `{card}` in the steps: the card.
async fn chore(steps: &mut Steps) -> Card {
    card(steps, "POST {cards} {chore} => 201 | card=/id").await
}

/// Completes the card `{card}`, and names what sets that back, `{set back}`: the answer.
async fn completed(steps: &mut Steps) -> ApiResponse {
    let done = steps.run(DONE).await;
    let back = set_back(steps.named("card"), steps.named("next"));
    steps.name("set back", back.to_string());
    done
}

/// Clones the card `seed_id` `count` times on its board, each with a number and a place
/// of its own, as fast as the database copies rows.
async fn clone_cards(th: &TestServer, seed_id: &str, count: u32) {
    let system = th.app.store().system();
    let query = "SELECT column_name::text FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = 'blocks' \
             ORDER BY ordinal_position";
    let columns = system.texts_unchecked(query).await.expect("columns");
    let (numbers, id, fields) = (
        format!("generate_series(1, {count}) AS n(i)"),
        "('c1000000-0000-4000-8000-' || lpad(to_hex(n.i), 12, '0'))::uuid".to_owned(),
        "json_build_object('order', 'W' || lpad(to_hex(n.i), 6, '0') || '1')".to_owned(),
    );
    let value = |column: &String| match column.as_str() {
        "id" => id.clone(),
        "fields" => fields.clone(),
        "number" => "1000000 + n.i".to_owned(),
        other => format!("t.{other}"),
    };
    let values: Vec<String> = columns.iter().map(value).collect();
    let (columns, values) = (columns.join(", "), values.join(", "));
    let cloned = format!(
        "INSERT INTO blocks ({columns}) SELECT {values} FROM {numbers}, \
         (SELECT * FROM blocks WHERE id = '{seed_id}' LIMIT 1) AS t"
    );
    let cloned = system.execute_unchecked(&cloned).await;
    cloned.expect("cloned");
}

#[tokio::test]
async fn a_board_takes_ten_thousand_cards_and_refuses_one_more_every_way() {
    let (th, mut steps, _) = started().await;
    let chore = chore(&mut steps).await;
    titled(&mut steps, "spare").await;
    clone_cards(&th, &chore.id, 9_997).await;

    // 9,999: the 10,000th is made, last in the board's order.
    let last = titled(&mut steps, "the ten thousandth").await;
    let last = last.order;
    assert!(last.as_str() > "W", "after the clones: {last}");
    let asked = r#"
POST {cards} {"title": "one more"} => 400 | because too_many_cards | /limit is 10000
POST {cards}/{spare}/duplicate {} => 400 | because too_many_cards | /limit is 10000
# The next card of a completed one.
PATCH {ws}/cards/{card} {"updatedProperties": {"status": "done"}} => 400
    | because too_many_cards | /limit is 10000
# A template is no card of the count.
POST {cards} {"title": "template", "isTemplate": true} => 201
# What comes back from the trash is counted.
POST {cards}/batch-delete {"cardIds": ["{spare}"]} => 204
POST {cards} {"title": "in its room"} => 201
POST {cards}/batch-restore {"cardIds": ["{spare}"]} => 400
    | because too_many_cards | /limit is 10000"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn cards_are_set_back_in_one_request_with_the_next_card_taken_back() {
    let (th, mut steps, _) = started().await;
    chore(&mut steps).await;
    titled(&mut steps, "other").await;
    // The next card's number.
    let done = completed(&mut steps).await;
    assert_eq!(done.value()["recurredToNumber"], json!(3), "its number");

    // Who may not edit the board is refused before the body is read.
    let refused = r#"member: POST {revert} "not a batch""#;
    let refused = steps.ask(refused).await.status;
    let hidden = matches!(refused, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND);
    assert!(hidden, "{refused}");
    let asked = r#"
POST {revert} {"cards": [{"cardId": "{card}",
    "takeBackNext": {"nextId": "{other}", "recurrence": {weekly}}}]} => 400
# It repeats again.
POST {revert} {"cards": [
    {"cardId": "{card}", "updatedProperties": {"status": "todo"},
        "takeBackNext": {"nextId": "{next}", "recurrence": {weekly}}},
    {"cardId": "{other}", "order": "0V"}]} => 200
    | /deletedNextIds is ["{next}"] | /cards/0/id is "{card}"
    | /cards/0/properties/status is "todo" | /cards/0/recurrence/unit is "week"
    | /cards/1/order is "0V" | /cards/0 lacks recurredTo | /cards/0 lacks recurredToNumber
GET {ws}/cards/{next} => 404"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A place longer than a card may be stored with is refused, whoever sends it; one as
/// long as it may be is taken, and the board still takes cards after it, at places as
/// short as the server makes them: after the greatest place there is (all `z`) only a
/// longer one, so the board is numbered anew.
#[tokio::test]
async fn a_place_too_long_is_refused_and_the_longest_leaves_room_after_it() {
    let (th, mut steps, _) = started().await;
    let too_long = format!("V{}", "x".repeat(CARD_ORDER_STORED_MAX_CHARS));
    let longest = "z".repeat(CARD_ORDER_STORED_MAX_CHARS);
    steps.name("too long", too_long);
    steps.name("longest", &longest);
    let asked = r#"POST {cards} {"title": "too long", "order": "{too long}"} => 400"#;
    steps.run(asked).await;
    titled(&mut steps, "kept").await;
    let asked = r#"
POST {revert} {"cards": [{"cardId": "{kept}", "order": "{too long}"}]} => 400
POST {revert} {"cards": [{"cardId": "{kept}", "order": "{longest}"}]} => 200
    | /cards/0/order is "{longest}""#;
    steps.run(asked).await;
    let mut previous = longest;
    for title in ["after", "after that"] {
        let after = titled(&mut steps, title).await.order;
        assert!(after.len() <= CARD_ORDER_MAX_CHARS, "{title}: {after}");
        let kept_now = card(&mut steps, "GET {ws}/cards/{kept} => 200").await.order;
        assert!(kept_now < after, "{title} goes last");
        assert!(kept_now.len() <= CARD_ORDER_MAX_CHARS, "numbered anew");
        assert_ne!(after, previous);
        previous = after;
    }
    th.teardown().await;
}

/// A next card that made a next card of its own while its document was written for
/// the revert is kept by the store, and its room with it: whoever edits it goes on.
#[tokio::test]
async fn a_next_card_the_revert_keeps_keeps_its_room() {
    let (th, mut steps, _) = started().await;
    chore(&mut steps).await;
    completed(&mut steps).await;
    let next_id = steps.named("next").to_owned();
    let mut editor = Peer::connect(&th.client, 701).await;
    editor.joined(TEST_WORKSPACE_ID, &next_id).await;
    editor.write_acked("typed in the next card").await;

    let collab = th.app.collab();
    let (waiting, go) = collab.pause_next_deletion(DeletionStage::BeforeRemoving);
    let reverting = tokio::spawn({
        let mut steps = steps.clone();
        async move { steps.run("POST {revert} {set back} => 200").await }
    });
    waiting.notified().await;
    // The next card is completed in the meantime: it made one of its own.
    let me = th.client.me().await.id;
    let mut done = BlockPatch::default();
    let updated = &mut done.property_changes.updated;
    updated.insert(STATUS.to_owned(), json!("done"));
    let patched = th.app.store().patch_block(&next_id, &done, &me).await;
    patched.expect("the next card completed");
    go.notify_one();
    let reverted = reverting.await.expect("the revert").value();
    assert_eq!(reverted["deletedNextIds"], json!([]), "the next card stays");

    editor.write_acked("still in its room").await;
    assert_eq!(th.app.collab().room_members(&th.app, &next_id).await, 1);
    steps.run("GET {ws}/cards/{next} => 200").await;
    th.teardown().await;
}

/// The cards below a next card the revert takes back go to the trash with it, and so
/// do their rooms: whoever edits one is told it is gone.
#[tokio::test]
async fn a_card_below_a_next_card_taken_back_loses_its_room() {
    let (th, mut steps, _) = started().await;
    chore(&mut steps).await;
    completed(&mut steps).await;
    let below = r#"POST {cards} {"title": "below", "parentId": "{next}"} => 201 | below=/id"#;
    let below = card(&mut steps, below).await;
    let mut editor = Peer::connect(&th.client, 703).await;
    editor.joined(TEST_WORKSPACE_ID, &below.id).await;
    editor.write_acked("typed below the next card").await;

    let reverted = r#"POST {revert} {set back} => 200 | /deletedNextIds is ["{next}"]"#;
    steps.run(reverted).await;
    assert_eq!(editor.text("docLeft").await["reason"], json!("not_found"));
    steps.run("GET {ws}/cards/{below} => 404").await;
    th.teardown().await;
}

/// On a board whose cards have no place (an archive of another server, places taken
/// away), a new card has none either, and comes after them as the last made; a copy of
/// one of them numbers the board, and comes right after its card.
#[tokio::test]
async fn on_a_board_of_cards_without_places_new_cards_go_last_and_copies_after_their_card() {
    let (th, mut steps, _) = started().await;
    titled(&mut steps, "first").await;
    titled(&mut steps, "second").await;
    let asked = r#"POST {revert} {"cards": [{"cardId": "{first}", "order": ""},
    {"cardId": "{second}", "order": ""}]} => 200"#;
    steps.run(asked).await;

    let third = titled(&mut steps, "third").await;
    // No place, after the others as the last made.
    assert_eq!(third.order, "", "no place");

    let copied = "POST {cards}/{first}/duplicate => 201 | copy=/id";
    card(&mut steps, copied).await;
    let mut places = Vec::new();
    for card_id in ["first", "copy", "second", "third"] {
        steps.name("id", steps.named(card_id).to_owned());
        let read = card(&mut steps, "GET {ws}/cards/{id} => 200").await;
        places.push(read.order);
    }
    let numbered = places.iter().all(|place| !place.is_empty());
    assert!(numbered, "numbered: {places:?}");
    // First, its copy, second, third.
    let in_order = places.windows(2).all(|pair| pair[0] < pair[1]);
    assert!(in_order, "in their order: {places:?}");
    th.teardown().await;
}

/// What a client holds of each card of a board: its place and when it changed last.
type Held = BTreeMap<String, (String, i64)>;

/// The cards of `board_id` as `client` reads them.
async fn held_cards(client: &Client, board_id: &str) -> Held {
    let cards: Vec<Card> = client.get(&cards_path(board_id)).await.ok_json();
    let held = |card: Card| (card.id, (card.order, card.updated_at));
    cards.into_iter().map(held).collect()
}

/// Takes in a card as the web app does: one it holds as changed later stays.
fn take_in(held: &mut Held, card_id: &str, order: &str, updated_at: i64) {
    if held.get(card_id).is_none_or(|(_, at)| *at <= updated_at) {
        held.insert(card_id.to_owned(), (order.to_owned(), updated_at));
    }
}

/// Takes in a card that a write answered with.
fn take_in_card(held: &mut Held, card: &Card) {
    take_in(held, &card.id, &card.order, card.updated_at);
}

/// Takes in the cards `messages` tell of.
fn take_in_told(held: &mut Held, messages: &[Value]) {
    for message in messages {
        let block = &message["block"];
        if message["type"] == json!("blockChanged") && block["type"] == json!("card") {
            let id = block["id"].as_str().expect("an identifier");
            let order = block["fields"]["order"].as_str().unwrap_or_default();
            take_in(
                held,
                id,
                order,
                block["updatedAt"].as_i64().expect("a time"),
            );
        }
    }
}

/// Gives the card `card_id` of `board_id` the place `order`, as an undo sets it back.
async fn set_place(client: &Client, board_id: &str, card_id: &str, order: &str) {
    let revert = format!("{TEST_WS}/boards/{board_id}/cards/batch-revert");
    let place = json!({"cards": [{"cardId": card_id, "order": order}]});
    client.post(&revert, &place).await.check_ok();
}

/// A socket of `client` subscribed to the test workspace, with nothing left to read.
async fn listening(th: &TestServer, client: &Client) -> WorkspaceSocket {
    let me = client.me().await.id;
    let mut socket = WorkspaceSocket::subscribe(th, client, TEST_WORKSPACE_ID, &me).await;
    socket.drain().await;
    socket
}

/// A card added after the last place, where the place after it would be longer than a
/// card is given, numbers the board anew. Whoever holds the board is told of every card
/// given a place then: a client that takes in the answer and what it is told holds each
/// card as it is stored.
#[tokio::test]
async fn the_cards_a_card_added_numbers_anew_are_told_of() {
    let (th, mut steps, board_id) = started().await;
    let client = &th.client;
    let longest = "z".repeat(CARD_ORDER_MAX_CHARS);
    titled(&mut steps, "first").await;
    let last = titled(&mut steps, "last").await;
    set_place(client, &board_id, &last.id, &longest).await;
    let mut socket = listening(&th, client).await;
    let mut held = held_cards(client, &board_id).await;

    let added = titled(&mut steps, "added").await;
    take_in_card(&mut held, &added);
    take_in_told(&mut held, &socket.drain().await);
    assert_ne!(held[&last.id].0, longest, "numbered anew");
    assert_eq!(held, held_cards(client, &board_id).await);
    th.teardown().await;
}

/// The first of two cards of one write takes the last place there is after the board's
/// last, and the second numbers the board anew, the first with it: the write gives both
/// back as they are stored, and tells of the other cards.
#[tokio::test]
async fn the_cards_of_one_write_numbered_anew_come_back_and_the_others_are_told_of() {
    let (th, mut steps, board_id) = started().await;
    let client = &th.client;
    let almost = format!("{}y", "z".repeat(CARD_ORDER_MAX_CHARS - 1));
    let fits = order_between(Some(&almost), None).expect("a place after");
    assert!(fits.len() <= CARD_ORDER_MAX_CHARS, "{fits}");
    let past = order_between(Some(&fits), None).expect("a place after");
    assert!(past.len() > CARD_ORDER_MAX_CHARS, "{past}");
    let kept = titled(&mut steps, "kept").await;
    set_place(client, &board_id, &kept.id, &almost).await;
    let mut socket = listening(&th, client).await;
    let mut held = held_cards(client, &board_id).await;

    let block = |title: &str| Block {
        id: new_id(),
        container_id: board_id.clone(),
        block_type: BlockType::Card,
        title: title.to_owned(),
        ..Block::default()
    };
    let mut blocks = vec![block("one"), block("two")];
    let (me, send) = (client.me().await.id, ChangeNotification::Send);
    let stored = th.app.insert_blocks_unchecked(&mut blocks, &me, send);
    stored.await.expect("the cards are stored");
    // The first comes back numbered anew.
    let first = card_order_of(&blocks[0].fields);
    assert_ne!(first, Some(fits.as_str()), "numbered anew");
    for block in &blocks {
        let order = card_order_of(&block.fields).expect("a place");
        take_in(&mut held, &block.id, order, block.updated_at);
    }
    take_in_told(&mut held, &socket.drain().await);
    assert_ne!(held[&kept.id].0, almost, "numbered anew");
    assert_eq!(held, held_cards(client, &board_id).await);
    th.teardown().await;
}

/// The next card of a card completed at the last place goes last, numbering the board
/// anew, the completed card with it: the answer and what is told hold every card as it is
/// stored, the completed card before its next.
#[tokio::test]
async fn the_cards_a_next_card_numbers_anew_are_told_of() {
    let (th, mut steps, board_id) = started().await;
    let client = &th.client;
    let longest = "z".repeat(CARD_ORDER_MAX_CHARS);
    titled(&mut steps, "other").await;
    let chore = chore(&mut steps).await;
    set_place(client, &board_id, &chore.id, &longest).await;
    let mut socket = listening(&th, client).await;
    let mut held = held_cards(client, &board_id).await;

    let completed: Card = completed(&mut steps).await.json();
    assert_ne!(completed.order, longest, "the completed card numbered anew");
    take_in_card(&mut held, &completed);
    take_in_told(&mut held, &socket.drain().await);
    let stored = held_cards(client, &board_id).await;
    assert_eq!(held, stored);
    let next_id = completed.recurred_to.as_deref().expect("the next card");
    let before = stored[&chore.id].0 < stored[next_id].0;
    assert!(before, "before its next card");
    th.teardown().await;
}

/// A next card deleted before the completion that made it is taken back is passed over:
/// the card set back repeats again and nothing is deleted. So is a card in the trash
/// that names a next card still there, which stays.
#[tokio::test]
async fn a_completion_is_set_back_whether_its_card_or_its_next_card_is_gone() {
    let (th, mut steps, _) = started().await;
    for title in ["chore", "errand"] {
        steps.name("made", repeating(title).to_string());
        let card = card(&mut steps, "POST {cards} {made} => 201 | card=/id").await;
        completed(&mut steps).await;
        steps.name(title, card.id);
        for (named, as_name) in [("next", "next"), ("set back", " set back")] {
            let value = steps.named(named).to_owned();
            steps.name(&format!("{title}{as_name}"), value);
        }
    }
    let asked = r#"
POST {cards}/batch-delete {"cardIds": ["{chorenext}"]} => 204
# It repeats again.
POST {revert} {chore set back} => 200 | /deletedNextIds is [] | /cards/0/id is "{chore}"
    | /cards/0/properties/status is "todo" | /cards/0/recurrence/unit is "week"
    | /cards/0 lacks recurredTo
POST {cards}/batch-delete {"cardIds": ["{errand}"]} => 204
# Passed over.
POST {revert} {errand set back} => 200 | /cards is [] | /deletedNextIds is []
GET {ws}/cards/{errandnext} => 200"#;
    steps.run(asked).await;
    th.teardown().await;
}
