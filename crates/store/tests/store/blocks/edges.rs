//! Blocks at the edges: many writers at once, lookups by identifier and by page, calls that
//! change nothing, and what the store will not keep.

use super::*;

/// Restoring a card or a board brings back every block that was deleted with it, and no
/// block of another board goes along.
#[tokio::test]
async fn undelete_block_children() {
    let test = start().await;
    let below_one = |count: usize| {
        let mut specs = vec![("one", "", "card"), ("two", "", "card")];
        specs.extend(["a", "b", "c", "d", "e"].map(|name| (name, "one", "attachment")));
        specs.truncate(2 + count);
        specs
    };
    let deleted = test.insert_named(&below_one(5)).await;
    let kept_board = another_board(&test, &test.workspace, &test.user).await;
    let mut kept = named_blocks(&kept_board, &below_one(4));
    common::insert_blocks(&test, &mut kept, &test.user).await;
    let before = test.blocks().await;
    let kept = board_blocks(&test, &kept_board).await;
    assert_eq!((before.len(), kept.len()), (7, 6));

    let card = id_of(&deleted, "one");
    test.delete(card).await;
    assert_no_block(&test, card).await;
    assert_eq!(sorted_names(&test.blocks().await), ["two"], "with the rest");
    assert_eq!(board_blocks(&test, &kept_board).await, kept);
    test.undelete(card).await;
    let back = test.blocks().await;
    assert_eq!(sorted_names(&back), sorted_names(&before));

    let gone = test.delete_container(&test.board, &test.user).await;
    gone.expect("the board is deleted");
    let error = test.get_container(&test.board).await.unwrap_err();
    assert_not_found(&error);
    assert_eq!(test.blocks().await, []);
    assert_eq!(board_blocks(&test, &kept_board).await, kept);
    let restored = test.undelete_container(&test.board, &test.user).await;
    restored.expect("the board is undeleted");
    test.get_container(&test.board).await.expect("it is back");
    assert_eq!(sorted_names(&test.blocks().await), sorted_names(&before));
}

/// What one task of [`concurrent_writers_on_one_board_all_succeed`] does on `board`, as
/// `writer`: per round, four writes and one read, of its own block of the round and of the
/// one that every task patches. On failure, says which operation failed.
async fn write_rounds(
    store: Store,
    task: usize,
    writer: String,
    [board, shared]: [String; 2],
    own_ids: Vec<String>,
) -> Result<(), String> {
    for (round, own_id) in own_ids.iter().enumerate() {
        let failed = |operation: &str| {
            let what = format!("task {task}, round {round}: {operation} failed");
            move |error: StoreError| format!("{what}: {error:?}")
        };
        let mut own = Block {
            parent_id: shared.clone(),
            block_type: BlockType::Attachment,
            ..block(own_id, &board)
        };
        let inserted = store.insert_block(&mut own, &writer).await;
        inserted.map_err(failed("insert"))?;
        let [patched, kept] = ["patched", "kept"].map(title_patch);
        let written = store.patch_block(own_id, &patched, &writer).await;
        written.map_err(failed("patch"))?;
        let title = title_patch(&format!("task {task}, round {round}"));
        let patched = store.patch_block(&shared, &title, &writer).await;
        patched.map_err(failed("patch of the shared block"))?;
        let below = BlockFilter::container(&board).with_parent(&shared);
        store.get_blocks(&below).await.map_err(failed("read"))?;
        if round % 2 == 0 {
            let deleted = store.delete_block(own_id, &writer).await;
            deleted.map_err(failed("delete"))?;
        } else {
            let written = store.patch_block(own_id, &kept, &writer).await;
            written.map_err(failed("second patch"))?;
        }
    }
    Ok(())
}

/// Many tasks insert, patch and delete blocks of one board through clones of one store
/// at the same time. Every operation must succeed, and afterwards the blocks and the
/// trash must add up: the block of a round that ended by deleting is in the trash as its
/// task left it, and the block of any other round exists as its task left it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writers_on_one_board_all_succeed() {
    const TASKS: usize = 16;
    /// Four writes per round, so twenty writes per task.
    const ROUNDS: usize = 5;
    /// The rounds of a task that end by deleting the block they inserted.
    const DELETING_ROUNDS: usize = ROUNDS.div_ceil(2);

    let test = start().await;
    let shared = Block {
        block_type: BlockType::Card,
        ..test.new_block()
    };
    let shared = test.insert(shared).await.id;
    // Every task writes as a user of its own, and its blocks have their identifiers
    // before it starts, so that the test can look for them afterwards.
    let mut tasks = Vec::with_capacity(TASKS);
    for task in 0..TASKS {
        let writer = common::user(&test, &format!("writer-{task}")).await;
        let own_ids: Vec<String> = (0..ROUNDS).map(|_| new_id()).collect();
        tasks.push((writer, own_ids));
    }
    let mut writers = JoinSet::new();
    for (task, (writer, own_ids)) in tasks.iter().cloned().enumerate() {
        let (store, on) = (test.store.clone(), [test.board.clone(), shared.clone()]);
        writers.spawn(write_rounds(store, task, writer, on, own_ids));
    }
    for outcome in writers.join_all().await {
        assert_eq!(outcome, Ok(()), "every operation of every task succeeds");
    }

    let blocks = test.blocks().await;
    let surviving = 1 + TASKS * (ROUNDS - DELETING_ROUNDS);
    assert_eq!(blocks.len(), surviving, "the shared block and the others");
    for (task, (who, own_ids)) in tasks.iter().enumerate() {
        for (round, own_id) in own_ids.iter().enumerate() {
            let of = format!("task {task}, round {round}");
            let existing = blocks.iter().find(|block| &block.id == own_id);
            if round % 2 == 0 {
                assert_eq!(existing, None, "{of} was deleted");
                let deleted = block_in_trash(&test, own_id).await;
                let by = (&deleted.deleted_by, &deleted.block.modified_by);
                assert_eq!(by, (who, who), "{of}");
                assert_eq!(deleted.block.title, "patched", "{of}");
                let deleted_at = deleted.block.deleted_at;
                assert!(deleted_at.is_some_and(|at| at > 0), "{of}");
            } else {
                let existing = existing.unwrap_or_else(|| panic!("{of} should exist"));
                let by = (&existing.created_by, &existing.modified_by);
                assert_eq!(by, (who, who), "{of}");
                assert_eq!(existing.title, "kept", "{of}");
                assert_not_in_trash(&test, own_id).await;
            }
        }
    }

    // The shared block is as one of the patches left it, whole: the title a task gave it
    // and that task's user as modifier.
    let shared = existing_block(&test, &shared).await;
    let titles = tasks.iter().enumerate().flat_map(|(task, (writer, _))| {
        (0..ROUNDS).map(move |round| (format!("task {task}, round {round}"), writer))
    });
    let last_writer = titles.into_iter().find(|(title, _)| *title == shared.title);
    let (_, last_writer) = last_writer.expect("the shared block has the title of a patch");
    assert_eq!(&shared.modified_by, last_writer, "{}", shared.title);
    assert_eq!(shared.created_by, test.user, "it keeps its creator");
}

/// `get_blocks_by_ids` succeeds only if it finds exactly one block per identifier.
#[tokio::test]
async fn get_blocks_by_ids_wants_one_block_per_identifier() {
    let test = start().await;
    let sample = test.insert_named(&TYPED_SAMPLE).await;
    let all = common::sorted_ids(&sample);
    let [one, four] = ["block1", "block4"].map(|name| id_of(&sample, name));
    for asked in [all.clone(), strings([one, four]), Vec::new()] {
        let blocks = test.get_blocks_by_ids(&asked).await.expect("all exist");
        let mut asked = asked;
        asked.sort();
        assert_eq!(common::sorted_ids(&blocks), asked, "exactly those");
    }
    // An identifier that no block has, text that is not even one, none that is there, and
    // the same one twice, which finds one block for two identifiers.
    for asked in [
        [one, &new_id()],
        [one, "missing"],
        [&new_id(), &new_id()],
        [one, one],
    ] {
        let asked = strings(asked);
        let error = test.get_blocks_by_ids(&asked).await.unwrap_err();
        assert!(error.is_not_found(), "it counts as not found: {error:?}");
        let StoreError::NotAllFound { entity, ids } = error else {
            panic!("expected a not-all-found error, got {error:?}");
        };
        assert_eq!((entity, ids), ("block", asked), "the error names them");
    }
}

/// `get_blocks` filters by parent and by type, each only if it is set, and returns the page
/// asked for together with the other filters.
#[tokio::test]
async fn get_blocks_filters_and_pages_the_result() {
    let test = start().await;
    let more = [
        ("card6", "", "card"),
        ("view-a", "", "view"),
        ("view-b", "", "view"),
    ];
    let sample = [&TYPED_SAMPLE[..], &more].concat();
    let sample = test.insert_named(&sample).await;
    let all = || BlockFilter::container(&test.board);
    let on_block1 = || all().with_parent(id_of(&sample, "block1"));
    let missing = new_id();
    let cards = ["block1", "block2", "block3", "block5", "card6"];
    for (what, filter, expected) in [
        ("the board", all(), &names(&sample)[..]),
        ("cards", all().with_type(BlockType::Card), &cards),
        (
            "views",
            all().with_type(BlockType::View),
            &["view-a", "view-b"],
        ),
        ("pages", all().with_type(BlockType::Page), &[]),
        ("on a block", on_block1(), &["block2", "block3", "block4"]),
        (
            "cards on a block",
            on_block1().with_type(BlockType::Card),
            &["block2", "block3"],
        ),
        (
            "pages on a block",
            on_block1().with_type(BlockType::Page),
            &[],
        ),
        ("on a missing block", all().with_parent(&missing), &[]),
        (
            "cards on a missing block",
            all().with_parent(&missing).with_type(BlockType::Card),
            &[],
        ),
        ("a missing board", BlockFilter::container(&missing), &[]),
        ("no identifier", BlockFilter::container("not-exists"), &[]),
    ] {
        let mut found = test.found(filter).await;
        found.sort();
        assert_eq!(found, expected, "{what}");
    }

    // Cards only, as the handler that lists the cards of a board asks for them; no
    // page size is no page.
    let page = |page: u32, per_page: u32| BlockFilter {
        paging: std::num::NonZeroU32::new(per_page).map(|per_page| Paging { page, per_page }),
        ..all().with_type(BlockType::Card)
    };
    let mut seen = Vec::new();
    for (number, expected_len) in [(0, 2), (1, 2), (2, 1), (3, 0)] {
        let found = test.get_blocks(&page(number, 2)).await.expect("a page");
        assert_eq!(found.len(), expected_len, "page {number}: {found:?}");
        seen.extend(found.into_iter().map(|block| block.id));
    }
    seen.sort();
    let mut stored = cards.map(|name| id_of(&sample, name).to_owned());
    stored.sort();
    assert_eq!(seen, stored, "every card once");
    for (number, per_page) in [(0, 10), (0, 0)] {
        let found = test.found(page(number, per_page)).await;
        assert_eq!(found.len(), 5, "{per_page} a page: {found:?}");
    }
}

/// The empty string is not a valid block identifier: no block is stored under it (see
/// `insert_block`), and deleting or undeleting it touches nothing, neither what exists nor
/// what is in the trash.
#[tokio::test]
async fn the_empty_id_names_no_block_and_deleting_it_leaves_its_board_alone() {
    let test = start().await;
    let tree = test.insert_named(&CARD_TREE).await;
    test.refused(block("", &test.board)).await;
    assert_no_block(&test, "").await;
    let before = test.blocks().await;
    test.delete("").await;
    assert_eq!(test.blocks().await, before, "every block is still there");
    assert_not_in_trash(&test, "").await;

    // Some of the board's blocks are in the trash, where undeleting the empty identifier
    // must leave them.
    let below = id_of(&tree, "below");
    test.delete(below).await;
    let left = test.blocks().await;
    let expected = ["card", "comment", "other card", "other text", "text"];
    assert_eq!(sorted_names(&left), expected, "what is below went along");
    assert_undelete_finds_nothing(&test, "", &test.user).await;
    assert_eq!(test.blocks().await, left, "nothing came back or changed");
    block_in_trash(&test, below).await;
}

/// Deleting an attachment, or a card that holds one, succeeds and leaves the record of the
/// file alone: a file is its board's, and its record goes and comes back with the board.
#[tokio::test]
async fn deleting_blocks_that_hold_files_leaves_the_file_records() {
    let test = start().await;
    // A block names its file by the name the file is stored under. Another board has a file
    // under the name of one whose block is deleted here.
    let other_board = another_board(&test, &test.workspace, &test.user).await;
    let mut files = vec![save_file(&test, &other_board, "direct.png").await];
    let stored = ["direct.png", "untouched.png", "image.png", "attachment.pdf"];
    for stored_name in stored {
        files.push(save_file(&test, &test.board, stored_name).await);
    }
    let files_are_there = async |when: &str| {
        for file in &files {
            let stored = test.get_file_record(&file.container_id, &file.stored_name);
            let stored = stored.await.expect("the file has a record");
            assert_eq!(&stored, file, "as it was saved, {when}");
        }
    };
    let specs = [("kept", "", "card"), ("deleted", "", "card")];
    let cards = test.insert_named(&specs).await;
    let mut blocks = Vec::new();
    for (stored_name, card) in stored.into_iter().zip([0, 0, 1, 1]) {
        let holding = Block {
            parent_id: cards[card].id.clone(),
            block_type: BlockType::Attachment,
            title: stored_name.to_owned(),
            fields: fields(json!({ "fileId": stored_name })),
            ..test.new_block()
        };
        blocks.push(test.insert(holding).await);
    }

    // An attachment on its own, then a card with two.
    test.delete(&blocks[0].id).await;
    test.delete(&cards[1].id).await;
    let left = test.blocks().await;
    assert_eq!(sorted_names(&left), ["kept", "untouched.png"]);
    files_are_there("after their blocks were deleted").await;
    // The blocks come back to the records they named.
    test.undelete(&blocks[0].id).await;
    test.undelete(&cards[1].id).await;
    assert_eq!(test.blocks().await.len(), 6, "all exist again");
    files_are_there("after their blocks were restored").await;
}

/// `get_block_counts_by_type` counts the blocks that exist, per type.
#[tokio::test]
async fn get_block_counts_by_type_counts_existing_blocks() {
    let test = start().await;
    let counts = async || {
        let counts = test.get_block_counts_by_type().await.expect("counted");
        counts.into_iter().collect::<Vec<_>>()
    };
    assert_eq!(counts().await, []);
    let sample = test.insert_named(&TYPED_SAMPLE).await;
    let other_board = another_board(&test, &test.workspace, &test.user).await;
    let view = Block {
        block_type: BlockType::View,
        ..block(&new_id(), &other_board)
    };
    test.insert(view).await;
    test.delete(id_of(&sample, "block5")).await;
    let expected = [("attachment", 1), ("card", 3), ("view", 1)];
    let expected = expected.map(|(name, count)| (name.to_owned(), count));
    assert_eq!(counts().await, expected, "of every board, those there are");
}

/// A block is not stored with `properties` that are not well-formed card property values,
/// whether inserted or patched, and the stored block stays unchanged.
#[tokio::test]
async fn blocks_with_malformed_properties_are_not_stored() {
    let test = start().await;
    let card_with = |properties: &Value| Block {
        block_type: BlockType::Card,
        fields: fields(json!({ "properties": properties })),
        ..test.new_block()
    };
    let well_formed = json!({"p1": "open", "p2": ["a", "b"], "p3": null});
    let fine = test.insert(card_with(&well_formed)).await;
    for malformed in [
        json!({"p1": 3}),
        json!({"p1": {"nested": true}}),
        json!("no object"),
    ] {
        let patch = BlockPatch {
            updated_fields: fields(json!({ "properties": malformed })),
            ..title_patch("renamed")
        };
        let patched = test.patch_block(&fine.id, &patch, &test.user).await;
        let patched = patched.expect_err("a patch to malformed properties");
        for error in [test.refused(card_with(&malformed)).await, patched] {
            let StoreError::InvalidBlock { source, .. } = error else {
                panic!("properties {malformed}: got {error:?}");
            };
            let refused = matches!(source, BlockError::InvalidCardProperties(_));
            assert!(refused, "properties {malformed}: got {source:?}");
        }
        assert_eq!(
            test.blocks().await,
            std::slice::from_ref(&fine),
            "{malformed}"
        );
    }
}
