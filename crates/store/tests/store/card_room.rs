//! The room of a board for cards (`CARDS_PER_BOARD`), the cards' own manual order
//! (`order`), and cards set back as they were (`revert_cards`).

use fvoci_model::{
    Block, BlockError, BlockPatch, BlockType, CARD_ORDER_MAX_CHARS, CARDS_PER_BOARD,
    CardMovesRequest, CardPropertyDefinition, CardRevertBatch, CardRevertItem, Container,
    ContainerVisibility, DoneWhen, DuplicateAs, PropertyColor, PropertyOption, PropertyType,
    Recurrence, TakeBackNext, card_order_of, is_order, new_id,
};
use fvoci_store::{DbType, StoreError};
use serde_json::json;

use crate::common::{self, TestStore, db_type};

const STATUS: &str = "status";
const DUE: &str = "due";
const TODO: &str = "todo";
const DONE: &str = "done";

/// A board on which cards repeat: a status whose `done` is done, and a due date.
async fn a_board(test: &TestStore, user_id: &str) -> String {
    let workspace_id = common::workspace_of(test, &[user_id]).await;
    let mut board = Container {
        id: new_id(),
        workspace_id,
        visibility: ContainerVisibility::Open,
        title: "room".to_owned(),
        card_properties: vec![
            CardPropertyDefinition {
                id: STATUS.to_owned(),
                name: "Status".to_owned(),
                property_type: PropertyType::Select,
                options: vec![
                    PropertyOption::new(TODO.to_owned(), "Todo", PropertyColor::Gray),
                    PropertyOption::new(DONE.to_owned(), "Done", PropertyColor::Green),
                ],
            },
            CardPropertyDefinition::new(DUE, "Due", PropertyType::Date),
        ],
        done_when: Some(DoneWhen {
            property_id: STATUS.to_owned(),
            option_ids: vec![DONE.to_owned()],
        }),
        due_date_property_id: Some(DUE.to_owned()),
        ..Container::default()
    };
    test.insert_container(&mut board, user_id)
        .await
        .expect("the board is stored");
    board.id
}

fn a_card(board_id: &str, title: &str) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: title.to_owned(),
        ..Block::default()
    }
}

async fn card(test: &TestStore, board_id: &str, title: &str, user_id: &str) -> Block {
    let mut card = a_card(board_id, title);
    test.insert_block(&mut card, user_id)
        .await
        .expect("the card is stored");
    card
}

fn order_of(card: &Block) -> String {
    card_order_of(&card.fields)
        .expect("the card has a place")
        .to_owned()
}

fn too_many<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    match result {
        Err(StoreError::InvalidBlock {
            source: BlockError::TooManyCards { limit },
            ..
        }) => assert_eq!(limit, CARDS_PER_BOARD, "the limit it names"),
        other => panic!("expected TooManyCards, got {other:?}"),
    }
}

/// Clones `seed` `count` times on its board, each with a number and a place of its own,
/// as fast as the database copies rows.
async fn clone_cards(test: &TestStore, seed: &Block, count: u32) {
    let system = test.system();
    let query = match db_type() {
        DbType::Sqlite => "SELECT name FROM pragma_table_info('blocks') ORDER BY cid",
        DbType::Postgres => {
            "SELECT column_name::text FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = 'blocks' \
             ORDER BY ordinal_position"
        }
    };
    let columns = system.texts_unchecked(query).await.expect("columns");
    let (numbers, id, fields) = match db_type() {
        DbType::Sqlite => (
            format!(
                "(WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {count}) SELECT i FROM n) AS n"
            ),
            "printf('c1000000-0000-4000-8000-%012x', n.i)".to_owned(),
            "json_object('order', printf('W%06x1', n.i))".to_owned(),
        ),
        DbType::Postgres => (
            format!("generate_series(1, {count}) AS n(i)"),
            "('c1000000-0000-4000-8000-' || lpad(to_hex(n.i), 12, '0'))::uuid".to_owned(),
            "json_build_object('order', 'W' || lpad(to_hex(n.i), 6, '0') || '1')".to_owned(),
        ),
    };
    let values: Vec<String> = columns
        .iter()
        .map(|column| match column.as_str() {
            "id" => id.clone(),
            "fields" => fields.clone(),
            "number" => "1000000 + n.i".to_owned(),
            other => format!("t.{other}"),
        })
        .collect();
    system
        .execute_unchecked(&format!(
            "INSERT INTO blocks ({}) SELECT {} FROM {numbers}, \
             (SELECT * FROM blocks WHERE id = '{}' LIMIT 1) AS t",
            columns.join(", "),
            values.join(", "),
            seed.id
        ))
        .await
        .expect("cloned");
}

#[tokio::test]
async fn a_board_takes_ten_thousand_cards_and_templates_besides() {
    let test = common::setup().await;
    let user = common::user(&test, "filler").await;
    let board_id = a_board(&test, &user).await;
    let seed = card(&test, &board_id, "seed", &user).await;
    let kept = card(&test, &board_id, "kept", &user).await;
    clone_cards(&test, &seed, CARDS_PER_BOARD - 3).await;

    // 9,999 cards: the 10,000th is made, last in the order.
    let last = card(&test, &board_id, "the ten thousandth", &user).await;
    assert!(order_of(&last).as_str() > "W", "after every clone");
    too_many(
        test.insert_block(&mut a_card(&board_id, "one more"), &user)
            .await,
    );
    too_many(common::duplicate_card(&test, &board_id, &kept.id, &user, DuplicateAs::Copy).await);

    // A template is not counted, and is no card until it is made one.
    let mut template = a_card(&board_id, "a template");
    template.fields.insert("isTemplate".to_owned(), json!(true));
    test.insert_block(&mut template, &user)
        .await
        .expect("a template on a full board");
    assert_eq!(
        card_order_of(&template.fields),
        None,
        "a template has no place"
    );
    common::duplicate_card(&test, &board_id, &kept.id, &user, DuplicateAs::Template)
        .await
        .expect("a copy as a template");
    let mut made_a_card = BlockPatch::default();
    made_a_card
        .updated_fields
        .insert("isTemplate".to_owned(), json!(false));
    too_many(test.patch_block(&template.id, &made_a_card, &user).await);

    // What comes back from the trash is counted.
    test.delete_block(&kept.id, &user).await.expect("deleted");
    card(&test, &board_id, "in its room", &user).await;
    too_many(test.undelete_block(&kept.id, &user).await);
    too_many(
        test.batch_restore_cards(&board_id, std::slice::from_ref(&kept.id), &user)
            .await,
    );
    test.teardown().await;
}

#[tokio::test]
async fn completing_a_card_on_a_full_board_is_refused_for_its_next_card() {
    let test = common::setup().await;
    let user = common::user(&test, "repeater").await;
    let board_id = a_board(&test, &user).await;
    let mut chore = a_card(&board_id, "chore");
    chore.fields.insert(
        "properties".to_owned(),
        json!({STATUS: TODO, DUE: {"from": "2027-01-15"}}),
    );
    chore.fields.insert(
        "recurrence".to_owned(),
        json!({"every": 1, "unit": "week", "anchor": "due"}),
    );
    test.insert_block(&mut chore, &user).await.expect("stored");
    clone_cards(&test, &chore, CARDS_PER_BOARD - 1).await;
    let mut done = BlockPatch::default();
    done.property_changes
        .updated
        .insert(STATUS.to_owned(), json!(DONE));
    too_many(test.patch_block(&chore.id, &done, &user).await);
    let stored = test.get_block(&chore.id).await.expect("the chore");
    assert_eq!(
        stored.fields["properties"][STATUS],
        json!(TODO),
        "nothing written"
    );
    test.teardown().await;
}

#[tokio::test]
async fn cards_take_places_of_their_own_and_moves_change_only_those() {
    let test = common::setup().await;
    let user = common::user(&test, "mover").await;
    let board_id = a_board(&test, &user).await;
    let mut cards = Vec::new();
    for title in ["a", "b", "c"] {
        cards.push(card(&test, &board_id, title, &user).await);
    }
    let orders: Vec<String> = cards.iter().map(order_of).collect();
    assert!(
        orders.windows(2).all(|pair| pair[0] < pair[1]),
        "{orders:?}"
    );
    assert!(orders.iter().all(|order| is_order(order)));

    // A change sends no place of its own: the stored one stays.
    let mut patch = BlockPatch::default();
    patch
        .updated_fields
        .insert("order".to_owned(), json!("0001"));
    patch.title = Some("a, renamed".to_owned());
    let renamed = test
        .patch_block(&cards[0].id, &patch, &user)
        .await
        .expect("patched");
    assert_eq!(order_of(&renamed), orders[0], "the order is the server's");

    // A copy comes right after its card.
    let copies = common::duplicate_card(&test, &board_id, &cards[0].id, &user, DuplicateAs::Copy)
        .await
        .expect("copied");
    let copy = order_of(&copies[0]);
    assert!(
        orders[0] < copy && copy < orders[1],
        "{copy} between a and b"
    );

    // c goes between a and its copy; nobody else moves.
    let views = test
        .create_board_view(
            &board_id,
            &fvoci_model::NewBoardView {
                title: "board".to_owned(),
                view_type: fvoci_model::ViewType::Board,
                ..fvoci_model::NewBoardView::default()
            },
            &user,
        )
        .await
        .expect("a view");
    let moved = test
        .move_cards_in_view(
            &board_id,
            &views.view.id,
            &CardMovesRequest {
                card_ids: vec![cards[2].id.clone()],
                after_card_id: Some(cards[0].id.clone()),
                ..CardMovesRequest::default()
            },
            &user,
        )
        .await
        .expect("moved");
    let placed = order_of(&moved.updated[0]);
    assert!(
        orders[0] < placed && placed < copy,
        "{placed} between a and its copy"
    );
    assert_eq!(moved.companions, Vec::<Block>::new(), "nobody else moves");
    assert_eq!(
        order_of(&test.get_block(&cards[1].id).await.expect("b")),
        orders[1]
    );
    test.teardown().await;
}

#[tokio::test]
async fn cards_set_back_take_their_values_places_and_next_cards_back() {
    let test = common::setup().await;
    let user = common::user(&test, "undoer").await;
    let board_id = a_board(&test, &user).await;
    let mut chore = a_card(&board_id, "chore");
    chore.fields.insert(
        "properties".to_owned(),
        json!({STATUS: TODO, DUE: {"from": "2027-01-15"}}),
    );
    let weekly = json!({"every": 1, "unit": "week", "anchor": "due"});
    chore.fields.insert("recurrence".to_owned(), weekly.clone());
    test.insert_block(&mut chore, &user).await.expect("stored");
    let other = card(&test, &board_id, "other", &user).await;
    let gone = card(&test, &board_id, "gone", &user).await;
    test.delete_block(&gone.id, &user).await.expect("deleted");

    let mut done = BlockPatch::default();
    done.property_changes
        .updated
        .insert(STATUS.to_owned(), json!(DONE));
    let completed = test
        .patch_block(&chore.id, &done, &user)
        .await
        .expect("completed");
    let next_id = completed.fields["recurredTo"]
        .as_str()
        .expect("next")
        .to_owned();
    let before_other = order_of(&other);

    let recurrence = Recurrence::of_fields(&chore.fields).expect("repeats");
    let batch = CardRevertBatch {
        cards: vec![
            CardRevertItem {
                card_id: chore.id.clone(),
                updated_properties: [(STATUS.to_owned(), json!(TODO))].into_iter().collect(),
                take_back_next: Some(TakeBackNext {
                    next_id: next_id.clone(),
                    recurrence,
                }),
                ..CardRevertItem::default()
            },
            CardRevertItem {
                card_id: other.id.clone(),
                order: Some("0V".to_owned()),
                ..CardRevertItem::default()
            },
            CardRevertItem {
                card_id: gone.id.clone(),
                updated_properties: [(STATUS.to_owned(), json!(DONE))].into_iter().collect(),
                ..CardRevertItem::default()
            },
        ],
    };

    // A next card the card does not name is refused, and nothing is written.
    let mut wrong = batch.clone();
    if let Some(take) = wrong.cards[0].take_back_next.as_mut() {
        take.next_id = other.id.clone();
    }
    assert!(matches!(
        test.revert_cards(&board_id, &wrong, &user).await,
        Err(StoreError::Refused(_))
    ));
    assert_eq!(
        order_of(&test.get_block(&other.id).await.expect("o")),
        before_other
    );

    let reverted = test
        .revert_cards(&board_id, &batch, &user)
        .await
        .expect("set back");
    let ids: Vec<&str> = reverted.cards.iter().map(|card| card.id.as_str()).collect();
    assert_eq!(
        ids,
        [chore.id.as_str(), other.id.as_str()],
        "the gone card passed over"
    );
    assert_eq!(reverted.deleted_next_ids, std::slice::from_ref(&next_id));
    let chore_now = &reverted.cards[0];
    assert_eq!(chore_now.fields["properties"][STATUS], json!(TODO));
    assert_eq!(chore_now.fields.get("recurredTo"), None);
    assert_eq!(chore_now.fields.get("recurredToNumber"), None);
    assert_eq!(
        Recurrence::of_fields(&chore_now.fields).map(|r| r.unit),
        Recurrence::of_fields(&chore.fields).map(|r| r.unit),
        "it repeats again"
    );
    assert_eq!(order_of(&reverted.cards[1]), "0V", "its place back");
    assert!(
        matches!(test.get_block(&next_id).await, Err(StoreError::NotFound(_))),
        "the next card is in the trash"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_template_or_a_card_of_no_board_of_these_is_not_set_back() {
    let test = common::setup().await;
    let user = common::user(&test, "undoer").await;
    let board_id = a_board(&test, &user).await;
    let mut template = a_card(&board_id, "template");
    template.fields.insert("isTemplate".to_owned(), json!(true));
    test.insert_block(&mut template, &user)
        .await
        .expect("stored");
    for card_id in [template.id.clone(), new_id()] {
        let batch = CardRevertBatch {
            cards: vec![CardRevertItem {
                card_id,
                ..CardRevertItem::default()
            }],
        };
        assert!(matches!(
            test.revert_cards(&board_id, &batch, &user).await,
            Err(StoreError::Refused(_))
        ));
    }
    test.teardown().await;
}

#[tokio::test]
async fn cards_go_last_past_the_longest_place_and_a_place_between_them_numbers_the_board_anew() {
    let test = common::setup().await;
    let user = common::user(&test, "appender").await;
    let board_id = a_board(&test, &user).await;
    // The board's last place is as long as a place between two cards may be.
    let longest = "z".repeat(CARD_ORDER_MAX_CHARS);
    let mut chore = a_card(&board_id, "chore");
    chore.fields.insert("order".to_owned(), json!(longest));
    chore.fields.insert(
        "properties".to_owned(),
        json!({STATUS: TODO, DUE: {"from": "2027-01-15"}}),
    );
    chore.fields.insert(
        "recurrence".to_owned(),
        json!({"every": 1, "unit": "week", "anchor": "due"}),
    );
    test.insert_block(&mut chore, &user).await.expect("stored");
    assert_eq!(
        order_of(&chore),
        longest,
        "a new card keeps a place it comes with"
    );

    // A new card still goes last: above the greatest place there is only a longer one.
    let after = card(&test, &board_id, "after", &user).await;
    assert!(order_of(&after) > longest);

    // So does the next card of one that repeats.
    let mut done = BlockPatch::default();
    done.property_changes
        .updated
        .insert(STATUS.to_owned(), json!(DONE));
    let completed = test
        .patch_block(&chore.id, &done, &user)
        .await
        .expect("completed");
    let next_id = completed.fields["recurredTo"]
        .as_str()
        .expect("next")
        .to_owned();
    let next = test.get_block(&next_id).await.expect("the next card");
    assert!(order_of(&next) > order_of(&after));

    // A card that comes back from the trash keeps its place.
    test.delete_block(&after.id, &user).await.expect("deleted");
    let restored = test
        .undelete_block(&after.id, &user)
        .await
        .expect("restored");
    assert_eq!(order_of(&restored), order_of(&after));

    // A copy between two of those places would be longer still: the board is numbered anew.
    let copies = common::duplicate_card(&test, &board_id, &chore.id, &user, DuplicateAs::Copy)
        .await
        .expect("copied");
    let mut places = Vec::new();
    for id in [&chore.id, &copies[0].id, &after.id, &next_id] {
        places.push(order_of(&test.get_block(id).await.expect("a card")));
    }
    assert!(
        places.windows(2).all(|pair| pair[0] < pair[1]),
        "chore, its copy, after, next: {places:?}"
    );
    assert!(
        places
            .iter()
            .all(|place| place.len() <= CARD_ORDER_MAX_CHARS),
        "{places:?}"
    );
    test.teardown().await;
}
