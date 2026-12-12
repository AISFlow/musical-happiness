//! A transaction takes the turn of a workspace's synced blocks once, however many of
//! them its bodies embed and in whatever order it writes them
//! (`synced_blocks::trash::take_turn`): a batch whose first card embeds the later of
//! two synced blocks, and a restore of a board whose synced block comes after one that
//! its cards embed, keep the order of the locks and are written.

use fvoci_model::{BlockPatch, BlockPatchBatch, BlockType, BodyChange, ContainerKind};

use crate::common;
use crate::synced_blocks::{embedders, embedding, make_container_and_block, make_synced};

#[tokio::test]
async fn a_batch_whose_first_card_embeds_the_later_synced_block_is_written() {
    let test = common::setup().await;
    let user_id = common::user(&test, "turn-batch").await;
    let ws = test.workspace_id.clone();
    let (wiki, _) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let (board, first) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let mut second = fvoci_model::Block {
        id: fvoci_model::new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Second".to_owned(),
        ..fvoci_model::Block::default()
    };
    common::insert_blocks(&test, std::slice::from_mut(&mut second), &user_id).await;
    let mut ids = [
        make_synced(&test, &wiki, None, &user_id).await.id,
        make_synced(&test, &wiki, None, &user_id).await.id,
    ];
    ids.sort_unstable();
    let [earlier, later] = ids;

    let set = |id: &str| BlockPatch {
        body: BodyChange::Set(embedding(id)),
        ..BlockPatch::default()
    };
    let batch = BlockPatchBatch {
        block_ids: vec![first.id.clone(), second.id.clone()],
        block_patches: vec![set(&later), set(&earlier)],
    };
    test.patch_blocks(&batch, &user_id)
        .await
        .expect("the batch is written");

    assert_eq!(embedders(&test, &ws, &later).await, vec![first.id.clone()]);
    assert_eq!(embedders(&test, &ws, &earlier).await, vec![second.id]);
}

#[tokio::test]
async fn a_board_whose_synced_block_comes_after_one_its_cards_embed_is_restored() {
    let test = common::setup().await;
    let user_id = common::user(&test, "turn-restore").await;
    let ws = test.workspace_id.clone();
    let (one, one_card) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let (other, other_card) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let of_one = make_synced(&test, &one, None, &user_id).await.id;
    let of_other = make_synced(&test, &other, None, &user_id).await.id;
    // The board to restore owns the later synced block; its card embeds the earlier one,
    // of the other board.
    let ((board, card, owned), embedded) = if of_one > of_other {
        ((one, one_card, of_one), of_other)
    } else {
        ((other, other_card, of_other), of_one)
    };
    let patch = BlockPatch {
        body: BodyChange::Set(embedding(&embedded)),
        ..BlockPatch::default()
    };
    test.patch_block(&card.id, &patch, &user_id)
        .await
        .expect("the card embeds the other board's synced block");

    test.delete_container(&board.id, &user_id)
        .await
        .expect("board trashed");
    test.undelete_container(&board.id, &user_id)
        .await
        .expect("the board is restored");

    assert!(
        test.get_synced_block(&ws, &owned)
            .await
            .expect("read")
            .is_some(),
        "its synced block comes back with it"
    );
    assert_eq!(embedders(&test, &ws, &embedded).await, vec![card.id]);
}
