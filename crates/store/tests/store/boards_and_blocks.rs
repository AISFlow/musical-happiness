//! Integration tests for atomic multi-board and block creation, deletion, and
//! duplication. Every identifier is generated, referenced workspaces and users are stored
//! first, and atomic rollback is asserted.

use fvoci_model::{
    BLOCK_TITLE_MAX_CHARS, Block, BlockError, BlockPatch, BlockType, Container, ContainerMember,
    ContainerRole, ContainerVisibility, ContainersAndBlocks, DeleteContainersAndBlocks,
    DuplicateAs, PublicContainers, is_id, new_id,
};
use fvoci_store::{
    BlockFilter, CopyChanges, CopyTitles, Creator, NewContainers, Store, StoreError,
};

use crate::boards::{new_board, sorted_board_ids};
use crate::calls::not_found;
use crate::common::{self, TestStore};
use crate::rows::{blocks_of, boards_seen, member, stored_board};

/// The titles of copies, in English, as a caller of the store brings them.
const TITLES: CopyTitles = CopyTitles {
    copy_of: |title| format!("{title} copy"),
    new_template: "New board template",
};

/// New identifiers, as many as the pattern they are bound to names.
fn new_ids<const N: usize>() -> [String; N] {
    std::array::from_fn(|_| new_id())
}

fn sorted<const N: usize>(ids: [&String; N]) -> Vec<String> {
    let mut ids = ids.map(String::clone).to_vec();
    ids.sort();
    ids
}

fn new_card(id: &str, board_id: &str) -> Block {
    Block {
        id: id.to_owned(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        ..Block::default()
    }
}

/// A block on the block `parent_id`.
fn on(parent_id: &str, block_type: BlockType, block: Block) -> Block {
    Block {
        parent_id: parent_id.to_owned(),
        block_type,
        ..block
    }
}

/// A test's store, with a workspace and a user who does not work in it.
async fn start() -> (TestStore, String, String) {
    let test = common::setup().await;
    let workspace = common::workspace(&test).await;
    let user = common::user(&test, "user").await;
    (test, workspace, user)
}

/// An open, a private and an open board of the workspace, with `blocks` on them.
fn three_boards(workspace_id: &str, ids: &[String; 3], blocks: Vec<Block>) -> ContainersAndBlocks {
    use ContainerVisibility::{Open, Private};
    let boards = ids.iter().zip([Open, Private, Open]);
    ContainersAndBlocks {
        containers: boards
            .map(|(id, visibility)| new_board(id, workspace_id, visibility))
            .collect(),
        blocks,
    }
}

/// Creates the boards and blocks, with an administrator of each board if `creator` is one.
async fn create(
    store: &Store,
    made: &mut ContainersAndBlocks,
    creator: Creator,
    user_id: &str,
) -> Result<Vec<ContainerMember>, StoreError> {
    let new = NewContainers::whole(made).creator(creator);
    let created = store.create_containers(new, user_id).await;
    created.map_err(StoreError::from)
}

/// Copies the board, with its administrator.
async fn duplicate(
    store: &Store,
    board_id: &str,
    user_id: &str,
    workspace_id: Option<&str>,
    duplicate_as: DuplicateAs,
) -> Result<(ContainersAndBlocks, Vec<ContainerMember>), StoreError> {
    let changes = CopyChanges::default();
    store
        .duplicate_container(
            board_id,
            user_id,
            workspace_id,
            duplicate_as,
            &TITLES,
            changes,
        )
        .await
}

/// Inserts a new block of the given board on behalf of the user and returns its
/// identifier. It is on the block `parent_id`, or on the board if that is empty.
async fn insert_new_block(store: &Store, board_id: &str, parent_id: &str, user_id: &str) -> String {
    let mut block = Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        parent_id: parent_id.to_owned(),
        ..Block::default()
    };
    let inserted = store.insert_block(&mut block, user_id).await;
    inserted.expect("the block is inserted");
    block.id
}

/// The boards and blocks keep their identifiers, and each board gets its creator as its
/// administrator if they are to be one.
#[tokio::test]
async fn create_containers_and_blocks() {
    let test = common::setup().await;
    let user = common::user(&test, "user").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let seen = boards_seen(&test, (&user, &workspace), PublicContainers::Include).await;
    assert_eq!(seen, []);

    for creator in [Creator::Nobody, Creator::Admin] {
        let boards = new_ids();
        let [card, other] = new_ids();
        let blocks = vec![new_card(&card, &boards[0]), new_card(&other, &boards[1])];
        let mut made = three_boards(&workspace, &boards, blocks);
        let members = create(&test, &mut made, creator, &user).await.unwrap();
        let ids = sorted(boards.each_ref());
        assert_eq!(sorted_board_ids(&made.containers), ids, "{creator:?}");
        assert_eq!(common::sorted_ids(&made.blocks), sorted([&card, &other]));
        if creator == Creator::Admin {
            let mut administered = Vec::new();
            for member in members {
                assert_eq!(member.user_id, user, "the creator is the member");
                administered.push(member.container_id);
            }
            administered.sort_unstable();
            assert_eq!(administered, ids, "one membership per board");
        }
    }
    let memberships = test.get_members_for_user(&user).await.unwrap();
    assert_eq!(memberships.len(), 3, "of the three boards made so");
}

/// If one block is refused, neither a board nor a block is stored.
#[tokio::test]
async fn create_containers_and_blocks_stores_nothing_if_one_block_is_refused() {
    let (test, workspace, user) = start().await;
    common::works_in(&test, &workspace, &user).await;
    let boards = new_ids();
    let [good, bad] = new_ids();
    let too_long = Block {
        title: "A".repeat(BLOCK_TITLE_MAX_CHARS + 1),
        ..new_card(&bad, &boards[1])
    };
    for (block, reason) in [
        (new_card(&bad, ""), BlockError::EmptyContainerId),
        (too_long, BlockError::TitleSizeLimitExceeded),
    ] {
        for creator in [Creator::Nobody, Creator::Admin] {
            let blocks = vec![new_card(&good, &boards[0]), block.clone()];
            let mut made = three_boards(&workspace, &boards, blocks);
            let error = create(&test, &mut made, creator, &user).await.unwrap_err();
            assert!(
                matches!(&error, StoreError::InvalidBlock { source, .. } if *source == reason),
                "{creator:?}: got {error:?}"
            );
            for board in &boards {
                not_found(test.get_container(board).await);
            }
            not_found(test.get_block(&good).await);
            assert_eq!(test.get_members_for_user(&user).await.unwrap(), []);
        }
    }
}

/// Two boards with two blocks each, used by the batch-deletion test cases.
struct TwoBoards {
    board_ids: [String; 2],
    block_ids: [String; 4],
}

impl TwoBoards {
    /// Inserts the boards and the blocks. `last_block_board_id` overrides the board of
    /// the fourth block; it must name a board that exists.
    async fn insert(
        store: &Store,
        workspace_id: &str,
        user_id: &str,
        last_block_board_id: Option<&str>,
    ) -> Self {
        let one = stored_board(store, workspace_id, user_id).await;
        let two = stored_board(store, workspace_id, user_id).await;
        let mut block_ids =
            [&one, &one, &two, last_block_board_id.unwrap_or(&two)].map(str::to_owned);
        for id in &mut block_ids {
            *id = insert_new_block(store, id, "", user_id).await;
        }
        Self {
            board_ids: [one, two],
            block_ids,
        }
    }

    /// The request that deletes all of them, and `more`.
    fn all_and(&self, more: &DeleteContainersAndBlocks) -> DeleteContainersAndBlocks {
        DeleteContainersAndBlocks {
            containers: [&self.board_ids[..], &more.containers].concat(),
            blocks: [&self.block_ids[..], &more.blocks].concat(),
        }
    }
}

/// A request that names a board or a block that is not there, or a block of a board it does
/// not name, deletes nothing. One whose entities are all related deletes them all.
#[tokio::test]
async fn delete_containers_and_blocks() {
    let (test, workspace, user) = start().await;
    let elsewhere = stored_board(&test, &workspace, &user).await;
    let more = |containers: &[String], blocks: &[String]| DeleteContainersAndBlocks {
        containers: containers.to_vec(),
        blocks: blocks.to_vec(),
    };
    let unrelated = "doesn't belong to any of the boards in the delete request";
    for (last_block_board, more, message) in [
        (Some(elsewhere.as_str()), more(&[], &[]), Some(unrelated)),
        (None, more(&[new_id()], &[]), None),
        (None, more(&[], &[new_id()]), None),
    ] {
        let entities = TwoBoards::insert(&test, &workspace, &user, last_block_board).await;
        let request = entities.all_and(&more);
        let refused = test.delete_containers_and_blocks(&request, &user).await;
        let error = refused.expect_err("one of the entities is not to be deleted");
        if let Some(message) = message {
            let block = &entities.block_ids[3];
            assert_eq!(error.to_string(), format!("block {block} {message}"));
        } else {
            assert!(error.is_not_found(), "got {error:?}");
        }
        for board in &entities.board_ids {
            test.get_container(board).await.expect("the board stays");
        }
        for block in &entities.block_ids {
            test.get_block(block).await.expect("the block stays");
        }
    }

    let entities = TwoBoards::insert(&test, &workspace, &user, None).await;
    let request = entities.all_and(&more(&[], &[]));
    let deleted = test.delete_containers_and_blocks(&request, &user).await;
    deleted.expect("the boards and blocks are deleted");
    for board in &entities.board_ids {
        not_found(test.get_container(board).await);
        let deleted = test.get_deleted_container(board).await.unwrap();
        assert_eq!(deleted.deleted_by, user, "who deleted board {board}");
    }
    for block in &entities.block_ids {
        not_found(test.get_block(block).await);
        let deleted = test.get_deleted_block(block).await.unwrap();
        assert_eq!(deleted.deleted_by, user, "who deleted block {block}");
    }
}

/// Duplicating a board copies its blocks, rewrites internal references, omits comments,
/// and applies template/title options.
#[tokio::test]
async fn duplicate_container_copies_under_new_ids_as_a_private_board_of_the_user() {
    let test = common::setup().await;
    let workspace = common::workspace(&test).await;
    let [author, user] = crate::rows::users(&test, ["author", "copier"]).await;
    let [source, card, words, comment] = new_ids();
    let titled = |id: &str, title: &str| Block {
        title: title.to_owned(),
        ..new_card(id, &source)
    };
    let mut made = ContainersAndBlocks {
        containers: vec![Container {
            title: "Roadmap".to_owned(),
            description: "Plans".to_owned(),
            icon: "🗺".to_owned(),
            ..new_board(&source, &workspace, ContainerVisibility::Open)
        }],
        blocks: vec![
            titled(&card, "Card"),
            on(&card, BlockType::Attachment, titled(&words, "Text")),
            on(&card, BlockType::Comment, titled(&comment, "")),
        ],
    };
    let created = create(&test, &mut made, Creator::Nobody, &author).await;
    created.expect("the board and its blocks are created");

    // board -> board, same workspace
    common::works_in(&test, &workspace, &user).await;
    let copied = duplicate(&test, &source, &user, None, DuplicateAs::Copy).await;
    let (copy, members) = copied.expect("the board is duplicated");
    let [board] = &copy.containers[..] else {
        panic!("one board: {:?}", copy.containers);
    };
    assert_ne!(board.id, source, "the copy has an identifier of its own");
    assert!(is_id(&board.id), "got {}", board.id);
    let expected = Container {
        id: board.id.clone(),
        title: "Roadmap copy".to_owned(),
        visibility: ContainerVisibility::Private,
        created_by: user.clone(),
        modified_by: user.clone(),
        is_template: false,
        is_builtin: false,
        ..board.clone()
    };
    assert_eq!(board, &expected, "the copier's private board");
    assert_eq!(
        (&*board.description, &*board.icon, &board.workspace_id),
        ("Plans", "🗺", &workspace),
        "copied, into the workspace it was in"
    );
    let administrator = member(&board.id, &user, ContainerRole::Admin);
    assert_eq!(members, [administrator]);

    // The blocks keep their shape under new identifiers; the comment is left behind.
    assert_eq!(copy.blocks.len(), 2, "got {:?}", copy.blocks);
    let of_type = |block_type| {
        let copied = copy.blocks.iter().find(|one| one.block_type == block_type);
        copied.expect("the block is copied")
    };
    let (card_copy, words_copy) = (of_type(BlockType::Card), of_type(BlockType::Attachment));
    assert_ne!(card_copy.id, card, "the card has an identifier of its own");
    assert!(is_id(&card_copy.id), "got {}", card_copy.id);
    assert_eq!(card_copy.container_id, board.id, "the card is on the copy");
    assert_eq!(card_copy.parent_id, "", "directly on its board");
    assert_eq!(card_copy.created_by, user, "the copier made the card");
    assert_eq!(words_copy.parent_id, card_copy.id, "it follows its card");
    assert_eq!(words_copy.container_id, board.id, "the text is on the copy");

    // What is returned is what is stored, and the source is untouched.
    assert_eq!(&test.get_container(&board.id).await.unwrap(), board);
    let stored = common::sorted_ids(&blocks_of(&test, &board.id).await);
    assert_eq!(stored, common::sorted_ids(&copy.blocks));
    let untouched = test.get_container(&source).await.unwrap();
    assert_eq!(untouched, made.containers[0], "the source board");
}

/// What a copy is, a board or a template, in which workspace and under which title, by what
/// it is a copy of. There is no copy of a board that does not exist.
#[tokio::test]
async fn duplicate_container_makes_boards_and_templates_of_each_other() {
    let (test, workspace, user) = start().await;
    let other_workspace = common::workspace_of(&test, &[&user]).await;
    common::works_in(&test, &workspace, &user).await;
    let boards = new_ids();
    let [card, comment, other] = new_ids();
    let blocks = vec![
        new_card(&card, &boards[0]),
        on(&card, BlockType::Comment, new_card(&comment, &boards[0])),
        new_card(&other, &boards[1]),
    ];
    let mut made = three_boards(&workspace, &boards, blocks);
    made.containers[0].title = "Roadmap".to_owned();
    let created = create(&test, &mut made, Creator::Nobody, &user).await;
    created.expect("the boards and blocks are created");

    let copy = async |of: &str, to: Option<&str>, duplicate_as| {
        let copied = duplicate(&test, of, &user, to, duplicate_as).await;
        let (copy, members) = copied.expect("the board is duplicated");
        assert_eq!(members.len(), 1, "got {members:?}");
        assert_eq!(copy.blocks.len(), 1, "the card: {:?}", copy.blocks);
        let [board] = &copy.containers[..] else {
            panic!("one board: {:?}", copy.containers);
        };
        board.clone()
    };
    let described = |board: &Container| {
        let what = (board.title.clone(), board.is_template);
        (what, board.workspace_id.clone())
    };
    let is = |title: &str, is_template, workspace: &str| {
        ((title.to_owned(), is_template), workspace.to_owned())
    };
    let (as_board, as_template) = (DuplicateAs::Copy, DuplicateAs::Template);

    let board = copy(&boards[0], Some(&workspace), as_board).await;
    assert_eq!(described(&board), is("Roadmap copy", false, &workspace));
    let template = copy(&boards[0], Some(&other_workspace), as_template).await;
    let new_template = "New board template";
    assert_eq!(
        described(&template),
        is(new_template, true, &other_workspace)
    );
    let of_template = copy(&template.id, None, as_template).await;
    assert_eq!(
        described(&of_template),
        is("New board template copy", true, &other_workspace),
        "in the workspace of the template"
    );
    let board = copy(&template.id, None, as_board).await;
    assert_eq!(
        described(&board),
        is(new_template, false, &other_workspace),
        "a board made from a template keeps the title"
    );
    not_found(duplicate(&test, &new_id(), &user, Some(&workspace), as_board).await);
}

/// A board without blocks, or with comments only, is copied as a board without blocks.
#[tokio::test]
async fn duplicate_container_copies_a_board_without_blocks() {
    let (test, workspace, user) = start().await;
    let empty = stored_board(&test, &workspace, &user).await;
    let only_comments = stored_board(&test, &workspace, &user).await;
    let card = insert_new_block(&test, &only_comments, "", &user).await;
    let mut comment = on(
        &card,
        BlockType::Comment,
        new_card(&new_id(), &only_comments),
    );
    test.insert_block(&mut comment, &user).await.unwrap();
    // A comment stored before a comment had to be on a card: on the board itself, the
    // card gone.
    let onto_the_board = format!(
        "UPDATE blocks SET parent_id = NULL WHERE id = '{}'",
        comment.id
    );
    common::execute_raw(&test.database_connection(), &onto_the_board).await;
    test.delete_block(&card, &user).await.unwrap();

    common::works_in(&test, &workspace, &user).await;
    for (board, what) in [(&empty, "empty"), (&only_comments, "comments only")] {
        let copied = duplicate(&test, board, &user, None, DuplicateAs::Copy).await;
        let (copy, members) = copied.expect(what);
        assert_eq!(copy.containers.len(), 1, "{what}: one board");
        assert_ne!(&copy.containers[0].id, board, "{what}: a new identifier");
        assert_eq!(copy.blocks, [], "{what}: no blocks");
        assert_eq!(members.len(), 1, "{what}: the copying user");
        assert_eq!(blocks_of(&test, &copy.containers[0].id).await, [], "{what}");
    }
}

/// A board goes to the trash with all its blocks, listed or not, in whatever order, as one
/// deletion: they come back together when the board is restored.
#[tokio::test]
async fn delete_containers_and_blocks_takes_every_block_of_the_boards_to_the_trash() {
    let (test, workspace, user) = start().await;
    for (what, listed) in [
        ("the parent first", &[0, 1][..]),
        ("the child first", &[1, 0]),
        ("neither of them", &[2]),
    ] {
        let board = stored_board(&test, &workspace, &user).await;
        let parent = insert_new_block(&test, &board, "", &user).await;
        let child = insert_new_block(&test, &board, &parent, &user).await;
        let other = insert_new_block(&test, &board, "", &user).await;
        let all = [&parent, &child, &other];

        let request = DeleteContainersAndBlocks {
            containers: vec![board.clone()],
            blocks: listed.iter().map(|&at| all[at].clone()).collect(),
        };
        let deleted = test.delete_containers_and_blocks(&request, &user).await;
        deleted.unwrap_or_else(|error| panic!("{what}: the request is refused: {error:?}"));
        not_found(test.get_container(&board).await);
        assert_eq!(blocks_of(&test, &board).await, [], "{what}");
        for block in all {
            not_found(test.get_block(block).await);
            let in_trash = test.get_deleted_block(block).await;
            in_trash.unwrap_or_else(|error| panic!("{what}: {block}: {error:?}"));
        }

        test.undelete_container(&board, &user).await.unwrap();
        let back = blocks_of(&test, &board).await;
        assert_eq!(common::sorted_ids(&back), sorted(all), "{what}");
        let on_its_parent = back.iter().find(|block| block.id == child);
        assert_eq!(on_its_parent.expect("the child").parent_id, parent);
    }
}

/// A block in the trash is no block of the board: a request that lists one is refused,
/// and nothing is deleted.
#[tokio::test]
async fn delete_containers_and_blocks_refuses_a_block_that_is_in_the_trash() {
    let (test, workspace, user) = start().await;
    let board = stored_board(&test, &workspace, &user).await;
    let kept = insert_new_block(&test, &board, "", &user).await;
    let deleted = insert_new_block(&test, &board, "", &user).await;
    test.delete_block(&deleted, &user).await.unwrap();

    let request = DeleteContainersAndBlocks {
        containers: vec![board.clone()],
        blocks: vec![kept.clone(), deleted],
    };
    not_found(test.delete_containers_and_blocks(&request, &user).await);
    test.get_container(&board).await.expect("the board stays");
    test.get_block(&kept).await.expect("its block stays");
}

/// The blocks of one request are stored parents first, wherever in the list each appears,
/// so foreign-key parent checks accept a child listed before its parent.
#[tokio::test]
async fn create_containers_and_blocks_accepts_a_block_listed_before_its_parent() {
    let (test, workspace, user) = start().await;
    let [board, card, words, checkbox] = new_ids();
    let block = |id: &str| new_card(id, &board);
    let mut made = ContainersAndBlocks {
        containers: vec![new_board(&board, &workspace, ContainerVisibility::Open)],
        blocks: vec![
            on(&words, BlockType::Attachment, block(&checkbox)),
            on(&card, BlockType::Card, block(&words)),
            block(&card),
        ],
    };
    let created = create(&test, &mut made, Creator::Nobody, &user).await;
    created.expect("children listed before their parents are accepted");
    let order: Vec<&str> = made.blocks.iter().map(|one| one.id.as_str()).collect();
    assert_eq!(order, [&checkbox, &words, &card], "as in the request");

    let stored = blocks_of(&test, &board).await;
    let parents = stored.into_iter().map(|one| (one.id, one.parent_id));
    let mut expected = [
        (card.clone(), String::new()),
        (words.clone(), card),
        (checkbox, words),
    ];
    expected.sort_unstable();
    assert_eq!(parents.collect::<Vec<_>>(), expected, "each on its parent");
}

/// A block may be older than the block it is on: one that was moved there. The copies
/// must be stored parent first all the same.
#[tokio::test]
async fn duplicate_container_copies_a_block_that_is_older_than_its_parent() {
    let (test, workspace, user) = start().await;
    let board = stored_board(&test, &workspace, &user).await;
    let words = insert_new_block(&test, &board, "", &user).await;
    let card = insert_new_block(&test, &board, "", &user).await;
    let onto_the_card = BlockPatch {
        parent_id: Some(card.clone()),
        ..BlockPatch::default()
    };
    let moved = test.patch_block(&words, &onto_the_card, &user).await;
    moved.expect("the text is moved onto the card");
    let source = test.get_blocks(&BlockFilter::container(&board)).await;
    let order: Vec<String> = source.unwrap().into_iter().map(|one| one.id).collect();
    assert_eq!(order, [words, card], "the text before the card it is on");

    common::works_in(&test, &workspace, &user).await;
    let copied = duplicate(&test, &board, &user, None, DuplicateAs::Copy).await;
    let (copy, _) = copied.expect("the board is duplicated");
    let stored = blocks_of(&test, &copy.containers[0].id).await;
    let (cards, on_a_block): (Vec<_>, Vec<_>) =
        stored.iter().partition(|one| one.parent_id.is_empty());
    let ([card], [words]) = (&cards[..], &on_a_block[..]) else {
        panic!("both blocks are copied, one directly on the board: {stored:?}");
    };
    assert_eq!(words.parent_id, card.id, "the text follows its card");
}
