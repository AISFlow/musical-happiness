//! Cards that repeat through the API: only a board with a rule of done and a due date
//! property lets a card repeat (`recurrence_needs_board_rules`), and the write that
//! completes one answers the card naming its next one, which is on the board and is
//! told of to whoever listens.

use fvoci_model::Card;
use fvoci_server::collab::DocChange;
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::collab::{body_of, editing_app, joined, told};
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::steps::Steps;

/// The property of the rule of done, and its options.
pub(crate) const STATUS: &str = "status";
/// The due date property.
pub(crate) const DUE: &str = "due";

/// How a card repeats every week from its due date.
pub(crate) fn weekly() -> Value {
    json!({"every": 1, "unit": "week", "anchor": "due"})
}

/// The properties of a board whose cards may repeat, which `status` is done by.
const PROPERTIES: &str = r#"{"id": "status", "name": "Status", "type": "select", "options": [
  {"id": "todo", "label": "Todo"}, {"id": "done", "label": "Done"}]},
  {"id": "due", "name": "Due", "type": "date", "options": []}"#;
/// Its rule of done and the due date it names.
const RULED: &str = r#""doneWhen": {"propertyId": "status", "optionIds": ["done"]},
  "dueDatePropertyId": "due""#;

/// A board of the test workspace with a status (`todo`, `done`) and a due date, `done`
/// its rule of done and `due` the due date it names: its cards may repeat.
pub(crate) async fn chores(client: &Client) -> String {
    let board = format!(
        r#"{{"visibility": "private", "title": "Chores", {RULED}, "cardProperties": [{PROPERTIES}]}}"#
    );
    let board: Value = serde_json::from_str(&board).expect("JSON");
    let made = client.post(&format!("{TEST_WS}/boards"), &board).await;
    let made: Value = made.created_json();
    made["id"].as_str().expect("an identifier").to_owned()
}

/// The first user before such a board, whose cards have an owner too: `cards` is the path
/// of its cards and `card` that of a card's identifier. The rules are by their names:
/// `weekly`, `counted` (as the next card of one due on the 15th of January 2099 repeats:
/// from that due date, the first of its chain) and `advancing`, monthly in the card itself.
async fn with_a_board(th: &TestServer) -> Steps {
    let mut steps = Steps::of(th);
    steps.identify("member").await;
    steps.name("me", th.client.me().await.id);
    for (name, value) in [
        ("weekly", r#"{"every": 1, "unit": "week", "anchor": "due"}"#),
        (
            "counted",
            r#"{"every": 1, "unit": "week", "anchor": "due", "from": "2099-01-15"}"#,
        ),
        (
            "advancing",
            r#"{"every": 1, "unit": "month", "anchor": "due", "mode": "advance_due"}"#,
        ),
        ("properties", PROPERTIES),
        ("ruled", RULED),
    ] {
        steps.name(name, value);
    }
    let asked = r#"
POST {ws}/boards {"visibility": "private", "title": "Recurring Ops", {ruled}, "cardProperties": [
  {properties}, {"id": "owner", "name": "Owner", "type": "person", "options": []}]} => 201 | b=/id"#;
    steps.run(asked).await;
    steps.name("cards", steps.filled("{ws}/boards/{b}/cards"));
    steps
}

#[tokio::test]
async fn a_card_repeats_only_where_the_board_has_the_rules_for_it() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    let asked = r#"
POST {ws}/boards {"visibility": "private", "cardProperties": [{properties}]} => 201 | bare=/id
POST {ws}/boards/{bare}/cards {"title": "sweep", "recurrence": {weekly}} => 400
  | because recurrence_needs_board_rules | at /recurrence
POST {ws}/boards/{bare}/cards {"title": "sweep"} => 201 | c=/id
PATCH {ws}/cards/{c} {"recurrence": {weekly}} => 400
POST {ws}/boards/{bare}/cards {"title": "sweep", "recurrence": {"every": 0, "unit": "day", "anchor": "due"}} => 400"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn completing_a_card_that_repeats_makes_and_announces_the_next() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    steps.name("b", chores(&th.client).await);
    let asked = r#"
POST {ws}/boards/{b}/cards {"title": "water", "recurrence": {weekly},
  "properties": {"status": "todo", "due": {"from": "2099-01-15"}}} => 201 | c=/id | /recurrence is {weekly}"#;
    steps.run(asked).await;
    let me = steps.named("me");
    let mut socket = WorkspaceSocket::subscribe(&th, &th.client, TEST_WORKSPACE_ID, me).await;
    let asked = r#"
PATCH {ws}/cards/{c} {"updatedProperties": {"status": "done"}} => 200 | next=/recurredTo | lacks recurrence"#;
    steps.run(asked).await;
    let (card, next) = (steps.named("c"), steps.named("next"));
    socket.expect("blockChanged", "/block/id", card).await;
    let told = socket.expect("blockChanged", "/block/id", next).await;
    assert_eq!(told["block"]["title"], "water", "{told}");
    // Undone, it repeats again; the next card is the client's to take away.
    let asked = r#"
GET {ws}/cards/{next} => 200 | /recurrence is {counted}
  | /properties is {"status": "todo", "due": {"from": "2099-01-22"}}
PATCH {ws}/cards/{c} {"updatedProperties": {"status": "todo"}, "recurrence": {weekly}} => 200
  | lacks recurredTo | /recurrence is {weekly}"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn completing_cards_that_repeat_at_once_tells_of_each_next_after_them() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    steps.name("b", chores(&th.client).await);
    let asked = r#"
POST {ws}/boards/{b}/cards {"title": "water", "recurrence": {weekly},
  "properties": {"status": "todo", "due": {"from": "2099-01-15"}}} => 201 | water=/id
POST {ws}/boards/{b}/cards {"title": "feed", "recurrence": {weekly},
  "properties": {"status": "todo", "due": {"from": "2099-01-15"}}} => 201 | feed=/id"#;
    steps.run(asked).await;
    let me = steps.named("me");
    let mut socket = WorkspaceSocket::subscribe(&th, &th.client, TEST_WORKSPACE_ID, me).await;
    let asked = r#"
POST {ws}/boards/{b}/cards/batch-patch {"cardIds": ["{water}", "{feed}"],
  "updatedProperties": {"status": "done"}} => 200 | len 2 | /0 lacks recurrence | /1 lacks recurrence
  | next-water=/0/recurredTo | next-feed=/1/recurredTo"#;
    steps.run(asked).await;
    // The completed cards, then their next cards, in the order of the batch.
    for card in ["water", "feed", "next-water", "next-feed"] {
        let card = steps.named(card);
        socket.expect("blockChanged", "/block/id", card).await;
    }
    let asked = r#"
GET {ws}/cards/{next-water} => 200 | /recurrence is {counted} | /properties/due is {"from": "2099-01-22"}
GET {ws}/cards/{next-feed} => 200 | /recurrence is {counted} | /properties/due is {"from": "2099-01-22"}"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn recurrence_validation_and_advance_due_and_today_integration() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    let now = fvoci_server::auth::now_millis();
    let today = fvoci_model::day_at(now, &fvoci_model::TimeZone::default()).expect("today");
    steps.name("today", &*today);
    let asked = r#"
POST {cards} {"title": "bad", "recurrence": {"every": 1, "unit": "month", "anchor": "due", "byWeekday": ["mon"]}} => 400
POST {cards} {"title": "bad", "recurrence": {"every": 1, "unit": "week", "anchor": "due",
  "byWeekday": ["mon", "mon"]}} => 400
POST {cards} {"title": "bad", "recurrence": {"every": 1, "unit": "day", "anchor": "due", "until": "2026-02-30"}} => 400
POST {cards} {"title": "bad", "recurrence": {"every": 1, "unit": "day", "anchor": "due",
  "from": "2026-05-10", "until": "2026-05-09"}} => 400
POST {cards} {"title": "biweekly sync", "properties": {"status": "todo", "due": {"from": "{today}"}, "owner": "{me}"},
  "recurrence": {"every": 2, "unit": "week", "anchor": "due", "byWeekday": ["mon", "fri"], "mode": "advance_due"}} => 201
  | c=/id"#;
    steps.run(asked).await;
    let answer: Value = th.client.get("/users/me/today").await.ok_json();
    let mut cards = answer["cards"].as_array().expect("cards").iter();
    let of_today = cards.find(|item| item["cardId"] == steps.named("c"));
    let rule = &of_today.expect("the card is in Today")["recurrence"];
    assert_eq!(rule["every"], 2);
    assert_eq!(rule["byWeekday"], json!(["mon", "fri"]));
    assert_eq!(rule["mode"], "advance_due");
    let asked = r#"
PATCH {ws}/cards/{c} {"updatedProperties": {"status": "done"}} => 200 | /id is "{c}"
  | /properties/status is "todo" | lacks recurredTo | advanced=/properties/due/from
GET {cards} => 200 | len 1"#;
    steps.run(asked).await;
    assert!(
        steps.named("advanced") > today.as_str(),
        "{}",
        steps.named("advanced")
    );
    th.teardown().await;
}

/// A card due on the last of January 2099 that advances itself, with a checked task in its
/// body: `c` is its identifier and `read-at` when it was read.
async fn advancing_card(steps: &mut Steps) -> Card {
    let asked = r#"
POST {cards} {"title": "monthly closing", "recurrence": {advancing},
  "properties": {"status": "todo", "due": {"from": "2099-01-31"}}, "body": {"type": "doc", "content": [
  {"type": "taskList", "content": [{"type": "taskItem", "attrs": {"checked": true}, "content": [
  {"type": "paragraph", "content": [{"type": "text", "text": "reconcile"}]}]}]}]}} => 201 | c=/id | /updatedAt number | read-at=/updatedAt"#;
    steps.run(asked).await.created_json()
}

/// How a card is completed: `patchCard`, a batch of cards (`batch-patch`) and a move to the
/// column of done of a view (`card-moves`), each with the `readAt` the card was read at.
const PATCH: &str =
    r#"PATCH {ws}/cards/{c} {"updatedProperties": {"status": "done"}, "readAt": {read-at}}"#;
const BATCH: &str = r#"POST {cards}/batch-patch {"cardIds": ["{c}"], "updatedProperties": {"status": "done"}, "readAt": {"{c}": {read-at}}}"#;
const MOVE: &str = r#"POST {ws}/boards/{b}/views/{v}/card-moves {"cardIds": ["{c}"], "groupPropertyId": "status", "groupValue": "done", "readAt": {"{c}": {read-at}}}"#;

/// Two clients complete the same occurrence of a card that advances itself, each with
/// the `readAt` it read: one advances it, the other is refused, and the card is advanced
/// by one step.
async fn completed_twice_at_once(steps: &mut Steps, completion: &str) {
    advancing_card(steps).await;
    let (first, second) = tokio::join!(steps.ask(completion), steps.ask(completion));
    let mut statuses = [first.status.as_u16(), second.status.as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409], "one of the two");
    let once = r#"GET {ws}/cards/{c} => 200 | /properties/due is {"from": "2099-02-28"} | /properties/status is "todo""#;
    steps.run(once).await;
}

#[tokio::test]
async fn completing_one_occurrence_twice_at_once_advances_the_card_once() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    completed_twice_at_once(&mut steps, PATCH).await;
    th.teardown().await;
}

/// A rule whose optional members are sent as `null`, as the input schema of the agents'
/// `save_card` lets them, is read as one that leaves them out, through the routes and
/// through the agents' tool.
#[tokio::test]
async fn a_rule_with_null_members_is_one_without_them() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    let rule = json!({"every": 1, "unit": "week", "anchor": "due",
        "byWeekday": null, "until": null, "mode": null});
    steps.name("nulls", rule.to_string());
    let asked = r#"
POST {cards} {"title": "nulls", "recurrence": {nulls}, "properties": {"due": {"from": "2026-01-15"}}} => 201
  | /recurrence is {weekly} | c=/id
PATCH {ws}/cards/{c} {"recurrence": {nulls}} => 200 | /recurrence is {weekly}"#;
    steps.run(asked).await;
    let agent = crate::mcp::agent_of(&th, &th.client, "write", &[TEST_WORKSPACE_ID]).await;
    let new = json!({"workspaceId": TEST_WORKSPACE_ID, "boardId": steps.named("b"),
        "title": "agent nulls", "properties": {DUE: {"from": "2026-01-15"}}, "recurrence": rule});
    let saved = crate::mcp::called(&agent, "save_card", &new).await;
    assert_eq!(saved["recurrence"], weekly(), "{saved}");
    th.teardown().await;
}

/// As with one card, in batches of cards. A `readAt` of a card the batch does not name is
/// refused.
#[tokio::test]
async fn completing_one_occurrence_twice_at_once_in_batches_advances_the_card_once() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    completed_twice_at_once(&mut steps, BATCH).await;
    steps.name("first", steps.filled("{c}"));
    advancing_card(&mut steps).await;
    let asked = r#"
POST {cards}/batch-patch {"cardIds": ["{first}"], "updatedProperties": {"status": "done"},
  "readAt": {"{c}": {read-at}}} => 400"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// As with one card, in moves to the column of done. A `readAt` of a card the move does
/// not name is refused.
#[tokio::test]
async fn moving_one_occurrence_to_done_twice_at_once_advances_the_card_once() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    let view = crate::card_moves::view_of(&th.client, steps.named("b")).await;
    steps.name("v", view);
    completed_twice_at_once(&mut steps, MOVE).await;
    steps.name("first", steps.filled("{c}"));
    advancing_card(&mut steps).await;
    let asked = r#"
POST {ws}/boards/{b}/views/{v}/card-moves {"cardIds": ["{first}"], "groupPropertyId": "status",
  "groupValue": "done", "readAt": {"{c}": {read-at}}} => 400"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A value of a card that advances itself changed while its body is open, which does
/// not complete it: the card is written around its document all the same, which keeps
/// its body; its room is not told to load it again, and its editors go on.
#[tokio::test]
async fn a_value_changed_under_the_open_body_of_a_card_that_advances_itself_leaves_its_editors_be()
{
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    let card = advancing_card(&mut steps).await;
    let e = editing_app(&th).await;
    let collab = e.app.collab();
    let mut events = collab.subscribe();
    let (editor, epoch) = joined(collab, &e.app, &card.id, 101).await;
    let types = async |text| {
        let update = editor.append_paragraph(text);
        collab
            .take(&e.app, &card.id, epoch, &e.user1, &update)
            .await
    };
    types("typed").await.expect("taken");
    let asked = r#"
PATCH {ws}/cards/{c} {"updatedProperties": {"owner": "{me}"}} => 200 | /properties/due is {"from": "2099-01-31"}"#;
    steps.run(asked).await;
    let again = told(&mut events, &card.id, DocChange::Replaced);
    assert!(!again, "the room is not told to load its body again");
    types("more").await.expect("the editor is still in step");
    th.teardown().await;
}

/// A completion that advances a card in place while its body is open, sent with
/// the `readAt` read before its editors typed: what they typed is written to the card
/// first, and is not taken for a change since the writer read it; the body is then
/// written whole with its tasks unchecked, the room is told to load it again, and an
/// editor that does finds both.
async fn completes_around_its_open_document(completion: &str) {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    let view = crate::card_moves::view_of(&th.client, steps.named("b")).await;
    steps.name("v", view);
    let card = advancing_card(&mut steps).await;
    let e = editing_app(&th).await;
    let collab = e.app.collab();
    let mut events = collab.subscribe();
    let (editor, epoch) = joined(collab, &e.app, &card.id, 101).await;
    let typed = editor.append_paragraph("typed");
    let taken = collab.take(&e.app, &card.id, epoch, &e.user1, &typed).await;
    taken.expect("taken");

    steps.run(&format!("{completion} => 200")).await;
    assert!(
        told(&mut events, &card.id, DocChange::Replaced),
        "the room is told"
    );
    let advanced = r#"GET {ws}/cards/{c} => 200 | /properties/due is {"from": "2099-02-28"}"#;
    let done: Card = steps.run(advanced).await.ok_json();
    let body = body_of(&done).expect("a body");
    let text = body.to_string();
    assert!(text.contains("typed"), "what was typed is kept: {text}");
    let unchecked = text.contains(r#""checked":false"#) && !text.contains(r#""checked":true"#);
    assert!(unchecked, "the tasks are unchecked: {text}");
    let (again, _) = joined(collab, &e.app, &card.id, 102).await;
    let found = again.body().map(|body| body.document().0.clone());
    assert_eq!(
        found,
        Some(body),
        "an editor that loads it again finds the body written"
    );
    th.teardown().await;
}

#[tokio::test]
async fn completing_a_card_that_advances_itself_writes_around_its_open_document() {
    completes_around_its_open_document(PATCH).await;
}

#[tokio::test]
async fn completing_a_card_that_advances_itself_in_a_batch_writes_around_its_open_document() {
    completes_around_its_open_document(BATCH).await;
}

#[tokio::test]
async fn moving_a_card_that_advances_itself_to_done_writes_around_its_open_document() {
    completes_around_its_open_document(MOVE).await;
}

/// The undo of a completion that advanced a card in place (`revertCards`), sent as the web
/// app sends it: its values and due date before, and its task items asked back.
const UNDO: &str = r#"POST {cards}/batch-revert {"cards": [{"cardId": "{c}", "restoreTasks": true,
  "updatedProperties": {"status": "todo", "due": {"from": "2099-01-31"}}}]} => 200"#;

/// The undo of a completion that advanced a card in place while its body is open gives
/// its task items back, written whole around the room: the room is told to load it
/// again, and an editor that does finds them checked.
#[tokio::test]
async fn undoing_a_completion_checks_its_tasks_again_around_its_open_document() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    let card = advancing_card(&mut steps).await;
    let e = editing_app(&th).await;
    let collab = e.app.collab();
    let mut events = collab.subscribe();
    let _ = joined(collab, &e.app, &card.id, 101).await;
    steps.run(&format!("{PATCH} => 200")).await;
    assert!(told(&mut events, &card.id, DocChange::Replaced));

    steps
        .run(&format!(
            "{UNDO} | /tasksNotRestored is [] | /cards/0/tasksDone is 1"
        ))
        .await;
    assert!(
        told(&mut events, &card.id, DocChange::Replaced),
        "the room is told"
    );
    let before = r#"GET {ws}/cards/{c} => 200 | /properties/due is {"from": "2099-01-31"}"#;
    let undone: Card = steps.run(before).await.ok_json();
    assert_eq!(
        body_of(&undone),
        body_of(&card),
        "the tasks are checked again"
    );
    let (again, _) = joined(collab, &e.app, &card.id, 102).await;
    let found = again.body().map(|body| body.document().0.clone());
    assert_eq!(
        found,
        body_of(&card),
        "an editor that loads it again finds them"
    );
    th.teardown().await;
}

/// What was typed in the body of a card after a completion advanced it stays when the
/// completion is undone: its task items are not given back, the card is named among
/// those whose were not, and its values come back all the same.
#[tokio::test]
async fn undoing_a_completion_keeps_what_was_typed_since() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    let card = advancing_card(&mut steps).await;
    steps.run(&format!("{PATCH} => 200")).await;
    let e = editing_app(&th).await;
    let collab = e.app.collab();
    let (editor, epoch) = joined(collab, &e.app, &card.id, 103).await;
    let since = editor.append_paragraph("since");
    let taken = collab.take(&e.app, &card.id, epoch, &e.user1, &since).await;
    taken.expect("taken");

    steps
        .run(&format!(r#"{UNDO} | /tasksNotRestored is ["{{c}}"]"#))
        .await;
    let asked = r#"
GET {ws}/cards/{c} => 200 | /properties/status is "todo" | /properties/due is {"from": "2099-01-31"}"#;
    let undone: Card = steps.run(asked).await.ok_json();
    let text = body_of(&undone).expect("a body").to_string();
    assert!(text.contains("since"), "what was typed stays: {text}");
    let unchecked = !text.contains(r#""checked":true"#);
    assert!(unchecked, "the tasks stay unchecked: {text}");
    th.teardown().await;
}

/// The undo of the completion of a card's last occurrence, which took its rule away,
/// gives the rule back, the first date of its chain with it (the card was advanced
/// before, so it is not its due date); a rule given back comes alone, not with a next
/// card to take back; completing the card again ends the series again.
#[tokio::test]
async fn undoing_the_completion_of_the_last_occurrence_gives_the_rule_back() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    let asked = r#"
POST {cards} {"title": "closing", "properties": {"status": "todo", "due": {"from": "2099-01-31"}},
  "recurrence": {"every": 1, "unit": "month", "anchor": "due", "until": "2099-03-15", "mode": "advance_due"}} => 201
  | c=/id | /updatedAt number | read-at=/updatedAt
PATCH {ws}/cards/{c} {"updatedProperties": {"status": "done"}, "readAt": {read-at}} => 200
  | /properties/due is {"from": "2099-02-28"} | /recurrence/from is "2099-01-31" | rule=/recurrence | /updatedAt number | read-at=/updatedAt
PATCH {ws}/cards/{c} {"updatedProperties": {"status": "done"}, "readAt": {read-at}} => 200 | /recurrence is null
POST {cards}/batch-revert {"cards": [{"cardId": "{c}", "recurrence": {rule},
  "takeBackNext": {"nextId": "{c}", "recurrence": {rule}}}]} => 400
POST {cards}/batch-revert {"cards": [{"cardId": "{c}", "updatedProperties": {"status": "todo"},
  "recurrence": {rule}}]} => 200 | /cards/0/recurrence is {rule}
GET {ws}/cards/{c} => 200 | /properties/status is "todo" | /properties/due is {"from": "2099-02-28"} | /updatedAt number | read-at=/updatedAt
PATCH {ws}/cards/{c} {"updatedProperties": {"status": "done"}, "readAt": {read-at}} => 200
  | /properties/status is "done" | /recurrence is null"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The undo of reopening a done card that advances its own due date sets it back to
/// done as it was: no completion of it, so its due date stays, its rule with its chain,
/// and its body's task items stay checked (the body is not written at all, so nothing
/// is written past the documents its editors may have open).
#[tokio::test]
async fn undoing_the_reopening_of_a_done_card_that_advances_itself_sets_it_back_as_it_was() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    let asked = r#"
POST {cards} {"title": "closed books", "recurrence": {advancing},
  "properties": {"status": "done", "due": {"from": "2099-01-31"}}, "body": {"type": "doc", "content": [
  {"type": "taskList", "content": [{"type": "taskItem", "attrs": {"checked": true}, "content": [
  {"type": "paragraph", "content": [{"type": "text", "text": "reconcile"}]}]}]}]}} => 201
  | c=/id | rule=/recurrence | body=/body
PATCH {ws}/cards/{c} {"updatedProperties": {"status": "todo"}} => 200 | /properties/status is "todo"
  | /properties/due is {"from": "2099-01-31"}
POST {cards}/batch-revert {"cards": [{"cardId": "{c}", "updatedProperties": {"status": "done"}}]} => 200
  | /cards/0/properties/status is "done"
GET {ws}/cards/{c} => 200 | /properties/status is "done" | /properties/due is {"from": "2099-01-31"}
  | /recurrence is {rule} | with "checked":true | /body is {body}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A revert that sets a card that advances its own due date back to done and moves its
/// due date settles its chain as one write of both would: a date off the chain the card
/// repeats on starts the chain anew from it, a date on the chain keeps it. Its next
/// completion counts from the chain so settled.
#[tokio::test]
async fn setting_a_card_back_to_done_on_another_due_date_settles_its_chain() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    for (due, from, next) in [
        ("2099-02-10", "/cards/0/recurrence lacks from", "2099-03-10"),
        (
            "2099-03-31",
            "/cards/0/recurrence/from is \"2099-01-31\"",
            "2099-04-30",
        ),
    ] {
        advancing_card(&mut steps).await;
        steps.name("due", due);
        steps.name("next", next);
        let asked = r#"
PATCH {ws}/cards/{c} {"updatedProperties": {"status": "done"}} => 200
  | /properties/due is {"from": "2099-02-28"} | /recurrence/from is "2099-01-31"
POST {cards}/batch-revert {"cards": [{"cardId": "{c}",
  "updatedProperties": {"status": "done", "due": {"from": "{due}"}}}]} => 200
  | /cards/0/properties/status is "done" | /cards/0/properties/due is {"from": "{due}"}"#;
        let reverted = steps.run(asked).await;
        steps.check("the chain settled", &reverted, &format!("200 | {from}"));
        let asked = r#"
PATCH {ws}/cards/{c} {"updatedProperties": {"status": "todo"}} => 200
PATCH {ws}/cards/{c} {"updatedProperties": {"status": "done"}} => 200 | /properties/due is {"from": "{next}"}"#;
        steps.run(asked).await;
    }
    th.teardown().await;
}

/// Setting back to done a card that makes its next card (`spawn_next`) completes it, and
/// the revert tells of the next card made after the cards, as a write that completes it
/// does: in a batch with a card that advances itself, placed again (`order`) or not.
#[tokio::test]
async fn setting_cards_back_to_done_tells_of_the_next_cards_they_make() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_a_board(&th).await;
    for (water, close) in [
        ("", ""),
        (r#", "order": "{water-at}""#, r#", "order": "{close-at}""#),
    ] {
        // A done card holds a rule where it was given one done: made so, then reopened.
        let asked = r#"
POST {cards} {"title": "water", "recurrence": {weekly},
  "properties": {"status": "done", "due": {"from": "2099-01-15"}}} => 201 | water=/id
PATCH {ws}/cards/{water} {"updatedProperties": {"status": "todo"}} => 200 | lacks recurredTo | water-at=/order
POST {cards} {"title": "close", "recurrence": {advancing},
  "properties": {"status": "done", "due": {"from": "2099-01-15"}}} => 201 | close=/id
PATCH {ws}/cards/{close} {"updatedProperties": {"status": "todo"}} => 200 | lacks recurredTo | close-at=/order"#;
        steps.run(asked).await;
        let me = steps.named("me");
        let mut socket = WorkspaceSocket::subscribe(&th, &th.client, TEST_WORKSPACE_ID, me).await;
        steps.name("water-placed", steps.filled(water));
        steps.name("close-placed", steps.filled(close));
        // The card that makes its next names it, and the card that advances itself makes none.
        let asked = r#"
POST {cards}/batch-revert {"cards": [
  {"cardId": "{water}", "updatedProperties": {"status": "done"}{water-placed}},
  {"cardId": "{close}", "updatedProperties": {"status": "done"}{close-placed}}]} => 200 | next=/cards/0/recurredTo"#;
        let reverted: Value = steps.run(asked).await.value();
        assert_eq!(reverted["cards"][1].get("recurredTo"), None, "{reverted}");
        // The cards set back, then the next card made.
        for card in ["water", "close"] {
            let card = steps.named(card);
            socket.expect("blockChanged", "/block/id", card).await;
        }
        let next = steps.named("next");
        let told = socket.expect("blockChanged", "/block/id", next).await;
        assert_eq!(told["block"]["title"], "water", "{told}");
        steps
            .run(r#"GET {ws}/cards/{next} => 200 | /properties/due is {"from": "2099-01-22"}"#)
            .await;
    }
    th.teardown().await;
}
