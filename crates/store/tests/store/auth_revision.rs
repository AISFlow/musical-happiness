//! Integration tests for [`fvoci_store::AuthRevision`] and
//! [`fvoci_store::ContainerRevision`] across SQLite and PostgreSQL.

use fvoci_model::{
    ApiTokenScope, Block, BlockType, Container, ContainerPatch, ContainerVisibility, Session,
    new_id,
};
use fvoci_store::testing::time_sql;
use fvoci_store::{GrantedWorkspace, Issuance, SuspensionAction, SuspensionOutcome, TokenToIssue};

use crate::common;

const T0: i64 = 1_800_000_000_000;

async fn assert_auth_moved_only(
    store: &fvoci_store::Store,
    prev_auth: fvoci_store::AuthRevision,
    vis_before: fvoci_store::VisibilityVersion,
    label: &str,
) -> fvoci_store::AuthRevision {
    let next_auth = store.auth_revision().await;
    assert_ne!(next_auth, prev_auth, "{label} bumps auth");
    assert_eq!(
        store.visibility_version().await,
        vis_before,
        "{label} preserves visibility"
    );
    next_auth
}

#[tokio::test]
async fn session_and_api_token_writes_move_auth_revision_only() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "alice").await;

    let vis_before = store.visibility_version().await;
    let auth_before = store.auth_revision().await;
    assert!(vis_before.cacheable(), "visibility starts cacheable");
    assert!(auth_before.cacheable(), "auth starts cacheable");

    // 1. Session create + touch move AuthRevision only, leaving VisibilityVersion untouched.
    let session = Session {
        id: new_id(),
        user_id: user_id.clone(),
        created_at: T0,
        last_used_at: T0,
        expires_at: T0 + 100_000,
        user_agent: "test".to_owned(),
        ..Session::default()
    };
    let created = store
        .create_session(&session, "digest-alice", "")
        .await
        .expect("session stored");
    assert!(created, "session created");
    let auth = assert_auth_moved_only(store, auth_before, vis_before, "create_session").await;

    store
        .touch_session(&session.id, T0 + 60_000)
        .await
        .expect("session touched");
    let auth = assert_auth_moved_only(store, auth, vis_before, "touch_session").await;

    // 2. API token issue + revoke move AuthRevision only.
    let token_id = new_id();
    let granted = [GrantedWorkspace {
        workspace_id: &test.workspace_id,
        org_id: &test.org_id,
    }];
    let issued = store
        .issue_api_token(&TokenToIssue {
            id: &token_id,
            user_id: &user_id,
            session_id: &session.id,
            name: "agent",
            token_prefix: "fvoci_pat_123456",
            token_digest: "token-digest-alice",
            scope: ApiTokenScope::Read,
            workspaces: &granted,
            allow_personal_space: false,
            notify_self: false,
            created_at: T0,
            expires_at: T0 + 100_000,
        })
        .await
        .expect("token issued");
    assert!(
        matches!(issued, Issuance::Issued(_)),
        "token issuance succeeds: {issued:?}"
    );
    let auth = assert_auth_moved_only(store, auth, vis_before, "issue_api_token").await;

    let revoked = store
        .revoke_api_token(&user_id, &token_id, T0 + 1_000)
        .await
        .expect("token revoked");
    assert!(revoked, "token revoked");
    let _ = assert_auth_moved_only(store, auth, vis_before, "revoke_api_token").await;

    test.teardown().await;
}

#[tokio::test]
async fn user_suspension_and_raw_sql_move_auth_revision_only() {
    let test = common::setup().await;
    let store = &test.store;
    let _admin_id = common::user(store, "admin").await;
    let user_id = common::user(store, "alice").await;
    let vis_before = store.visibility_version().await;
    let auth_before = store.auth_revision().await;

    // 1. Processing suspension moves AuthRevision only.
    let outcome = store
        .operator_set_processing_suspended(
            &user_id,
            SuspensionAction::Suspend { reason: "audit" },
            T0 + 2_000,
            None,
        )
        .await
        .expect("suspension applied");
    assert!(
        matches!(outcome, SuspensionOutcome::Applied(_)),
        "expected suspension to apply, got {outcome:?}"
    );
    let auth =
        assert_auth_moved_only(store, auth_before, vis_before, "processing suspension").await;

    // 2. Raw execute_unchecked on users/sessions bumps AuthRevision immediately.
    let ts = time_sql(T0 + 3_000);
    store
        .execute_unchecked(&format!(
            "UPDATE users SET updated_at = {ts} WHERE id = '{user_id}'"
        ))
        .await
        .expect("raw update users");
    let _ = assert_auth_moved_only(store, auth, vis_before, "execute_unchecked on users").await;

    test.teardown().await;
}

#[tokio::test]
async fn container_revision_tracks_title_patches_while_ignoring_card_writes() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "editor").await;

    let mut board = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        visibility: ContainerVisibility::Private,
        title: "Before".to_owned(),
        ..Container::default()
    };
    store
        .insert_container_with_admin(&mut board, &user_id)
        .await
        .expect("board created");

    let vis_before = store.visibility_version().await;
    let auth_before = store.auth_revision().await;
    let cont_before = store.container_revision().await;

    // Creating a card increments containers.next_card_number (changing_no_access) and must
    // leave VisibilityVersion, AuthRevision, and ContainerRevision untouched.
    let mut card = Block {
        id: new_id(),
        container_id: board.id.clone(),
        block_type: BlockType::Card,
        title: "Task 1".to_owned(),
        ..Block::default()
    };
    store
        .insert_block(&mut card, &user_id)
        .await
        .expect("card inserted");
    assert_eq!(
        store.visibility_version().await,
        vis_before,
        "card insert preserves visibility"
    );
    assert_eq!(
        store.auth_revision().await,
        auth_before,
        "card insert preserves auth"
    );
    assert_eq!(
        store.container_revision().await,
        cont_before,
        "card insert (next_card_number) preserves container metadata revision"
    );

    // Patching board title keeps VisibilityVersion & AuthRevision untouched, but moves
    // ContainerRevision so cached Container payloads never go stale.
    let patch = ContainerPatch {
        title: Some("After".to_owned()),
        ..ContainerPatch::default()
    };
    store
        .patch_container(&board.id, &patch, &user_id)
        .await
        .expect("board patched");
    assert_eq!(
        store.visibility_version().await,
        vis_before,
        "title-only patch preserves visibility"
    );
    assert_eq!(
        store.auth_revision().await,
        auth_before,
        "title-only patch preserves auth"
    );
    assert_ne!(
        store.container_revision().await,
        cont_before,
        "title-only patch moves container metadata revision"
    );

    test.teardown().await;
}

#[tokio::test]
async fn abandoned_auth_write_unsettles_auth_without_unsettling_visibility() {
    let test = common::setup().await;
    let store = &test.store;
    assert!(
        store.auth_revision().await.cacheable(),
        "auth starts cacheable"
    );
    assert!(
        store.visibility_version().await.cacheable(),
        "visibility starts cacheable"
    );

    store.abandon_auth_write_for_test().await;

    assert!(
        !store.auth_revision().await.cacheable(),
        "abandoned auth write marks auth uncacheable"
    );
    assert!(
        store.visibility_version().await.cacheable(),
        "abandoned auth write leaves org visibility cacheable"
    );

    test.teardown().await;
}
