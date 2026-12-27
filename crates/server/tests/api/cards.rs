//! Integration and application-layer tests for cards (the card view of blocks of type
//! `card`), covering permissions, validation order and error messages, paging, malformed
//! fields, and websocket/webhook notifications.
//!
//! Each test runs against its own isolated server and real store.

use std::collections::BTreeSet;
use std::time::Duration;

use fvoci_model::{
    BLOCK_TITLE_MAX_CHARS, Block, BlockType, Card, CardPatch, Container, ContainerMember,
    ContainerRole, ContainerVisibility, JsonMap, is_id, new_id,
};
use fvoci_server::app::ChangeNotification;
use fvoci_server::error::ErrorKind;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::common::TEST_WS;
use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TestServer, UNKNOWN_ID};

/// How long background notifications may take to finish.
const BACKGROUND: Duration = Duration::from_secs(10);

/// What a card with a longer icon is refused with.
const ICON_TOO_LONG: &str = "an icon is at most one grapheme";

// -- helpers --------------------------------------------------------------------------

/// A private board of the first user (`th.client`, its administrator) with one more
/// member of each role. `th.client2` is no member.
pub(crate) struct Roles {
    pub(crate) board: Container,
    pub(crate) editor: Client,
    pub(crate) commenter: Client,
    pub(crate) viewer: Client,
}

pub(crate) async fn board_with_roles(th: &TestServer) -> Roles {
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let member = async |name: &str, role: ContainerRole| {
        let client = th.add_user(name).await;
        let member = ContainerMember::new(&board.id, client.me().await.id, role);
        th.client.add_member(&member).await.check_ok();
        client
    };
    Roles {
        editor: member("editor", ContainerRole::Editor).await,
        commenter: member("commenter", ContainerRole::Commenter).await,
        viewer: member("viewer", ContainerRole::Viewer).await,
        board,
    }
}

/// Checks that the answer is the error with this status and message.
#[track_caller]
pub(crate) fn check_error(response: &ApiResponse, status: StatusCode, message: &str) {
    response.check_error(status, message);
}

pub(crate) fn cards_path(board_id: &str) -> String {
    format!("{TEST_WS}/boards/{board_id}/cards")
}

fn card_path(card_id: &str) -> String {
    format!("{TEST_WS}/cards/{card_id}")
}

/// A server with an open board of the first user.
async fn open_board() -> (TestServer, Container) {
    let th = Setup::native().start().await.init_basic().await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    (th, board)
}

/// `GetCard`, expecting success.
async fn read_card(client: &Client, card_id: &str) -> Card {
    client.get(&card_path(card_id)).await.ok_json()
}

/// `PatchCard`, expecting success.
async fn patch_card(client: &Client, card_id: &str, patch: Value) -> Card {
    client.patch(&card_path(card_id), &patch).await.ok_json()
}

/// `CreateCard`, expecting success. Returns the card, which is stored as answered.
async fn create_card(client: &Client, board_id: &str, card: Value) -> Card {
    let created: Card = client
        .post(&cards_path(board_id), &card)
        .await
        .created_json();
    let read = read_card(client, &created.id).await;
    assert_eq!(read, created, "the card is stored as answered");
    read
}

/// `GetCards`, expecting success.
async fn cards_of(client: &Client, board_id: &str, query: &str) -> Vec<Card> {
    client
        .get(&format!("{}{query}", cards_path(board_id)))
        .await
        .ok_json()
}

/// The values of a card, as JSON.
fn values(card: &Card) -> Value {
    serde_json::to_value(&card.properties).expect("properties are JSON")
}

/// `value` as the members of a JSON object.
fn members(value: Value) -> JsonMap {
    serde_json::from_value(value).expect("a JSON object")
}

/// The answer that is an empty card of the board, but for what `own` says of it.
fn card_answer(board_id: &str, own: Value) -> Value {
    let mut card = json!({
        "boardId": board_id, "parentId": "", "title": "", "icon": "", "isTemplate": false,
        "properties": {}, "body": null, "hasBody": false, "tasksTotal": 0, "tasksDone": 0,
        "lastCommentAt": 0,
    });
    let answer = card.as_object_mut().expect("an object");
    answer.extend(members(own));
    card
}

/// `count` properties with random names and values.
fn make_card_props(count: usize) -> JsonMap {
    (0..count).map(|_| (new_id(), json!(new_id()))).collect()
}

/// Builds a test block with a freshly generated identifier and both timestamps set to 1.
pub(crate) fn new_block(board_id: &str, parent_id: &str, block_type: BlockType) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        parent_id: parent_id.to_owned(),
        created_at: 1,
        updated_at: 1,
        block_type,
        ..Block::default()
    }
}

/// Makes one block by the route of its type and returns it as the server answered.
pub(crate) async fn insert_block(client: &Client, block: &Block) -> Block {
    crate::blocks::insert_one(client, block).await
}

/// Stores a block through the application, as the first user, telling nobody.
async fn store_block(th: &TestServer, mut block: Block) -> Block {
    let user_id = th.client.me().await.id;
    th.app
        .insert_block_unchecked(&mut block, &user_id, ChangeNotification::Suppress)
        .await
        .expect("the block is stored");
    block
}

/// Stores a card block with the given raw fields through the application.
async fn store_card_block(th: &TestServer, board_id: &str, fields: Value) -> Block {
    let block = new_block(board_id, "", BlockType::Card);
    let fields = members(fields);
    store_block(th, Block { fields, ..block }).await
}

fn title_patch(title: &str) -> CardPatch {
    CardPatch {
        title: Some(title.to_owned()),
        ..CardPatch::default()
    }
}

/// No route of cards answers who is not signed in.
#[tokio::test]
async fn an_anonymous_user_is_refused_by_every_route() {
    let (th, board) = open_board().await;
    let card = create_card(&th.client, &board.id, json!({"title": "basic card"})).await;
    let (cards, path) = (cards_path(&board.id), card_path(&card.id));
    let nobody = th.anonymous();
    nobody.post(&cards, &card).await.check_unauthorized();
    let first_ten = format!("{cards}?page=0&perPage=10");
    nobody.get(&first_ten).await.check_unauthorized();
    let renamed = title_patch("another title");
    nobody.patch(&path, &renamed).await.check_unauthorized();
    nobody.get(&path).await.check_unauthorized();
    assert_eq!(cards_of(&th.client, &board.id, "").await, [card]);
    th.teardown().await;
}

// -- Application-layer card tests, through the real store ---------------------------------

/// The application makes a card and returns it, refuses a block the store does not take
/// and a board that does not exist, and reads a card block, but no other, as a card.
#[tokio::test]
async fn the_application_creates_and_reads_cards() {
    let (th, board) = open_board().await;
    let user_id = th.stranger().await;
    let create = async |card: Card, board_id: &str| {
        th.app
            .create_card_unchecked(card, board_id, &user_id, ChangeNotification::Send)
            .await
    };
    let card = Card {
        title: "test card".to_owned(),
        properties: make_card_props(3),
        ..Card::default()
    };
    let created = create(card.clone(), &board.id).await.expect("created");
    assert_eq!(created.board_id, board.id, "the board");
    assert_eq!(created.title, card.title, "the title");
    assert_eq!(created.properties, card.properties, "the properties");

    let title = "a".repeat(BLOCK_TITLE_MAX_CHARS + 1);
    let too_long = Card { title, ..card };
    let error = create(too_long, &board.id).await.expect_err("too long");
    assert_eq!(error.kind(), ErrorKind::BadRequest, "{error:?}");
    let told = error.to_string();
    assert!(
        told.ends_with(": block title size limit exceeded"),
        "what is wrong with the card, without the app layer's own words: {told}"
    );
    for board_id in [UNKNOWN_ID, "no-such-board"] {
        let error = create(Card::default(), board_id).await.expect_err("none");
        assert!(error.is_not_found(), "{board_id}: {error:?}");
    }
    let all = fvoci_server::app::ListPage {
        page: 0,
        per_page: fvoci_server::app::MAX_PER_PAGE,
    };
    let cards = th
        .app
        .cards_for_board(&board.id, all, fvoci_server::app::CardPreviews::Without)
        .await
        .expect("the cards are read");
    assert_eq!(cards, [created], "nothing else was created");

    let props = make_card_props(5);
    let order = [new_id(), new_id()];
    let fields =
        json!({"contentOrder": order, "properties": props, "icon": "😀", "isTemplate": true});
    let block = Block {
        title: "test card".to_owned(),
        fields: members(fields),
        ..new_block(&board.id, "", BlockType::Card)
    };
    let block = store_block(&th, block).await;
    let card = th.app.card(&block.id).await.expect("the card is read");
    assert_eq!(card.board_id, board.id, "the board");
    assert_eq!(card.title, block.title, "the title");
    assert_eq!(card.icon, "😀", "the icon");
    assert!(card.is_template, "a template");
    assert_eq!(card.properties, props, "the properties");

    for bogus_id in [UNKNOWN_ID, "nope"] {
        let error = th.app.card(bogus_id).await.expect_err("no such block");
        assert!(error.is_not_found(), "{bogus_id}: {error:?}");
    }
    let view = insert_block(&th.client, &new_block(&board.id, "", BlockType::View)).await;
    let error = th.app.card(&view.id).await.expect_err("a view is no card");
    assert_eq!(error.kind(), ErrorKind::Internal, "{error:?}");
    let passed_on = "cannot convert block to card: not a card block";
    assert_eq!(error.to_string(), passed_on, "what the handlers pass on");
    th.teardown().await;
}

/// The application patches a card and returns it as patched; it refuses a missing card, an
/// oversized title and an invalid patch, and applies nothing of them.
#[tokio::test]
async fn the_application_patches_cards() {
    let (th, board) = open_board().await;
    let user_id = th.stranger().await;
    let patch_card = async |patch: &CardPatch, card_id: &str| {
        th.app
            .patch_card_unchecked(patch, card_id, &user_id, ChangeNotification::Send)
            .await
    };
    let properties = make_card_props(3);
    let card = json!({"title": "test card for patch", "properties": properties});
    let card = create_card(&th.client, &board.id, card).await;
    let anew = properties.keys().map(|id| (id.clone(), json!(new_id())));
    let patch = CardPatch {
        title: Some("patched".to_owned()),
        icon: Some("😀".to_owned()),
        updated_properties: anew.collect(),
        ..CardPatch::default()
    };
    let patched = patch_card(&patch, &card.id).await.expect("patched");
    assert_eq!(patched.board_id, board.id, "the board");
    assert_eq!(patched.title, "patched", "the title");
    assert_eq!(patched.icon, "😀", "the icon");
    assert_eq!(patched.properties, patch.updated_properties, "the values");

    for card_id in [UNKNOWN_ID, "no-such-card"] {
        let refused = patch_card(&title_patch("x"), card_id).await;
        let error = refused.expect_err("there is no such card");
        assert!(error.is_not_found(), "{card_id}: {error:?}");
        assert_eq!(error.to_string(), "not found", "nothing but that");
    }
    let bad_icon = CardPatch {
        icon: Some("😀😀".to_owned()),
        ..CardPatch::default()
    };
    let too_long = title_patch(&"a".repeat(BLOCK_TITLE_MAX_CHARS + 1));
    for patch in [too_long, bad_icon] {
        let error = patch_card(&patch, &card.id).await.expect_err("refused");
        assert_eq!(error.kind(), ErrorKind::BadRequest, "{error:?}");
    }
    let unchanged = th.app.card(&card.id).await.expect("the card is read");
    assert_eq!(unchanged, patched, "no patch was applied");
    th.teardown().await;
}

// -- POST /boards/{board_id}/cards --------------------------------------------------------

/// The server chooses the identifier, the board, the creator and the times of a new
/// card, whatever the request says, and stores the card as a block of the board. A card
/// need not say anything about itself.
#[tokio::test]
async fn create_card_answer_and_stored_block() {
    let (th, board) = open_board().await;
    let me = th.client.me().await.id;
    let before = fvoci_server::auth::now_millis();
    // Everything a card can say about itself.
    let everything = json!({
        "id": "myid", "boardId": board.id, "createdBy": "someone", "modifiedBy": "else",
        "title": "t", "contentOrder": ["a", "b"], "icon": "👨‍👩‍👧", "isTemplate": true,
        "properties": {"p": "v", "q": ["1", "2"]}, "createdAt": 5, "updatedAt": 6, "deletedAt": 7,
    });
    let path = cards_path(&board.id);
    let response = th.client.post(&path, &everything).await;
    let card: Card = response.created_json();
    assert!(is_id(&card.id), "not the client's identifier: {}", card.id);
    let (created, updated) = (card.created_at, card.updated_at);
    assert!(created >= before, "created now: {created}");
    assert!(updated >= created, "written at {updated}, not before");
    let expected = json!({
        "id": card.id, "number": null, "order": "", "createdBy": me, "modifiedBy": me,
        "title": "t", "icon": "👨‍👩‍👧", "isTemplate": true, "createdAt": created,
        "updatedAt": updated, "properties": {"p": "v", "q": ["1", "2"]},
    });
    assert_eq!(
        response.value(),
        card_answer(&board.id, expected),
        "the answer is the card with the server's identifier, creator and times"
    );

    let block = th.app.block(&card.id).await.expect("the block is stored");
    assert_eq!(
        serde_json::to_value(&block).expect("a block is JSON"),
        json!({
            "id": card.id, "parentId": "", "createdBy": me, "modifiedBy": me, "type": "card",
            "title": "t", "body": null, "createdAt": created, "updatedAt": updated,
            "containerId": board.id,
            // A content order is no member of a card: what the request had is not stored.
            "fields": {
                "icon": "👨‍👩‍👧", "isTemplate": true, "properties": {"p": "v", "q": ["1", "2"]},
            },
        }),
        "a card block directly on its board, with the times that were answered"
    );

    // On a board that has no card yet.
    let open = ContainerVisibility::Open;
    let board = th.create_board(TEST_WORKSPACE_ID, open).await;
    assert_eq!(cards_of(&th.client, &board.id, "").await, [], "no card");
    let path = cards_path(&board.id);
    let response = th.client.post(&path, &json!({})).await;
    let card: Card = response.created_json();
    let expected = json!({
        "id": card.id, "number": 1, "order": "V", "createdBy": me, "modifiedBy": me,
        "createdAt": card.created_at, "updatedAt": card.updated_at,
    });
    let expected = card_answer(&board.id, expected);
    assert_eq!(response.value(), expected, "an empty card");
    th.teardown().await;
}

/// What `POST /boards/{id}/cards` refuses, in the order the checks are made: whether
/// the board can be seen, then the permission, then the body, then the card.
#[tokio::test]
async fn create_card_refusals() {
    let th = Setup::native().start().await.init_basic().await;
    let roles = board_with_roles(&th).await;
    let path = cards_path(&roles.board.id);

    // Creating a card takes the permission to manage the board's cards. Who is no
    // member of the private board is told that there is no such board, as for a board
    // that does not exist; the body is not looked at.
    let (forbidden, not_found) = (StatusCode::FORBIDDEN, StatusCode::NOT_FOUND);
    for (who, client, status, message) in [
        (
            "commenter",
            &roles.commenter,
            forbidden,
            "access denied to create card",
        ),
        (
            "viewer",
            &roles.viewer,
            forbidden,
            "access denied to create card",
        ),
        ("outsider", &th.client2, not_found, "board not found"),
    ] {
        for body in ["{\"title\":\"x\"}", "{\"title\":", "null"] {
            let response = client.send_raw_body(Method::POST, &path, body).await;
            assert_eq!(response.status, status, "{who}: {body}");
            response.check_error(status, message);
        }
    }
    let card = json!({"title": "x"});
    for board_id in [UNKNOWN_ID, "no-such-board"] {
        let response = th.client.post(&cards_path(board_id), &card).await;
        response.check_error(not_found, "board not found");
    }

    // A body that is no card is a bad request.
    let (cut, title, icon) = ("{\"title\":", "{\"title\":5}", "{\"icon\":5}");
    for body in [cut, "", "[]", "null", title, "\"card\"", icon] {
        let response = th.client.send_raw_body(Method::POST, &path, body).await;
        response.check_bad_request();
        assert_eq!(response.problem_type(), "/problems/bad-request", "{body}");
    }
    let by_editor = create_card(&roles.editor, &roles.board.id, card).await;
    let editor = roles.editor.me().await.id;
    assert_eq!(by_editor.created_by, editor, "an editor creates cards");

    let another_board = "the card names another board than the path";
    for (card, message) in [
        (json!({"boardId": UNKNOWN_ID}), another_board),
        (json!({"boardId": "other"}), another_board),
        (json!({"icon": "😱😱"}), ICON_TOO_LONG),
    ] {
        let response = th.client.post(&path, &card).await;
        response.check_error(StatusCode::BAD_REQUEST, message);
    }
    // The store's limits are the client's mistake too.
    let too_long = json!({"title": "a".repeat(BLOCK_TITLE_MAX_CHARS + 1)});
    let response = th.client.post(&path, &too_long).await;
    response.check_bad_request();
    let message = response.error_message();
    let block_id = message
        .strip_prefix("error validating block ")
        .and_then(|rest| rest.strip_suffix(": block title size limit exceeded"));
    assert!(
        block_id.is_some_and(is_id),
        "the message names the block by the identifier it would have had: {message}"
    );

    let cards = cards_of(&th.client, &roles.board.id, "").await;
    assert_eq!(cards, [by_editor], "only the editor's card was created");
    th.teardown().await;
}

// -- GET /boards/{board_id}/cards ---------------------------------------------------------

/// Everyone who may view the board gets its cards; a malformed paging parameter is
/// refused.
#[tokio::test]
async fn get_cards_permissions_and_malformed_paging() {
    let th = Setup::native().start().await.init_basic().await;
    let roles = board_with_roles(&th).await;
    let board_id = roles.board.id.as_str();
    let path = cards_path(board_id);
    let card = create_card(&th.client, board_id, json!({"title": "card"})).await;
    for client in [&th.client, &roles.editor, &roles.commenter, &roles.viewer] {
        let cards = cards_of(client, board_id, "").await;
        let expected = std::slice::from_ref(&card);
        assert_eq!(cards, expected, "every member reads the cards");
    }
    // The private board answers an outsider as a board that does not exist, and that
    // before the paging is looked at.
    for (client, path) in [
        (&th.client2, path.clone()),
        (&th.client2, format!("{path}?page=x")),
        (&th.client, cards_path(UNKNOWN_ID)),
        (&th.client, cards_path("no-such-board")),
    ] {
        let response = client.get(&path).await;
        response.check_error(StatusCode::NOT_FOUND, "board not found");
    }

    // Invalid paging parameters return a single error response naming the parameter.
    for (query, name, reason) in [
        ("?page=x", "page", "not a whole number"),
        ("?perPage=x", "perPage", "not a whole number"),
        ("?perPage=1.5", "perPage", "not a whole number"),
        ("?perPage=%202", "perPage", "not a whole number"),
        ("?page=99999999999999999999", "page", "out of range"),
    ] {
        let response = th.client.get(&format!("{path}{query}")).await;
        let message = format!("invalid `{name}` parameter: {reason}");
        response.check_error(StatusCode::BAD_REQUEST, &message);
        let refused = format!("parameter {name}");
        assert_eq!(response.refused_at(), refused, "{query}");
    }
    // Both wrong: both are told, each with its own words.
    let response = th.client.get(&format!("{path}?page=x&perPage=y")).await;
    let message = "2 things of the request were refused";
    response.check_error(StatusCode::BAD_REQUEST, message);
    let places = response.refused_places();
    assert_eq!(places, ["parameter page", "parameter perPage"]);
    assert_eq!(
        response.value()["errors"],
        json!([
            {"parameter": "page", "reason": "invalid"},
            {"parameter": "perPage", "reason": "invalid"},
        ])
    );
    th.teardown().await;
}

/// `page` counts from zero and defaults to it, `perPage` defaults to 50 and is 1 to
/// 1000: there is no asking for all cards at once. What is below a card is not listed.
#[tokio::test]
async fn get_cards_paging() {
    let (th, board) = open_board().await;
    let total = 103;
    let mut blocks: Vec<Block> = (0..total)
        .map(|number| Block {
            title: number.to_string(),
            ..new_block(&board.id, "", BlockType::Card)
        })
        .collect();
    let below = blocks[0].id.clone();
    blocks.extend((0..3).map(|_| new_block(&board.id, &below, BlockType::Attachment)));
    let user_id = th.stranger().await;
    th.app
        .insert_blocks_unchecked(&mut blocks, &user_id, ChangeNotification::Suppress)
        .await
        .expect("the blocks are stored");
    for (query, count, what) in [
        ("", 50, "a page has 50 cards by default"),
        ("?page=2", 3, "the rest is on the third page"),
        ("?page=3", 0, "and nothing on the fourth"),
        ("?page=&perPage=", 50, "empty is absent"),
        ("?perPage=2", 2, "a smaller page"),
        ("?perPage=%2B2", 2, "a sign is fine"),
        ("?page=00&perPage=03", 3, "so are zeros"),
        ("?page=51&perPage=2", 1, "the last card"),
        ("?page=1000&perPage=2", 0, "beyond the end"),
        ("?perPage=1000", total, "the largest page"),
    ] {
        let cards = cards_of(&th.client, &board.id, query).await;
        assert_eq!(cards.len(), count, "{what}");
    }
    let path = cards_path(&board.id);
    for query in [
        // The page size has one spelling; another is refused under strict query validation.
        "?per_page=2",
        "?per_page=x",
        "?perPage=0",
        "?page=1&perPage=0",
        "?perPage=1001",
        "?perPage=2147483647",
        "?perPage=-1",
        "?page=-1",
        "?page=2147483648",
        "?perPage=1000000000000",
    ] {
        let response = th.client.get(&format!("{path}{query}")).await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST, "{query}");
        response.check_bad_request();
    }

    // Pages do not overlap and leave nothing out.
    let (mut lengths, mut titles) = (Vec::new(), BTreeSet::new());
    for page in 0..6 {
        let query = format!("?page={page}&perPage=20");
        let cards = cards_of(&th.client, &board.id, &query).await;
        lengths.push(cards.len());
        titles.extend(cards.into_iter().map(|card| card.title));
    }
    assert_eq!(lengths, [20, 20, 20, 20, 20, 3], "the length of each page");
    let every: BTreeSet<String> = (0..total).map(|number| number.to_string()).collect();
    assert_eq!(titles, every, "every card is on one of the pages");
    th.teardown().await;
}

/// A card whose `icon` is not a string or whose `isTemplate` is not a boolean is refused
/// (400, as the body is read), so invalid card metadata cannot poison the board's card
/// list.
/// `null` stands for an absent field, and stored `contentOrder` is ignored regardless of
/// shape.
#[tokio::test]
async fn a_malformed_card_block_is_refused() {
    let (th, board) = open_board().await;
    create_card(&th.client, &board.id, json!({"title": "fine"})).await;
    // Side-by-side content layout stores nested arrays in `contentOrder`.
    store_card_block(&th, &board.id, json!({"contentOrder": ["a", ["b", "c"]]})).await;
    store_card_block(&th, &board.id, json!({"contentOrder": "a"})).await;
    let nulls = json!({"icon": null, "isTemplate": null});
    let nulls = store_card_block(&th, &board.id, nulls).await;
    let read = read_card(&th.client, &nulls.id).await;
    assert_eq!(read.icon, "", "null is no icon");
    assert!(!read.is_template, "null is not a template");

    let path = cards_path(&board.id);
    for fields in [
        json!({"icon": 5}),
        json!({"icon": ["x"]}),
        json!({"isTemplate": "yes"}),
        json!({"isTemplate": 1}),
    ] {
        th.client.post(&path, &fields).await.check_bad_request();
        // Nor can a card get an icon by a patch.
        if fields.get("icon").is_some() {
            let response = th.client.patch(&card_path(&nulls.id), &fields).await;
            response.check_bad_request();
        }
    }
    // Another block may hold such fields: only a card is read as one.
    let below = new_block(&board.id, &nulls.id, BlockType::Attachment);
    let fields = members(json!({"icon": 5}));
    store_block(&th, Block { fields, ..below }).await;
    let cards = cards_of(&th.client, &board.id, "").await;
    assert_eq!(cards.len(), 4, "the list works, with the four cards");
    th.teardown().await;
}

/// A card an older server stored with a malformed field is read without it, and is
/// written and copied without it: a request is refused for what it writes, not for
/// what was there.
#[tokio::test]
async fn a_card_stored_with_a_malformed_field_is_written_and_copied_without_it() {
    let (th, board) = open_board().await;
    let card = create_card(&th.client, &board.id, json!({"title": "old"})).await;
    let stored = members(json!({"icon": 5, "isTemplate": "yes", "properties": []}));
    let store_as_an_older_server = async || {
        let store = th.app.store();
        let written = store.set_block_fields_unchecked(&card.id, &stored).await;
        written.expect("written as an older server would have");
    };
    store_as_an_older_server().await;
    let read = read_card(&th.client, &card.id).await;
    assert_eq!(read.icon, "", "read without it");
    let patched = patch_card(&th.client, &card.id, json!({"title": "new"})).await;
    assert_eq!(patched.title, "new", "the patch writes the title");
    store_as_an_older_server().await;
    for copied in [
        format!("{TEST_WS}/containers/{}/duplicate", board.id),
        format!("{}/{}/duplicate", cards_path(&board.id), card.id),
    ] {
        th.client.post_empty(&copied).await.check_created();
    }
    th.teardown().await;
}

/// U+0000 is refused (400) at the member of the request that holds it: PostgreSQL stores
/// it neither in text nor in jsonb, which was a 500.
#[tokio::test]
async fn u0000_is_refused_where_it_is() {
    let (th, board) = open_board().await;
    let card = create_card(&th.client, &board.id, json!({"title": "fine"})).await;
    let note = json!({"updatedCardProperties": [{"id": "note", "name": "Note", "type": "text"}]});
    let container = format!("{TEST_WS}/containers/{}", board.id);
    th.client.patch(&container, &note).await.check_ok();
    let boards = format!("{TEST_WS}/boards");
    let views = format!("{boards}/{}/views", board.id);
    let (cards, card) = (cards_path(&board.id), card_path(&card.id));
    let board = json!({"workspaceId": TEST_WORKSPACE_ID, "visibility": "open", "title": "x\u{0}"});
    let named = json!({"updatedCardProperties": [{"id": "p", "name": "a\u{0}", "type": "text"}]});
    let (post, patch) = (Method::POST, Method::PATCH);
    for (method, path, body, place) in [
        (&post, &cards, json!({"title": "a\u{0}b"}), "/title"),
        (
            &post,
            &views,
            json!({"title": "a\u{0}b", "viewType": "board"}),
            "/title",
        ),
        (&patch, &card, json!({"title": "a\u{0}b"}), "/title"),
        // In a field, as in the title: a value of a property, or the icon.
        (
            &post,
            &cards,
            json!({"title": "t", "properties": {"note": "a\u{0}"}}),
            "/properties",
        ),
        (
            &patch,
            &card,
            json!({"updatedProperties": {"note": "\u{0}"}}),
            "/updatedProperties",
        ),
        (&patch, &card, json!({"icon": "\u{0}"}), "/icon"),
        (&patch, &container, json!({"title": "a\u{0}"}), "/title"),
        (
            &patch,
            &container,
            json!({"description": "\u{0}"}),
            "/description",
        ),
        (&patch, &container, json!({"icon": "\u{0}"}), "/icon"),
        (
            &patch,
            &container,
            json!({"updatedProperties": {"k": "a\u{0}"}}),
            "/updatedProperties",
        ),
        (
            &patch,
            &container,
            json!({"updatedProperties": {"a\u{0}": "v"}}),
            "/updatedProperties",
        ),
        (&patch, &container, named, "/updatedCardProperties"),
        (&post, &boards, board, "/title"),
    ] {
        let sent = body.to_string();
        let response = th.client.send_raw_body(method.clone(), path, &sent).await;
        response.check_bad_request();
        assert_eq!(response.refused_at(), place, "{method} {path} {body}");
    }
    th.teardown().await;
}

// -- GET /cards/{card_id} -----------------------------------------------------------------

/// Reading a single card requires view permission on the board, matching the board's card
/// list (so viewers and commenters can read it). Because the path names a card without a
/// board, nonexistent cards and cards on unreadable boards return the same 404.
#[tokio::test]
async fn get_card_permissions_and_refusals() {
    let th = Setup::native().start().await.init_basic().await;
    let roles = board_with_roles(&th).await;
    let board_id = roles.board.id.as_str();
    let outsider = &th.client2;
    let card = create_card(&th.client, board_id, json!({"title": "card"})).await;
    for client in [&th.client, &roles.editor, &roles.commenter, &roles.viewer] {
        let read = read_card(client, &card.id).await;
        assert_eq!(read, card, "every member of the board reads the card");
    }
    let response = outsider.get(&card_path(&card.id)).await;
    response.check_error(StatusCode::NOT_FOUND, "card not found");

    // No card: an identifier nobody has, a block that is no card, a board.
    let text = new_block(board_id, &card.id, BlockType::Attachment);
    let text = insert_block(&th.client, &text).await;
    for card_id in [UNKNOWN_ID, "nope", text.id.as_str(), board_id] {
        for client in [&th.client, outsider] {
            let response = client.get(&card_path(card_id)).await;
            response.check_error(StatusCode::NOT_FOUND, "card not found");
        }
    }

    // A card block without fields is an empty card.
    let bare = store_card_block(&th, board_id, json!({})).await;
    let response = th.client.get(&card_path(&bare.id)).await;
    response.check_ok();
    let answer = response.value();
    let expected = json!({
        "id": bare.id, "number": 2, "order": "W", "createdBy": bare.created_by,
        "modifiedBy": bare.modified_by, "createdAt": answer["createdAt"],
        "updatedAt": answer["updatedAt"],
    });
    assert_eq!(answer, card_answer(board_id, expected), "a bare card block");
    th.teardown().await;
}

// -- PATCH /cards/{card_id} ---------------------------------------------------------------

/// What `PATCH /cards/{id}` refuses, in the order the checks are made: whether there is
/// such a card for the user, then the permission on its board, then the body.
#[tokio::test]
async fn patch_card_refusals() {
    let th = Setup::native().start().await.init_basic().await;
    let roles = board_with_roles(&th).await;
    let board_id = roles.board.id.as_str();
    let outsider = &th.client2;
    let card = create_card(&th.client, board_id, json!({"title": "card"})).await;
    let path = card_path(&card.id);
    let text = new_block(board_id, &card.id, BlockType::Attachment);
    let text = insert_block(&th.client, &text).await;
    let (fine, cut) = ("{\"title\":\"x\"}", "{\"title\":");
    let long_icon = "{\"icon\":\"🐿🐿🐿\"}";
    let refused = async |client: &Client, path: &str, body: &str, status, message: &str| {
        let response = client.send_raw_body(Method::PATCH, path, body).await;
        response.check_error(status, message);
    };

    // No card: not found for everyone, whatever the body. A card on a board the user
    // cannot read answers the same.
    let not_found = StatusCode::NOT_FOUND;
    for card_id in [UNKNOWN_ID, "nope", text.id.as_str()] {
        for client in [&th.client, outsider] {
            refused(
                client,
                &card_path(card_id),
                cut,
                not_found,
                "card not found",
            )
            .await;
        }
    }
    for body in [fine, cut] {
        refused(outsider, &path, body, not_found, "card not found").await;
    }
    // No permission to manage the board's cards: refused, whatever the body.
    let denied = "access denied to patch card";
    for client in [&roles.commenter, &roles.viewer] {
        for body in [fine, cut, long_icon] {
            refused(client, &path, body, StatusCode::FORBIDDEN, denied).await;
        }
    }

    // Malformed bodies, `null`, and icons longer than one grapheme are bad requests.
    let (title, icon) = ("{\"title\":5}", "{\"icon\":5}");
    for body in [cut, "", "[]", "null", title, icon, long_icon] {
        let response = th.client.send_raw_body(Method::PATCH, &path, body).await;
        response.check_bad_request();
        assert_eq!(response.problem_type(), "/problems/bad-request", "{body}");
    }
    let bad_request = StatusCode::BAD_REQUEST;
    refused(&th.client, &path, long_icon, bad_request, ICON_TOO_LONG).await;
    let too_long = json!({"title": "a".repeat(BLOCK_TITLE_MAX_CHARS + 1)}).to_string();
    let why = "block title size limit exceeded";
    let message = format!("error validating block {}: {why}", card.id);
    refused(&th.client, &path, &too_long, bad_request, &message).await;

    let unchanged = read_card(&th.client, &card.id).await;
    assert_eq!(unchanged, card, "no patch was applied");
    th.teardown().await;
}

/// Two patches that set different properties of a card at about the same time both keep
/// their value; of two that set the same property, the later one wins.
#[tokio::test]
async fn patches_of_different_properties_at_the_same_time_both_stay() {
    let (th, board) = open_board().await;
    let card = create_card(&th.client, &board.id, json!({"title": "t"})).await;
    for round in 0..10 {
        let (a, b) = (format!("a{round}"), format!("b{round}"));
        tokio::join!(
            patch_card(&th.client, &card.id, json!({"updatedProperties": {"a": a}})),
            patch_card(&th.client, &card.id, json!({"updatedProperties": {"b": b}})),
        );
        let read = values(&read_card(&th.client, &card.id).await);
        let both = json!({"a": a, "b": b});
        assert_eq!(read, both, "both values of round {round}");
    }
    for value in ["first", "later"] {
        let patch = json!({"updatedProperties": {"a": value}});
        patch_card(&th.client, &card.id, patch).await;
    }
    let read = read_card(&th.client, &card.id).await;
    assert_eq!(read.properties["a"], json!("later"), "the later one wins");
    th.teardown().await;
}

/// What a patch changes and what it leaves alone. `updatedProperties` is merged into the
/// values a card has; `deletedProperties` takes values away, also the last one, and wins
/// over `updatedProperties`.
#[tokio::test]
async fn patch_card_changes() {
    let th = Setup::native().start().await.init_basic().await;
    let roles = board_with_roles(&th).await;
    let board_id = roles.board.id.as_str();
    let me = th.client.me().await;
    let editor = roles.editor.me().await;
    let card = json!({
        "title": "t", "contentOrder": ["a", "b"], "icon": "😱", "isTemplate": true,
        "properties": {"p": "v", "q": ["1", "2"]},
    });
    let card = create_card(&th.client, board_id, card).await;
    let send = async |body: Value| patch_card(&th.client, &card.id, body).await;

    // The title alone; the answer is the whole card.
    let patched = send(json!({"title": "patched"})).await;
    assert!(patched.updated_at >= card.updated_at, "modified now");
    let expected = Card {
        title: "patched".to_owned(),
        updated_at: patched.updated_at,
        ..card.clone()
    };
    assert_eq!(patched, expected, "only the title changed");
    // Patches that change nothing but the modification time.
    for body in [
        json!({}),
        json!({"updatedProperties": {}}),
        json!({"title": null, "contentOrder": null, "icon": null}),
        json!({"isTemplate": false, "deletedAt": 5, "boardId": "x"}),
        json!({"deletedProperties": ["none"]}),
    ] {
        let mut patched = send(body.clone()).await;
        patched.updated_at = expected.updated_at;
        assert_eq!(patched, expected, "nothing changed by {body}");
    }

    for (patch, left, what) in [
        (
            json!({"updatedProperties": {"z": "only", "p": "w"}}),
            json!({"p": "w", "q": ["1", "2"], "z": "only"}),
            "the others stay",
        ),
        (
            json!({"deletedProperties": ["p", "q"]}),
            json!({"z": "only"}),
            "deleted",
        ),
        (
            json!({"updatedProperties": {"z": "again"}, "deletedProperties": ["z"]}),
            json!({}),
            "set and deleted: deleted, the last value too",
        ),
        (
            json!({"updatedProperties": {"z": "only", "y": "1"}, "deletedProperties": ["y"]}),
            json!({"z": "only"}),
            "set beside a deleted one",
        ),
    ] {
        assert_eq!(values(&send(patch).await), left, "{what}");
    }

    // The icon, by an editor, without notification. A content order is not a member
    // of a card any more and changes nothing.
    let quiet = format!("{}?disableNotify=true", card_path(&card.id));
    let patch = json!({"contentOrder": ["x", "y", "z"], "icon": "🐿"});
    let response = roles.editor.patch(&quiet, &patch).await;
    let patched: Card = response.ok_json();
    assert!(response.value()["contentOrder"].is_null(), "no order");
    assert_eq!(patched.icon, "🐿", "the new icon");
    assert_eq!(patched.modified_by, editor.id, "modified by the editor");
    assert_eq!(patched.created_by, me.id, "still created by its creator");
    // The icon can be emptied.
    let patched = send(json!({"icon": ""})).await;
    assert_eq!(patched.icon, "", "no icon");
    assert_eq!(patched.modified_by, me.id, "modified by the admin again");

    let block = th.app.block(&card.id).await.expect("the block is stored");
    assert_eq!(block.title, "patched", "the block's title");
    let fields = members(json!({"icon": "", "isTemplate": true, "properties": {"z": "only"}}));
    assert_eq!(block.fields, fields, "the block's fields");

    // A card block stored with empty fields can still be patched cleanly.
    let bare = store_card_block(&th, board_id, json!({})).await;
    let patch = json!({"title": "x", "updatedProperties": {"a": "b"}});
    let patched = patch_card(&th.client, &bare.id, patch).await;
    assert_eq!(patched.title, "x", "the title of the bare card");
    assert_eq!(values(&patched), json!({"a": "b"}), "its properties");
    th.teardown().await;
}

// -- who is told about a change -----------------------------------------------------------

/// Creating and patching a card is broadcast as the change of its block to the
/// board's members who listen to its workspace, with or without `disableNotify`.
#[tokio::test]
async fn card_changes_are_broadcast() {
    let th = Setup::native().start().await.init_basic().await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let listen = async |client: &Client| {
        let user = client.me().await.id;
        WorkspaceSocket::subscribe(&th, client, TEST_WORKSPACE_ID, &user).await
    };
    let mut member = listen(&th.client).await;
    let mut outsider = listen(&th.client2).await;

    for (query, title) in [("", "card"), ("?disableNotify=true", "quiet card")] {
        let path = format!("{}{query}", cards_path(&board.id));
        let created = th.client.post(&path, &json!({"title": title})).await;
        let card: Card = created.created_json();
        let message = member.expect("blockChanged", "/block/id", &card.id).await;
        let block = &message["block"];
        assert_eq!(message["workspaceId"], TEST_WORKSPACE_ID, "{message}");
        assert_eq!(block["type"], "card", "{message}");
        assert_eq!(block["title"], title, "{message}");
        assert_eq!(block["containerId"], board.id, "{message}");

        for (query, title) in [("", "patched"), ("?disableNotify=true", "patched quietly")] {
            let path = format!("{}{query}", card_path(&card.id));
            let patched = th.client.patch(&path, &title_patch(title)).await;
            patched.check_ok();
            let message = member.expect("blockChanged", "/block/id", &card.id).await;
            assert_eq!(message["block"]["title"], title, "{message}");
        }
    }
    let finished = th.app.finish_background(BACKGROUND).await;
    assert!(finished, "background work finishes");
    let nothing = [json!(null); 0];
    assert_eq!(member.drain().await, nothing, "nothing else");
    assert_eq!(outsider.drain().await, nothing, "no member of the board");
    th.teardown().await;
}

/// A created and a patched card are posted to the organization's webhook, each by its
/// identifiers; a subscription is not.
#[tokio::test]
async fn card_changes_call_the_webhook() {
    use crate::webhook_sink::{EVERY_EVENT, WebhookSink, deliver, register, with_webhooks};

    let sink = WebhookSink::start().await;
    let th = Setup::native()
        .configure(with_webhooks)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = crate::oidc::org_of(&th).await;
    register(&th.client, &org_id, &sink.url, &EVERY_EVENT, None).await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let me = th.client.me().await;
    // What the webhook got since the last call, as (type, card) pairs.
    let take_posted = async || -> Vec<(String, String)> {
        deliver(&th).await;
        let heard = sink
            .heard()
            .iter()
            .map(|heard| {
                let body = heard.body();
                let card = body["data"]["cardId"].as_str().unwrap_or_default();
                (heard.kind(), card.to_owned())
            })
            .collect();
        sink.clear();
        heard
    };
    let told = |kind: &str, card: &Card| vec![(kind.to_owned(), card.id.clone())];

    let card = create_card(&th.client, &board.id, json!({"title": "card"})).await;
    let posted = take_posted().await;
    assert_eq!(posted, told("card.created", &card), "a new card");
    let quiet = format!("{}?disableNotify=true", card_path(&card.id));
    let patched = th.client.patch(&quiet, &title_patch("patched")).await;
    patched.check_ok();
    let posted = take_posted().await;
    assert_eq!(posted, told("card.updated", &card), "a patched card");

    let path = format!("{TEST_WS}/subscriptions");
    let subscription = json!({"blockType": "card", "blockId": card.id, "userId": me.id});
    th.client.post(&path, &subscription).await.check_created();
    let path = format!("{path}/{}/{}", card.id, me.id);
    th.client.delete(&path).await.check_no_content();
    assert_eq!(take_posted().await, [], "subscriptions are not posted");
    th.teardown().await;
}

/// A body that says `text`.
fn said(text: &str) -> Value {
    let paragraph = json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
    json!({"type": "doc", "content": [paragraph]})
}

/// Both the card list and `getCard` report when a card's last comment was posted (zero if
/// none); deleted comments do not count, and commenting leaves the card's `updatedAt` unchanged.
#[tokio::test]
async fn a_card_says_when_it_was_last_commented_on() {
    let (th, board) = open_board().await;
    let card = create_card(&th.client, &board.id, json!({"title": "first"})).await;
    let other = create_card(&th.client, &board.id, json!({"title": "second"})).await;
    let comments = format!("{}/{}/comments", cards_path(&board.id), card.id);
    // Posts a comment on the card and returns it as stored (the server says when).
    let comment = async || -> Block {
        let body = json!({"body": said("said")});
        let stored = th.client.post(&comments, &body).await.created_json();
        // The next comment is posted a millisecond later at least.
        tokio::time::sleep(Duration::from_millis(3)).await;
        stored
    };
    let listed = async |query: &str| -> BTreeSet<(String, i64)> {
        let cards = cards_of(&th.client, &board.id, query).await;
        let said = cards
            .into_iter()
            .map(|card| (card.id, card.last_comment_at));
        said.collect()
    };
    let expected = |first: i64| BTreeSet::from([(card.id.clone(), first), (other.id.clone(), 0)]);

    assert_eq!(listed("").await, expected(0));
    let earlier = comment().await;
    let later = comment().await;
    let (first, last) = (earlier.created_at, later.created_at);
    assert!(last > first, "posted one after the other");
    assert_eq!(listed("").await, expected(last));
    // What is not a comment of the card does not count: an attachment made after it.
    tokio::time::sleep(Duration::from_millis(3)).await;
    let attachment = new_block(&board.id, &card.id, BlockType::Attachment);
    insert_block(&th.client, &attachment).await;
    let page = listed("?page=0&perPage=1").await;
    let expected_page = BTreeSet::from([(card.id.clone(), last)]);
    assert_eq!(page, expected_page, "a page of the list says it too");
    let read = read_card(&th.client, &card.id).await;
    assert_eq!(read.last_comment_at, last, "getCard says it too");
    assert_eq!(read.updated_at, card.updated_at, "the card is not touched");

    let delete = async |comment: &Block| {
        let path = format!("{comments}/{}", comment.id);
        th.client.delete(&path).await.check_no_content();
    };
    delete(&later).await;
    let read = read_card(&th.client, &card.id).await;
    assert_eq!(read.last_comment_at, first, "a deleted one does not count");
    let patched = patch_card(&th.client, &card.id, json!({"title": "renamed"})).await;
    assert_eq!(patched.last_comment_at, first, "patchCard says it too");
    // A comment changed is not a comment posted.
    let again = json!({"body": said("said again"), "readAt": earlier.updated_at});
    let path = format!("{comments}/{}", earlier.id);
    th.client.patch(&path, &again).await.check_ok();
    let read = read_card(&th.client, &card.id).await;
    assert_eq!(read.last_comment_at, first, "the time it was posted");
    delete(&earlier).await;
    assert_eq!(listed("").await, expected(0));
    th.teardown().await;
}
