//! Store tests for synced blocks (`synced_blocks` and `synced_block_usages`): CRUD and
//! optimistic version conflict, which blocks embed one following their bodies, the trash
//! of the container that owns one and of a block that embeds one, the per-workspace cap,
//! and the DB triggers refusing a diary as source or host and a host of another
//! workspace; and what a copied board's action buttons act on.

use fvoci_model::{
    Block, BlockPatch, BlockType, Body, BodyChange, Container, ContainerKind, ContainerVisibility,
    DiaryMaking, DuplicateAs, Workspace, WorkspaceRole, new_id,
};
use fvoci_store::synced_blocks::{
    CreateSyncedBlockOutcome, NewSyncedBlock, StoredSyncedBlock, UpdateSyncedBlockOutcome,
};
use fvoci_store::{CopyChanges, CopyTitles, Store, StoreError};
use serde_json::{Value, json};

use crate::common;

pub(crate) fn doc_body(text: &str) -> Body {
    Body::from_stored(serde_json::json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]
    }))
}

/// A body that embeds the synced block `id` below a line of text.
pub(crate) fn embedding(id: &str) -> Body {
    Body::from_stored(serde_json::json!({
        "type": "doc",
        "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": "Above"}]},
            {"type": "syncedBlock", "attrs": {"id": id}}
        ]
    }))
}

fn is_restrict_violation(err: &StoreError) -> bool {
    match err {
        StoreError::Database(db) => db
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .is_some_and(|code| code == "23001"),
        _ => false,
    }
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
    store
        .insert_container_with_admin(&mut container, user_id)
        .await
        .expect("container created");
    let mut block = Block {
        id: new_id(),
        container_id: container.id.clone(),
        block_type,
        title: format!("{block_type:?} block"),
        ..Block::default()
    };
    common::insert_blocks(store, std::slice::from_mut(&mut block), user_id).await;
    (container, block)
}

/// Makes a synced block owned by `source` with `body`, which must be made.
pub(crate) async fn make_synced(
    store: &Store,
    source: &Container,
    body: Option<&Body>,
    user_id: &str,
) -> StoredSyncedBlock {
    let created = store
        .create_synced_block(NewSyncedBlock {
            id: &new_id(),
            workspace_id: &source.workspace_id,
            source_container_id: &source.id,
            title: "Shared",
            body_json: body,
            created_by: user_id,
        })
        .await
        .expect("create synced block");
    let CreateSyncedBlockOutcome::Created(stored) = created else {
        panic!("expected Created, got {created:?}");
    };
    *stored
}

/// Gives the block `block_id` the body `body`.
pub(crate) async fn write_body(store: &Store, block_id: &str, body: Body, user_id: &str) {
    let patch = BlockPatch {
        body: BodyChange::Set(body),
        ..BlockPatch::default()
    };
    store
        .patch_block(block_id, &patch, user_id)
        .await
        .expect("body written");
}

/// The blocks, sorted, that the store says embed `synced_block_id`.
pub(crate) async fn embedders(
    store: &Store,
    workspace_id: &str,
    synced_block_id: &str,
) -> Vec<String> {
    let mut ids: Vec<String> = store
        .get_synced_block(workspace_id, synced_block_id)
        .await
        .expect("read")
        .expect("the synced block is there")
        .usages
        .into_iter()
        .map(|usage| usage.block_id)
        .collect();
    ids.sort_unstable();
    ids
}

fn sorted(ids: &[&str]) -> Vec<String> {
    let mut ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
    ids.sort_unstable();
    ids
}

/// Seeds a synced block and a block that embeds it for
/// `tenancy_tables::something_in_every_table`.
pub(crate) async fn seed_for_tenancy(store: &Store, board: &Container, user_id: &str) {
    let synced = make_synced(
        store,
        board,
        Some(&doc_body("Synced tenancy seed")),
        user_id,
    )
    .await;
    let mut card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Embeds a synced block".to_owned(),
        body: Some(embedding(&synced.id)),
        ..Block::default()
    };
    common::insert_blocks(store, std::slice::from_mut(&mut card), user_id).await;
}

#[tokio::test]
async fn synced_block_crud_optimistic_concurrency_and_embedding_bodies() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sync-owner").await;
    let ws = test.workspace_id.clone();
    let (wiki, page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let (_, card) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;

    let stored = make_synced(&test, &wiki, None, &user_id).await;
    let sb_id = stored.id.clone();
    assert_eq!(
        (stored.version, &stored.body_json, stored.usages.len()),
        (1, &None, 0),
        "an empty synced block that nothing embeds yet"
    );

    write_body(&test, &page.id, embedding(&sb_id), &user_id).await;
    write_body(&test, &card.id, embedding(&sb_id), &user_id).await;
    assert_eq!(
        embedders(&test, &ws, &sb_id).await,
        sorted(&[&page.id, &card.id])
    );

    let v2_body = doc_body("Updated sprint goals");
    let updated = test
        .update_synced_block(&ws, &sb_id, None, &BodyChange::Set(v2_body.clone()), 1)
        .await
        .expect("update");
    let UpdateSyncedBlockOutcome::Updated(v2) = updated else {
        panic!("expected Updated, got {updated:?}");
    };
    assert_eq!((v2.version, v2.body_json), (2, Some(v2_body)));
    let stale = test
        .update_synced_block(&ws, &sb_id, Some("Late"), &BodyChange::Clear, 1)
        .await
        .expect("stale update");
    assert_eq!(
        stale,
        UpdateSyncedBlockOutcome::VersionConflict { current_version: 2 },
        "a stale version is refused"
    );
    let cleared = test
        .update_synced_block(&ws, &sb_id, Some("Emptied"), &BodyChange::Clear, 2)
        .await
        .expect("clear");
    let UpdateSyncedBlockOutcome::Updated(v3) = cleared else {
        panic!("expected Updated, got {cleared:?}");
    };
    assert_eq!((v3.title.as_str(), v3.body_json), ("Emptied", None));

    // A body that no longer embeds it, or no body, is no longer listed.
    write_body(&test, &card.id, doc_body("Something else"), &user_id).await;
    assert_eq!(embedders(&test, &ws, &sb_id).await, sorted(&[&page.id]));

    assert_eq!(
        test.delete_synced_block(&ws, &sb_id).await.expect("delete"),
        Some(wiki.id.clone())
    );
    assert!(
        test.get_synced_block(&ws, &sb_id)
            .await
            .expect("read")
            .is_none(),
        "a deleted synced block is not there"
    );
}

#[tokio::test]
async fn trashing_and_restoring_the_source_board_keeps_the_synced_block_and_its_usages() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sync-trash").await;
    let ws = test.workspace_id.clone();
    let (board, card) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let (_, page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let (_, gone_page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let body = doc_body("Shared by the board and the wiki");
    let sb_id = make_synced(&test, &board, Some(&body), &user_id).await.id;
    for host in [&card.id, &page.id, &gone_page.id] {
        write_body(&test, host, embedding(&sb_id), &user_id).await;
    }
    let before = test
        .get_synced_block(&ws, &sb_id)
        .await
        .expect("read")
        .expect("the synced block is there");

    test.delete_container(&board.id, &user_id)
        .await
        .expect("board trashed");
    assert!(
        test.get_synced_block(&ws, &sb_id)
            .await
            .expect("read")
            .is_none(),
        "a synced block of a board in the trash is read by nobody"
    );
    // Meanwhile one page stops embedding it: it is not listed once the board is back.
    write_body(&test, &gone_page.id, doc_body("No longer"), &user_id).await;
    test.undelete_container(&board.id, &user_id)
        .await
        .expect("board restored");

    let after = test
        .get_synced_block(&ws, &sb_id)
        .await
        .expect("read")
        .expect("the synced block comes back with its board");
    assert_eq!(
        (&after.title, &after.body_json, after.version),
        (&before.title, &before.body_json, before.version),
        "it comes back as it went"
    );
    assert_eq!(
        embedders(&test, &ws, &sb_id).await,
        sorted(&[&card.id, &page.id]),
        "the card of the board and the page of the wiki still embed it"
    );
}

#[tokio::test]
async fn a_block_in_the_trash_keeps_its_synced_block_in_use() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sync-host-trash").await;
    let ws = test.workspace_id.clone();
    let (wiki, page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let sb_id = make_synced(&test, &wiki, Some(&doc_body("Kept")), &user_id)
        .await
        .id;
    write_body(&test, &page.id, embedding(&sb_id), &user_id).await;

    test.delete_block(&page.id, &user_id)
        .await
        .expect("page trashed");
    assert_eq!(
        embedders(&test, &ws, &sb_id).await,
        Vec::<String>::new(),
        "a page in the trash is not listed"
    );
    test.undelete_block(&page.id, &user_id)
        .await
        .expect("page restored");
    assert_eq!(embedders(&test, &ws, &sb_id).await, sorted(&[&page.id]));
}

/// Tries to make a synced block of `source` by `user_id`.
async fn attempt(store: &Store, source: &Container, user_id: &str) -> CreateSyncedBlockOutcome {
    store
        .create_synced_block(NewSyncedBlock {
            id: &new_id(),
            workspace_id: &source.workspace_id,
            source_container_id: &source.id,
            title: "",
            body_json: None,
            created_by: user_id,
        })
        .await
        .expect("create")
}

/// Members who fill the workspace's cap, each to their share.
async fn fill_the_cap(store: &Store, source: &Container, made: usize) -> Vec<String> {
    use fvoci_model::synced_block::{SYNCED_BLOCKS_PER_CREATOR, SYNCED_BLOCKS_PER_WORKSPACE};
    let mut makers = Vec::new();
    for at in made..SYNCED_BLOCKS_PER_WORKSPACE {
        if (at - made).is_multiple_of(SYNCED_BLOCKS_PER_CREATOR) {
            makers.push(common::user(store, &format!("filler-{}", new_id())).await);
        }
        let maker = makers.last().expect("a maker");
        make_synced(store, source, None, maker).await;
    }
    makers
}

#[tokio::test]
async fn the_cap_counts_what_is_embedded_or_new_and_lets_long_unused_ones_go() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sync-cap").await;
    let ws = test.workspace_id.clone();
    let (wiki, page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    // One embedded by a page in the trash, the rest by nothing.
    let embedded = make_synced(&test, &wiki, None, &user_id).await.id;
    write_body(&test, &page.id, embedding(&embedded), &user_id).await;
    test.delete_block(&page.id, &user_id)
        .await
        .expect("page trashed");
    fill_the_cap(&test, &wiki, 1).await;
    let newcomer = common::user(&test, "sync-cap-newcomer").await;
    assert_eq!(
        attempt(&test, &wiki, &newcomer).await,
        CreateSyncedBlockOutcome::LimitReached,
        "new ones that nothing embeds yet still count"
    );

    // An hour later, the unused ones give their places up; the embedded one stays.
    test.execute_unchecked(&format!(
        "UPDATE synced_blocks SET updated_at = updated_at - interval '2 hours' \
         WHERE workspace_id = '{ws}'"
    ))
    .await
    .expect("aged");
    assert!(
        matches!(
            attempt(&test, &wiki, &newcomer).await,
            CreateSyncedBlockOutcome::Created(_)
        ),
        "a full workspace of long unused synced blocks takes a new one"
    );
    assert!(
        test.get_synced_block(&ws, &embedded)
            .await
            .expect("read")
            .is_some(),
        "what a page in the trash embeds is kept"
    );
}

#[tokio::test]
async fn one_member_makes_their_share_and_the_others_still_make_theirs() {
    use fvoci_model::synced_block::SYNCED_BLOCKS_PER_CREATOR;

    let test = common::setup().await;
    let (heavy, other) = (
        common::user(&test, "sync-share-heavy").await,
        common::user(&test, "sync-share-other").await,
    );
    let ws = test.workspace_id.clone();
    let (wiki, page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &heavy).await;
    let mut made = Vec::new();
    for _ in 0..SYNCED_BLOCKS_PER_CREATOR {
        made.push(make_synced(&test, &wiki, None, &heavy).await.id);
    }
    // Embedded, or written within the hour: none of them gives its place up.
    write_body(&test, &page.id, embedding(&made[0]), &heavy).await;
    assert_eq!(
        attempt(&test, &wiki, &heavy).await,
        CreateSyncedBlockOutcome::ShareReached,
        "one member makes no more than their share"
    );
    assert!(
        matches!(
            attempt(&test, &wiki, &other).await,
            CreateSyncedBlockOutcome::Created(_)
        ),
        "another member still makes one"
    );

    // Its maker, or an administrator, removes one that nothing embeds, and not another.
    assert_eq!(
        test.delete_unused_synced_block(&ws, &made[0])
            .await
            .expect("asked"),
        None,
        "one a page embeds is not removed as unused"
    );
    assert_eq!(
        test.delete_unused_synced_block(&ws, &made[1])
            .await
            .expect("removed"),
        Some(wiki.id.clone())
    );
    assert!(
        matches!(
            attempt(&test, &wiki, &heavy).await,
            CreateSyncedBlockOutcome::Created(_)
        ),
        "the place it gave up is the maker's again"
    );
}

#[tokio::test]
async fn a_restored_board_brings_its_synced_blocks_back_past_the_cap() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sync-cap-restore").await;
    let ws = test.workspace_id.clone();
    let (board, card) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let (wiki, _) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let kept = make_synced(&test, &board, Some(&doc_body("Kept")), &user_id)
        .await
        .id;
    write_body(&test, &card.id, embedding(&kept), &user_id).await;
    test.delete_container(&board.id, &user_id)
        .await
        .expect("board trashed");
    fill_the_cap(&test, &wiki, 0).await;

    test.undelete_container(&board.id, &user_id)
        .await
        .expect("a restore is not refused at the cap");
    assert!(
        test.get_synced_block(&ws, &kept)
            .await
            .expect("read")
            .is_some(),
        "the board brings its synced block back past the cap"
    );
    let newcomer = common::user(&test, "sync-cap-restore-newcomer").await;
    assert_eq!(
        attempt(&test, &wiki, &newcomer).await,
        CreateSyncedBlockOutcome::LimitReached,
        "and the cap refuses a new one until the count is under it again"
    );
}

#[tokio::test]
async fn a_host_in_the_trash_keeps_its_synced_block_through_a_restore_of_its_source() {
    use fvoci_model::synced_block::SYNCED_BLOCKS_PER_CREATOR;

    let test = common::setup().await;
    let user_id = common::user(&test, "sync-host-away").await;
    let ws = test.workspace_id.clone();
    let (board, _) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let (_, page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let synced = make_synced(&test, &board, Some(&doc_body("Away")), &user_id)
        .await
        .id;
    write_body(&test, &page.id, embedding(&synced), &user_id).await;
    test.delete_block(&page.id, &user_id)
        .await
        .expect("host trashed");
    test.delete_container(&board.id, &user_id)
        .await
        .expect("source trashed");
    test.undelete_container(&board.id, &user_id)
        .await
        .expect("source restored");
    test.execute_unchecked(&format!(
        "UPDATE synced_blocks SET updated_at = updated_at - interval '2 hours' \
         WHERE id = '{synced}'"
    ))
    .await
    .expect("aged");
    // At the maker's share, what nothing embeds and nobody wrote for an hour goes.
    for _ in 1..SYNCED_BLOCKS_PER_CREATOR {
        make_synced(&test, &board, None, &user_id).await;
    }
    assert_eq!(
        attempt(&test, &board, &user_id).await,
        CreateSyncedBlockOutcome::ShareReached
    );
    assert_eq!(
        test.delete_unused_synced_block(&ws, &synced)
            .await
            .expect("asked"),
        None,
        "nor is it removed as unused"
    );
    test.undelete_block(&page.id, &user_id)
        .await
        .expect("host restored");
    assert_eq!(
        embedders(&test, &ws, &synced).await,
        sorted(&[&page.id]),
        "the page in the trash kept it: it embeds it again"
    );
}

#[tokio::test]
async fn a_body_that_came_to_embed_a_synced_block_while_its_source_was_in_the_trash_keeps_it() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sync-host-later").await;
    let ws = test.workspace_id.clone();
    let (board, _) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let (_, page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let synced = make_synced(&test, &board, Some(&doc_body("Later")), &user_id)
        .await
        .id;
    test.delete_container(&board.id, &user_id)
        .await
        .expect("source trashed");
    write_body(&test, &page.id, embedding(&synced), &user_id).await;
    test.undelete_container(&board.id, &user_id)
        .await
        .expect("source restored");
    assert_eq!(
        embedders(&test, &ws, &synced).await,
        sorted(&[&page.id]),
        "the page that came to embed it while it was away embeds it"
    );
    test.execute_unchecked(&format!(
        "UPDATE synced_blocks SET updated_at = updated_at - interval '2 hours' \
         WHERE id = '{synced}'"
    ))
    .await
    .expect("aged");
    assert_eq!(
        test.delete_unused_synced_block(&ws, &synced)
            .await
            .expect("asked"),
        None,
        "so it is not removed as unused"
    );
}

#[tokio::test]
async fn db_triggers_refuse_diary_source_and_usage() {
    let test = common::setup().await;
    let user_id = common::user(&test, "diary-guard").await;
    let (own, own_ws) = common::in_own_space(&test, &user_id).await;
    let own_org = own.tenant().org_id().expect("own org id");
    let diary = own
        .create_diary(
            crate::diaries::new_diary(&own_ws),
            &user_id,
            DiaryMaking::Another,
        )
        .await
        .expect("diary created")
        .diary;
    let mut entry = Block {
        id: new_id(),
        container_id: diary.id.clone(),
        block_type: BlockType::Entry,
        title: "2026-12-09".to_owned(),
        fields: serde_json::json!({"date": "2026-12-09"})
            .as_object()
            .cloned()
            .expect("fields object"),
        ..Block::default()
    };
    common::insert_blocks(&own, std::slice::from_mut(&mut entry), &user_id).await;
    let (wiki, _) = make_container_and_block(
        &own,
        &own_ws,
        ContainerKind::Wiki,
        BlockType::Page,
        &user_id,
    )
    .await;

    let from_diary = own
        .create_synced_block(NewSyncedBlock {
            id: &new_id(),
            workspace_id: &own_ws,
            source_container_id: &diary.id,
            title: "Bad",
            body_json: None,
            created_by: &user_id,
        })
        .await
        .expect("checked");
    assert_eq!(
        from_diary,
        CreateSyncedBlockOutcome::SourceNotFound,
        "diary source must be refused"
    );
    let trigger_err = own
        .execute_unchecked(&format!(
            "INSERT INTO synced_blocks \
             (id, org_id, workspace_id, source_container_id, title, version, created_by, created_at, updated_at) \
             VALUES ('{}', '{own_org}', '{own_ws}', '{}', 'Bad', 1, '{user_id}', now(), now())",
            new_id(),
            diary.id
        ))
        .await
        .expect_err("DB trigger must refuse diary as synced_block source");
    assert!(is_restrict_violation(&trigger_err), "got {trigger_err:?}");

    let valid_sb_id = make_synced(&own, &wiki, None, &user_id).await.id;
    let usage_err = own
        .execute_unchecked(&format!(
            "INSERT INTO synced_block_usages (org_id, synced_block_id, block_id, embedded_at) \
             VALUES ('{own_org}', '{valid_sb_id}', '{}', now())",
            entry.id
        ))
        .await
        .expect_err("DB trigger must refuse a diary entry as a host");
    assert!(is_restrict_violation(&usage_err), "got {usage_err:?}");
}

#[tokio::test]
async fn a_host_of_another_workspace_is_refused_and_not_derived() {
    let test = common::setup().await;
    let user_id = common::user(&test, "cross-ws-guard").await;
    let ws1 = test.workspace_id.clone();
    let ws2 = Workspace {
        id: new_id(),
        title: "ws-two".to_owned(),
        ..Workspace::default()
    };
    test.create_workspace(&ws2).await.expect("second workspace");
    test.add_workspace_member(&ws2.id, &user_id, WorkspaceRole::Admin)
        .await
        .expect("ws2 member");
    let (wiki, _) =
        make_container_and_block(&test, &ws1, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let (_, other_card) = make_container_and_block(
        &test,
        &ws2.id,
        ContainerKind::Board,
        BlockType::Card,
        &user_id,
    )
    .await;
    let sb_id = make_synced(&test, &wiki, None, &user_id).await.id;

    // A body of another workspace that names it embeds nothing of this one.
    write_body(&test, &other_card.id, embedding(&sb_id), &user_id).await;
    assert_eq!(embedders(&test, &ws1, &sb_id).await, Vec::<String>::new());
    let cross_ws_err = test
        .execute_unchecked(&format!(
            "INSERT INTO synced_block_usages (org_id, synced_block_id, block_id, embedded_at) \
             VALUES ('{}', '{sb_id}', '{}', now())",
            test.org_id, other_card.id
        ))
        .await
        .expect_err("DB trigger must refuse cross-workspace usage");
    assert!(is_restrict_violation(&cross_ws_err), "got {cross_ws_err:?}");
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

/// Copies `board_id` as `duplicate_as`: the copy's identifier and its card's body.
async fn copy_board(
    store: &Store,
    board_id: &str,
    user_id: &str,
    duplicate_as: DuplicateAs,
) -> (String, Body) {
    let (copies, _) = store
        .duplicate_container(
            board_id,
            user_id,
            None,
            duplicate_as,
            &TITLES,
            CopyChanges::default(),
        )
        .await
        .expect("the board is copied");
    let card = copies
        .blocks
        .iter()
        .find(|block| block.block_type == BlockType::Card)
        .expect("the card is copied");
    let stored = store.get_block(&card.id).await.expect("the copy is stored");
    (
        copies.containers[0].id.clone(),
        stored.body.expect("the copy has its body"),
    )
}

#[tokio::test]
async fn a_copied_board_acts_on_its_copy_and_on_nothing_it_did_not_copy() {
    let test = common::setup().await;
    let user_id = common::user(&test, "button-copy").await;
    let ws = test.workspace_id.clone();
    common::works_in(&test, &ws, &user_id).await;
    let (board, card) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let (other, _) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let body = Body::from_stored(json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "Sprint 12"}]},
        button("New bug", &json!([
            {"type": "create_card", "boardId": board.id, "title": "Bug"},
            {"type": "open_target", "targetKind": "board", "containerId": other.id}
        ])),
        button("Backlog", &json!([
            {"type": "create_card", "boardId": other.id, "title": "Later"}
        ]))
    ]}));
    write_body(&test, &card.id, body, &user_id).await;

    let (copy, copied) = copy_board(&test, &board.id, &user_id, DuplicateAs::Copy).await;
    assert_eq!(
        steps_of(&copied, 1),
        json!([{"type": "create_card", "boardId": copy, "title": "Bug"}]),
        "the button makes cards on the copy, and leaves out the board it did not copy"
    );
    assert_eq!(
        copied.document()["content"][2],
        json!({"type": "paragraph", "content": [{"type": "text", "text": "Backlog"}]}),
        "a button that acted only on what was not copied is its label alone"
    );

    // A template, and a board made from it, each act on themselves.
    let (template, templated) = copy_board(&test, &board.id, &user_id, DuplicateAs::Template).await;
    assert_eq!(steps_of(&templated, 1)[0]["boardId"], json!(template));
    let (made, made_body) = copy_board(&test, &template, &user_id, DuplicateAs::Copy).await;
    assert_eq!(
        steps_of(&made_body, 1),
        json!([{"type": "create_card", "boardId": made, "title": "Bug"}]),
        "a board made from a template makes cards on itself"
    );

    let original = test
        .get_block(&card.id)
        .await
        .expect("the original is there")
        .body
        .expect("its body");
    assert_eq!(
        steps_of(&original, 1)[0]["boardId"],
        json!(board.id),
        "the original acts where it did"
    );
}

/// Milliseconds since the Unix epoch, now.
fn now_millis() -> i64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after the epoch");
    i64::try_from(since.as_millis()).expect("in range")
}

/// The rows of `table` whose `column` is `id`.
async fn rows_naming(store: &Store, table: &str, column: &str, id: &str) -> usize {
    store
        .texts_unchecked(&format!(
            "SELECT {column}::text FROM {table} WHERE {column} = '{id}'"
        ))
        .await
        .expect("counted")
        .len()
}

#[tokio::test]
async fn a_file_only_a_synced_block_shows_is_kept_until_nothing_shows_it() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sync-files").await;
    let ws = test.workspace_id.clone();
    let (board, _) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let stored_name = format!("{}.png", new_id());
    let file = fvoci_model::FileRecord {
        id: new_id(),
        container_id: board.id.clone(),
        path: format!("boards/{}/{stored_name}", board.id),
        stored_name,
        created_at: now_millis(),
        name: "Diagram".to_owned(),
        extension: ".png".to_owned(),
        size: 64,
        ..fvoci_model::FileRecord::default()
    };
    test.save_file_record(&file).await.expect("file recorded");
    let picture = Body::from_stored(json!({"type": "doc", "content": [
        {"type": "image", "attrs": {"fileId": file.stored_name}}
    ]}));
    let synced = make_synced(&test, &board, Some(&picture), &user_id).await;
    let is_there = async || {
        test.get_file_record(&board.id, &file.stored_name)
            .await
            .is_ok()
    };

    // A purge forgets what blocks gone for good showed, not what a synced block shows.
    test.purge_trash(0).await.expect("purged");
    test.collect_unreferenced_files(i64::MAX)
        .await
        .expect("collected");
    assert!(is_there().await, "a file a synced block shows is kept");

    // Nor while its board is in the trash, and the board brings it back shown.
    test.delete_container(&board.id, &user_id)
        .await
        .expect("board trashed");
    test.purge_trash(0).await.expect("purged");
    test.undelete_container(&board.id, &user_id)
        .await
        .expect("board restored");
    test.collect_unreferenced_files(i64::MAX)
        .await
        .expect("collected");
    assert!(
        is_there().await,
        "it is kept through the trash of its board"
    );

    let plain = BodyChange::Set(doc_body("No picture"));
    test.update_synced_block(&ws, &synced.id, None, &plain, synced.version)
        .await
        .expect("updated");
    test.collect_unreferenced_files(i64::MAX)
        .await
        .expect("collected");
    assert!(
        !is_there().await,
        "a file nothing shows any more is collected"
    );
}

#[tokio::test]
async fn a_synced_block_refuses_a_file_its_board_does_not_have() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sync-files-foreign").await;
    let ws = test.workspace_id.clone();
    let (board, _) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let picture = Body::from_stored(json!({"type": "doc", "content": [
        {"type": "image", "attrs": {"fileId": "not-recorded.png"}}
    ]}));
    let refused = test
        .create_synced_block(NewSyncedBlock {
            id: &new_id(),
            workspace_id: &ws,
            source_container_id: &board.id,
            title: "",
            body_json: Some(&picture),
            created_by: &user_id,
        })
        .await
        .expect_err("a file of no record is refused");
    assert!(
        matches!(
            refused,
            StoreError::InvalidBlock {
                source: fvoci_model::BlockError::BodyFileNotOfContainer,
                ..
            }
        ),
        "got {refused:?}"
    );
}

#[tokio::test]
async fn a_purge_forgets_what_a_host_and_a_source_kept() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sync-purge").await;
    let ws = test.workspace_id.clone();
    let (board, _) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;
    let (_, page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let synced = make_synced(&test, &board, Some(&doc_body("Purged")), &user_id)
        .await
        .id;
    write_body(&test, &page.id, embedding(&synced), &user_id).await;
    let usages = "synced_block_usages";

    // A host in the trash keeps its row until it is gone for good.
    test.delete_block(&page.id, &user_id)
        .await
        .expect("host trashed");
    assert_eq!(rows_naming(&test, usages, "block_id", &page.id).await, 1);
    test.purge_trash(now_millis() + 60_000)
        .await
        .expect("purged");
    assert_eq!(
        rows_naming(&test, usages, "block_id", &page.id).await,
        0,
        "a host gone for good embeds nothing"
    );

    // A source in the trash keeps its synced block until it is gone for good.
    test.delete_container(&board.id, &user_id)
        .await
        .expect("source trashed");
    let kept = test
        .texts_unchecked(&format!(
            "SELECT id::text FROM deleted_containers WHERE id = '{}' \
             AND synced_blocks @> '[{{\"id\": \"{synced}\"}}]'::jsonb",
            board.id
        ))
        .await
        .expect("read");
    assert_eq!(
        kept,
        std::slice::from_ref(&board.id),
        "the trash keeps the synced block"
    );
    test.purge_trash(now_millis() + 60_000)
        .await
        .expect("purged");
    assert_eq!(
        rows_naming(&test, "deleted_containers", "id", &board.id).await,
        0
    );
    assert_eq!(rows_naming(&test, "synced_blocks", "id", &synced).await, 0);
    assert!(
        test.undelete_container(&board.id, &user_id).await.is_err(),
        "nothing is left to bring back"
    );
}
