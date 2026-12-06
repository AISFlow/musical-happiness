//! A batch of writes notes the changes of its cards for the webhooks in one statement
//! at its end, not one a card: a batch of patches, and a batch of blocks stored again.

use fvoci_model::{Block, BlockPatch, BlockPatchBatch, WebhookEventType};

use crate::common;
use crate::webhooks::{admin, board, card, endpoint, rows};

/// Counts the statements that write to `webhook_deliveries` from now on, as the owner of
/// the tables: a trigger of each statement, which the role of the tests cannot make.
async fn count_outbox_statements(owner: &mut sqlx::PgConnection) {
    sqlx::raw_sql(
        "CREATE SEQUENCE outbox_statements; \
         CREATE FUNCTION count_outbox_statement() RETURNS trigger LANGUAGE plpgsql \
         SECURITY DEFINER SET search_path = public AS $$ \
         BEGIN PERFORM nextval('outbox_statements'); RETURN NULL; END $$; \
         CREATE TRIGGER count_outbox_statement AFTER INSERT ON webhook_deliveries \
         FOR EACH STATEMENT EXECUTE FUNCTION count_outbox_statement()",
    )
    .execute(owner)
    .await
    .expect("the test-only counter is installed");
}

/// How many statements wrote to `webhook_deliveries` since [`count_outbox_statements`].
async fn outbox_statements(owner: &mut sqlx::PgConnection) -> i64 {
    sqlx::query_scalar(
        "SELECT CASE WHEN is_called THEN last_value ELSE 0 END FROM outbox_statements",
    )
    .fetch_one(owner)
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
    let mut owner = common::connect_past_the_store(&test.owner_database_connection()).await;
    count_outbox_statements(&mut owner).await;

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
        outbox_statements(&mut owner).await,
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
    assert_eq!(outbox_statements(&mut owner).await, 2);
    assert_eq!(rows(&test).await, 5);
}
