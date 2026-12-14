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
use fvoci_store::{SYSTEM_ORG_ID, SYSTEM_WORKSPACE_ID, Store, StoreError};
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

async fn setup_default_category(store: &Store, workspace_id: &str, user_id: &str) -> String {
    let category = Category {
        id: new_id(),
        name: "Default".to_owned(),
        user_id: user_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        category_type: CategoryType::System,
        ..Category::default()
    };
    store
        .create_category(&category)
        .await
        .expect("default category created");
    category.id
}

async fn filed_container_ids(store: &Store, user_id: &str, workspace_id: &str) -> Vec<String> {
    store
        .get_user_category_containers(user_id, workspace_id)
        .await
        .expect("categories")
        .into_iter()
        .flat_map(|c| c.container_metadata.into_iter().map(|m| m.container_id))
        .collect()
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
    let filed = filed_container_ids(store, &member, &workspace_id).await;
    assert!(!filed.contains(&board.id), "stale filing removed");
    assert!(
        filed.contains(&other_board.id),
        "unrelated container filing kept"
    );
    assert!(
        filed_container_ids(store, &admin, &workspace_id)
            .await
            .contains(&board.id),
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
    let removed_change = store
        .remove_member(&other_board.id, &member)
        .await
        .expect("remove direct member with team access");
    assert_eq!(removed_change, fvoci_store::MemberChange::Done);
    assert!(
        matches!(
            store
                .get_member_for_container(&other_board.id, &member)
                .await,
            Err(StoreError::NotFound(_))
        ),
        "direct membership row must be removed even while team access remains"
    );
    assert!(
        filed_container_ids(store, &member, &workspace_id)
            .await
            .contains(&other_board.id),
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
    let noop = store
        .delete_category_moving_to_default(
            &default_cat.id,
            &default_cat.id,
            &user_id,
            &workspace_id,
        )
        .await
        .expect("self delete no-op");
    assert_eq!(noop.moved, Vec::<String>::new());
    assert!(store.get_category(&default_cat.id).await.is_ok());

    // Deleting custom category moves its filing into default_cat atomically.
    let outcome = store
        .delete_category_moving_to_default(&custom_cat, &default_cat.id, &user_id, &workspace_id)
        .await
        .expect("atomic move + delete");
    assert_eq!(outcome.moved, vec![board.id.clone()]);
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
async fn postgres_rejects_cross_workspace_category_containers_inserts_and_updates() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "cross_ws_cat_user").await;
    let ws_a = common::workspace(store).await;
    let ws_b = common::workspace(store).await;
    let board_a = &common::create_test_boards(store, &ws_a, &user_id, 1).await[0];
    let board_b = &common::create_test_boards(store, &ws_b, &user_id, 1).await[0];
    let cat_a = setup_member_with_category(store, &ws_a, &user_id, "Cat A").await;
    let cat_b = setup_member_with_category(store, &ws_b, &user_id, "Cat B").await;
    let org_id = store.tenant().org_id().expect("org");

    // Direct INSERT of ws_b's board into ws_a's category is refused by the trigger.
    let bad_insert = store
        .execute_unchecked(&format!(
            "INSERT INTO category_containers \
             (id, user_id, category_id, container_id, created_at, updated_at, org_id) \
             VALUES ('{}', '{user_id}', '{cat_a}', '{}', now(), now(), '{org_id}')",
            new_id(),
            board_b.id
        ))
        .await
        .expect_err("cross-workspace INSERT must fail");
    assert!(
        common::refused_over_a_foreign_key(&bad_insert),
        "expected foreign_key_violation from trigger: {bad_insert:?}"
    );

    // Valid same-workspace filing succeeds, and updating its category_id or container_id
    // across workspaces is refused by the trigger.
    store
        .add_update_category_container(&user_id, &cat_a, std::slice::from_ref(&board_a.id))
        .await
        .expect("same-workspace filing succeeds");
    let bad_update_cat = store
        .execute_unchecked(&format!(
            "UPDATE category_containers SET category_id = '{cat_b}' \
             WHERE user_id = '{user_id}' AND container_id = '{}'",
            board_a.id
        ))
        .await
        .expect_err("cross-workspace UPDATE of category_id must fail");
    assert!(
        common::refused_over_a_foreign_key(&bad_update_cat),
        "expected foreign_key_violation on category_id update: {bad_update_cat:?}"
    );
    let bad_update_container = store
        .execute_unchecked(&format!(
            "UPDATE category_containers SET container_id = '{}' \
             WHERE user_id = '{user_id}' AND category_id = '{cat_a}'",
            board_b.id
        ))
        .await
        .expect_err("cross-workspace UPDATE of container_id must fail");
    assert!(
        common::refused_over_a_foreign_key(&bad_update_container),
        "expected foreign_key_violation on container_id update: {bad_update_container:?}"
    );

    // Parent-row immutability: moving a category or container to another workspace cannot
    // break an existing filing.
    let moved_cat = store
        .execute_unchecked(&format!(
            "UPDATE categories SET workspace_id = '{ws_b}' WHERE id = '{cat_a}'"
        ))
        .await
        .expect_err("updating categories.workspace_id must fail");
    assert!(is_restrict_violation(&moved_cat), "cat: {moved_cat:?}");
    let moved_container = store
        .execute_unchecked(&format!(
            "UPDATE containers SET workspace_id = '{ws_b}' WHERE id = '{}'",
            board_a.id
        ))
        .await
        .expect_err("updating containers.workspace_id must fail");
    assert!(
        is_restrict_violation(&moved_container),
        "container: {moved_container:?}"
    );
    assert_builtin_template_filing_rules(store, &user_id, &ws_a, &org_id).await;
    test.teardown().await;
}

fn is_restrict_violation(err: &StoreError) -> bool {
    matches!(
        err,
        StoreError::Database(sqlx::Error::Database(db)) if db.code().as_deref() == Some("23001")
    )
}

async fn assert_builtin_template_filing_rules(
    store: &Store,
    user_id: &str,
    ws_id: &str,
    org_id: &str,
) {
    let system_org = store.for_org(SYSTEM_ORG_ID).expect("system org");
    let mut builtin_tpl = Container {
        id: new_id(),
        workspace_id: SYSTEM_WORKSPACE_ID.to_owned(),
        visibility: ContainerVisibility::Open,
        is_template: true,
        ..Container::default()
    };
    system_org
        .insert_container(&mut builtin_tpl, "")
        .await
        .expect("built-in template stored");
    let mut non_builtin_sys = Container {
        id: new_id(),
        workspace_id: SYSTEM_WORKSPACE_ID.to_owned(),
        visibility: ContainerVisibility::Open,
        is_template: false,
        ..Container::default()
    };
    system_org
        .insert_container(&mut non_builtin_sys, user_id)
        .await
        .expect("non-built-in system board stored");
    let default_cat = setup_default_category(store, ws_id, user_id).await;
    let tpl_cat = setup_member_with_category(store, ws_id, user_id, "Tpl Cat").await;
    store
        .add_update_category_container(user_id, &tpl_cat, std::slice::from_ref(&builtin_tpl.id))
        .await
        .expect("built-in template filed");
    let moved = store
        .delete_category_moving_to_default(&tpl_cat, &default_cat, user_id, ws_id)
        .await
        .expect("built-in template moves to default on category delete");
    assert_eq!(moved.moved, vec![builtin_tpl.id.clone()], "moved builtin");
    assert!(
        filed_container_ids(store, user_id, ws_id)
            .await
            .contains(&builtin_tpl.id),
        "built-in template filed in default category"
    );
    let unset_builtin = system_org
        .execute_unchecked(&format!(
            "UPDATE containers SET is_builtin = false WHERE id = '{}'",
            builtin_tpl.id
        ))
        .await
        .expect_err("unsetting containers.is_builtin must fail");
    assert!(
        is_restrict_violation(&unset_builtin),
        "unset is_builtin: {unset_builtin:?}"
    );
    let non_builtin_err = store
        .execute_unchecked(&format!(
            "INSERT INTO category_containers \
             (id, user_id, category_id, container_id, created_at, updated_at, org_id) \
             VALUES ('{}', '{user_id}', '{default_cat}', '{}', now(), now(), '{org_id}')",
            new_id(),
            non_builtin_sys.id
        ))
        .await
        .expect_err("non-built-in system-org board must be refused");
    assert!(
        common::refused_over_a_foreign_key(&non_builtin_err),
        "non-built-in system board: {non_builtin_err:?}"
    );
}

#[tokio::test]
async fn delete_category_moving_to_default_preserves_other_moves_and_avoids_deadlock() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "race_cat_user").await;
    let workspace_id = common::workspace(store).await;
    let boards = common::create_test_boards(store, &workspace_id, &user_id, 2).await;
    let (board_stay, board_move) = (&boards[0].id, &boards[1].id);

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
    let cat_x = setup_member_with_category(store, &workspace_id, &user_id, "Cat X").await;
    let cat_y = setup_member_with_category(store, &workspace_id, &user_id, "Cat Y").await;

    // File both boards in X, then move board_move to Y before deleting X.
    store
        .add_update_category_container(&user_id, &cat_x, &[board_stay.clone(), board_move.clone()])
        .await
        .expect("filed in X");
    store
        .add_update_category_container(&user_id, &cat_y, std::slice::from_ref(board_move))
        .await
        .expect("moved to Y");
    let outcome = store
        .delete_category_moving_to_default(&cat_x, &default_cat.id, &user_id, &workspace_id)
        .await
        .expect("delete X");
    assert_eq!(outcome.moved, vec![board_stay.clone()]);

    let listed = store
        .get_user_category_containers(&user_id, &workspace_id)
        .await
        .expect("listed");
    let cat_of = |cid: &str| {
        listed
            .iter()
            .find(|c| c.container_metadata.iter().any(|m| m.container_id == cid))
            .map(|c| c.category.id.as_str())
    };
    assert_eq!(
        cat_of(board_move),
        Some(cat_y.as_str()),
        "moved board stays in Y"
    );
    assert_eq!(
        cat_of(board_stay),
        Some(default_cat.id.as_str()),
        "remaining board moved to Default"
    );

    // Concurrent move-to-default + delete-category completes with zero 40P01 deadlocks.
    for i in 0..8 {
        let doomed =
            setup_member_with_category(store, &workspace_id, &user_id, &format!("D{i}")).await;
        store
            .add_update_category_container(&user_id, &doomed, std::slice::from_ref(board_stay))
            .await
            .expect("filed in doomed");
        let (move_res, del_res) = tokio::join!(
            store.add_update_category_container(
                &user_id,
                &default_cat.id,
                std::slice::from_ref(board_stay)
            ),
            store.delete_category_moving_to_default(
                &doomed,
                &default_cat.id,
                &user_id,
                &workspace_id
            ),
        );
        move_res.expect("concurrent move succeeds without deadlock");
        del_res.expect("concurrent delete succeeds without deadlock");
    }

    test.teardown().await;
}

#[tokio::test]
async fn file_container_in_default_category_if_member_preserves_custom_and_skips_removed() {
    let test = common::setup().await;
    let store = &test.store;
    let owner = common::user(store, "file_owner").await;
    let member = common::user(store, "file_member").await;
    let removed = common::user(store, "file_removed").await;
    let workspace_id = common::workspace(store).await;
    let board = &common::create_test_boards(store, &workspace_id, &owner, 1).await[0];

    store
        .save_member(&ContainerMember::new(
            &board.id,
            &member,
            ContainerRole::Editor,
        ))
        .await
        .expect("member added");

    let member_default = setup_default_category(store, &workspace_id, &member).await;
    let member_custom = setup_member_with_category(store, &workspace_id, &member, "Custom").await;
    let removed_default = setup_default_category(store, &workspace_id, &removed).await;

    // 1. Non-member / removed member gets zero stale rows.
    let filed_removed = store
        .file_container_in_default_category_if_member(
            &removed,
            &workspace_id,
            &board.id,
            &removed_default,
        )
        .await
        .expect("removed check");
    assert!(!filed_removed, "non-member must not receive stale filing");
    assert_eq!(
        filed_container_ids(store, &removed, &workspace_id).await,
        Vec::<String>::new()
    );

    // 2. Member who already dragged board into Custom keeps Custom placement.
    store
        .add_update_category_container(&member, &member_custom, std::slice::from_ref(&board.id))
        .await
        .expect("custom filing");
    let overwritten = store
        .file_container_in_default_category_if_member(
            &member,
            &workspace_id,
            &board.id,
            &member_default,
        )
        .await
        .expect("do nothing on existing filing");
    assert!(!overwritten, "existing custom placement must be preserved");
    let member_cats = store
        .get_user_category_containers(&member, &workspace_id)
        .await
        .expect("member cats");
    let in_custom = member_cats
        .iter()
        .find(|c| c.category.id == member_custom)
        .expect("custom cat")
        .container_metadata
        .iter()
        .any(|m| m.container_id == board.id);
    assert!(in_custom, "board remains in custom category");

    // 3. Unfiled active member is filed into default category cleanly.
    let board2 = &common::create_test_boards(store, &workspace_id, &owner, 1).await[0];
    store
        .save_member(&ContainerMember::new(
            &board2.id,
            &member,
            ContainerRole::Viewer,
        ))
        .await
        .expect("member added to board2");
    let inserted = store
        .file_container_in_default_category_if_member(
            &member,
            &workspace_id,
            &board2.id,
            &member_default,
        )
        .await
        .expect("insert default filing");
    assert!(inserted, "active unfiled member gets default filing");

    test.teardown().await;
}

fn mention_body(user_id: &str, label: &str) -> Body {
    Body::from_stored(json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [
            {"type": "mention", "attrs": {"userId": user_id, "label": label}}
        ]}]
    }))
}

#[tokio::test]
async fn trip_day_note_mentions_enqueue_no_outbox_and_batch_added_notifies_all_recipients() {
    let test = common::setup().await;
    let store = &test.store;
    let actor = common::user(store, "trip_actor").await;
    let r1 = common::user(store, "trip_r1").await;
    let r2 = common::user(store, "trip_r2").await;
    let workspace_id = common::workspace(store).await;

    // 1. Trip day note with real `@mention` (`attrs.userId`) enqueues zero notification_outbox rows.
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
        body: Some(mention_body(&r1, "trip_r1")),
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

    // Positive control: the exact same mention body on a regular board card enqueues 1 row for r1.
    let board = &common::create_test_boards(store, &workspace_id, &actor, 1).await[0];
    let mut card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Board Card".to_owned(),
        body: Some(mention_body(&r1, "trip_r1")),
        ..Block::default()
    };
    store
        .insert_block(&mut card, &actor)
        .await
        .expect("board card");
    let board_outbox = store
        .system()
        .texts_unchecked(&format!(
            "SELECT recipient_id::text FROM notification_outbox WHERE container_id = '{}'",
            board.id
        ))
        .await
        .expect("board outbox");
    assert_eq!(
        board_outbox,
        vec![r1.clone()],
        "board card mention must enqueue outbox row for mentioned user"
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

#[tokio::test]
async fn category_writes_reject_invalid_ids_and_put_guards_removed_private_member() {
    let test = common::setup().await;
    let store = &test.store;
    let admin = common::user(store, "put_admin").await;
    let member = common::user(store, "put_member").await;
    let workspace_id = common::workspace(store).await;
    let missing_cat = new_id();

    // Invalid UUIDs fail with StoreError::InvalidId even when the category does not exist.
    assert!(matches!(
        store
            .delete_category_moving_to_default("bad-id", &missing_cat, &admin, &workspace_id)
            .await,
        Err(StoreError::InvalidId(_))
    ));
    assert!(matches!(
        store
            .reorder_category_containers(&missing_cat, vec!["bad-id".to_owned()])
            .await,
        Err(StoreError::InvalidId(_))
    ));
    assert!(matches!(
        store
            .reorder_category_containers("bad-id", vec![new_id()])
            .await,
        Err(StoreError::InvalidId(_))
    ));
    assert_eq!(
        store
            .reorder_category_containers(&missing_cat, Vec::new())
            .await
            .expect("empty reorder is a no-op"),
        Vec::<String>::new()
    );

    // Private board: member can file while a member, and loses put access once removed.
    let mut private_board = Container {
        id: new_id(),
        workspace_id: workspace_id.clone(),
        kind: ContainerKind::Board,
        visibility: ContainerVisibility::Private,
        title: "Private Filing Board".to_owned(),
        ..Container::default()
    };
    store
        .insert_container(&mut private_board, &admin)
        .await
        .expect("private board");
    store
        .save_member(&ContainerMember::new(
            &private_board.id,
            &admin,
            ContainerRole::Admin,
        ))
        .await
        .expect("admin member");
    store
        .save_member(&ContainerMember::new(
            &private_board.id,
            &member,
            ContainerRole::Editor,
        ))
        .await
        .expect("member added");
    let cat_id = setup_member_with_category(store, &workspace_id, &member, "Private Cat").await;
    let update = fvoci_model::CategoryContainerUpdate {
        index: Some(0),
        hidden: Some(false),
    };
    store
        .put_category_container(&member, &workspace_id, &cat_id, &private_board.id, &update)
        .await
        .expect("active member may file private board");

    // Concurrent remove_member + put_category_container never leaves a stale filing behind.
    let (rem_res, _put_res) = tokio::join!(
        store.remove_member(&private_board.id, &member),
        store.put_category_container(&member, &workspace_id, &cat_id, &private_board.id, &update),
    );
    assert_eq!(
        rem_res.expect("remove succeeds"),
        fvoci_store::MemberChange::Done
    );
    let err = store
        .put_category_container(&member, &workspace_id, &cat_id, &private_board.id, &update)
        .await
        .expect_err("removed member must be refused filing on private board");
    assert!(err.is_not_found(), "got {err:?}");
    let after = filed_container_ids(store, &member, &workspace_id).await;
    assert_eq!(
        after,
        Vec::<String>::new(),
        "no stale filing remains after concurrent remove_member: {after:?}"
    );

    test.teardown().await;
}

#[tokio::test]
async fn put_category_container_allows_workspace_admin_on_private_board() {
    let test = common::setup().await;
    let store = &test.store;
    let owner = common::user(store, "ws_priv_owner").await;
    let ws_admin = common::user(store, "ws_priv_admin").await;
    let workspace_id = common::workspace(store).await;
    test.add_workspace_member(&workspace_id, &ws_admin, fvoci_model::WorkspaceRole::Admin)
        .await
        .expect("workspace admin");
    let mut private_board = Container {
        id: new_id(),
        workspace_id: workspace_id.clone(),
        kind: ContainerKind::Board,
        visibility: ContainerVisibility::Private,
        title: "Admin Visible Private Board".to_owned(),
        ..Container::default()
    };
    store
        .insert_container(&mut private_board, &owner)
        .await
        .expect("private board");
    let cat_id = setup_member_with_category(store, &workspace_id, &ws_admin, "Admin Cat").await;
    store
        .put_category_container(
            &ws_admin,
            &workspace_id,
            &cat_id,
            &private_board.id,
            &fvoci_model::CategoryContainerUpdate {
                index: Some(0),
                hidden: Some(true),
            },
        )
        .await
        .expect("workspace admin may file private workspace board");
    assert_eq!(
        filed_container_ids(store, &ws_admin, &workspace_id).await,
        vec![private_board.id]
    );
    test.teardown().await;
}
