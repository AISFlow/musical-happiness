//! Integration tests for block storage, patching, deletion, trash restoration, subtree
//! queries, pagination, concurrent writers, and property validation.
//!
//! Every user, workspace, board, and block uses a generated UUID identifier, and
//! referenced parents and boards are stored first. Deleted blocks move to the trash
//! tables rather than keeping a full per-edit history.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fvoci_model::{
    BLOCK_FIELDS_MAX_CHARS, BLOCK_TITLE_MAX_CHARS, BODY_VERSION, Block, BlockError, BlockPatch,
    BlockPatchBatch, BlockType, Body, BodyChange, CardPreview, ContainersAndBlocksError,
    FileRecord, JsonMap, new_id,
};
use fvoci_store::testing::time_sql;
use fvoci_store::{BlockFilter, DeletedBlock, Paging, Previews, Store, StoreError};
use serde_json::{Value, json};
use tokio::sync::Barrier;
use tokio::task::JoinSet;

use crate::calls::{not_found, read};
use crate::common::{self, TestStore};
use crate::rows::users;

mod edges;
mod races;
mod trash;
mod writes;

/// Five sample blocks of varying types used by pagination and filter tests.
const TYPED_SAMPLE: [(&str, &str, &str); 5] = [
    ("block1", "", "card"),
    ("block2", "block1", "card"),
    ("block3", "block1", "card"),
    ("block4", "block1", "attachment"),
    ("block5", "block2", "card"),
];

/// What has to exist before a block does: a user to write it and a board to hold it,
/// which in turn is a workspace's.
#[expect(
    clippy::struct_field_names,
    reason = "the members are identifiers, named like the variables that hold them"
)]
pub(crate) struct Fixture {
    pub(crate) user_id: String,
    pub(crate) workspace_id: String,
    pub(crate) board_id: String,
}

/// Stores a user, a workspace and a board of that workspace.
pub(crate) async fn fixture(store: &Store) -> Fixture {
    let user_id = common::user(store, "test-user").await;
    let workspace_id = common::workspace(store).await;
    let board_id = another_board(store, &workspace_id, &user_id).await;
    Fixture {
        user_id,
        workspace_id,
        board_id,
    }
}

/// Stores one more board of a workspace and returns its identifier.
pub(crate) async fn another_board(store: &Store, workspace_id: &str, user_id: &str) -> String {
    let mut boards = common::create_test_boards(store, workspace_id, user_id, 1).await;
    boards.remove(0).id
}

/// A store of its own with what [`fixture`] stores: what is written here is written by
/// `user` on `board`, unless a test says otherwise.
struct Started {
    test: TestStore,
    user: String,
    workspace: String,
    board: String,
}

impl std::ops::Deref for Started {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

async fn start() -> Started {
    let test = common::setup().await;
    let fixture = fixture(&test).await;
    Started {
        test,
        user: fixture.user_id,
        workspace: fixture.workspace_id,
        board: fixture.board_id,
    }
}

impl Started {
    /// A new block of the board.
    fn new_block(&self) -> Block {
        block(&new_id(), &self.board)
    }

    /// A new card of the board with the body.
    fn card(&self, body: Value) -> Block {
        Block {
            block_type: BlockType::Card,
            body: Body::parse(body).expect("the body is allowed"),
            ..self.new_block()
        }
    }

    async fn insert(&self, block: Block) -> Block {
        self.insert_by(&self.user, block).await
    }

    async fn insert_by(&self, user_id: &str, mut block: Block) -> Block {
        let inserted = self.insert_block(&mut block, user_id).await;
        inserted.expect("the block is inserted");
        block
    }

    /// Stores blocks as [`named_blocks`] makes them.
    async fn insert_named(&self, specs: &[(&str, &str, &str)]) -> Vec<Block> {
        let mut blocks = named_blocks(&self.board, specs);
        common::insert_blocks(self, &mut blocks, &self.user).await;
        blocks
    }

    /// The refusal of a block that is not to be written.
    async fn refused(&self, mut block: Block) -> StoreError {
        let written = self.insert_block(&mut block, &self.user).await;
        written.expect_err("the block is refused")
    }

    /// Patches a block as the user, and reads it back.
    async fn patch(&self, block_id: &str, patch: BlockPatch, user_id: &str) -> Block {
        let patched = self.patch_block(block_id, &patch, user_id).await;
        patched.expect("the block is patched");
        existing_block(self, block_id).await
    }

    async fn delete(&self, block_id: &str) {
        let deleted = self.delete_block(block_id, &self.user).await;
        deleted.expect("the block is deleted");
    }

    async fn undelete(&self, block_id: &str) -> Block {
        let restored = self.undelete_block(block_id, &self.user).await;
        restored.expect("the block is restored")
    }

    /// The blocks of the board.
    async fn blocks(&self) -> Vec<Block> {
        board_blocks(self, &self.board).await
    }

    /// The titles of the blocks that the filter finds, in the order they come.
    async fn found(&self, filter: BlockFilter) -> Vec<String> {
        let blocks = self.get_blocks(&filter).await.expect("the query runs");
        blocks.into_iter().map(|block| block.title).collect()
    }
}

/// A block with the given identifier and board and nothing else.
/// Every insert overwrites `modified_by`, so it is only set when a test checks it.
pub(crate) fn block(id: &str, board_id: &str) -> Block {
    Block {
        id: id.to_owned(),
        container_id: board_id.to_owned(),
        ..Block::default()
    }
}

/// Blocks of a board with new identifiers, from the name, the parent's name and the type
/// of each. A parent comes before its children; the empty name means no parent.
///
/// The name of a block is its title, and [`id_of`] finds its identifier by it.
pub(crate) fn named_blocks(board_id: &str, specs: &[(&str, &str, &str)]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::with_capacity(specs.len());
    for &(name, parent, block_type) in specs {
        let parent_id = if parent.is_empty() {
            String::new()
        } else {
            id_of(&blocks, parent).to_owned()
        };
        blocks.push(Block {
            parent_id,
            block_type: block_type.parse().expect("known block type"),
            title: name.to_owned(),
            ..block(&new_id(), board_id)
        });
    }
    blocks
}

/// The block that [`named_blocks`] made under the given name.
#[track_caller]
fn block_named<'a>(blocks: &'a [Block], name: &str) -> &'a Block {
    let mut blocks = blocks.iter();
    let named = blocks.find(|block| block.title == name);
    named.unwrap_or_else(|| panic!("no block is named {name}"))
}

/// The identifier of the block that [`named_blocks`] made under the given name.
#[track_caller]
pub(crate) fn id_of<'a>(blocks: &'a [Block], name: &str) -> &'a str {
    &block_named(blocks, name).id
}

/// The titles of the blocks, in the order they came.
fn names(blocks: &[Block]) -> Vec<&str> {
    blocks.iter().map(|block| block.title.as_str()).collect()
}

/// The names of blocks that [`named_blocks`] made, sorted.
pub(crate) fn sorted_names(blocks: &[Block]) -> Vec<&str> {
    let mut names = names(blocks);
    names.sort_unstable();
    names
}

/// The fields of a block, from a JSON object literal.
pub(crate) fn fields(object: Value) -> JsonMap {
    serde_json::from_value(object).expect("the literal is a JSON object")
}

/// A patch that sets the title.
pub(crate) fn title_patch(title: &str) -> BlockPatch {
    BlockPatch {
        title: Some(title.to_owned()),
        ..BlockPatch::default()
    }
}

/// Owned strings from string slices: a list of identifiers, or of field names.
fn strings<const N: usize>(strings: [&str; N]) -> Vec<String> {
    strings.into_iter().map(str::to_owned).collect()
}

pub(crate) fn now_millis() -> i64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH);
    let millis = since_epoch.expect("the clock is past 1970").as_millis();
    i64::try_from(millis).expect("the time fits 64 bits")
}

/// Asserts that a time is the current one, to a second.
#[track_caller]
fn assert_is_now(actual: i64, what: &str) {
    let now = now_millis();
    assert!((actual - now).abs() <= 1000, "{what} at {now}: {actual}");
}

/// Asserts that a write was refused because nothing has the identifier.
#[track_caller]
fn assert_not_found(error: &StoreError) {
    let not_found = matches!(error, StoreError::NotFound(_));
    assert!(not_found, "expected a not-found error, got {error:?}");
}

/// Asserts that a block was refused for what it is.
#[track_caller]
fn assert_invalid_block(error: &StoreError, expected: &BlockError) {
    assert!(
        matches!(error, StoreError::InvalidBlock { source, .. } if source == expected),
        "expected the validation error {expected:?}, got {error:?}"
    );
}

/// The blocks of a board.
pub(crate) async fn board_blocks(store: &Store, board_id: &str) -> Vec<Block> {
    let blocks = store.get_blocks(&BlockFilter::container(board_id)).await;
    blocks.expect("the blocks of a board are read")
}

/// The block, which has to exist.
pub(crate) async fn existing_block(store: &Store, block_id: &str) -> Block {
    let block = store.get_block(block_id).await;
    block.unwrap_or_else(|error| panic!("block {block_id} should exist: {error:?}"))
}

/// Asserts that there is no such block.
pub(crate) async fn assert_no_block(store: &Store, block_id: &str) {
    match store.get_block(block_id).await {
        Ok(block) => panic!("block {block_id} should not exist, got {block:?}"),
        Err(error) => assert_not_found(&error),
    }
}

/// The block as the trash has it, where it has to be.
pub(crate) async fn block_in_trash(store: &Store, block_id: &str) -> DeletedBlock {
    let deleted = store.get_deleted_block(block_id).await;
    deleted.unwrap_or_else(|error| panic!("block {block_id} should be in the trash: {error:?}"))
}

/// Asserts that no block of the identifier is in the trash.
async fn assert_not_in_trash(store: &Store, block_id: &str) {
    match store.get_deleted_block(block_id).await {
        Ok(deleted) => panic!("block {block_id} should not be in the trash, got {deleted:?}"),
        Err(error) => assert_not_found(&error),
    }
}

/// Asserts that there is nothing to restore under the identifier.
async fn assert_undelete_finds_nothing(store: &Store, block_id: &str, user_id: &str) {
    match store.undelete_block(block_id, user_id).await {
        Ok(block) => panic!("block {block_id:?} should not be restored, got {block:?}"),
        Err(error) => assert_not_found(&error),
    }
}

/// A block is refused for what is wrong with it, whether it is new or exists, and
/// changes nothing. A new one names who inserted it, and an update who changed it.
#[tokio::test]
async fn insert_block() {
    let test = start().await;
    let [one, two, three] = users(&test, ["user-1", "user-2", "user-3"]).await;
    let old = Block {
        title: "Old Title".to_owned(),
        ..test.new_block()
    };
    let old = test.insert_by(&one, old).await;
    assert_eq!(old.created_by, one, "the creator is the inserting user");

    let too_long = "A".repeat(BLOCK_TITLE_MAX_CHARS + 1);
    let part = Value::String("1".repeat(BLOCK_FIELDS_MAX_CHARS / 4));
    let too_large = json!({ "one": part, "two": part, "three": part, "four": part });
    for id in [new_id(), old.id.clone()] {
        let of_no_board = block(&id, "");
        let mut long_title = block(&id, &test.board);
        long_title.title.clone_from(&too_long);
        let mut large_fields = block(&id, &test.board);
        large_fields.fields = fields(too_large.clone());
        for (refused, why) in [
            (of_no_board, BlockError::EmptyContainerId),
            (long_title, BlockError::TitleSizeLimitExceeded),
            (large_fields, BlockError::FieldsSizeLimitExceeded),
        ] {
            assert_invalid_block(&test.refused(refused).await, &why);
        }
    }
    let error = test.refused(block("", &test.board)).await;
    assert!(
        matches!(&error, StoreError::InvalidId(refused) if refused.is_empty()),
        "the empty text is no identifier: {error:?}"
    );
    assert_eq!(
        test.blocks().await,
        std::slice::from_ref(&old),
        "nothing changed"
    );

    let new = Block {
        created_by: three.clone(),
        title: "New Title".to_owned(),
        ..block(&old.id, &test.board)
    };
    let new = test.insert_by(&two, new).await;
    assert_eq!(new.created_by, three, "as given, what is written is not");
    let stored = existing_block(&test, &old.id).await;
    assert_eq!(
        (&stored.created_by, &stored.modified_by, &*stored.title),
        (&one, &two, "New Title"),
        "an update changes the title and not the stored creator"
    );
}

/// A block that names another creator and modifier and other times is stored with the
/// inserting user's and the current ones. No block is under any other identifier.
#[tokio::test]
async fn a_block_is_stored_with_who_wrote_it_and_when() {
    let test = start().await;
    let [five, six] = users(&test, ["user-5", "user-6"]).await;
    let given = Block {
        title: "Old Title".to_owned(),
        // `1990-01-01T01:00:00Z` and a day later.
        created_at: 631_155_600_000,
        updated_at: 631_242_000_000,
        created_by: five,
        modified_by: six,
        ..test.new_block()
    };
    let given = test.insert(given).await;
    let stored = existing_block(&test, &given.id).await;
    assert_eq!((&stored.id, &stored.container_id), (&given.id, &test.board));
    let by = (&stored.created_by, &stored.modified_by);
    assert_eq!(by, (&test.user, &test.user), "the inserting user");
    assert_is_now(stored.created_at, "create time");
    assert_is_now(stored.updated_at, "update time");
    // The argument has the times that were stored, not the ones given.
    assert_eq!(given.created_at, stored.created_at);
    assert_eq!(given.updated_at, stored.updated_at);

    for missing in [new_id().as_str(), "non-existing-id", ""] {
        assert_no_block(&test, missing).await;
    }
}

/// A batch with an invalid block stores none of its blocks.
#[tokio::test]
async fn insert_blocks() {
    let test = start().await;
    let mut batch = [test.new_block(), block(&new_id(), "")];
    let refused = test.insert_blocks(&mut batch, &test.user).await;
    let error = refused.expect_err("a batch with an invalid block");
    assert_invalid_block(&error, &BlockError::EmptyContainerId);
    assert_eq!(test.blocks().await, [], "none was inserted");
}

/// Patching a block: the title, and fields that are set and removed among the others.
#[tokio::test]
async fn patch_block() {
    let test = start().await;
    let [other] = users(&test, ["user-2"]).await;
    let block = Block {
        title: "oldTitle".to_owned(),
        fields: fields(json!({ "test": "test value", "test2": "test value 2" })),
        ..test.new_block()
    };
    let block = test.insert(block).await;
    for missing in [new_id().as_str(), "invalid-block-id"] {
        let patch = title_patch("no");
        let patched = test.patch_block(missing, &patch, &test.user).await;
        let error = patched.expect_err("there is no such block");
        assert_not_found(&error);
        assert!(error.is_not_found(), "counts as not found: {error:?}");
    }
    assert_eq!(
        test.blocks().await,
        std::slice::from_ref(&block),
        "nothing changed"
    );

    let set = BlockPatch {
        updated_fields: fields(json!({ "test": "new test value", "test3": "new value" })),
        ..BlockPatch::default()
    };
    let remove = BlockPatch {
        deleted_fields: strings(["test", "test3", "test100"]),
        ..BlockPatch::default()
    };
    let as_it_was = json!({ "test": "test value", "test2": "test value 2" });
    let as_set = json!({ "test": "new test value", "test2": "test value 2", "test3": "new value" });
    for (patch, expected) in [
        (title_patch("New title"), as_it_was),
        (set, as_set),
        (remove, json!({ "test2": "test value 2" })),
    ] {
        let patched = test.patch(&block.id, patch, &other).await;
        assert_eq!(patched.modified_by, other, "the patching user");
        assert_eq!(patched.title, "New title");
        let mut left = patched.fields;
        left.remove("order").expect("the store gives it a place");
        assert_eq!(left, fields(expected));
    }
}

/// A block's `updated_at` moves on with every change, even when the clock has not: a
/// patch made against the time a block was read at must see every change after it.
#[tokio::test]
async fn updated_at_moves_on_with_every_change() {
    let test = start().await;
    let block = test.insert(test.new_block()).await;
    // A time an hour ahead of the clock, as a block written by a clock that ran fast.
    let ahead = block.updated_at + 3_600_000;
    let set = time_sql(ahead);
    let set = format!(
        "UPDATE blocks SET updated_at = {set} WHERE id = '{}'",
        block.id
    );
    common::execute_raw(&test.database_connection(), &set).await;
    for (title, expected) in [("once", ahead + 1), ("twice", ahead + 2)] {
        let patched = test.patch(&block.id, title_patch(title), &test.user);
        assert_eq!(patched.await.updated_at, expected, "{title}");
    }
}

/// The store keeps beside a body the version of the allowlist it was checked against
/// and its words for searching, and clears both with the body.
#[tokio::test]
async fn a_body_is_stored_with_its_version_and_text() {
    let test = start().await;
    let card = test.card(json!({"type": "doc", "content": [
        {"type": "heading", "attrs": {"level": 1}, "content": [{"type": "text", "text": "Plan"}]},
        {"type": "paragraph", "content": [
            {"type": "text", "text": "x is "}, {"type": "inlineMath", "attrs": {"latex": "a^2"}},
        ]},
        {"type": "blockMath", "attrs": {"latex": "b"}},
    ]}));
    let card = test.insert(card).await;
    let derived = "SELECT COALESCE(CAST(body_version AS TEXT), '-') || '|' || \
                   COALESCE(body_text, '-') FROM blocks";
    let expected = format!("{BODY_VERSION}|Plan\nx is a^2\nb");
    assert_eq!(read(&test, derived).await, [expected]);
    let clear = BlockPatch {
        body: BodyChange::Clear,
        ..BlockPatch::default()
    };
    test.patch(&card.id, clear, &test.user).await;
    assert_eq!(read(&test, derived).await, ["-|-"]);
}

/// A list asked for previews reads the beginning of a card's plain text, 201 characters
/// of it, so that a letter and its accent that the 200 units of a preview would split are
/// left out together.
#[tokio::test]
async fn a_preview_reads_one_character_past_its_length() {
    let test = start().await;
    let opening = "a".repeat(199);
    let written = format!("{opening}e\u{301} and more");
    let card = test.card(json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": written}]},
    ]}));
    test.insert(card).await;

    let cards = BlockFilter::container(&test.board);
    let listed = test.get_listed_blocks(&cards, Previews::With).await;
    let listed = listed.expect("the cards are listed");
    assert_eq!(listed.len(), 1);
    let preview = listed[0].preview.as_ref().expect("a preview");
    assert_eq!(preview.text, format!("{opening}e\u{301}"), "201 characters");
    let shown = CardPreview::new(String::new(), &preview.text).text;
    assert_eq!(shown, opening, "the accented letter is left out whole");
}

/// One block read as a list reads it (`get_listed_block`) is the one the list gives:
/// without its body, with the summary and the preview the store worked out of the body
/// when it was written, which are the body's own; no such block is not found.
#[tokio::test]
async fn one_block_is_read_as_the_list_reads_it() {
    let test = start().await;
    let task = |checked: bool, words: &str| {
        json!({"type": "taskItem", "attrs": {"checked": checked}, "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": words}]},
        ]})
    };
    let image = save_file(&test, &test.board, "picture.png").await;
    let image = image.stored_name;
    let card = test.card(json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "가나다😀 ".repeat(60)}]},
        {"type": "image", "attrs": {"fileId": image}},
        {"type": "taskList", "content": [task(true, "one"), task(false, "two")]},
    ]}));
    let body = card.body.clone().expect("a body");
    let card = test.insert(card).await;

    let one = test.get_listed_block(&card.id).await.expect("read");
    let cards = BlockFilter::container(&test.board);
    let listed = test.get_listed_blocks(&cards, Previews::With).await;
    assert_eq!(
        listed.unwrap(),
        std::slice::from_ref(&one),
        "as the list reads it"
    );
    assert_eq!(one.block.body, None, "without its body");
    assert_eq!(one.summary, body.summary(), "the body's own summary");
    let preview = one.preview.as_ref().expect("a preview");
    assert_eq!(preview.first_image.as_ref(), Some(&image));
    let shown = CardPreview::new(image.clone(), &preview.text);
    assert_eq!(shown, CardPreview::of(&body), "the body's own preview");
    not_found(test.get_listed_block(&new_id()).await);
}

/// A batch patches blocks of several boards, all or none of them. More identifiers than
/// patches are refused; patches past the last identifier are ignored.
#[tokio::test]
async fn patch_blocks() {
    let test = start().await;
    let other_board = another_board(&test, &test.workspace, &test.user).await;
    let first = test.insert(test.new_block()).await.id;
    let second = test.insert(block(&new_id(), &other_board)).await.id;
    let patch = async |block_ids: &[&str], titles: &[&str]| {
        let batch = BlockPatchBatch {
            block_ids: block_ids.iter().map(|&id| id.to_owned()).collect(),
            block_patches: titles.iter().map(|title| title_patch(title)).collect(),
        };
        test.patch_blocks(&batch, &test.user).await
    };
    let both = async || {
        let first = existing_block(&test, &first).await;
        [first, existing_block(&test, &second).await]
    };
    let patched = patch(&[&first, &second], &["one", "two"]).await;
    patched.expect("both blocks are patched");
    let before = both().await;
    assert_eq!(names(&before), ["one", "two"]);

    let missing = patch(&[&first, &new_id()], &["no", "no"]).await;
    assert_not_found(&missing.expect_err("one of the two is missing"));
    let too_few = patch(&[&first, &second], &["no"]).await;
    let mismatch = ContainersAndBlocksError::BlockIdsAndPatchesMismatch;
    assert!(
        matches!(&too_few, Err(StoreError::InvalidContainersAndBlocks(why)) if *why == mismatch),
        "the second identifier has no patch: {too_few:?}"
    );
    assert_eq!(both().await, before, "modifier and time included");

    let surplus = patch(&[&first], &["patched", "ignored"]).await;
    surplus.expect("surplus patches are ignored");
    assert_eq!(names(&both().await), ["patched", "two"]);
}

/// Deleting a block puts it in the trash, once, under who deleted it; a block that does
/// not exist is deleted without a word and nothing is written. It is restored as often as
/// it is deleted, and not when it is not.
#[tokio::test]
async fn delete_and_undelete_block() {
    let test = start().await;
    let cards = [
        ("block1", "", "card"),
        ("block2", "", "card"),
        ("block3", "", "card"),
    ];
    let cards = test.insert_named(&cards).await;
    let block1 = id_of(&cards, "block1");
    let before = test.blocks().await;
    let missing = new_id();
    test.delete(&missing).await;
    assert_not_in_trash(&test, &missing).await;
    assert_eq!(test.blocks().await, before, "modifier and time included");

    test.delete(block1).await;
    assert_no_block(&test, block1).await;
    let deleted = block_in_trash(&test, block1).await;
    assert_eq!(deleted.deleted_by, test.user, "who deleted the block");
    assert_eq!(sorted_names(&test.blocks().await), ["block2", "block3"]);
    for again in [block1, block1, &missing] {
        test.delete(again).await;
        assert_eq!(block_in_trash(&test, block1).await, deleted);
    }

    test.undelete(block1).await;
    test.delete(block1).await;
    assert_no_block(&test, block1).await;
    test.undelete(block1).await;
    let restored = existing_block(&test, block1).await;
    assert_undelete_finds_nothing(&test, block1, &test.user).await;
    assert_undelete_finds_nothing(&test, &missing, &test.user).await;
    assert_eq!(existing_block(&test, block1).await, restored);
    assert_no_block(&test, &missing).await;
}

/// Stores the record of a file that a board has under the given stored name, and
/// returns it.
async fn save_file(store: &Store, board_id: &str, stored_name: &str) -> FileRecord {
    let file_record = FileRecord {
        id: new_id(),
        container_id: board_id.to_owned(),
        stored_name: stored_name.to_owned(),
        name: format!("uploaded as {stored_name}"),
        size: 1,
        path: format!("{board_id}/{stored_name}"),
        created_at: now_millis(),
        ..FileRecord::default()
    };
    let saved = store.save_file_record(&file_record).await;
    saved.expect("the record of a file is stored");
    file_record
}

/// A card with what is on it, down to the third level below it, and a second card with
/// one text block, which no deletion of the first card may touch: the name of each
/// block, the name of its parent and its type.
const CARD_TREE: [(&str, &str, &str); 7] = [
    ("card", "", "card"),
    ("text", "card", "card"),
    ("comment", "card", "comment"),
    ("below", "text", "card"),
    ("deepest", "below", "attachment"),
    ("other card", "", "card"),
    ("other text", "other card", "attachment"),
];

/// The blocks of [`CARD_TREE`] that are the first card and everything below it, and the
/// others.
const CARD_AND_BELOW: [&str; 5] = ["card", "text", "comment", "below", "deepest"];
const THE_OTHERS: [&str; 2] = ["other card", "other text"];

/// Asserts that the named blocks of a tree exist again as they were stored, parents and
/// `modified_by` included, with `updated_at` at `restored_at`, and none in the trash.
async fn assert_restored(store: &Store, tree: &[Block], restored: &[&str], restored_at: i64) {
    for name in restored {
        let expected = Block {
            updated_at: restored_at,
            ..block_named(tree, name).clone()
        };
        let stored = existing_block(store, &expected.id).await;
        assert_eq!(stored, expected, "{name} is back, with its last editor");
        assert_not_in_trash(store, &expected.id).await;
    }
}

/// The blocks of a tree that are in the trash under the given names, as the trash has
/// them.
async fn trash_of(store: &Store, tree: &[Block], deleted: &[&str]) -> Vec<DeletedBlock> {
    let mut in_trash = Vec::with_capacity(deleted.len());
    for name in deleted {
        in_trash.push(block_in_trash(store, id_of(tree, name)).await);
    }
    in_trash
}

/// How many times each race below is run.
pub(crate) const RACE_ROUNDS: usize = 40;

/// How many calls compete in a round of a race below.
const RACERS: usize = 4;
