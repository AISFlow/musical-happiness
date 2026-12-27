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
    Block, BlockType, Body, CategoryContainerUpdate, Container, ContainerKind, ContainerRole,
    ContainerVisibility, MinimumRole, WorkspaceRole, new_id,
};
use fvoci_store::personal_export::{OwnBlocks, TrashedTripSnapshot, WatermarkScope};
use fvoci_store::{MemberChange, SYSTEM_ORG_ID, SYSTEM_WORKSPACE_ID, Store, StoreError};
use serde_json::json;

use crate::calls::{exact_not_found, not_found, read};
use crate::categories::{Sidebar, ids};
use crate::common;
use crate::rows::{member, new_block, save_members, users};

/// Asserts that the store refused text that is not an identifier.
#[track_caller]
fn invalid_id<T>(answer: Result<T, StoreError>) {
    match answer {
        Err(StoreError::InvalidId(_)) => {}
        Err(error) => panic!("refused, but as {error:?}"),
        Ok(_) => panic!("it is not an identifier"),
    }
}

/// Stores a private container of the workspace, of which the user is the creator alone.
async fn private(store: &Store, workspace_id: &str, kind: ContainerKind, user_id: &str) -> String {
    let mut container = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        kind,
        visibility: ContainerVisibility::Private,
        title: "Private".to_owned(),
        ..Container::default()
    };
    let stored = store.insert_container(&mut container, user_id).await;
    stored.expect("the container is stored");
    container.id
}

/// Invalid UUIDs fail with `StoreError::InvalidId` instead of bubbling a database error.
#[tokio::test]
async fn personal_export_rejects_invalid_uuids() {
    let test = common::setup().await;
    let user = common::user(&test, "pe_invalid_id_user").await;
    let ws = common::workspace(&test).await;
    let bad = "bad-id";
    invalid_id(test.own_trashed_containers_page((bad, &ws), None, 10).await);
    let live = test.live_containers_with_own_trash_page((&user, &ws), Some(bad), 10);
    invalid_id(live.await);
    invalid_id(test.container_is_in_trash(bad, &ws).await);
    let trip = test.personal_trashed_trip_snapshot((&user, &ws, bad)).await;
    invalid_id(trip);
    let current = WatermarkScope::Current;
    invalid_id(test.own_trash_watermark((bad, &ws), current).await);
    invalid_id(test.export_user_unit_progress_page(bad, None, 10).await);
    invalid_id(
        test.export_user_unit_progress_page(&user, Some(bad), 10)
            .await,
    );
}

#[tokio::test]
async fn personal_export_trash_excludes_card_templates_and_distinguishes_missing_trip() {
    let test = common::setup().await;
    let user = common::user(&test, "pe_user").await;
    let ws = common::workspace(&test).await;
    let nothing = new_id();
    let trip = test.personal_trashed_trip_snapshot((&user, &ws, &nothing));
    let trip = trip.await.expect("missing trip query");
    assert!(matches!(trip, TrashedTripSnapshot::Missing));

    // Board with one regular card and one card template: both deleted -> watermark excludes template.
    let board = private(&test, &ws, ContainerKind::Board, &user).await;
    save_members(&test, &[member(&board, &user, ContainerRole::Admin)]).await;
    let template = Block {
        fields: serde_json::from_value(json!({"isTemplate": true})).expect("fields"),
        ..new_block(&board, "", BlockType::Card)
    };
    let mut cards = [new_block(&board, "", BlockType::Card), template];
    common::insert_blocks(&test, &mut cards, &user).await;
    common::delete_blocks(&test, &cards, &user).await;

    // Both `own_trash_watermark` and `own_trashed_blocks_page` succeed on the read-only path.
    let watermark = test.own_trash_watermark((&user, &ws), WatermarkScope::Current);
    let watermark = watermark.await.expect("watermark");
    assert_eq!(watermark.block_count, 1, "the card template is left out");
    let own = OwnBlocks {
        container_id: &board,
        block_type: BlockType::Card,
        written_by: &user,
    };
    let page = test.own_trashed_blocks_page(own, None, 10, 1_000_000).await;
    let blocks = page.expect("trashed cards page").blocks;
    assert_eq!(
        blocks.len(),
        2,
        "the app leaves out templates of a raw page"
    );
    let not_templates = blocks.iter().filter(|one| !one.block.is_template());
    let not_templates: Vec<&str> = not_templates.map(|one| &*one.block.id).collect();
    assert_eq!(not_templates, [&cards[0].id]);
}

#[tokio::test]
async fn remove_member_cleans_up_sidebar_categories_unless_team_access_remains() {
    let test = common::setup().await;
    let [admin, user] = users(&test, ["cat_admin", "cat_member"]).await;
    let ws = common::workspace(&test).await;
    for (user_id, role) in [
        (&admin, WorkspaceRole::Admin),
        (&user, WorkspaceRole::Member),
    ] {
        let added = test.add_workspace_member(&ws, user_id, role).await;
        added.expect("a member of the workspace");
    }
    let of_admin = Sidebar::of(&test, &admin, &ws);
    let of_member = Sidebar::of(&test, &user, &ws);
    let [board, other] = of_admin.boards().await;
    let editor = ContainerRole::Editor;
    let members = [member(&board, &user, editor), member(&other, &user, editor)];
    save_members(&test, &members).await;
    let [theirs, own] = [
        of_admin.custom("Admin Cat").await,
        of_member.custom("Member Cat").await,
    ];
    of_admin.file(&theirs, &[&board]).await;
    of_member.file(&own, &[&board, &other]).await;

    // Removing direct member without team access drops their category filing for `board` only,
    // and nobody else's.
    let removed = test.remove_member(&board, &user).await;
    assert_eq!(removed.expect("asked"), MemberChange::Done);
    let filed = [(own, other.clone())];
    assert_eq!(of_member.filed().await, filed);
    assert_eq!(of_admin.filed().await, [(theirs, board)]);

    // When the member still holds team access on `other`, removing direct membership keeps
    // their filing.
    let team = test
        .create_team(&ws, "Keepers", &admin)
        .await
        .expect("team");
    let joined = test.add_team_member(&ws, &team, &user, &admin).await;
    joined.expect("team member");
    let viewer = Some(MinimumRole::Viewer);
    let granted = test.set_container_team(&ws, &other, &team, viewer, &admin);
    granted.await.expect("team grant");
    let removed = test.remove_member(&other, &user).await;
    assert_eq!(removed.expect("asked"), MemberChange::Done);
    exact_not_found(test.get_member_for_container(&other, &user).await);
    assert_eq!(of_member.filed().await, filed, "team access remains");
}

impl Sidebar {
    /// Deletes the category, whose boards go to the default one: which those are.
    async fn delete_to(&self, category_id: &str, default_id: &str) -> Vec<String> {
        let (user, workspace) = (&self.user, &self.workspace);
        let deleted =
            self.store
                .delete_category_moving_to_default(category_id, default_id, user, workspace);
        deleted.await.expect("deleted without a deadlock").moved
    }
}

#[tokio::test]
async fn delete_category_moving_to_default_moves_filings_atomically_and_guards_self_delete() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let [board] = sidebar.boards().await;
    let default = sidebar.default().await;
    let custom = sidebar.custom("Custom").await;
    sidebar.file(&custom, &[&board]).await;

    // Self-delete guard: passing the default one as both arguments is a safe no-op.
    assert_eq!(sidebar.delete_to(&default, &default).await, [""; 0]);
    test.get_category(&default)
        .await
        .expect("it is there still");

    // Deleting custom category moves its filing into the default one atomically.
    let moved = sidebar.delete_to(&custom, &default).await;
    assert_eq!(moved, std::slice::from_ref(&board));
    exact_not_found(test.get_category(&custom).await);
    assert_eq!(sidebar.listed().await.len(), 1, "the default one");
    assert_eq!(sidebar.filed().await, [(default, board)]);
}

/// Asserts that the database refuses the statement, with this state.
async fn refused(store: &Store, state: &str, statement: String) {
    let refused = store.execute_unchecked(&statement).await;
    let Err(StoreError::Database(sqlx::Error::Database(error))) = refused else {
        panic!("refused by the database: {statement}: {refused:?}");
    };
    assert_eq!(error.code().as_deref(), Some(state), "{statement}: {error}");
}

const FOREIGN_KEY: &str = "23503";
const RESTRICT: &str = "23001";

#[tokio::test]
async fn postgres_rejects_cross_workspace_category_containers_inserts_and_updates() {
    let test = common::setup().await;
    let here = Sidebar::start(&test).await;
    let user = &here.user;
    let there = Sidebar::of(&test, user, &common::workspace(&test).await);
    let ([board], [board_there]) = (here.boards().await, there.boards().await);
    let category = here.custom("Cat A").await;
    let category_there = there.custom("Cat B").await;
    let org_id = &test.org_id;
    let filing = |category: &str, board: &str| {
        let id = new_id();
        format!(
            "INSERT INTO category_containers \
             (id, user_id, category_id, container_id, created_at, updated_at, org_id) \
             VALUES ('{id}', '{user}', '{category}', '{board}', now(), now(), '{org_id}')"
        )
    };
    // The trigger refuses a board of one workspace in a category of another, however it
    // would come there.
    refused(&test, FOREIGN_KEY, filing(&category, &board_there)).await;
    here.file(&category, &[&board]).await;
    let update = format!("UPDATE category_containers SET category_id = '{category_there}'");
    let update = format!("{update} WHERE user_id = '{user}' AND container_id = '{board}'");
    refused(&test, FOREIGN_KEY, update).await;
    let update = format!("UPDATE category_containers SET container_id = '{board_there}'");
    let update = format!("{update} WHERE user_id = '{user}' AND category_id = '{category}'");
    refused(&test, FOREIGN_KEY, update).await;
    // Parent-row immutability: moving a category or container to another workspace cannot
    // break an existing filing.
    for (table, id) in [("categories", &category), ("containers", &board)] {
        let to = &there.workspace;
        let update = format!("UPDATE {table} SET workspace_id = '{to}' WHERE id = '{id}'");
        refused(&test, RESTRICT, update).await;
    }

    // Of the boards of the system's organization, the built-in templates alone are filed.
    let system = test.for_org(SYSTEM_ORG_ID).expect("system org");
    let [mut builtin, mut plain] = [true, false].map(|is_template| Container {
        id: new_id(),
        workspace_id: SYSTEM_WORKSPACE_ID.to_owned(),
        visibility: ContainerVisibility::Open,
        is_template,
        ..Container::default()
    });
    let stored = system.insert_container(&mut builtin, "").await;
    stored.expect("built-in template stored");
    let stored = system.insert_container(&mut plain, user).await;
    stored.expect("non-built-in system board stored");
    let default = here.default().await;
    let custom = here.custom("Tpl Cat").await;
    here.file(&custom, &[&builtin.id]).await;
    let moved = here.delete_to(&custom, &default).await;
    assert_eq!(moved, std::slice::from_ref(&builtin.id));
    let filed = (default.clone(), builtin.id.clone());
    assert!(here.filed().await.contains(&filed), "in the default one");
    let id = &builtin.id;
    let unset = format!("UPDATE containers SET is_builtin = false WHERE id = '{id}'");
    refused(&system, RESTRICT, unset).await;
    refused(&test, FOREIGN_KEY, filing(&default, &plain.id)).await;
}

#[tokio::test]
async fn delete_category_moving_to_default_preserves_other_moves_and_avoids_deadlock() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let [stays, taken] = sidebar.boards().await;
    let default = sidebar.default().await;
    let x = sidebar.custom("Cat X").await;
    let y = sidebar.custom("Cat Y").await;
    // File both boards in X, then move one to Y before deleting X.
    sidebar.file(&x, &[&stays, &taken]).await;
    sidebar.file(&y, &[&taken]).await;
    let moved = sidebar.delete_to(&x, &default).await;
    assert_eq!(moved, std::slice::from_ref(&stays));
    let mut filed = sidebar.filed().await;
    filed.sort();
    let mut expected = [(y, taken), (default.clone(), stays.clone())];
    expected.sort();
    assert_eq!(filed, expected, "the moved one stays in Y");

    // Concurrent move-to-default + delete-category completes with zero 40P01 deadlocks.
    for index in 0..8 {
        let doomed = sidebar.custom(&format!("D{index}")).await;
        sidebar.file(&doomed, &[&stays]).await;
        let to_default = [&*stays];
        tokio::join!(
            sidebar.file(&default, &to_default),
            sidebar.delete_to(&doomed, &default),
        );
    }
}

#[tokio::test]
async fn file_container_in_default_category_if_member_preserves_custom_and_skips_removed() {
    let test = common::setup().await;
    let of_owner = Sidebar::start(&test).await;
    let of_member = of_owner.of_another("file_member").await;
    let of_removed = of_owner.of_another("file_removed").await;
    let [board, unfiled] = of_owner.boards().await;
    let members = [&board, &unfiled].map(|id| member(id, &of_member.user, ContainerRole::Editor));
    save_members(&test, &members).await;
    let default = of_member.default().await;
    let custom = of_member.custom("Custom").await;
    let default_of_removed = of_removed.default().await;
    let file = async |sidebar: &Sidebar, board: &str, default: &str| {
        let (user, ws) = (&sidebar.user, &sidebar.workspace);
        let filed = test.file_container_in_default_category_if_member(user, ws, board, default);
        filed.await.expect("asked")
    };

    // 1. Non-member / removed member gets zero stale rows.
    let is_filed = file(&of_removed, &board, &default_of_removed).await;
    assert!(!is_filed, "of who is no member");
    assert_eq!(of_removed.filed().await, []);
    // 2. Member who already dragged board into Custom keeps Custom placement.
    of_member.file(&custom, &[&board]).await;
    let is_filed = file(&of_member, &board, &default).await;
    assert!(!is_filed, "it has a place already");
    let mut filed = vec![(custom, board)];
    assert_eq!(of_member.filed().await, filed);
    // 3. Unfiled active member is filed into default category cleanly.
    assert!(file(&of_member, &unfiled, &default).await, "it has none");
    filed.push((default, unfiled));
    filed.sort();
    let mut filed_now = of_member.filed().await;
    filed_now.sort();
    assert_eq!(filed_now, filed);
}

fn mention_body(user_id: &str) -> Body {
    let mention = json!({"type": "mention", "attrs": {"userId": user_id, "label": "somebody"}});
    let paragraph = json!({"type": "paragraph", "content": [mention]});
    Body::from_stored(json!({"type": "doc", "content": [paragraph]}))
}

#[tokio::test]
async fn trip_day_note_mentions_enqueue_no_outbox_and_batch_added_notifies_all_recipients() {
    let test = common::setup().await;
    let [actor, first, second] = users(&test, ["trip_actor", "trip_r1", "trip_r2"]).await;
    let ws = common::workspace(&test).await;
    let trip = private(&test, &ws, ContainerKind::Trip, &actor).await;
    let members = [&actor, &first, &second].map(|id| member(&trip, id, ContainerRole::Editor));
    save_members(&test, &members).await;
    let [board] = Sidebar::of(&test, &actor, &ws).boards().await;
    // Whom the outbox tells about the container, and of what.
    let told = async |container: &str| {
        let told = format!(
            "SELECT kind || ' ' || recipient_id::text FROM notification_outbox \
             WHERE container_id = '{container}' ORDER BY recipient_id"
        );
        read(&test.system(), told).await
    };

    // 1. Trip day note with real `@mention` (`attrs.userId`) enqueues zero notification_outbox
    // rows; the exact same mention body on a regular board card enqueues one.
    let day = json!({"tripSectionKind": "day", "dayDate": "2026-10-01"});
    let mut blocks = [
        Block {
            title: String::new(),
            fields: serde_json::from_value(day).expect("trip day note fields"),
            body: Some(mention_body(&first)),
            ..new_block(&trip, "", BlockType::Page)
        },
        Block {
            body: Some(mention_body(&first)),
            ..new_block(&board, "", BlockType::Card)
        },
    ];
    common::insert_blocks(&test, &mut blocks, &actor).await;
    assert_eq!(told(&trip).await, [""; 0], "of an untitled note");
    assert_eq!(told(&board).await, [format!("mention {first}")]);

    // 2. Batch `note_added_to_container_batch` enqueues for both (skipping actor and bad IDs).
    let added = ids(&[&actor, &first, &second, "bad-id"]);
    let noted = test.note_added_to_container_batch(&trip, &added, &actor);
    noted.await.expect("batch notify");
    let mut expected = [first, second].map(|id| format!("added_to_container {id}"));
    expected.sort();
    assert_eq!(told(&trip).await, expected);
}

/// Where a board is put in a category.
const FIRST: CategoryContainerUpdate = CategoryContainerUpdate {
    index: Some(0),
    hidden: Some(false),
};

#[tokio::test]
async fn category_writes_reject_invalid_ids_and_put_guards_removed_private_member() {
    let test = common::setup().await;
    let of_admin = Sidebar::start(&test).await;
    let (admin, ws) = (&of_admin.user, &of_admin.workspace);
    // Invalid UUIDs fail with StoreError::InvalidId even when the category does not exist.
    let (bad, missing) = ("bad-id", new_id());
    let deleted = test.delete_category_moving_to_default(bad, &missing, admin, ws);
    invalid_id(deleted.await);
    for (category, order) in [(&*missing, bad), (bad, &missing)] {
        let reordered = test.reorder_category_containers(category, ids(&[order]));
        invalid_id(reordered.await);
    }
    let reordered = test.reorder_category_containers(&missing, Vec::new());
    assert_eq!(reordered.await.expect("a no-op"), [""; 0]);

    // Private board: member can file while a member, and loses put access once removed.
    let board = private(&test, ws, ContainerKind::Board, admin).await;
    let sidebar = of_admin.of_another("put_member").await;
    let user = &sidebar.user;
    let members = [
        member(&board, admin, ContainerRole::Admin),
        member(&board, user, ContainerRole::Editor),
    ];
    save_members(&test, &members).await;
    let category = sidebar.custom("Private Cat").await;
    let put = sidebar.put(&category, &board, &FIRST).await;
    put.expect("active member may file private board");
    // Concurrent remove_member + put_category_container never leaves a stale filing behind.
    let (removed, _) = tokio::join!(
        test.remove_member(&board, user),
        sidebar.put(&category, &board, &FIRST),
    );
    assert_eq!(removed.expect("asked"), MemberChange::Done);
    not_found(sidebar.put(&category, &board, &FIRST).await);
    assert_eq!(sidebar.filed().await, [], "no stale filing remains");
}

#[tokio::test]
async fn put_category_container_allows_workspace_admin_on_private_board() {
    let test = common::setup().await;
    let of_owner = Sidebar::start(&test).await;
    let sidebar = of_owner.of_another("ws_priv_admin").await;
    let ws = &sidebar.workspace;
    let added = test.add_workspace_member(ws, &sidebar.user, WorkspaceRole::Admin);
    added.await.expect("workspace admin");
    let board = private(&test, ws, ContainerKind::Board, &of_owner.user).await;
    let category = sidebar.custom("Admin Cat").await;
    let put = sidebar.put(&category, &board, &FIRST).await;
    put.expect("workspace admin may file private workspace board");
    assert_eq!(sidebar.filed().await, [(category, board)]);
}
