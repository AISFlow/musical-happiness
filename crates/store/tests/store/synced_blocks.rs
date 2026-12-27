//! Store tests for synced blocks (`synced_blocks` and `synced_block_usages`): CRUD and
//! optimistic version conflict, which blocks embed one following their bodies, the trash
//! of the container that owns one and of a block that embeds one, the per-workspace cap,
//! and the DB triggers refusing a diary as source or host and a host of another
//! workspace; and what a copied board's action buttons act on.

use std::ops::Deref;

use fvoci_model::synced_block::{SYNCED_BLOCKS_PER_CREATOR, SYNCED_BLOCKS_PER_WORKSPACE};
use fvoci_model::{
    Block, BlockError, BlockPatch, BlockType, Body, BodyChange, Container, ContainerKind,
    ContainerVisibility, DiaryMaking, DuplicateAs, FileRecord, Workspace, WorkspaceRole, new_id,
};
use fvoci_store::synced_blocks::{
    CreateSyncedBlockOutcome, NewSyncedBlock, StoredSyncedBlock, UpdateSyncedBlockOutcome,
};
use fvoci_store::{CopyChanges, CopyTitles, Store, StoreError};
use serde_json::{Value, json};

use crate::calls::{read, run};
use crate::common::{self, TestStore};
use crate::rows::new_block;

/// A body of this content.
fn body_of(content: &Value) -> Body {
    Body::from_stored(json!({"type": "doc", "content": content}))
}

fn paragraph(text: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
}

pub(crate) fn doc_body(text: &str) -> Body {
    body_of(&json!([paragraph(text)]))
}

/// A body that embeds the synced block `id` below a line of text.
pub(crate) fn embedding(id: &str) -> Body {
    body_of(&json!([paragraph("Above"), {"type": "syncedBlock", "attrs": {"id": id}}]))
}

/// Asserts that a trigger of the schema refuses the statement.
async fn refused_by_a_trigger(store: &Store, statement: &str) {
    let refused = store.execute_unchecked(statement).await;
    let Err(StoreError::Database(error)) = &refused else {
        panic!("refused by the database: {statement}: {refused:?}");
    };
    let is_by_trigger = error
        .as_database_error()
        .is_some_and(|error| error.code().as_deref() == Some("23001"));
    assert!(is_by_trigger, "{statement}: {error}");
}

pub(crate) async fn make_container_and_block(
    store: &Store,
    workspace_id: &str,
    kind: ContainerKind,
    block_type: BlockType,
    user_id: &str,
) -> (Container, Block) {
    let mut container = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind,
        title: format!("{kind:?} container"),
        ..Container::default()
    };
    let created = store.insert_container_with_admin(&mut container, user_id);
    created.await.expect("container created");
    let mut block = [new_block(&container.id, "", block_type)];
    common::insert_blocks(store, &mut block, user_id).await;
    let [block] = block;
    (container, block)
}

/// Asks for a synced block owned by `source` with `body`.
async fn create(
    store: &Store,
    source: &Container,
    body_json: Option<&Body>,
    created_by: &str,
) -> Result<CreateSyncedBlockOutcome, StoreError> {
    let id = new_id();
    let created = store.create_synced_block(NewSyncedBlock {
        id: &id,
        workspace_id: &source.workspace_id,
        source_container_id: &source.id,
        title: "Shared",
        body_json,
        created_by,
    });
    created.await
}

/// Makes a synced block owned by `source` with `body`, which must be made.
pub(crate) async fn make_synced(
    store: &Store,
    source: &Container,
    body: Option<&Body>,
    user_id: &str,
) -> StoredSyncedBlock {
    match create(store, source, body, user_id).await.expect("asked") {
        CreateSyncedBlockOutcome::Created(stored) => *stored,
        other => panic!("expected Created, got {other:?}"),
    }
}

/// Gives the block `block_id` the body `body`.
pub(crate) async fn write_body(store: &Store, block_id: &str, body: Body, user_id: &str) {
    let patch = BlockPatch {
        body: BodyChange::Set(body),
        ..BlockPatch::default()
    };
    let written = store.patch_block(block_id, &patch, user_id).await;
    written.expect("body written");
}

/// The blocks, sorted, that the store says embed `synced_block_id`.
pub(crate) async fn embedders(
    store: &Store,
    workspace_id: &str,
    synced_block_id: &str,
) -> Vec<String> {
    let read = store.get_synced_block(workspace_id, synced_block_id).await;
    let read = read.expect("read").expect("the synced block is there");
    let usages = read.usages.into_iter();
    let mut ids: Vec<String> = usages.map(|usage| usage.block_id).collect();
    ids.sort_unstable();
    ids
}

/// Seeds a synced block and a block that embeds it for
/// `tenancy_tables::something_in_every_table`.
pub(crate) async fn seed_for_tenancy(store: &Store, board: &Container, user_id: &str) {
    let body = doc_body("Synced tenancy seed");
    let synced = make_synced(store, board, Some(&body), user_id).await;
    let mut card = [Block {
        body: Some(embedding(&synced.id)),
        ..new_block(&board.id, "", BlockType::Card)
    }];
    common::insert_blocks(store, &mut card, user_id).await;
}

/// A workspace whose member makes synced blocks and embeds them.
struct Syncing {
    test: TestStore,
    user: String,
    ws: String,
}

impl Deref for Syncing {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Syncing {
    async fn start() -> Self {
        let test = common::setup().await;
        let user = common::user(&test, "sync-owner").await;
        let ws = test.workspace_id.clone();
        Self { test, user, ws }
    }

    /// A new board and its card.
    async fn board(&self) -> (Container, Block) {
        let (kind, block) = (ContainerKind::Board, BlockType::Card);
        make_container_and_block(self, &self.ws, kind, block, &self.user).await
    }

    /// A new wiki and its page.
    async fn wiki(&self) -> (Container, Block) {
        let (kind, block) = (ContainerKind::Wiki, BlockType::Page);
        make_container_and_block(self, &self.ws, kind, block, &self.user).await
    }

    /// Makes a synced block of the source with a line of text: its identifier.
    async fn synced(&self, source: &Container) -> String {
        let body = doc_body("Shared");
        make_synced(self, source, Some(&body), &self.user).await.id
    }

    async fn write(&self, block: &Block, body: Body) {
        write_body(self, &block.id, body, &self.user).await;
    }

    async fn embed(&self, block: &Block, synced_id: &str) {
        self.write(block, embedding(synced_id)).await;
    }

    /// Asserts which blocks the store says embed the synced block.
    async fn embedded_by(&self, synced_id: &str, blocks: &[&Block], what: &str) {
        let mut ids: Vec<&str> = blocks.iter().map(|block| &*block.id).collect();
        ids.sort_unstable();
        let found = embedders(self, &self.ws, synced_id).await;
        assert_eq!(found, ids, "{what}");
    }

    async fn found(&self, synced_id: &str) -> Option<StoredSyncedBlock> {
        let found = self.get_synced_block(&self.ws, synced_id).await;
        found.expect("read")
    }

    /// Asks for one more synced block of the source.
    async fn attempt(&self, source: &Container, user_id: &str) -> CreateSyncedBlockOutcome {
        create(self, source, None, user_id).await.expect("asked")
    }

    async fn makes_one(&self, source: &Container, user_id: &str, what: &str) {
        let made = self.attempt(source, user_id).await;
        let is_made = matches!(made, CreateSyncedBlockOutcome::Created(_));
        assert!(is_made, "{what}: {made:?}");
    }

    /// Asks to remove the synced block as unused: the source it was removed from.
    async fn remove_unused(&self, synced_id: &str) -> Option<String> {
        let removed = self.delete_unused_synced_block(&self.ws, synced_id).await;
        removed.expect("asked")
    }

    async fn trash(&self, container: &Container) {
        let trashed = self.delete_container(&container.id, &self.user).await;
        trashed.expect("trashed");
    }

    async fn restore(&self, container: &Container) {
        let restored = self.undelete_container(&container.id, &self.user).await;
        restored.expect("restored");
    }

    async fn trash_block(&self, block: &Block) {
        let trashed = self.delete_block(&block.id, &self.user).await;
        trashed.expect("trashed");
    }

    async fn restore_block(&self, block: &Block) {
        let restored = self.undelete_block(&block.id, &self.user).await;
        restored.expect("restored");
    }

    /// Two hours pass for every synced block: one that nothing embeds may be let go.
    async fn age(&self) {
        let aged = "UPDATE synced_blocks SET updated_at = updated_at - interval '2 hours'";
        let aged = run(self, aged).await;
        assert!(aged > 0, "there are synced blocks");
    }

    /// Members who fill the workspace's cap, each to their share.
    async fn fill_the_cap(&self, source: &Container, made: usize) {
        let mut maker = String::new();
        for at in made..SYNCED_BLOCKS_PER_WORKSPACE {
            if (at - made).is_multiple_of(SYNCED_BLOCKS_PER_CREATOR) {
                maker = common::user(self, &format!("filler-{}", new_id())).await;
            }
            make_synced(self, source, None, &maker).await;
        }
    }

    /// Deletes for good what went to the trash before this time.
    async fn purge(&self, before: i64) {
        self.purge_trash(before).await.expect("purged");
    }
}

#[tokio::test]
async fn synced_block_crud_optimistic_concurrency_and_embedding_bodies() {
    let test = Syncing::start().await;
    let (wiki, page) = test.wiki().await;
    let (_, card) = test.board().await;
    let stored = make_synced(&test, &wiki, None, &test.user).await;
    let made = (stored.version, &stored.body_json, stored.usages.len());
    assert_eq!(made, (1, &None, 0), "empty, and nothing embeds it yet");
    let id = &stored.id;
    test.embed(&page, id).await;
    test.embed(&card, id).await;
    test.embedded_by(id, &[&page, &card], "both").await;

    let update = async |title: Option<&str>, body: &BodyChange, version| {
        let updated = test.update_synced_block(&test.ws, id, title, body, version);
        updated.await.expect("asked")
    };
    let body = doc_body("Updated sprint goals");
    let updated = update(None, &BodyChange::Set(body.clone()), 1).await;
    let UpdateSyncedBlockOutcome::Updated(second) = updated else {
        panic!("expected Updated, got {updated:?}");
    };
    assert_eq!((second.version, second.body_json), (2, Some(body)));
    let stale = update(Some("Late"), &BodyChange::Clear, 1).await;
    let conflict = UpdateSyncedBlockOutcome::VersionConflict { current_version: 2 };
    assert_eq!(stale, conflict, "a stale version is refused");
    let cleared = update(Some("Emptied"), &BodyChange::Clear, 2).await;
    let UpdateSyncedBlockOutcome::Updated(third) = cleared else {
        panic!("expected Updated, got {cleared:?}");
    };
    assert_eq!((&*third.title, third.body_json), ("Emptied", None));

    // A body that no longer embeds it, or no body, is no longer listed.
    test.write(&card, doc_body("Something else")).await;
    test.embedded_by(id, &[&page], "the card no more").await;
    let deleted = test.delete_synced_block(&test.ws, id).await;
    assert_eq!(deleted.expect("asked"), Some(wiki.id));
    assert_eq!(test.found(id).await, None, "it is deleted");
}

#[tokio::test]
async fn trashing_and_restoring_the_source_board_keeps_the_synced_block_and_its_usages() {
    let test = Syncing::start().await;
    let (board, card) = test.board().await;
    let (_, page) = test.wiki().await;
    let (_, gone_page) = test.wiki().await;
    let id = &test.synced(&board).await;
    for host in [&card, &page, &gone_page] {
        test.embed(host, id).await;
    }
    let before = test.found(id).await.expect("it is there");
    test.trash(&board).await;
    let away = test.found(id).await;
    assert_eq!(away, None, "nobody reads it of a board in the trash");
    // Meanwhile one page stops embedding it: it is not listed once the board is back.
    test.write(&gone_page, doc_body("No longer")).await;
    test.restore(&board).await;
    let after = test.found(id).await.expect("back with its board");
    assert_eq!(
        (after.title, after.body_json, after.version),
        (before.title, before.body_json, before.version),
        "it comes back as it went"
    );
    test.embedded_by(id, &[&card, &page], "still").await;
}

#[tokio::test]
async fn a_block_in_the_trash_keeps_its_synced_block_in_use() {
    let test = Syncing::start().await;
    let (wiki, page) = test.wiki().await;
    let id = &test.synced(&wiki).await;
    test.embed(&page, id).await;
    test.trash_block(&page).await;
    test.embedded_by(id, &[], "none that is in the trash").await;
    test.restore_block(&page).await;
    test.embedded_by(id, &[&page], "once it is back").await;
}

#[tokio::test]
async fn the_cap_counts_what_is_embedded_or_new_and_lets_long_unused_ones_go() {
    let test = Syncing::start().await;
    let (wiki, page) = test.wiki().await;
    // One embedded by a page in the trash, the rest by nothing.
    let embedded = make_synced(&test, &wiki, None, &test.user).await.id;
    test.embed(&page, &embedded).await;
    test.trash_block(&page).await;
    test.fill_the_cap(&wiki, 1).await;
    let newcomer = common::user(&test, "newcomer").await;
    let refused = test.attempt(&wiki, &newcomer).await;
    let full = CreateSyncedBlockOutcome::LimitReached;
    assert_eq!(refused, full, "new ones that nothing embeds yet count");
    // An hour later, the unused ones give their places up; the embedded one stays.
    test.age().await;
    test.makes_one(&wiki, &newcomer, "unused ones let go").await;
    let kept = test.found(&embedded).await;
    assert!(kept.is_some(), "what a page in the trash embeds is kept");
}

#[tokio::test]
async fn one_member_makes_their_share_and_the_others_still_make_theirs() {
    let test = Syncing::start().await;
    let other = common::user(&test, "other").await;
    let (wiki, page) = test.wiki().await;
    let mut made = Vec::new();
    for _ in 0..SYNCED_BLOCKS_PER_CREATOR {
        made.push(make_synced(&test, &wiki, None, &test.user).await.id);
    }
    // Embedded, or written within the hour: none of them gives its place up.
    test.embed(&page, &made[0]).await;
    let refused = test.attempt(&wiki, &test.user).await;
    assert_eq!(refused, CreateSyncedBlockOutcome::ShareReached);
    test.makes_one(&wiki, &other, "another member").await;

    // Its maker, or an administrator, removes one that nothing embeds, and not another.
    let removed = test.remove_unused(&made[0]).await;
    assert_eq!(removed, None, "a page embeds it");
    let removed = test.remove_unused(&made[1]).await;
    assert_eq!(removed.as_ref(), Some(&wiki.id));
    test.makes_one(&wiki, &test.user, "in its place").await;
}

#[tokio::test]
async fn a_restored_board_brings_its_synced_blocks_back_past_the_cap() {
    let test = Syncing::start().await;
    let (board, card) = test.board().await;
    let (wiki, _) = test.wiki().await;
    let kept = test.synced(&board).await;
    test.embed(&card, &kept).await;
    test.trash(&board).await;
    test.fill_the_cap(&wiki, 0).await;
    test.restore(&board).await;
    let back = test.found(&kept).await;
    assert!(back.is_some(), "the board brings it back past the cap");
    let newcomer = common::user(&test, "newcomer").await;
    let refused = test.attempt(&wiki, &newcomer).await;
    let full = CreateSyncedBlockOutcome::LimitReached;
    assert_eq!(refused, full, "until the count is under it again");
}

#[tokio::test]
async fn a_host_in_the_trash_keeps_its_synced_block_through_a_restore_of_its_source() {
    let test = Syncing::start().await;
    let (board, _) = test.board().await;
    let (_, page) = test.wiki().await;
    let id = &test.synced(&board).await;
    test.embed(&page, id).await;
    test.trash_block(&page).await;
    test.trash(&board).await;
    test.restore(&board).await;
    test.age().await;
    // At the maker's share, what nothing embeds and nobody wrote for an hour goes.
    for _ in 1..SYNCED_BLOCKS_PER_CREATOR {
        make_synced(&test, &board, None, &test.user).await;
    }
    let refused = test.attempt(&board, &test.user).await;
    assert_eq!(refused, CreateSyncedBlockOutcome::ShareReached);
    assert_eq!(test.remove_unused(id).await, None, "nor as unused");
    test.restore_block(&page).await;
    test.embedded_by(id, &[&page], "the page kept it").await;
}

#[tokio::test]
async fn a_body_that_came_to_embed_a_synced_block_while_its_source_was_in_the_trash_keeps_it() {
    let test = Syncing::start().await;
    let (board, _) = test.board().await;
    let (_, page) = test.wiki().await;
    let id = &test.synced(&board).await;
    test.trash(&board).await;
    test.embed(&page, id).await;
    test.restore(&board).await;
    test.embedded_by(id, &[&page], "it came while it was away")
        .await;
    test.age().await;
    assert_eq!(test.remove_unused(id).await, None, "it is in use");
}

#[tokio::test]
async fn db_triggers_refuse_diary_source_and_usage() {
    let test = common::setup().await;
    let user = common::user(&test, "diary-guard").await;
    let (own, ws) = common::in_own_space(&test, &user).await;
    let org = own.tenant().org_id().expect("own org id");
    let diary = crate::diaries::new_diary(&ws);
    let diary = own.create_diary(diary, &user, DiaryMaking::Another).await;
    let diary = diary.expect("diary created").diary;
    let mut entry = [Block {
        title: "2026-12-09".to_owned(),
        fields: serde_json::from_value(json!({"date": "2026-12-09"})).expect("fields"),
        ..new_block(&diary.id, "", BlockType::Entry)
    }];
    common::insert_blocks(&own, &mut entry, &user).await;
    let (kind, block) = (ContainerKind::Wiki, BlockType::Page);
    let (wiki, _) = make_container_and_block(&own, &ws, kind, block, &user).await;

    let from_diary = create(&own, &diary, None, &user).await.expect("asked");
    assert_eq!(from_diary, CreateSyncedBlockOutcome::SourceNotFound);
    let (id, diary) = (new_id(), &diary.id);
    let source = format!(
        "INSERT INTO synced_blocks (id, org_id, workspace_id, source_container_id, title, \
         version, created_by, created_at, updated_at) \
         VALUES ('{id}', '{org}', '{ws}', '{diary}', 'Bad', 1, '{user}', now(), now())"
    );
    refused_by_a_trigger(&own, &source).await;
    let synced = make_synced(&own, &wiki, None, &user).await.id;
    refused_by_a_trigger(&own, &usage(&org, &synced, &entry[0].id)).await;
}

/// The statement that says the block embeds the synced block.
fn usage(org_id: &str, synced_id: &str, block_id: &str) -> String {
    format!(
        "INSERT INTO synced_block_usages (org_id, synced_block_id, block_id, embedded_at) \
         VALUES ('{org_id}', '{synced_id}', '{block_id}', now())"
    )
}

#[tokio::test]
async fn a_host_of_another_workspace_is_refused_and_not_derived() {
    let test = Syncing::start().await;
    let elsewhere = Workspace {
        id: new_id(),
        title: "ws-two".to_owned(),
        ..Workspace::default()
    };
    let created = test.create_workspace(&elsewhere).await;
    created.expect("second workspace");
    let (ws, role) = (&elsewhere.id, WorkspaceRole::Admin);
    let added = test.add_workspace_member(ws, &test.user, role).await;
    added.expect("a member of it");
    let (kind, block) = (ContainerKind::Board, BlockType::Card);
    let (_, card) = make_container_and_block(&test, ws, kind, block, &test.user).await;
    let (wiki, _) = test.wiki().await;
    let id = &test.synced(&wiki).await;
    // A body of another workspace that names it embeds nothing of this one.
    test.embed(&card, id).await;
    test.embedded_by(id, &[], "none of another workspace").await;
    refused_by_a_trigger(&test, &usage(&test.org_id, id, &card.id)).await;
}

/// The titles of copies, as a caller of the store brings them.
const TITLES: CopyTitles = CopyTitles {
    copy_of: |title| format!("{title} copy"),
    new_template: "New board template",
};

/// An action button labelled `label` with the steps `actions`.
fn button(label: &str, actions: &Value) -> Value {
    json!({"type": "actionButton", "attrs": {"label": label, "actionsJson": actions.to_string()}})
}

/// The steps of the action button at `index` of the top of `body`.
fn steps_of(body: &Body, index: usize) -> Value {
    let raw = body.document()["content"][index]["attrs"]["actionsJson"]
        .as_str()
        .expect("an action button");
    serde_json::from_str(raw).expect("its steps")
}

impl Syncing {
    /// Copies `board_id` as `duplicate_as`: the copy's identifier and its card's body.
    async fn copy_board(&self, board_id: &str, duplicate_as: DuplicateAs) -> (String, Body) {
        let changes = CopyChanges::default();
        let copies =
            self.duplicate_container(board_id, &self.user, None, duplicate_as, &TITLES, changes);
        let (copies, _) = copies.await.expect("the board is copied");
        let mut blocks = copies.blocks.iter();
        let card = blocks.find(|block| block.block_type == BlockType::Card);
        let id = copies.containers[0].id.clone();
        (id, self.body(card.expect("the card is copied")).await)
    }

    /// The body of the block as it is stored.
    async fn body(&self, block: &Block) -> Body {
        let stored = self.get_block(&block.id).await.expect("it is stored");
        stored.body.expect("it has its body")
    }
}

#[tokio::test]
async fn a_copied_board_acts_on_its_copy_and_on_nothing_it_did_not_copy() {
    let test = Syncing::start().await;
    common::works_in(&test, &test.ws, &test.user).await;
    let (board, card) = test.board().await;
    let (other, _) = test.board().await;
    let body = body_of(&json!([
        paragraph("Sprint 12"),
        button(
            "New bug",
            &json!([
                {"type": "create_card", "boardId": board.id, "title": "Bug"},
                {"type": "open_target", "targetKind": "board", "containerId": other.id}
            ])
        ),
        button(
            "Backlog",
            &json!([
                {"type": "create_card", "boardId": other.id, "title": "Later"}
            ])
        )
    ]));
    test.write(&card, body).await;

    // The button makes cards on the copy, and leaves out the board it did not copy. A
    // button that acted only on what was not copied is its label alone.
    let makes_cards_on =
        |board: &str| json!([{"type": "create_card", "boardId": board, "title": "Bug"}]);
    let (copy, copied) = test.copy_board(&board.id, DuplicateAs::Copy).await;
    assert_eq!(steps_of(&copied, 1), makes_cards_on(&copy));
    assert_eq!(copied.document()["content"][2], paragraph("Backlog"));
    // A template, and a board made from it, each act on themselves.
    let (template, templated) = test.copy_board(&board.id, DuplicateAs::Template).await;
    assert_eq!(steps_of(&templated, 1), makes_cards_on(&template));
    let (made, made_body) = test.copy_board(&template, DuplicateAs::Copy).await;
    assert_eq!(steps_of(&made_body, 1), makes_cards_on(&made));
    let original = steps_of(&test.body(&card).await, 1);
    assert_eq!(original[0]["boardId"], json!(board.id), "where it did");
}

/// A body that shows the file.
fn picture(stored_name: &str) -> Body {
    body_of(&json!([{"type": "image", "attrs": {"fileId": stored_name}}]))
}

#[tokio::test]
async fn a_file_only_a_synced_block_shows_is_kept_until_nothing_shows_it() {
    let test = Syncing::start().await;
    let (board, _) = test.board().await;
    let stored_name = format!("{}.png", new_id());
    let file = FileRecord {
        id: new_id(),
        container_id: board.id.clone(),
        path: format!("boards/{}/{stored_name}", board.id),
        stored_name,
        created_at: test.now_millis(),
        name: "Diagram".to_owned(),
        extension: ".png".to_owned(),
        size: 64,
        ..FileRecord::default()
    };
    test.save_file_record(&file).await.expect("file recorded");
    let picture = picture(&file.stored_name);
    let synced = make_synced(&test, &board, Some(&picture), &test.user).await;
    let is_kept = async || {
        let collected = test.collect_unreferenced_files(i64::MAX).await;
        collected.expect("collected");
        let found = test.get_file_record(&board.id, &file.stored_name).await;
        found.is_ok()
    };

    // A purge forgets what blocks gone for good showed, not what a synced block shows.
    test.purge(0).await;
    assert!(is_kept().await, "a file a synced block shows is kept");
    // Nor while its board is in the trash, and the board brings it back shown.
    test.trash(&board).await;
    test.purge(0).await;
    test.restore(&board).await;
    assert!(is_kept().await, "through the trash of its board");
    let plain = BodyChange::Set(doc_body("No picture"));
    let updated = test.update_synced_block(&test.ws, &synced.id, None, &plain, synced.version);
    updated.await.expect("updated");
    assert!(!is_kept().await, "nothing shows it any more");
}

#[tokio::test]
async fn a_synced_block_refuses_a_file_its_board_does_not_have() {
    let test = Syncing::start().await;
    let (board, _) = test.board().await;
    let picture = picture("not-recorded.png");
    let refused = create(&test, &board, Some(&picture), &test.user).await;
    let is_refused = matches!(
        refused,
        Err(StoreError::InvalidBlock {
            source: BlockError::BodyFileNotOfContainer,
            ..
        })
    );
    assert!(is_refused, "got {refused:?}");
}

#[tokio::test]
async fn a_purge_forgets_what_a_host_and_a_source_kept() {
    let test = Syncing::start().await;
    let (board, _) = test.board().await;
    let (_, page) = test.wiki().await;
    let id = &test.synced(&board).await;
    test.embed(&page, id).await;
    let later = test.now_millis() + 60_000;
    let rows = async |table: &str, column: &str, id: &str| {
        let rows = format!("SELECT {column}::text FROM {table} WHERE {column} = '{id}'");
        read(&test, rows).await.len()
    };

    // A host in the trash keeps its row until it is gone for good.
    let usages = "synced_block_usages";
    test.trash_block(&page).await;
    assert_eq!(rows(usages, "block_id", &page.id).await, 1);
    test.purge(later).await;
    let left = rows(usages, "block_id", &page.id).await;
    assert_eq!(left, 0, "a host gone for good embeds nothing");

    // A source in the trash keeps its synced block until it is gone for good.
    test.trash(&board).await;
    let source = &board.id;
    let kept = format!(
        "SELECT id::text FROM deleted_containers WHERE id = '{source}' \
         AND synced_blocks @> '[{{\"id\": \"{id}\"}}]'::jsonb"
    );
    assert_eq!(read(&test, kept).await, [&**source], "with its trash");
    test.purge(later).await;
    assert_eq!(rows("deleted_containers", "id", source).await, 0);
    assert_eq!(rows("synced_blocks", "id", id).await, 0);
    let restored = test.undelete_container(source, &test.user).await;
    assert!(restored.is_err(), "nothing is left to bring back");
}
