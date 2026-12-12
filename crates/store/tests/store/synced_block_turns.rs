//! A transaction takes the turns of its workspaces' synced blocks in their order, each
//! once, however many of them its bodies embed and in whatever order it writes them
//! (`synced_blocks::trash::take_turn`): a batch whose first card embeds the later of
//! two synced blocks, a restore of a board whose synced block comes after one that its
//! cards embed, a patch, an insert or a making of boards whose first card is of the
//! later of two workspaces, an insert whose two-way links write cards of two workspaces
//! that embed some, and a making of boards whose new cards are of the earlier workspace
//! keep the order of the locks and are written.

use fvoci_model::{
    Block, BlockPatch, BlockPatchBatch, BlockType, BodyChange, CardPropertyDefinition, Container,
    ContainerKind, ContainerPatch, ContainerVisibility, ContainersAndBlocks, PropertyType, new_id,
};
use fvoci_store::{Creator, NewBodyFiles, NewContainers, Store, StoreError};
use serde_json::json;

use crate::common;
use crate::synced_blocks::{embedders, embedding, make_container_and_block, make_synced};

/// A board of one workspace of the organization, with a card and a synced block.
struct Side {
    workspace_id: String,
    card: Block,
    synced: String,
}

/// A side in each of two workspaces of the organization, the later workspace first: the
/// order in which a write that took their turns as it came to them would take them
/// backwards.
async fn two_workspaces(test: &common::TestStore, user_id: &str) -> [Side; 2] {
    let other = common::workspace_of(test, &[user_id]).await;
    let mut sides = Vec::new();
    for workspace_id in [test.workspace_id.clone(), other] {
        let (board, card) = make_container_and_block(
            test,
            &workspace_id,
            ContainerKind::Board,
            BlockType::Card,
            user_id,
        )
        .await;
        let synced = make_synced(test, &board, None, user_id).await.id;
        sides.push(Side {
            workspace_id,
            card,
            synced,
        });
    }
    sides.sort_by(|one, other| other.workspace_id.cmp(&one.workspace_id));
    sides
        .try_into()
        .map_err(|_| "two sides")
        .expect("two sides")
}

/// A new card of `container_id` whose body embeds the synced block `synced`.
fn embedding_card(container_id: &str, synced: &str) -> Block {
    Block {
        id: new_id(),
        container_id: container_id.to_owned(),
        block_type: BlockType::Card,
        title: "Embeds".to_owned(),
        body: Some(embedding(synced)),
        ..Block::default()
    }
}

/// Who embeds each side's synced block.
async fn embedders_of(store: &Store, sides: &[Side; 2]) -> [Vec<String>; 2] {
    let [later, earlier] = sides;
    [
        embedders(store, &later.workspace_id, &later.synced).await,
        embedders(store, &earlier.workspace_id, &earlier.synced).await,
    ]
}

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

#[tokio::test]
async fn a_patch_of_cards_of_two_workspaces_is_written() {
    let test = common::setup().await;
    let user_id = common::user(&test, "turns-patch").await;
    let sides = two_workspaces(&test, &user_id).await;
    let set = |side: &Side| BlockPatch {
        body: BodyChange::Set(embedding(&side.synced)),
        ..BlockPatch::default()
    };
    let batch = BlockPatchBatch {
        block_ids: sides.iter().map(|side| side.card.id.clone()).collect(),
        block_patches: sides.iter().map(set).collect(),
    };
    test.patch_blocks(&batch, &user_id)
        .await
        .expect("the batch is written");
    let [later, earlier] = &sides;
    assert_eq!(
        embedders_of(&test, &sides).await,
        [vec![later.card.id.clone()], vec![earlier.card.id.clone()]]
    );
}

#[tokio::test]
async fn an_insert_of_cards_of_two_workspaces_is_written() {
    let test = common::setup().await;
    let user_id = common::user(&test, "turns-insert").await;
    let sides = two_workspaces(&test, &user_id).await;
    let mut cards = sides
        .each_ref()
        .map(|side| embedding_card(&side.card.container_id, &side.synced));
    test.insert_blocks(&mut cards, &user_id)
        .await
        .expect("the cards are written");
    let [later, earlier] = &cards;
    assert_eq!(
        embedders_of(&test, &sides).await,
        [vec![later.id.clone()], vec![earlier.id.clone()]]
    );
}

#[tokio::test]
async fn boards_of_two_workspaces_made_together_are_written() {
    let test = common::setup().await;
    let user_id = common::user(&test, "turns-make").await;
    let sides = two_workspaces(&test, &user_id).await;
    let containers: Vec<Container> = sides
        .iter()
        .map(|side| Container {
            id: new_id(),
            workspace_id: side.workspace_id.clone(),
            visibility: ContainerVisibility::Private,
            kind: ContainerKind::Board,
            title: "Made".to_owned(),
            ..Container::default()
        })
        .collect();
    let blocks = sides
        .iter()
        .zip(&containers)
        .map(|(side, board)| embedding_card(&board.id, &side.synced))
        .collect();
    let mut made = ContainersAndBlocks { containers, blocks };
    test.create_containers(
        NewContainers::whole(&mut made)
            .body_files(NewBodyFiles::Unchecked)
            .creator(Creator::Nobody),
        &user_id,
    )
    .await
    .map_err(StoreError::from)
    .expect("the boards are made");
    assert_eq!(
        embedders_of(&test, &sides).await,
        [
            vec![made.blocks[0].id.clone()],
            vec![made.blocks[1].id.clone()]
        ]
    );
}

/// A board of `side`'s workspace whose relation it returns is two-way with the board of
/// `side`'s card, which embeds the side's synced block from now on: a card of the board
/// that links it writes it, and puts down again that it embeds the block.
async fn paired_with(test: &common::TestStore, side: &Side, user_id: &str) -> (String, String) {
    let mut board = Container {
        id: new_id(),
        workspace_id: side.workspace_id.clone(),
        visibility: ContainerVisibility::Open,
        kind: ContainerKind::Board,
        title: "Links".to_owned(),
        ..Container::default()
    };
    test.insert_container(&mut board, user_id)
        .await
        .expect("the board is stored");
    let (to_side, back) = (new_id(), new_id());
    let mut paired = CardPropertyDefinition::new(&to_side, "Side", PropertyType::Relation);
    paired.paired_board_id = Some(side.card.container_id.clone());
    paired.paired_property_id = Some(back);
    let pairing = ContainerPatch {
        updated_card_properties: vec![paired],
        ..ContainerPatch::default()
    };
    test.patch_container_syncing_relations(&board.id, &pairing, user_id, None)
        .await
        .expect("the boards are paired");
    let embeds = BlockPatch {
        body: BodyChange::Set(embedding(&side.synced)),
        ..BlockPatch::default()
    };
    test.patch_block(&side.card.id, &embeds, user_id)
        .await
        .expect("the card embeds the synced block");
    (board.id, to_side)
}

/// A new card of `board_id` that links the card `card` in its relation `property`.
fn linking(board_id: &str, property: &str, card: &str) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: "Links".to_owned(),
        fields: json!({"properties": {property: [{"card": card}]}})
            .as_object()
            .cloned()
            .expect("an object"),
        ..Block::default()
    }
}

#[tokio::test]
async fn cards_of_two_workspaces_mirrored_into_cards_that_embed_are_written() {
    let test = common::setup().await;
    let user_id = common::user(&test, "turns-mirror").await;
    let sides = two_workspaces(&test, &user_id).await;
    let mut cards = Vec::new();
    for side in &sides {
        let (board, property) = paired_with(&test, side, &user_id).await;
        cards.push(linking(&board, &property, &side.card.id));
    }
    test.insert_blocks(&mut cards, &user_id)
        .await
        .expect("the cards are written");
    let [later, earlier] = &sides;
    assert_eq!(
        embedders_of(&test, &sides).await,
        [vec![later.card.id.clone()], vec![earlier.card.id.clone()]]
    );
}

#[tokio::test]
async fn boards_made_with_new_cards_of_the_earlier_workspace_are_written() {
    let test = common::setup().await;
    let user_id = common::user(&test, "turns-new-cards").await;
    let sides = two_workspaces(&test, &user_id).await;
    let containers: Vec<Container> = sides
        .iter()
        .map(|side| Container {
            id: new_id(),
            workspace_id: side.workspace_id.clone(),
            visibility: ContainerVisibility::Private,
            kind: ContainerKind::Board,
            title: "Made".to_owned(),
            ..Container::default()
        })
        .collect();
    let [later, earlier] = &sides;
    let blocks = vec![embedding_card(&containers[0].id, &later.synced)];
    let mut new_cards = [embedding_card(&containers[1].id, &earlier.synced)];
    let mut made = ContainersAndBlocks { containers, blocks };
    test.create_containers(
        NewContainers::whole(&mut made)
            .body_files(NewBodyFiles::Unchecked)
            .creator(Creator::Nobody)
            .with_new_cards(&mut new_cards),
        &user_id,
    )
    .await
    .map_err(StoreError::from)
    .expect("the boards are made");
    assert_eq!(
        embedders_of(&test, &sides).await,
        [
            vec![made.blocks[0].id.clone()],
            vec![new_cards[0].id.clone()]
        ]
    );
}
