//! What card property definitions and values must look like to be stored.
//!
//! Validation rejects malformed property definitions and card property values (missing
//! definition IDs, non-string property values, or non-object card property maps) so one
//! member cannot break rendering or card listing for the rest of a board. Every way of
//! writing them now answers 400 and stores nothing.

use std::io::{Cursor, Write as _};

use fvoci_model::{Card, Container};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::export::import;
use crate::steps::Steps;

/// Card property definitions with missing/empty IDs (semantic validation failures):
/// what each is, and after the colon the definition.
const ID_MISSING: &str = r#"no id: {"name": "Status", "type": "select"}
an empty id: {"id": "", "name": "Status"}
an option with an empty id: {"id": "p1", "type": "select", "options": [{"id": "", "label": "Open"}]}
two options with the same id: {"id": "p1", "type": "select", "options": [{"id": "o1", "label": "Open"}, {"id": "o1", "label": "Closed"}]}"#;

/// Card property definitions whose wire shape, property type, or option fields/colors
/// violate the static [`CardPropertyDefinition`] contract, but for the one with a legacy
/// prefixed color ([`wire_invalid_definitions`]).
const WIRE_INVALID: &str = r#"a number as id: {"id": 7, "name": "Status"}
a number as name: {"id": "p1", "name": 7}
a list as type: {"id": "p1", "type": ["select"]}
an unknown type: {"id": "p1", "type": "unknown"}
an unknown definition field: {"id": "p1", "propertyType": "date"}
options that are no list: {"id": "p1", "options": "none"}
options that are null: {"id": "p1", "options": null}
an option that is no object: {"id": "p1", "options": ["a"]}
an option with legacy value key instead of label: {"id": "p1", "options": [{"id": "o1", "value": "Open", "color": "red"}]}
an option with legacy value key alongside label: {"id": "p1", "options": [{"id": "o1", "label": "Open", "value": "Legacy", "color": "red"}]}
an option with an unknown color: {"id": "p1", "options": [{"id": "o1", "label": "Open", "color": "neon"}]}
an option with a number as label: {"id": "p1", "options": [{"id": "o1", "label": 1, "color": "red"}]}"#;

/// What steps refuse a date value in `{properties}`, the values of a card, at
/// `{property}`: making a card, changing one and changing a batch of one.
const REFUSED_DATES: &str = r#"
POST {cards} {"title": "Card", "properties": {properties}} => 400
    | /errors is [{"pointer": "/properties/{property}", "reason": "invalid"}]
PATCH {ws}/cards/{card} {"updatedProperties": {properties}} => 400
    | /errors is [{"pointer": "/updatedProperties/{property}", "reason": "invalid"}]
POST {cards}/batch-patch {"cardIds": ["{card}"], "updatedProperties": {properties}} => 400
    | /errors is [{"pointer": "/updatedProperties/{property}", "reason": "invalid"}]"#;

/// The cases of a table: what each is, and its JSON.
fn cases(table: &'static str) -> Vec<(&'static str, Value)> {
    let case = |line: &'static str| {
        let (what, json) = line.split_once(": ").expect("what, a colon, the JSON");
        let json: Value = serde_json::from_str(json).expect("the JSON of a case");
        (what, json)
    };
    table.lines().map(case).collect()
}

fn wire_invalid_definitions() -> Vec<(&'static str, Value)> {
    let mut definitions = cases(WIRE_INVALID);
    let legacy = json!({"id": "o1", "label": "Open", "color": concat!("prop", "ColorRed")});
    let legacy = json!({"id": "p1", "options": [legacy]});
    definitions.push(("an option with legacy prefixed color", legacy));
    definitions
}

/// Card property values that are malformed.
fn malformed_values() -> Vec<(&'static str, Value)> {
    vec![
        ("an object", json!({"nested": "x"})),
        ("a number", json!(3)),
        ("a boolean", json!(true)),
        ("a list with a number", json!(["a", 1])),
        ("a list with a list", json!([["a"]])),
    ]
}

/// The definitions of a date, `due`, and of a text, `note`.
fn dated() -> Value {
    json!([
        {"id": "due", "name": "Due", "type": "date"},
        {"id": "note", "name": "Note", "type": "text"},
    ])
}

async fn new_board(client: &Client, card_properties: Value) -> ApiResponse {
    let board = json!({
        "workspaceId": TEST_WORKSPACE_ID, "visibility": "private", "title": "Properties",
        "cardProperties": card_properties,
    });
    client.post(&format!("{TEST_WS}/boards"), &board).await
}

fn card_block(board_id: &str, properties: Value) -> Value {
    let mut block = json!({
        "id": "c1", "containerId": board_id, "type": "card", "title": "Card",
        "createdAt": 1, "updatedAt": 1, "fields": {},
    });
    block["fields"]["properties"] = properties;
    block
}

/// Checks that a request was refused as a bad request.
#[track_caller]
fn check_bad(response: &ApiResponse, what: &str) {
    let told = response.text();
    assert_eq!(response.status, StatusCode::BAD_REQUEST, "{what}: {told}");
}

/// Checks that a request was refused as a bad request that says what is wrong.
#[track_caller]
fn check_refused(response: &ApiResponse, what: &str) {
    check_bad(response, what);
    let names = response.error_message().contains("card propert");
    let told = response.text();
    assert!(names, "{what}: the refusal names the property data: {told}");
}

/// A private board of the first user with one well-formed definition and one card that
/// has a value for it.
async fn board_with_card(th: &TestServer) -> (Container, Card) {
    let options = json!([
        {"id": "open", "label": "Open", "color": "default"},
        {"id": "x", "label": "X", "color": "default"},
    ]);
    let status = json!({"id": "p1", "name": "Status", "type": "select", "options": options});
    let board: Container = new_board(&th.client, json!([status])).await.created_json();
    let cards = format!("{TEST_WS}/boards/{}/cards", board.id);
    let made = json!({"title": "Card", "properties": {"p1": "open"}});
    let card: Card = th.client.post(&cards, &made).await.created_json();
    (board, card)
}

/// The steps of a server about a board of the first user, `{board}`, whose cards are
/// at `{cards}`.
fn steps_of(th: &TestServer, board: &Container) -> Steps {
    let mut steps = Steps::of(th);
    steps.name("board", &board.id);
    steps.name("cards", format!("{TEST_WS}/boards/{}/cards", board.id));
    steps
}

/// A server with [`board_with_card`], and its steps, in which the card is `{card}`.
async fn started() -> (TestServer, Steps, Container, Card) {
    let th = Setup::native().start().await.init_basic().await;
    let (board, card) = board_with_card(&th).await;
    let mut steps = steps_of(&th, &board);
    steps.name("card", &card.id);
    (th, steps, board, card)
}

async fn board_count(client: &Client) -> usize {
    let boards: Vec<Container> = client.get(&format!("{TEST_WS}/boards")).await.ok_json();
    boards.len()
}

// -- definitions --------------------------------------------------------------------------

#[tokio::test]
async fn a_board_with_a_malformed_card_property_definition_is_not_created() {
    let th = Setup::native().start().await.init_basic().await;

    for (what, definition) in cases(ID_MISSING) {
        // Among well-formed ones, too.
        let response = new_board(&th.client, json!([{"id": "ok"}, definition])).await;
        check_refused(&response, what);
    }
    for (what, definition) in wire_invalid_definitions() {
        let response = new_board(&th.client, json!([{"id": "ok"}, definition])).await;
        check_bad(&response, what);
    }
    let not_objects = new_board(&th.client, json!(["p1"])).await;
    check_bad(&not_objects, "a definition that is no object");
    assert_eq!(board_count(&th.client).await, 0, "no board was created");
    th.teardown().await;
}

#[tokio::test]
async fn a_board_patch_with_a_malformed_card_property_definition_changes_nothing() {
    let (th, _, board, _) = started().await;
    let path = format!("{TEST_WS}/containers/{}", board.id);
    let change = |definition: Value| json!({"title": "renamed", "updatedCardProperties": [{"id": "p2"}, definition]});

    for (what, definition) in cases(ID_MISSING) {
        let response = th.client.patch(&path, &change(definition)).await;
        check_refused(&response, what);
    }
    for (what, definition) in wire_invalid_definitions() {
        let response = th.client.patch(&path, &change(definition)).await;
        check_bad(&response, what);
    }
    let stored: Container = th.client.get(&path).await.ok_json();
    // The title was not changed either.
    assert_eq!(stored.title, "Properties", "the title is as it was");
    let (now, before) = (stored.card_properties, board.card_properties);
    assert_eq!(now, before, "the definitions are as they were");
    th.teardown().await;
}

#[tokio::test]
async fn well_formed_card_property_definitions_are_stored_as_sent() {
    let th = Setup::native().start().await.init_basic().await;
    let sent = json!([
        {"id": "p1"},
        {"id": "p2", "name": "Status", "type": "select", "options": [
            {"id": "o1", "label": "Open", "color": "red"},
            {"id": "o2", "label": ""},
        ]},
        {"id": "p3", "name": "", "type": "text", "options": []},
    ]);
    let expected = json!([
        {"id": "p1", "name": "", "type": "text", "options": []},
        {"id": "p2", "name": "Status", "type": "select", "options": [
            {"id": "o1", "label": "Open", "color": "red"},
            {"id": "o2", "label": "", "color": "default"},
        ]},
        {"id": "p3", "name": "", "type": "text", "options": []},
    ]);

    let board: Value = new_board(&th.client, sent).await.created_json();
    // Created as a normalized CardPropertyDefinition.
    assert_eq!(board["cardProperties"], expected, "created normalized");

    let added = json!({"id": "p4", "name": "Owner", "type": "person", "options": []});
    let board_id = board["id"].as_str().expect("an id");
    let path = format!("{TEST_WS}/containers/{board_id}");
    let change = json!({"updatedCardProperties": [added]});
    let patched: Value = th.client.patch(&path, &change).await.ok_json();
    // A well-formed definition is added by a patch.
    assert_eq!(patched["cardProperties"][3], added, "added by a patch");
    th.teardown().await;
}

// -- values -------------------------------------------------------------------------------

/// A batch with a malformed value changes none of its cards, and values that are no
/// object are refused.
#[tokio::test]
async fn a_batch_patch_with_malformed_properties_changes_nothing() {
    let (th, mut steps, _, card) = started().await;
    let second = r#"POST {cards} {"title": "Second"} => 201 | second=/id"#;
    steps.run(second).await.json::<Card>();

    for (what, value) in malformed_values() {
        let batch = json!({"cardIds": ["{second}", "{card}"], "updatedProperties": {"p1": value}});
        steps.name("batch", steps.filled(&batch.to_string()));
        let response = steps.ask("POST {cards}/batch-patch {batch}").await;
        check_refused(&response, &format!("a batch with {what}"));
    }
    let asked = r#"
# Properties that are no object are refused as the body is read.
PATCH {ws}/cards/{card} {"updatedProperties": "text"} => 400
# The title was not changed.
GET {ws}/cards/{card} => 200 | /title is "Card""#;
    let stored: Card = steps.run(asked).await.json();
    let (now, before) = (stored.properties, card.properties);
    assert_eq!(now, before, "the values are as they were");
    // Nor was the other block of the batch.
    let other = r#"GET {ws}/cards/{second} => 200 | /title is "Second""#;
    steps.run(other).await.json::<Card>();
    th.teardown().await;
}

#[tokio::test]
async fn a_card_with_malformed_property_values_is_neither_created_nor_patched() {
    let (th, mut steps, _, card) = started().await;

    for (what, value) in malformed_values() {
        steps.name("value", value.to_string());
        let created = r#"POST {cards} {"title": "Another", "properties": {"p1": {value}}}"#;
        check_refused(&steps.ask(created).await, what);
        let patched =
            r#"PATCH {ws}/cards/{card} {"title": "renamed", "updatedProperties": {"p1": {value}}}"#;
        check_refused(&steps.ask(patched).await, what);
    }
    // No card was created, and the card was not changed.
    let cards = r#"GET {cards} => 200 | len 1 | /0/title is "Card""#;
    let cards: Vec<Card> = steps.run(cards).await.json();
    assert_eq!(cards[0].properties, card.properties);
    th.teardown().await;
}

#[tokio::test]
async fn well_formed_property_values_are_stored_as_sent() {
    let (th, mut steps, ..) = started().await;
    let values = json!({
        "text": "hello", "empty": "", "many": ["a", "b"], "none": [], "unset": null,
    });
    steps.name("values", values.to_string());

    let asked = r#"
# A card is created with them.
POST {cards} {"title": "Another", "properties": {values}} => 201 | /properties is {values}
PATCH {ws}/cards/{card} {"updatedProperties": {values}} => 200"#;
    let patched = steps.run(asked).await.value();
    for (id, value) in values.as_object().expect("an object") {
        // Merged into the values the card had.
        let patched = patched["properties"].get(id);
        assert_eq!(patched, Some(value), "patched with {id}");
    }

    let batched = r#"POST {cards}/batch-patch
    {"cardIds": ["{card}"], "updatedProperties": {"p1": "x"}} => 200 | /0/properties/p1 is "x""#;
    steps.run(batched).await;
    th.teardown().await;
}

// -- the import ---------------------------------------------------------------------------

/// An archive with one board and one card on it.
fn archive(card_properties: &Value, values: Value) -> Vec<u8> {
    let board = json!({"type": "container", "data": {
        "id": "b1", "workspaceId": TEST_WORKSPACE_ID, "visibility": "private", "title": "Imported",
        "cardProperties": card_properties, "createdAt": 1, "updatedAt": 1,
    }});
    let block = json!({"type": "block", "data": card_block("b1", values)});
    let options = zip::write::SimpleFileOptions::default();
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer.start_file("version.json", options).expect("start");
    let version = br#"{"version":0,"date":1}"#;
    writer.write_all(version).expect("write");
    let started = writer.start_file("b1/container.jsonl", options);
    started.expect("start");
    let lines = format!("{board}\n{block}\n");
    writer.write_all(lines.as_bytes()).expect("write");
    writer.finish().expect("finish").into_inner()
}

/// An archive is another way in, open to every signed-in user.
#[tokio::test]
async fn an_archive_with_malformed_property_data_is_refused() {
    let th = Setup::native().start().await.init_basic().await;
    let imported = async |definitions: Value, values: Value| {
        let archive = archive(&definitions, values);
        import(&th.client, TEST_WORKSPACE_ID, &archive).await
    };

    let response = imported(json!([{"name": "no id"}]), json!({})).await;
    check_refused(&response, "an archive with a definition without id");
    assert_eq!(board_count(&th.client).await, 0, "no board was imported");

    let response = imported(json!([{"id": "p1"}]), json!({"p1": 3})).await;
    check_refused(&response, "an archive with a number as value");
    // The board of the archive is not left behind without its card.
    assert_eq!(board_count(&th.client).await, 0, "none without its card");

    // The same archive, well-formed, is imported.
    let well_formed = imported(json!([{"id": "p1"}]), json!({"p1": "v"})).await;
    well_formed.check_ok();
    th.teardown().await;
}

/// A date property holds a date value: a calendar date, a
/// range of them or a time, or `null`. Text in its place is refused, and so is a date
/// value in another property, on the routes of cards and of blocks.
#[tokio::test]
async fn date_properties_hold_date_values() {
    let th = Setup::native().start().await.init_basic().await;
    let board: Container = new_board(&th.client, dated()).await.created_json();
    let mut steps = steps_of(&th, &board);

    let asked = r#"
POST {cards} {"title": "Card", "properties": {"due": {"from": "2026-03-05"}}} => 201
    | /properties/due is {"from": "2026-03-05"}
POST {cards} {"title": "Card", "properties": {"due": {"from": "2026-03-05", "to": "2026-03-09"}}}
    => 201 | /properties/due is {"from": "2026-03-05", "to": "2026-03-09"}
POST {cards} {"title": "Card", "properties": {"due": {"from": 1772703000000}}} => 201
    | /properties/due is {"from": 1772703000000}
POST {cards} {"title": "Card", "properties": {"due": null}} => 201 | /properties/due is null
POST {cards} {"title": "Card", "properties": {"note": "x"}} => 201 | card=/id"#;
    let card: Card = steps.run(asked).await.json();

    assert_refused_date_cases(&mut steps).await;
    let stored: Card = steps.run("GET {ws}/cards/{card} => 200").await.json();
    // The refused patches changed nothing.
    assert_eq!(stored.properties, card.properties, "nothing changed");

    th.teardown().await;
}

async fn assert_refused_date_cases(steps: &mut Steps) {
    for (property, value) in [
        ("due", json!("{\"from\":1772679600000}")), // a date as text
        ("due", json!({"from": "2026-02-30"})),     // no calendar day
        ("due", json!({"from": 1, "timeZone": "UTC"})), // a time zone
        ("due", json!({"from": "2026-03-05", "to": "2026-03-01"})), // to before from
        ("note", json!({"from": "2026-03-05"})),    // a date in a text property
        ("other", json!({"from": "2026-03-05"})),   // a date in no property
    ] {
        steps.name("property", property);
        steps.name("properties", json!({property: value}).to_string());
        // Filled here: a step that fails then shows the date it refused, or did not.
        let asked = steps.filled(REFUSED_DATES);
        assert_eq!(steps.filled(&asked), asked, "nothing is left to fill");
        steps.run(&asked).await;
    }
}

/// A change of the board's definitions leaves the cards' values as they are: a card
/// whose value no longer fits is still written, copied and exported, and the value is
/// checked when it is written again. A copy clears such a value.
#[tokio::test]
async fn values_left_behind_by_a_change_of_definitions_stay_until_written() {
    let th = Setup::native().start().await.init_basic().await;
    let board: Container = new_board(&th.client, dated()).await.created_json();
    let mut steps = steps_of(&th, &board);
    let made = r#"POST {cards}
    {"title": "Card", "properties": {"due": {"from": "2026-03-05"}, "note": "x"}} => 201
    | card=/id"#;
    let card: Card = steps.run(made).await.json();
    let asked = r#"
PATCH {ws}/containers/{board} {"deletedCardProperties": ["due"],
    "updatedCardProperties": [{"id": "note", "name": "Note", "type": "date"}]} => 200
PATCH {ws}/cards/{card} {"title": "Renamed"} => 200"#;
    let renamed: Card = steps.run(asked).await.json();
    assert_eq!(renamed.properties, card.properties, "the values stay");

    let asked = r#"
# A text written to what is now a date.
PATCH {ws}/cards/{card} {"updatedProperties": {"note": "y"}} => 400
    | /errors is [{"pointer": "/updatedProperties/note", "reason": "invalid"}]
PATCH {ws}/cards/{card} {"updatedProperties": {"note": {"from": "2026-03-06"}}} => 200
# The date of the deleted property is cleared in the copy.
POST {cards}/{card}/duplicate => 201 | /properties/due is null
    | /properties/note is {"from": "2026-03-06"}
POST {ws}/containers/{board}/duplicate => 201"#;
    steps.run(asked).await;

    th.teardown().await;
}

/// A batch of cards takes date values as a card does. An archive keeps a date value of
/// a date property and clears a value of the other kind, as a copy of a card does: its
/// board may have changed its definitions since.
#[tokio::test]
async fn date_values_in_a_batch_and_in_an_archive() {
    let (th, mut steps, ..) = started().await;
    let asked = r#"
PATCH {ws}/containers/{board}
    {"updatedCardProperties": [{"id": "due", "name": "Due", "type": "date"}]} => 200
# A batch refuses a text for the date.
POST {cards}/batch-patch {"cardIds": ["{card}"], "updatedProperties": {"p1": "open", "due": "soon"}}
    => 400 | /errors is [{"pointer": "/updatedProperties/due", "reason": "invalid"}]
POST {cards}/batch-patch {"cardIds": ["{card}"],
    "updatedProperties": {"p1": "open", "due": {"from": "2026-03-05"}}} => 200"#;
    steps.run(asked).await;

    let values = json!({"due": {"from": "2026-03-05"}, "note": {"from": "2026-03-06"}});
    let archive = archive(&dated(), values);
    let imported = import(&th.client, TEST_WORKSPACE_ID, &archive).await;
    imported.check_ok();
    let boards: Vec<Container> = steps.run("GET {ws}/boards => 200").await.json();
    let imported = boards.iter().find(|board| board.title == "Imported");
    let imported = imported.expect("the imported board");
    let blocks = crate::blocks::stored_blocks(&th, &imported.id).await;
    // The date stays and the value of the other kind is cleared.
    let kept = json!({"due": {"from": "2026-03-05"}, "note": null});
    assert_eq!(blocks[0].fields["properties"], kept, "the date stays");

    th.teardown().await;
}
