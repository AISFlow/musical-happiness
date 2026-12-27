//! Integration tests for container-scoped file metadata records, retention, and cleanup.

use std::ops::Deref;

use fvoci_model::{Block, BlockPatch, BlockType, Body, BodyChange, FileRecord, new_id};
use fvoci_store::{Store, StoreError, Tenant};
use serde_json::json;

use crate::calls::exact_not_found;
use crate::common::{self, TestStore};
use crate::rows::new_block;

const HOUR: i64 = 3_600_000;

/// The boards of a user, whose files the tests are about.
struct Boards {
    test: TestStore,
    user: String,
    ids: Vec<String>,
}

impl Deref for Boards {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Boards {
    async fn start(count: usize) -> Self {
        let test = common::setup().await;
        let user = common::user(&test, "michael.scott").await;
        let workspace = common::workspace(&test).await;
        let boards = common::create_test_boards(&test, &workspace, &user, count).await;
        let ids = boards.into_iter().map(|board| board.id).collect();
        Self { test, user, ids }
    }

    async fn save(&self, file: &FileRecord) {
        let saved = self.save_file_record(file).await;
        saved.expect("the file is recorded");
    }

    /// Records a new file of the board under the stored name.
    async fn upload(&self, board_id: &str, stored_name: &str) -> FileRecord {
        let file = record_of(self, board_id, stored_name);
        self.save(&file).await;
        file
    }

    /// Asserts that the board finds the file as it was recorded, every member of it.
    async fn finds(&self, file: &FileRecord) {
        let (board_id, name) = (&file.container_id, &file.stored_name);
        let found = self.get_file_record(board_id, name).await;
        assert_eq!(found.expect("found"), *file, "as it was recorded");
    }

    async fn lacks(&self, board_id: &str, stored_name: &str) {
        exact_not_found(self.get_file_record(board_id, stored_name).await);
    }

    async fn insert(&self, block: &mut Block) {
        let inserted = self.insert_block(block, &self.user).await;
        inserted.expect("the block is stored");
    }

    async fn trash_block(&self, block_id: &str) {
        let trashed = self.delete_block(block_id, &self.user).await;
        trashed.expect("the block is trashed");
    }

    async fn restore_block(&self, block_id: &str) {
        let restored = self.undelete_block(block_id, &self.user).await;
        restored.expect("the block is restored");
    }

    async fn trash(&self, board_id: &str) {
        let trashed = self.delete_container(board_id, &self.user).await;
        trashed.expect("the board is trashed");
    }

    async fn restore(&self, board_id: &str) {
        let restored = self.undelete_container(board_id, &self.user).await;
        restored.expect("the board is restored");
    }

    /// Deletes for good what is in the trash.
    async fn purge(&self) {
        let purged = self.purge_trash(self.now_millis() + 60_000).await;
        purged.expect("the trash is purged");
    }

    /// Collects the files that no block has shown since before `before`, and asserts
    /// their stored names.
    async fn collects(&self, before: i64, expected: &[&str], what: &str) {
        let collected = self.collect_unreferenced_files(before).await;
        let collected = collected.expect("collected").into_iter();
        let mut names: Vec<String> = collected.map(|file| file.stored_name).collect();
        names.sort();
        assert_eq!(names, expected, "{what}");
    }
}

/// A file record of the board under the stored name, as an upload makes it.
fn record_of(store: &Store, board_id: &str, stored_name: &str) -> FileRecord {
    FileRecord {
        id: new_id(),
        container_id: board_id.to_owned(),
        stored_name: stored_name.to_owned(),
        created_at: store.now_millis(),
        path: format!("boards/{board_id}/{stored_name}"),
        name: "upload.png".to_owned(),
        extension: ".png".to_owned(),
        size: 7,
        ..FileRecord::default()
    }
}

/// Every member of a file record is stored and read back accurately, through its
/// container and stored name.
#[tokio::test]
async fn file_record_stores_every_member() {
    let test = Boards::start(1).await;
    let board = &test.ids[0];
    let file = FileRecord {
        id: new_id(),
        container_id: board.clone(),
        stored_name: "7abc.png".to_owned(),
        created_at: 1_700_000_000_000,
        path: "boards/20240101/7abc.png".to_owned(),
        name: "picture.png".to_owned(),
        extension: ".png".to_owned(),
        size: 112_233,
        ..FileRecord::default()
    };
    test.save(&file).await;
    test.finds(&file).await;

    // A board has one file under a stored name, and a record has one identifier.
    let same_name = FileRecord {
        id: new_id(),
        name: "another upload.png".to_owned(),
        size: 9,
        ..file.clone()
    };
    let same_id = FileRecord {
        stored_name: "7def.png".to_owned(),
        ..file.clone()
    };
    for (second, what) in [(same_name, "stored name"), (same_id, "identifier")] {
        let refused = test.save_file_record(&second).await;
        let is_duplicate = matches!(
            &refused,
            Err(StoreError::Database(sqlx::Error::Database(refusal)))
                if refusal.is_unique_violation()
        );
        assert!(is_duplicate, "a second of the {what}: {refused:?}");
    }
    test.finds(&file).await;
    test.lacks(board, "7def.png").await;

    // The stored name is compared exactly.
    let missing = test.get_file_record(board, "7ABC.PNG").await;
    let missing = missing.expect_err("another name").to_string();
    assert_eq!(missing, "{file} not found");

    // Text that is not an identifier names no board: nothing is found under it, and
    // nothing is stored under it.
    test.lacks("not-a-board", "7abc.png").await;
    let no_board = FileRecord {
        id: new_id(),
        container_id: "not-a-board".to_owned(),
        ..file.clone()
    };
    let no_id = FileRecord {
        id: "not-an-id".to_owned(),
        stored_name: "7ghi.png".to_owned(),
        ..file
    };
    for (record, id) in [(no_board, "not-a-board"), (no_id, "not-an-id")] {
        let refused = test.save_file_record(&record).await;
        let is_refused = matches!(&refused, Err(StoreError::InvalidId(refused)) if refused == id);
        assert!(is_refused, "{id}: {refused:?}");
    }
}

/// A file record belongs to one board: another board does not find it and may hold a file
/// of its own under the same stored name. Deleting the block that shows a file leaves the
/// records of both boards.
#[tokio::test]
async fn a_file_is_found_through_its_own_board_only() {
    let test = Boards::start(3).await;
    let [own, other, third] = &test.ids[..] else {
        panic!("three boards");
    };
    let name = "7shared.png";
    let own_file = test.upload(own, name).await;
    test.finds(&own_file).await;
    test.lacks(other, name).await;
    test.lacks(third, name).await;

    // The stored name is taken within a board, not across boards.
    let other_file = FileRecord {
        name: "theirs.png".to_owned(),
        ..record_of(&test, other, name)
    };
    test.save(&other_file).await;
    test.finds(&own_file).await;
    test.finds(&other_file).await;
    test.lacks(third, name).await;

    // Deleting the image block of one board leaves both records as they are: nothing
    // marks a file record deleted.
    let mut host_card = new_block(other, "", BlockType::Card);
    test.insert(&mut host_card).await;
    let mut image = attachment(other, &host_card.id, name);
    test.insert(&mut image).await;
    test.trash_block(&image.id).await;
    test.finds(&other_file).await;
    test.finds(&own_file).await;
}

/// A block under the card that shows the file.
fn attachment(board_id: &str, card_id: &str, stored_name: &str) -> Block {
    let fields = json!({ "fileId": stored_name });
    Block {
        fields: serde_json::from_value(fields).expect("an object"),
        ..new_block(board_id, card_id, BlockType::Attachment)
    }
}

/// A file record requires an existing board: saving one for a missing board returns
/// not-found and stores nothing.
#[tokio::test]
async fn a_file_record_for_a_board_that_does_not_exist_is_refused() {
    let test = Boards::start(1).await;
    let (board, no_board, name) = (&test.ids[0], new_id(), "7orphan.png");
    let record = record_of(&test, &no_board, name);
    let refused = test.save_file_record(&record).await;
    let is_refused = matches!(&refused, Err(StoreError::NotFound(what)) if what == "board");
    assert!(is_refused, "{refused:?}");
    test.lacks(&no_board, name).await;
    test.lacks(board, name).await;

    // The same record for a board that exists is stored.
    let record = FileRecord {
        container_id: board.clone(),
        ..record
    };
    test.save(&record).await;
}

/// A file record goes with its board: while the board is in the trash the record is not
/// found, and it comes back, unchanged, when the board is restored. The record of
/// another board stays throughout.
#[tokio::test]
async fn a_file_record_goes_with_its_board_and_comes_back_with_it() {
    let test = Boards::start(2).await;
    let (doomed, other) = (&test.ids[0], &test.ids[1]);
    let first = test.upload(doomed, "7party.png").await;
    let second = test.upload(doomed, "7second.png").await;
    let of_other = test.upload(other, "7party.png").await;
    test.trash(doomed).await;
    test.lacks(doomed, "7party.png").await;
    test.lacks(doomed, "7second.png").await;
    test.finds(&of_other).await;
    test.restore(doomed).await;
    for file in [&first, &second, &of_other] {
        test.finds(file).await;
    }
}

/// A body that says `text` and shows the files.
fn body_showing(text: &str, names: &[&str]) -> Option<Body> {
    let mut content =
        vec![json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})];
    content.extend(names.iter().map(
        |name| json!({"type": crate::image_files::node_kind(name), "attrs": {"fileId": name}}),
    ));
    let body = Body::parse(json!({"type": "doc", "content": content}));
    body.expect("the body may be stored")
}

/// A card whose body shows the files.
fn card_showing(board_id: &str, names: &[&str]) -> Block {
    Block {
        body: body_showing("x", names),
        ..new_block(board_id, "", BlockType::Card)
    }
}

/// A file referenced by an image block or a card's body stays; one that no block shows,
/// live or in the trash, is collected once the grace period has passed since it became
/// unreferenced, and its record goes.
#[tokio::test]
async fn a_file_no_block_shows_is_collected_after_the_grace_period() {
    let test = Boards::start(1).await;
    let board = &test.ids[0];
    let started = test.now_millis();
    let later = started + HOUR;
    for name in ["7image.png", "7body.png", "7block.pdf", "7none.png"] {
        test.upload(board, name).await;
    }
    let mut card = card_showing(board, &["7body.png", "7block.pdf"]);
    test.insert(&mut card).await;
    let mut image = attachment(board, &card.id, "7image.png");
    test.insert(&mut image).await;
    test.collects(started - 1, &[], "within the grace period")
        .await;
    let none = ["7none.png"];
    test.collects(later, &none, "counted from its upload").await;
    test.lacks(board, "7none.png").await;

    // The body no longer shows its file; the version kept of the body before does.
    card.body = None;
    test.insert(&mut card).await;
    // A block in the trash still shows its file: it can come back.
    test.trash_block(&image.id).await;
    let what = "a version of the body can be gone back to with its file";
    test.collects(later, &[], what).await;
    // Once that version is kept no longer, nothing shows the file.
    test.set_body_versions_kept(1);
    card.body = body_showing("x", &[]);
    test.insert(&mut card).await;
    let of_body = ["7block.pdf", "7body.png"];
    test.collects(later, &of_body, "no version").await;

    // Once the image is gone for good, so is what it showed.
    test.purge().await;
    test.collects(started - 1, &[], "counted anew").await;
    test.collects(later, &["7image.png"], "gone for good").await;
}

/// A block that comes back from the trash shows its files again, and an unreferenced file
/// of a restored board is counted from the restoring time, not from its upload.
#[tokio::test]
async fn a_restored_block_or_board_shows_its_files_again() {
    let test = Boards::start(1).await;
    let board = &test.ids[0];
    let old = FileRecord {
        created_at: 1,
        ..record_of(&test, board, "7old.png")
    };
    test.save(&old).await;
    let shown = ["7shown.png", "7shown.pdf"];
    for name in shown {
        test.upload(board, name).await;
    }
    let mut card = card_showing(board, &shown);
    test.insert(&mut card).await;
    test.trash_block(&card.id).await;
    test.restore_block(&card.id).await;
    test.trash(board).await;
    let restored_at = test.now_millis();
    test.restore(board).await;
    test.collects(restored_at - 1, &[], "counted from the restoring")
        .await;
    let later = test.now_millis() + HOUR;
    let what = "the card that came back shows its files";
    test.collects(later, &["7old.png"], what).await;
}

/// A patch of a comment's title that sets its body to the text, or keeps the body.
pub(crate) fn title_and_body(body: Option<&str>) -> BlockPatch {
    let body = body.map_or(BodyChange::Keep, |words| body_patch(words, &[]).body);
    BlockPatch {
        title: Some("title".to_owned()),
        body,
        ..BlockPatch::default()
    }
}

/// A patch that writes a body saying `words` and showing `names`.
fn body_patch(words: &str, names: &[&str]) -> BlockPatch {
    BlockPatch {
        body: BodyChange::Set(body_showing(words, names).expect("a body")),
        ..BlockPatch::default()
    }
}

/// A board with the files `7first.png` and `7second.png`, and a comment on a card of it,
/// posted by `author`, whose body says `v1` and shows the first file.
pub(crate) async fn posted_comment(store: &Store, author: &str) -> Block {
    let workspace_id = common::workspace(store).await;
    let boards = common::create_test_boards(store, &workspace_id, author, 1).await;
    let board_id = &boards[0].id;
    for name in ["7first.png", "7second.png"] {
        let file = record_of(store, board_id, name);
        let saved = store.save_file_record(&file).await;
        saved.expect("a file of the board is stored");
    }
    let card = card_showing(board_id, &[]);
    let mut comment = Block {
        body: body_showing("v1", &["7first.png"]),
        ..new_block(board_id, &card.id, BlockType::Comment)
    };
    common::insert_blocks(store, &mut [card], author).await;
    common::insert_blocks(store, std::slice::from_mut(&mut comment), author).await;
    store.get_block(&comment.id).await.expect("the comment")
}

impl Boards {
    /// Asserts the versions of a comment, and the texts of them.
    async fn versions(&self, comment_id: &str, expected: &[(i64, &str)], what: &str) {
        let versions = self.get_comment_versions(comment_id).await;
        let versions = versions.expect("the versions are read").into_iter();
        let versions = versions.map(|version| {
            let text = version.body.map_or_default(|body| body.text());
            (version.version, text)
        });
        let versions: Vec<(i64, String)> = versions.collect();
        let versions: Vec<(i64, &str)> = versions
            .iter()
            .map(|(version, text)| (*version, text.as_str()))
            .collect();
        assert_eq!(versions, expected, "{what}");
    }

    async fn patch(&self, block_id: &str, patch: &BlockPatch, user_id: &str) {
        let patched = self.patch_block(block_id, patch, user_id).await;
        patched.expect("the comment is changed");
    }
}

/// Each change of a comment's body keeps what it said before, with who wrote it and when,
/// up to the set number of versions (the first and the newest). The files of the kept
/// versions stay, and the versions go with the comment when it is gone for good, not
/// while it is in the trash.
#[tokio::test]
async fn a_changed_comment_keeps_what_it_said_before() {
    let test = Boards::start(0).await;
    let author = &test.user;
    let editor = &common::user(&test, "kelly.kapoor").await;
    let posted = posted_comment(&test, author).await;
    let id = &posted.id;
    assert_eq!(posted.edited_at, 0, "never changed");
    test.versions(id, &[], "none yet").await;
    test.patch(id, &title_and_body(None), author).await;
    test.versions(id, &[], "none of the title alone").await;

    test.patch(id, &title_and_body(Some("v2")), editor).await;
    let changed = test.get_block(id).await.expect("the comment");
    assert_eq!(changed.edited_at, changed.updated_at, "with its body");
    let versions = test.get_comment_versions(id).await.expect("the versions");
    let [first] = &versions[..] else {
        panic!("one version: {versions:?}");
    };
    let as_posted = (1, author, posted.created_at);
    let kept = (first.version, &first.written_by, first.written_at);
    assert_eq!(kept, as_posted, "the text it was posted with");
    // A body that stays makes none either.
    test.patch(id, &title_and_body(Some("v2")), editor).await;
    test.versions(id, &[(1, "v1")], "the same body").await;

    // The first version shows its file: it stays while the version is kept.
    let later = test.now_millis() + HOUR;
    test.collects(later, &["7second.png"], "never shown").await;

    // With three kept, the first and the two newest stay.
    test.set_comment_versions_kept(3);
    for words in ["v3", "v4", "v5", "v6"] {
        test.patch(id, &title_and_body(Some(words)), editor).await;
    }
    let three = [(1, "v1"), (4, "v4"), (5, "v5")];
    test.versions(id, &three, "the body has v6").await;
    let versions = test.get_comment_versions(id).await.expect("the versions");
    assert_eq!(versions[1].written_by, *editor, "who changed it to v4");

    // In the trash the versions stay, and back from it too.
    test.trash_block(id).await;
    test.versions(id, &three, "in the trash").await;
    test.restore_block(id).await;
    test.versions(id, &three, "back from the trash").await;
    test.collects(later, &[], "the first is kept").await;

    // Gone for good, the versions go, and so does what only they showed.
    test.trash_block(id).await;
    test.purge().await;
    test.versions(id, &[], "gone for good").await;
    test.collects(later, &["7first.png"], "of a version gone")
        .await;
}

/// With one comment version kept, only the first stays, and the file of a version that
/// goes is collected once its grace window passes.
#[tokio::test]
async fn pruning_comment_versions_releases_files_shown_only_in_dropped_versions() {
    let test = Boards::start(0).await;
    let author = &test.user;
    let id = &posted_comment(&test, author).await.id;
    let later = test.now_millis() + HOUR;
    let with_file = body_patch("v2", &["7second.png"]);
    test.patch(id, &with_file, author).await;
    test.patch(id, &body_patch("v3", &[]), author).await;
    test.collects(later, &[], "the versions are kept").await;
    test.set_comment_versions_kept(1);
    test.patch(id, &body_patch("v4", &[]), author).await;
    test.versions(id, &[(1, "v1")], "only the first").await;
    test.collects(later, &["7second.png"], "of a version that went")
        .await;
}

/// The organization the keys of a board's files begin with is that of the board's
/// workspace; a board the handle does not reach has none (PostgreSQL: another
/// organization's).
#[tokio::test]
async fn a_boards_files_are_of_its_workspaces_organization() {
    let test = Boards::start(1).await;
    let ours = test.org_of_container(&test.ids[0]).await;
    assert_eq!(ours.expect("found"), test.org_id);
    exact_not_found(test.org_of_container(&new_id()).await);

    let unset = test.scoped(Tenant::Unset);
    let (org, workspace) = common::organization(&unset, "the other").await;
    let theirs = test.for_org(&org).expect("an identifier");
    let user = common::user(&theirs, "theirs").await;
    let boards = common::create_test_boards(&theirs, &workspace, &user, 1).await;
    let board = &boards[0].id;
    let found = theirs.org_of_container(board).await;
    assert_eq!(found.expect("found"), org, "theirs by their handle");
    exact_not_found(test.org_of_container(board).await);
}
