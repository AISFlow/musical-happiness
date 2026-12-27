//! How a write is checked and kept: its parent, its board, its place among the others, its
//! creator, and the trash it is purged from.

use fvoci_model::{Container, ContainerVisibility, ContainersAndBlocks};

use super::*;

/// The parent of a block is a block of the same board that exists; the board itself is
/// none. A block with any other parent is refused as invalid, whether it is new or exists
/// or in a batch, and nothing is written.
#[tokio::test]
async fn insert_block_refuses_a_parent_that_is_not_a_block_of_the_board() {
    let test = start().await;
    let sample = [("card", "", "card"), ("deleted", "", "card")];
    let sample = test.insert_named(&sample).await;
    let [card, deleted] = ["card", "deleted"].map(|name| id_of(&sample, name));
    test.delete(deleted).await;
    let other_board = another_board(&test, &test.workspace, &test.user).await;
    let foreign = block(&new_id(), &other_board);
    let foreign = test.insert(foreign).await.id;
    let boards = async || {
        let blocks = test.blocks().await;
        (blocks, board_blocks(&test, &other_board).await)
    };
    let before = boards().await;

    let (own, unknown) = (new_id(), new_id());
    for (what, child, parent) in [
        ("a block of another board", new_id(), &*foreign),
        ("a block that does not exist", new_id(), &unknown),
        ("the block itself", own.clone(), &own),
        ("a block in the trash", new_id(), deleted),
        ("text that is no identifier", new_id(), "no-identifier"),
        ("the board", new_id(), &test.board),
        // A block that exists is refused such a parent too.
        ("itself, of one that exists", card.to_owned(), card),
        (
            "one of another board, of one that exists",
            card.to_owned(),
            &foreign,
        ),
        (
            "the board, of one that exists",
            card.to_owned(),
            &test.board,
        ),
    ] {
        let refused = Block {
            parent_id: parent.to_owned(),
            block_type: BlockType::Attachment,
            title: "refused".to_owned(),
            ..block(&child, &test.board)
        };
        let mut batch = [refused.clone()];
        let in_a_batch = test.insert_blocks(&mut batch, &test.user).await;
        let in_a_batch = in_a_batch.expect_err(what);
        for error in [test.refused(refused).await, in_a_batch] {
            assert!(
                matches!(
                    &error,
                    StoreError::InvalidBlock { id, source: BlockError::ParentNotOnContainer }
                        if *id == child
                ),
                "a block whose parent is {what} is refused over it, got {error:?}"
            );
        }
        assert_eq!(boards().await, before, "a block whose parent is {what}");
    }
    let below_board = BlockFilter::container(&test.board).with_parent(&test.board);
    let below_board = test.found(below_board).await;
    assert_eq!(below_board, [""; 0], "no block is below the board");
}

/// A batch may give children before their parents, at any depth: all of it is stored.
/// A batch with a block whose parent is neither stored nor in the batch stores nothing.
#[tokio::test]
async fn insert_blocks_stores_children_given_before_their_parents() {
    let test = start().await;
    // The deepest block first and the card it is below last.
    let mut batch = named_blocks(&test.board, &CARD_TREE);
    batch.reverse();
    let given = ["other text", "other card"];
    assert_eq!(names(&batch)[..2], given, "a child right before its parent");
    let parents = |blocks: &[Block]| -> Vec<String> {
        let parents = blocks.iter().map(|block| block.parent_id.clone());
        parents.collect()
    };
    let given_parents = parents(&batch);
    let stored = test.insert_blocks(&mut batch, &test.user).await;
    stored.expect("a batch with children before their parents is stored");
    let stored = test.blocks().await;
    assert_eq!(stored.len(), CARD_TREE.len(), "every block once");
    for block in &batch {
        let stored = existing_block(&test, &block.id).await;
        assert_eq!(&stored, block, "as the batch says it was");
    }
    assert_eq!(
        parents(&batch),
        given_parents,
        "each on the one it was given"
    );

    // All or none: the first two blocks alone would be fine.
    let late = [
        ("late card", "", "card"),
        ("late text", "late card", "card"),
    ];
    let mut late = named_blocks(&test.board, &late);
    late.reverse();
    late.push(Block {
        parent_id: new_id(),
        ..test.new_block()
    });
    let refused = test.insert_blocks(&mut late, &test.user).await;
    let error = refused.expect_err("one is on a block that does not exist");
    assert_invalid_block(&error, &BlockError::ParentNotOnContainer);
    assert_eq!(test.blocks().await, stored, "none of its blocks");
}

/// Every list of blocks comes oldest first, by creation time and then by identifier,
/// whatever the order in which the blocks were written and asked for.
#[tokio::test]
async fn lists_of_blocks_are_ordered_by_creation_time_then_identifier() {
    /// The children of the card: which of the identifiers each has, counted from the
    /// smallest, its creation time and its type. They are written in this order, which is
    /// neither that of the identifiers nor that of the creation times.
    const CHILDREN: [(usize, i64, BlockType); 6] = [
        (2, 4000, BlockType::Comment),
        (4, 3000, BlockType::Attachment),
        (1, 5000, BlockType::Attachment),
        (5, 2000, BlockType::Attachment),
        (0, 4000, BlockType::Attachment),
        (3, 3000, BlockType::Comment),
    ];
    /// The children by the number of their identifier, oldest first; of two that are
    /// equally old the one with the smaller identifier first. The card is written first and
    /// is the youngest, with the greatest identifier.
    const OLDEST_FIRST: [&str; 7] = ["5", "3", "4", "0", "2", "1", "card"];
    let on_a_card = &OLDEST_FIRST[..6];

    let test = start().await;
    let board = || BlockFilter::container(&test.board);
    let mut ids: Vec<String> = (0..CHILDREN.len()).map(|_| new_id()).collect();
    ids.sort();
    let card = test
        .insert_named(&[("card", "", "card")])
        .await
        .remove(0)
        .id;
    // The store creates every block now, so the creation times are set past it: two
    // pairs of blocks are equally old, which the clock would make a matter of luck.
    let set = |id: &str, created_at: i64| {
        let created_at = time_sql(created_at);
        format!("UPDATE blocks SET created_at = {created_at} WHERE id = '{id}';")
    };
    let mut set_times = set(&card, 9000);
    for (number, created_at, block_type) in CHILDREN {
        let child = Block {
            parent_id: card.clone(),
            block_type,
            title: number.to_string(),
            ..block(&ids[number], &test.board)
        };
        test.insert(child).await;
        set_times.push_str(&set(&ids[number], created_at));
    }
    common::execute_raw(&test.database_connection(), &set_times).await;

    let comments = BlockType::Comment;
    let page = |page: u32| BlockFilter {
        paging: Some(Paging {
            page,
            per_page: std::num::NonZeroU32::new(4).expect("a page size"),
        }),
        ..board().with_parent(&card)
    };
    let of_a_type = ["5", "4", "0", "1"];
    for (what, filter, expected) in [
        ("the blocks of a board", board(), &OLDEST_FIRST[..]),
        (
            "all blocks there are",
            BlockFilter::default(),
            &OLDEST_FIRST,
        ),
        ("those on a card", board().with_parent(&card), on_a_card),
        (
            "of a type",
            board().with_type(BlockType::Attachment),
            &of_a_type,
        ),
        (
            "of a type on a card",
            board().with_parent(&card).with_type(comments),
            &["3", "2"],
        ),
        ("page 0 on a card, four per page", page(0), &on_a_card[..4]),
        ("page 1 on a card, four per page", page(1), &on_a_card[4..]),
    ] {
        assert_eq!(test.found(filter).await, expected, "{what}");
    }
    // Asked for from the smallest identifier to the greatest.
    ids.push(card);
    let by_ids = test.get_blocks_by_ids(&ids).await.expect("all exist");
    assert_eq!(names(&by_ids), OLDEST_FIRST, "with given identifiers");
}

/// Purging the trash removes for good what was deleted before the given time and leaves
/// what was deleted later, which can still be restored, and what exists.
#[tokio::test]
async fn purge_trash_removes_what_was_deleted_before_the_cutoff() {
    let test = start().await;
    let tree = test.insert_named(&CARD_TREE).await;
    let kept = test.insert(test.new_block()).await;
    let delete = async |name: &str| {
        // A later millisecond, so that the two deletions have different times.
        tokio::time::sleep(Duration::from_millis(2)).await;
        test.delete(id_of(&tree, name)).await;
        let deleted = block_in_trash(&test, id_of(&tree, name)).await;
        deleted.block.deleted_at.expect("a deletion time")
    };
    let purge = async |cutoff: i64| {
        let purged = test.purge_trash(cutoff).await;
        purged.expect("the trash is purged")
    };
    let older = delete("card").await;
    let newer = delete("other card").await;
    assert!(newer > older, "{newer} after {older}");
    let newer_trash = trash_of(&test, &tree, &THE_OTHERS).await;

    let nothing = common::purged_without_files(0);
    assert_eq!(purge(older).await, nothing, "at the cutoff, not before it");
    block_in_trash(&test, id_of(&tree, "card")).await;
    let purged = purge(newer).await;
    assert_eq!(
        purged,
        common::purged_without_files(5),
        "the card and below"
    );
    for name in CARD_AND_BELOW {
        let block_id = id_of(&tree, name);
        assert_not_in_trash(&test, block_id).await;
        assert_no_block(&test, block_id).await;
        assert_undelete_finds_nothing(&test, block_id, &test.user).await;
    }
    let after = trash_of(&test, &tree, &THE_OTHERS).await;
    assert_eq!(after, newer_trash, "what was deleted at the cutoff");
    assert_eq!(test.blocks().await, [kept], "what exists is as it was");

    let other_card = test.undelete(id_of(&tree, "other card")).await;
    assert_restored(&test, &tree, &THE_OTHERS, other_card.updated_at).await;
    assert_eq!(
        purge(now_millis() + 60_000).await,
        nothing,
        "nothing is left"
    );
    let blocks = test.blocks().await;
    assert_eq!(sorted_names(&blocks), ["", "other card", "other text"]);
}

/// A block stays on its board: writing a block under an identifier that a block of
/// another board has is a not-found error and changes neither board.
#[tokio::test]
async fn insert_block_of_an_identifier_on_another_board_is_not_found() {
    let test = start().await;
    let [other] = users(&test, ["user-b"]).await;
    let other_board = another_board(&test, &test.workspace, &other).await;
    let original = test.insert(test.new_block()).await;
    let mut moved = [Block {
        title: "moved".to_owned(),
        ..block(&original.id, &other_board)
    }];
    let written = test.insert_block(&mut moved[0], &other).await;
    assert_not_found(&written.expect_err("not under another board"));
    let written = test.insert_blocks(&mut moved, &other).await;
    assert_not_found(&written.expect_err("nor in a batch"));
    let after = existing_block(&test, &original.id).await;
    assert_eq!(after, original, "the block is untouched");
    assert_eq!(board_blocks(&test, &other_board).await, []);
}

/// An update, by a write of the whole block or by a patch, leaves the stored creator and
/// creation time alone, whatever the written block says, and sets modifier and
/// modification time.
#[tokio::test]
async fn an_update_keeps_the_creator_and_the_creation_time() {
    let test = start().await;
    let [other] = users(&test, ["updater"]).await;
    let created = test.insert(test.new_block()).await;
    let mut before = created.clone();
    for title in ["written", "patched"] {
        // A later millisecond, so that the modification times can be told apart.
        tokio::time::sleep(Duration::from_millis(2)).await;
        if title == "written" {
            let update = Block {
                title: title.to_owned(),
                created_by: other.clone(),
                created_at: 631_155_600_000,
                ..block(&created.id, &test.board)
            };
            test.insert_by(&other, update).await;
        } else {
            test.patch(&created.id, title_patch(title), &other).await;
        }
        let updated = existing_block(&test, &created.id).await;
        let made = (&updated.created_by, updated.created_at);
        assert_eq!(made, (&created.created_by, created.created_at), "{title}");
        let changed = (&*updated.title, &updated.modified_by);
        assert_eq!(changed, (title, &other));
        assert!(updated.updated_at > before.updated_at, "{title}: later");
        before = updated;
    }
}

/// One batch may write the same block many times: the first write inserts it, the others
/// update it in the order given, and the block is in the state of the last write.
#[tokio::test]
async fn one_batch_writing_a_block_many_times_keeps_the_last_write() {
    let test = start().await;
    let batched = test.new_block();
    let writes = (0..100).map(|write| Block {
        title: format!("write {write}"),
        ..batched.clone()
    });
    let mut batch: Vec<Block> = writes.collect();
    let written = test.insert_blocks(&mut batch, &test.user).await;
    written.expect("a batch may write one block many times");
    assert_eq!(names(&test.blocks().await), ["write 99"], "once, the last");
}

/// The blocks an import brings with times of their own keep them, held to what can be:
/// a time after the import's is the import's, and a block changed before it was made was
/// changed when it was made. A block without one is made now, and `made` is left with the
/// times stored.
#[tokio::test]
async fn an_import_keeps_the_times_its_blocks_came_with() {
    const DAY: i64 = 86_400_000;
    let test = start().await;
    // What is imported is made by a member of the workspace.
    common::works_in(&test, &test.workspace, &test.user).await;
    let before = now_millis();
    let board = Container {
        id: new_id(),
        workspace_id: test.workspace.clone(),
        visibility: ContainerVisibility::Open,
        ..Container::default()
    };
    let to_come = before + DAY;
    let given = [
        (1_672_628_645_000, 1_675_000_000_000),
        (to_come, to_come),
        (1_672_628_645_000, 1_600_000_000_000),
        (0, 0),
    ];
    let cards = given.map(|(created_at, updated_at)| Block {
        block_type: BlockType::Card,
        created_at,
        updated_at,
        ..block(&new_id(), &board.id)
    });
    let mut made = ContainersAndBlocks {
        blocks: cards.into(),
        containers: vec![board],
    };
    let imported = test.create_containers_keeping_times(&mut made, &[], &test.user);
    imported.await.expect("the board is imported");

    let mut stored: Vec<(i64, i64)> = Vec::new();
    for kept in &made.blocks {
        let block = existing_block(&test, &kept.id).await;
        stored.push((block.created_at, block.updated_at));
        assert_eq!(stored.last(), Some(&(kept.created_at, kept.updated_at)));
    }
    assert_eq!(stored[0], given[0], "times that can be are kept");
    let (created_at, updated_at) = stored[1];
    let of_the_import = (before..to_come).contains(&created_at) && updated_at == created_at;
    assert!(of_the_import, "a time to come is the import's: {stored:?}");
    assert_eq!(stored[2], (1_672_628_645_000, 1_672_628_645_000));
    assert!(stored[3].0 >= before, "a block without a time is made now");
}
