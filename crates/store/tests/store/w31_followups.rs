//! Store integration tests covering Wave 31 follow-ups:
//! - Deliverable 3 (`#392`): `personal_export` invalid UUID validation (`StoreError::InvalidId`),
//!   card template exclusion in `own_trash_watermark`, `TrashedTripSnapshot` states, and
//!   read-only `SELECT * FROM (WITH ...)` execution.
//! - Deliverable 4 (`#391`): `remove_member` cleans up removed member's `category_containers`
//!   rows (unless team access remains) and `delete_category_moving_to_default` moves filings
//!   atomically without violating lock order.
//! - Deliverable 6 (`#394`/`#395`): untitled trip day note mentions enqueue zero outbox rows.
//! - Deliverable 7 (`#398`): `note_added_to_container_batch` enqueues multiple recipients in one SQL call.

use fvoci_model::{
    Block, BlockType, Body, Category, CategoryType, Container, ContainerKind, ContainerMember,
    ContainerRole, ContainerVisibility, MinimumRole, new_id,
};
use fvoci_store::personal_export::{OwnBlocks, TrashedTripSnapshot, WatermarkScope};
use fvoci_store::{Store, StoreError};
use serde_json::json;

use crate::common;

async fn setup_member_with_category(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    name: &str,
) -> String {
    let category = Category {
        id: new_id(),
        name: name.to_owned(),
        user_id: user_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        category_type: CategoryType::Custom,
        ..Category::default()
    };
    store
        .create_category(&category)
        .await
        .expect("category created");
    category.id
}

#[tokio::test]
async fn personal_export_rejects_invalid_uuids() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "pe_invalid_id_user").await;
    let workspace_id = common::workspace(store).await;

    // Invalid UUIDs fail with StoreError::InvalidId instead of bubbling a database error.
    assert!(matches!(
        store
            .own_trashed_containers_page(("not-a-uuid", &workspace_id), None, 10)
            .await,
        Err(StoreError::InvalidId(_))
    ));
    assert!(matches!(
        store
            .live_containers_with_own_trash_page((&user_id, &workspace_id), Some("bad-id"), 10)
            .await,
        Err(StoreError::InvalidId(_))
    ));
    assert!(matches!(
        store.container_is_in_trash("bad-id", &workspace_id).await,
        Err(StoreError::InvalidId(_))
    ));
    assert!(matches!(
        store
            .personal_trashed_trip_snapshot((&user_id, &workspace_id, "bad-id"))
            .await,
        Err(StoreError::InvalidId(_))
    ));
    assert!(matches!(
        store
            .own_trash_watermark(("bad-id", &workspace_id), WatermarkScope::Current)
            .await,
        Err(StoreError::InvalidId(_))
    ));
    assert!(matches!(
        store
            .export_user_unit_progress_page("bad-id", None, 10)
            .await,
        Err(StoreError::InvalidId(_))
    ));
    assert!(matches!(
        store
            .export_user_unit_progress_page(&user_id, Some("bad-id"), 10)
            .await,
        Err(StoreError::InvalidId(_))
    ));

    test.teardown().await;
}

#[tokio::test]
async fn personal_export_trash_excludes_card_templates_and_distinguishes_missing_trip() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "pe_user").await;
    let workspace_id = common::workspace(store).await;
    let valid_id = new_id();

    // Missing trashed trip returns TrashedTripSnapshot::Missing.
    let missing = store
        .personal_trashed_trip_snapshot((&user_id, &workspace_id, &valid_id))
        .await
        .expect("missing trip query");
    assert!(matches!(missing, TrashedTripSnapshot::Missing));

    // Board with one regular card and one card template: both deleted -> watermark excludes template.
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.clone(),
        kind: ContainerKind::Board,
        visibility: ContainerVisibility::Private,
        title: "Trash Board".to_owned(),
        ..Container::default()
    };
    store
        .insert_container(&mut board, &user_id)
        .await
        .expect("board");
    store
        .save_member(&ContainerMember::new(
            &board.id,
            &user_id,
            ContainerRole::Admin,
        ))
        .await
        .expect("member");

    let mut real_card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Real Card".to_owned(),
        ..Block::default()
    };
    let mut template_card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Template Card".to_owned(),
        fields: serde_json::from_value(json!({"isTemplate": true})).expect("fields"),
        ..Block::default()
    };
    store
        .insert_block(&mut real_card, &user_id)
        .await
        .expect("real card");
    store
        .insert_block(&mut template_card, &user_id)
        .await
        .expect("template card");
    store
        .delete_block(&real_card.id, &user_id)
        .await
        .expect("delete real card");
    store
        .delete_block(&template_card.id, &user_id)
        .await
        .expect("delete template card");

    // Both `own_trash_watermark` and `own_trashed_blocks_page` succeed on the read-only path.
    let wm = store
        .own_trash_watermark((&user_id, &workspace_id), WatermarkScope::Current)
        .await
        .expect("watermark");
    assert_eq!(
        wm.block_count, 1,
        "card template excluded from trash watermark"
    );
    let page = store
        .own_trashed_blocks_page(
            OwnBlocks {
                container_id: &board.id,
                block_type: BlockType::Card,
                written_by: &user_id,
            },
            None,
            10,
            1_000_000,
        )
        .await
        .expect("trashed cards page");
    assert_eq!(
        page.blocks.len(),
        2,
        "raw page returns both rows; app layer filters templates"
    );
    let non_templates: Vec<&str> = page
        .blocks
        .iter()
        .filter(|b| !b.block.is_template())
        .map(|b| b.block.id.as_str())
        .collect();
    assert_eq!(non_templates, vec![real_card.id.as_str()]);

    test.teardown().await;
}

#[tokio::test]
async fn remove_member_cleans_up_sidebar_categories_unless_team_access_remains() {
    let test = common::setup().await;
    let store = &test.store;
    let admin = common::user(store, "cat_admin").await;
    let member = common::user(store, "cat_member").await;
    let workspace_id = common::workspace(store).await;
    test.add_workspace_member(&workspace_id, &admin, fvoci_model::WorkspaceRole::Admin)
        .await
        .expect("workspace admin");
    test.add_workspace_member(&workspace_id, &member, fvoci_model::WorkspaceRole::Member)
        .await
        .expect("workspace member");
    let board = &common::create_test_boards(store, &workspace_id, &admin, 1).await[0];
    let other_board = &common::create_test_boards(store, &workspace_id, &admin, 1).await[0];

    for b in [board, other_board] {
        store
            .save_member(&ContainerMember::new(&b.id, &member, ContainerRole::Editor))
            .await
            .expect("member added");
    }

    let admin_cat = setup_member_with_category(store, &workspace_id, &admin, "Admin Cat").await;
    let member_cat = setup_member_with_category(store, &workspace_id, &member, "Member Cat").await;
    store
        .add_update_category_container(&admin, &admin_cat, std::slice::from_ref(&board.id))
        .await
        .expect("admin filed");
    store
        .add_update_category_container(
            &member,
            &member_cat,
            &[board.id.clone(), other_board.id.clone()],
        )
        .await
        .expect("member filed");

    // Removing direct member without team access drops their category filing for `board` only.
    store
        .remove_member(&board.id, &member)
        .await
        .expect("remove member");
    let member_cats = store
        .get_user_category_containers(&member, &workspace_id)
        .await
        .expect("member categories");
    let filed: Vec<&str> = member_cats
        .iter()
        .flat_map(|c| c.container_metadata.iter().map(|m| m.container_id.as_str()))
        .collect();
    assert!(!filed.contains(&board.id.as_str()), "stale filing removed");
    assert!(
        filed.contains(&other_board.id.as_str()),
        "unrelated container filing kept"
    );
    let admin_cats = store
        .get_user_category_containers(&admin, &workspace_id)
        .await
        .expect("admin categories");
    assert!(
        admin_cats
            .iter()
            .flat_map(|c| c.container_metadata.iter())
            .any(|m| m.container_id == board.id),
        "other members' category filings are untouched"
    );

    // When the member still holds team access on `other_board`, removing direct membership keeps their filing.
    let team_id = store
        .create_team(&workspace_id, "Keepers", &admin)
        .await
        .expect("team");
    store
        .add_team_member(&workspace_id, &team_id, &member, &admin)
        .await
        .expect("team member");
    store
        .set_container_team(
            &workspace_id,
            &other_board.id,
            &team_id,
            Some(MinimumRole::Viewer),
            &admin,
        )
        .await
        .expect("team grant");
    store
        .remove_member(&other_board.id, &member)
        .await
        .expect("remove direct member with team access");
    let member_cats_after = store
        .get_user_category_containers(&member, &workspace_id)
        .await
        .expect("member categories after");
    assert!(
        member_cats_after
            .iter()
            .flat_map(|c| c.container_metadata.iter())
            .any(|m| m.container_id == other_board.id),
        "filing kept when team access remains"
    );

    test.teardown().await;
}

#[tokio::test]
async fn delete_category_moving_to_default_moves_filings_atomically_and_guards_self_delete() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "del_cat_user").await;
    let workspace_id = common::workspace(store).await;
    let board = &common::create_test_boards(store, &workspace_id, &user_id, 1).await[0];

    let default_cat = Category {
        id: new_id(),
        name: "Default".to_owned(),
        user_id: user_id.clone(),
        workspace_id: workspace_id.clone(),
        category_type: CategoryType::System,
        ..Category::default()
    };
    store
        .create_category(&default_cat)
        .await
        .expect("default category");
    let custom_cat = setup_member_with_category(store, &workspace_id, &user_id, "Custom").await;
    store
        .add_update_category_container(&user_id, &custom_cat, std::slice::from_ref(&board.id))
        .await
        .expect("filed");

    // Self-delete guard: passing default_cat as both arguments is a safe no-op.
    store
        .delete_category_moving_to_default(
            &default_cat.id,
            &default_cat.id,
            &user_id,
            &workspace_id,
        )
        .await
        .expect("self delete no-op");
    assert!(store.get_category(&default_cat.id).await.is_ok());

    // Deleting custom category moves its filing into default_cat atomically.
    store
        .delete_category_moving_to_default(&custom_cat, &default_cat.id, &user_id, &workspace_id)
        .await
        .expect("atomic move + delete");
    assert!(store.get_category(&custom_cat).await.is_err());
    let listed = store
        .get_user_category_containers(&user_id, &workspace_id)
        .await
        .expect("listed");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].category.id, default_cat.id);
    assert_eq!(listed[0].container_metadata.len(), 1);
    assert_eq!(listed[0].container_metadata[0].container_id, board.id);

    test.teardown().await;
}

#[tokio::test]
async fn trip_day_note_mentions_enqueue_no_outbox_and_batch_added_notifies_all_recipients() {
    let test = common::setup().await;
    let store = &test.store;
    let actor = common::user(store, "trip_actor").await;
    let r1 = common::user(store, "trip_r1").await;
    let r2 = common::user(store, "trip_r2").await;
    let workspace_id = common::workspace(store).await;

    // 1. Trip day note with @mention enqueues zero notification_outbox rows.
    let mut trip = Container {
        id: new_id(),
        workspace_id: workspace_id.clone(),
        kind: ContainerKind::Trip,
        visibility: ContainerVisibility::Private,
        title: "Autumn Trip".to_owned(),
        ..Container::default()
    };
    store
        .insert_container(&mut trip, &actor)
        .await
        .expect("trip");
    for uid in [&actor, &r1, &r2] {
        store
            .save_member(&ContainerMember::new(&trip.id, uid, ContainerRole::Editor))
            .await
            .expect("trip member");
    }
    let mut day_note = Block {
        id: new_id(),
        container_id: trip.id.clone(),
        block_type: BlockType::Page,
        title: String::new(),
        fields: serde_json::from_value(json!({
            "tripSectionKind": "day",
            "dayDate": "2026-10-01",
        }))
        .expect("trip day note fields"),
        body: Some(Body::from_stored(json!({
            "type": "doc",
            "content": [{"type": "paragraph", "content": [
                {"type": "mention", "attrs": {"id": r1, "label": "trip_r1"}}
            ]}]
        }))),
        ..Block::default()
    };
    store
        .insert_block(&mut day_note, &actor)
        .await
        .expect("day note");
    let outbox = store
        .system()
        .texts_unchecked(&format!(
            "SELECT COUNT(*)::text FROM notification_outbox WHERE container_id = '{}'",
            trip.id
        ))
        .await
        .expect("count outbox");
    assert_eq!(
        outbox[0], "0",
        "trip day note mention enqueues no outbox row"
    );

    // 2. Batch `note_added_to_container_batch` enqueues for r1 & r2 (skipping actor and bad IDs).
    store
        .note_added_to_container_batch(
            &trip.id,
            &[actor.clone(), r1.clone(), r2.clone(), "bad-id".to_owned()],
            &actor,
        )
        .await
        .expect("batch notify");
    let added = store
        .system()
        .texts_unchecked(&format!(
            "SELECT recipient_id::text FROM notification_outbox WHERE container_id = '{}' \
             AND kind = 'added_to_container' ORDER BY recipient_id",
            trip.id
        ))
        .await
        .expect("added outbox");
    let mut expected = vec![r1, r2];
    expected.sort();
    assert_eq!(added, expected, "batch inserted both recipients cleanly");

    test.teardown().await;
}
