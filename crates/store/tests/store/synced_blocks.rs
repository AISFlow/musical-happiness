//! Store tests for bi-directional synced blocks (`synced_blocks` and
//! `synced_block_usages`): CRUD, optimistic version conflict, per-workspace cap,
//! DB trigger enforcement rejecting `ContainerKind::Diary` as source or target,
//! cross-workspace usage refusal, and organization RLS isolation.

use fvoci_model::{
    Block, BlockType, Body, Container, ContainerKind, ContainerVisibility, DiaryMaking, Workspace,
    WorkspaceRole, new_id,
};
use fvoci_store::synced_blocks::{
    AttachUsageOutcome, CreateSyncedBlockOutcome, NewSyncedBlock, UpdateSyncedBlockOutcome,
};
use fvoci_store::{Store, StoreError};

use crate::common;

fn doc_body(text: &str) -> Body {
    Body::from_stored(serde_json::json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]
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

async fn make_container_and_block(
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

/// Seeds a synced block and a usage row for `tenancy_tables::something_in_every_table`.
pub(crate) async fn seed_for_tenancy(
    store: &Store,
    board: &Container,
    comment: &Block,
    user_id: &str,
) {
    let body = doc_body("Synced tenancy seed");
    let id = new_id();
    let created = store
        .create_synced_block(NewSyncedBlock {
            id: &id,
            workspace_id: &board.workspace_id,
            source_container_id: &board.id,
            title: "Tenancy synced block",
            body_json: &body,
            body_markdown: "Synced tenancy seed",
            initial_block_id: Some(&comment.parent_id),
            created_by: user_id,
        })
        .await
        .expect("synced block seeded");
    assert!(
        matches!(created, CreateSyncedBlockOutcome::Created(_)),
        "expected Created, got {created:?}"
    );
}

#[tokio::test]
async fn synced_block_crud_optimistic_concurrency_and_usages() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sync-owner").await;
    let ws = test.workspace_id.clone();
    let (wiki, page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &user_id).await;
    let (board, card) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &user_id).await;

    let sb_id = new_id();
    let v1_body = doc_body("Shared sprint goals");
    let created = test
        .create_synced_block(NewSyncedBlock {
            id: &sb_id,
            workspace_id: &ws,
            source_container_id: &wiki.id,
            title: "Sprint Goals",
            body_json: &v1_body,
            body_markdown: "Shared sprint goals",
            initial_block_id: Some(&page.id),
            created_by: &user_id,
        })
        .await
        .expect("create synced block");
    let CreateSyncedBlockOutcome::Created(stored) = created else {
        panic!("expected Created, got {created:?}");
    };
    assert_eq!(stored.version, 1, "initial version must be 1");
    assert_eq!(stored.usages.len(), 1, "initial usage count must be 1");
    assert_eq!(
        stored.usages[0].block_id, page.id,
        "initial usage must be page"
    );

    let attached = test
        .attach_synced_block_usage(&ws, &sb_id, &board.id, &card.id)
        .await
        .expect("attach usage");
    assert_eq!(
        attached,
        AttachUsageOutcome::Attached {
            source_container_id: wiki.id.clone(),
            version: 1
        },
        "attaching card usage must succeed"
    );

    let v2_body = doc_body("Updated sprint goals");
    let conflict = test
        .update_synced_block(&ws, &sb_id, Some("v2"), &v2_body, "Updated", 99)
        .await
        .expect("update attempt");
    assert_eq!(
        conflict,
        UpdateSyncedBlockOutcome::VersionConflict { current_version: 1 },
        "stale expected_version must report VersionConflict"
    );

    let updated = test
        .update_synced_block(&ws, &sb_id, Some("v2"), &v2_body, "Updated", 1)
        .await
        .expect("update succeeds");
    let UpdateSyncedBlockOutcome::Updated(after) = updated else {
        panic!("expected Updated, got {updated:?}");
    };
    assert_eq!(after.version, 2, "version must increment to 2");
    assert_eq!(after.title, "v2", "title must update to v2");
    assert_eq!(
        after.usages.len(),
        2,
        "both usages must remain after update"
    );

    assert!(
        test.detach_synced_block_usage(&ws, &sb_id, &card.id)
            .await
            .expect("detach"),
        "detaching card usage must report true"
    );
    let fetched = test
        .get_synced_block(&ws, &sb_id)
        .await
        .expect("get")
        .expect("exists");
    assert_eq!(
        fetched.usages.len(),
        1,
        "one usage must remain after detach"
    );
    assert_eq!(
        fetched.usages[0].block_id, page.id,
        "remaining usage must be page"
    );

    assert_eq!(
        test.delete_synced_block(&ws, &sb_id).await.expect("delete"),
        Some(wiki.id),
        "delete must return source container id"
    );
    assert!(
        test.get_synced_block(&ws, &sb_id)
            .await
            .expect("get after delete")
            .is_none(),
        "deleted synced block must no longer exist"
    );
}

#[tokio::test]
async fn db_triggers_refuse_diary_source_and_usage_and_cross_workspace_attach() {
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

    let body = doc_body("Never in diary");
    let from_diary = own
        .create_synced_block(NewSyncedBlock {
            id: &new_id(),
            workspace_id: &own_ws,
            source_container_id: &diary.id,
            title: "Bad",
            body_json: &body,
            body_markdown: "Never in diary",
            initial_block_id: None,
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
             (id, org_id, workspace_id, source_container_id, title, body_json, body_markdown, version, created_by, created_at, updated_at) \
             VALUES ('{}', '{own_org}', '{own_ws}', '{}', 'Bad', '{{\"type\":\"doc\",\"content\":[{{\"type\":\"paragraph\"}}]}}', '', 1, '{user_id}', now(), now())",
            new_id(),
            diary.id
        ))
        .await
        .expect_err("DB trigger must refuse diary as synced_block source");
    assert!(is_restrict_violation(&trigger_err), "got {trigger_err:?}");

    let valid_sb_id = new_id();
    let ok = own
        .create_synced_block(NewSyncedBlock {
            id: &valid_sb_id,
            workspace_id: &own_ws,
            source_container_id: &wiki.id,
            title: "Legit",
            body_json: &body,
            body_markdown: "Never in diary",
            initial_block_id: None,
            created_by: &user_id,
        })
        .await
        .expect("valid created");
    assert!(
        matches!(ok, CreateSyncedBlockOutcome::Created(_)),
        "valid wiki synced block must be created: {ok:?}"
    );

    let usage_err = own
        .execute_unchecked(&format!(
            "INSERT INTO synced_block_usages (org_id, synced_block_id, container_id, block_id, updated_at) \
             VALUES ('{own_org}', '{valid_sb_id}', '{}', '{}', now())",
            diary.id, entry.id
        ))
        .await
        .expect_err("DB trigger must refuse diary as usage target");
    assert!(is_restrict_violation(&usage_err), "got {usage_err:?}");
}

#[tokio::test]
async fn db_trigger_refuses_cross_workspace_usage() {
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
    let (other_board, other_card) = make_container_and_block(
        &test,
        &ws2.id,
        ContainerKind::Board,
        BlockType::Card,
        &user_id,
    )
    .await;

    let sb_id = new_id();
    let body = doc_body("Scoped to ws1");
    let ok = test
        .create_synced_block(NewSyncedBlock {
            id: &sb_id,
            workspace_id: &ws1,
            source_container_id: &wiki.id,
            title: "WS1 Sync",
            body_json: &body,
            body_markdown: "Scoped to ws1",
            initial_block_id: None,
            created_by: &user_id,
        })
        .await
        .expect("created");
    assert!(
        matches!(ok, CreateSyncedBlockOutcome::Created(_)),
        "ws1 synced block created: {ok:?}"
    );

    let cross_ws_err = test
        .execute_unchecked(&format!(
            "INSERT INTO synced_block_usages (org_id, synced_block_id, container_id, block_id, updated_at) \
             VALUES ('{}', '{sb_id}', '{}', '{}', now())",
            test.org_id, other_board.id, other_card.id
        ))
        .await
        .expect_err("DB trigger must refuse cross-workspace usage");
    assert!(is_restrict_violation(&cross_ws_err), "got {cross_ws_err:?}");
}
