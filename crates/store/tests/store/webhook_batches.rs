//! A batch of writes notes the changes of its cards for the webhooks in one statement
//! at its end, not one a card: a batch of patches, a batch of blocks stored again, a
//! move of cards to another group of a view, and cards set back by an undo.

use fvoci_model::{
    Block, BlockPatch, BlockPatchBatch, CardMovesRequest, CardPropertyDefinition, CardRevertBatch,
    CardRevertItem, Container, ContainerVisibility, NewBoardView, PropertyColor, PropertyOption,
    PropertyType, ViewType, WebhookEventType, new_id,
};
use serde_json::json;

use crate::common::{self, TestStore};
use crate::webhooks::{Gate, Hooked, UPDATED, admin, board, card, endpoint, meet, retitled, rows};

/// Counts the statements that write to `webhook_deliveries` from now on, as the owner of
/// the tables: a trigger of each statement, which the role of the tests cannot make.
async fn count_outbox_statements(administrator: &mut sqlx::PgConnection) {
    sqlx::raw_sql(
        "CREATE SEQUENCE outbox_statements; \
         CREATE FUNCTION count_outbox_statement() RETURNS trigger LANGUAGE plpgsql \
         SECURITY DEFINER SET search_path = public AS $$ \
         BEGIN PERFORM nextval('outbox_statements'); RETURN NULL; END $$; \
         CREATE TRIGGER count_outbox_statement AFTER INSERT ON webhook_deliveries \
         FOR EACH STATEMENT EXECUTE FUNCTION count_outbox_statement()",
    )
    .execute(administrator)
    .await
    .expect("the test-only counter is installed");
}

/// How many statements wrote to `webhook_deliveries` since [`count_outbox_statements`].
async fn outbox_statements(administrator: &mut sqlx::PgConnection) -> i64 {
    sqlx::query_scalar(
        "SELECT CASE WHEN is_called THEN last_value ELSE 0 END FROM outbox_statements",
    )
    .fetch_one(administrator)
    .await
    .expect("counted")
}

#[tokio::test]
async fn a_batch_notes_the_changes_of_its_cards_in_one_statement() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &[WebhookEventType::CardUpdated]).await;
    let board_id = board(&test, &test.workspace_id, &alice).await;
    let mut cards: Vec<Block> = (0..5).map(|n| card(&board_id, &n.to_string())).collect();
    test.insert_blocks(&mut cards, &alice)
        .await
        .expect("stored");
    let mut administrator =
        common::connect_past_the_store(&test.administrator_database_connection()).await;
    count_outbox_statements(&mut administrator).await;

    let batch = BlockPatchBatch {
        block_ids: cards.iter().map(|card| card.id.clone()).collect(),
        block_patches: cards
            .iter()
            .map(|card| BlockPatch {
                title: Some(format!("{} again", card.title)),
                ..BlockPatch::default()
            })
            .collect(),
    };
    test.patch_blocks(&batch, &alice).await.expect("patched");
    assert_eq!(
        outbox_statements(&mut administrator).await,
        1,
        "five changes, one statement"
    );
    assert_eq!(rows(&test).await, 5, "a change of each card");

    // Stored again, changed: the changes still to be posted are told of once.
    for card in &mut cards {
        card.title = format!("{} once more", card.title);
    }
    test.insert_blocks(&mut cards, &alice)
        .await
        .expect("stored again");
    assert_eq!(outbox_statements(&mut administrator).await, 2);
    assert_eq!(rows(&test).await, 5);
}

/// A board whose cards have a status, `todo` or `done`, and a note, with a view of it:
/// its identifier, and its view's.
async fn board_with_a_status(test: &TestStore, actor: &str) -> (String, String) {
    common::works_in(test, &test.workspace_id, actor).await;
    let mut board = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        visibility: ContainerVisibility::Open,
        title: "statuses".to_owned(),
        card_properties: vec![
            CardPropertyDefinition {
                options: vec![
                    PropertyOption::new("todo".to_owned(), "Todo", PropertyColor::Gray),
                    PropertyOption::new("done".to_owned(), "Done", PropertyColor::Green),
                ],
                ..CardPropertyDefinition::new(
                    "status".to_owned(),
                    "Status".to_owned(),
                    PropertyType::Select,
                )
            },
            CardPropertyDefinition::new("note", "Note", PropertyType::Text),
        ],
        ..Container::default()
    };
    test.insert_container(&mut board, actor)
        .await
        .expect("the board is stored");
    let view = NewBoardView {
        title: "Board".to_owned(),
        view_type: ViewType::Board,
        after: None,
        fields: None,
    };
    let view = test
        .create_board_view(&board.id, &view, actor)
        .await
        .expect("the view is made")
        .view;
    (board.id, view.id)
}

/// Five cards of `board_id`, stored: their identifiers.
async fn five_cards(test: &TestStore, board_id: &str, actor: &str) -> Vec<String> {
    let mut cards: Vec<Block> = (0..5).map(|n| card(board_id, &n.to_string())).collect();
    test.insert_blocks(&mut cards, actor).await.expect("stored");
    cards.into_iter().map(|card| card.id).collect()
}

#[tokio::test]
async fn cards_moved_to_another_group_of_a_view_are_noted_in_one_statement() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &[WebhookEventType::CardUpdated]).await;
    let (board_id, view_id) = board_with_a_status(&test, &alice).await;
    let ids = five_cards(&test, &board_id, &alice).await;
    let mut administrator =
        common::connect_past_the_store(&test.administrator_database_connection()).await;
    count_outbox_statements(&mut administrator).await;

    let moves = CardMovesRequest {
        card_ids: ids,
        group_property_id: Some("status".to_owned()),
        group_value: Some(json!("done").into()),
        ..CardMovesRequest::default()
    };
    test.move_cards_in_view(&board_id, &view_id, &moves, &alice)
        .await
        .expect("moved");
    assert_eq!(
        outbox_statements(&mut administrator).await,
        1,
        "five moved, one statement"
    );
    assert_eq!(rows(&test).await, 5, "a change of each card");
}

#[tokio::test]
async fn cards_set_back_at_once_are_noted_in_one_statement() {
    let test = common::setup().await;
    let alice = admin(&test, "alice").await;
    endpoint(&test, &alice, &[WebhookEventType::CardUpdated]).await;
    let (board_id, _) = board_with_a_status(&test, &alice).await;
    let ids = five_cards(&test, &board_id, &alice).await;
    let mut administrator =
        common::connect_past_the_store(&test.administrator_database_connection()).await;
    count_outbox_statements(&mut administrator).await;

    let batch = CardRevertBatch {
        cards: ids
            .iter()
            .map(|card_id| CardRevertItem {
                card_id: card_id.clone(),
                updated_properties: [("note".to_owned(), json!("as it was"))]
                    .into_iter()
                    .collect(),
                ..CardRevertItem::default()
            })
            .collect(),
    };
    test.revert_cards(&board_id, &batch, &alice)
        .await
        .expect("set back");
    assert_eq!(
        outbox_statements(&mut administrator).await,
        1,
        "five set back, one statement"
    );
    assert_eq!(rows(&test).await, 5, "a change of each card");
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
