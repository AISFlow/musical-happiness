//! Regression tests for Phase 2 Axis 1 SQL/PIPA remediation (items A1-1..A1-6, B1-1..B1-6).

mod coderabbit;
mod embeddings;
mod tokens;

use std::num::NonZeroU32;

use fvoci_model::paper::PageRange;
use fvoci_model::{
    Block, BlockType, Capability, Container, ContainerKind, ContainerMember, ContainerRole,
    ContainerVisibility, EntitlementMode, LoginOrigin, OrgRole, Session, TripSectionKind,
    WebhookEventType, WebhookPayloadFormat, WorkspaceRole, new_id, note_field_map,
};
use fvoci_store::embeddings::EmbeddingSource;
use fvoci_store::paper::prepare_pages_for_storage;
use fvoci_store::testing::time_sql;
use fvoci_store::{
    Attempt, ClaimLimits, DeliveryLimits, EndpointChange, Erasing, ErasureInitiator, Making,
    MemberChange, MembershipChange, NotificationReader, OrgDeletionAsked, OrgPurger, OrgRoleChange,
    OverPlan, Paging, Settled, Store, StoreError, WorkspaceTrashing,
};

use crate::attachment_search::{insert_card_with_files, plain_body, save_doc_file};
use crate::common::{self, TestStore};
use crate::embeddings::{NOW as EMB_NOW, activate as activate_emb, model as emb_model, take_all};
use crate::paper_rag::upload_dav_file;
use crate::webhooks::{admin, endpoint};

pub(super) const T0: i64 = 1_840_000_000_000;

pub(super) async fn make_session(
    store: &Store,
    user_id: &str,
    digest: &str,
    login: Option<LoginOrigin>,
    now: i64,
) -> String {
    let user = store.get_user_by_id(user_id).await.expect("user exists");
    let id = new_id();
    let session = Session {
        id: id.clone(),
        user_id: user_id.to_owned(),
        created_at: now,
        last_used_at: now,
        expires_at: now + 86_400_000,
        login,
        ..Session::default()
    };
    assert!(
        store
            .create_session(&session, digest, &user.password_hash)
            .await
            .expect("session created"),
        "session must be created for active user"
    );
    id
}

async fn suspend_user(test: &TestStore, user_id: &str) {
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET processing_suspended_at = {}, \
             processing_suspended_reason = 'pipa' WHERE id = '{user_id}'",
            time_sql(T0)
        ))
        .await
        .expect("suspend user");
}

async fn mark_user_pending_deletion(test: &TestStore, user_id: &str) {
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET deleted_at = {}, delete_after = {} WHERE id = '{user_id}'",
            time_sql(T0),
            time_sql(T0 + 86_400_000)
        ))
        .await
        .expect("mark user deleted");
}

async fn soft_delete_dav_node(test: &TestStore, node_id: &str, actor_id: &str) {
    let del_id = new_id();
    test.execute_unchecked(&format!(
        "UPDATE dav_nodes SET deleted_at = {}, deleted_by = '{actor_id}', \
         deletion_id = '{del_id}' WHERE id = '{node_id}'",
        time_sql(T0)
    ))
    .await
    .expect("soft-delete dav_node");
}

async fn seed_notif_and_outbox(store: &Store, org_id: &str, user_id: &str, nid: &str) {
    let (src, blk, ctr, at) = (new_id(), new_id(), new_id(), time_sql(T0));
    store
        .execute_unchecked(&format!(
            "INSERT INTO notifications (id, org_id, recipient_id, kind, source_id, block_id, \
             container_id, created_at, updated_at, times, doers, counted) VALUES \
             ('{nid}', '{org_id}', '{user_id}', 'mention', '{src}', '{blk}', '{ctr}', \
             {at}, {at}, 1, '[]', '[]')"
        ))
        .await
        .expect("seed notification");
    store
        .execute_unchecked(&format!(
            "INSERT INTO notification_outbox (org_id, recipient_id, kind, source_id, block_id, \
             container_id, seq, due_at) VALUES \
             ('{org_id}', '{user_id}', 'mention', '{src}', '{blk}', '{ctr}', 1, {at})"
        ))
        .await
        .expect("seed outbox");
}

async fn assert_notif_tables_empty(test: &TestStore, org_id: &str, label: &str) {
    for table in ["notifications", "notification_outbox"] {
        let count = test
            .system()
            .texts_unchecked(&format!(
                "SELECT count(*)::text FROM {table} WHERE org_id = '{org_id}'"
            ))
            .await
            .expect("count");
        assert_eq!(count, ["0"], "{table} must be empty ({label})");
    }
}

/// A1-1: Soft-deleted organizations are excluded from notification reads/counts/push checks,
/// and purging an organization removes both `notifications` and `notification_outbox` rows
/// (also enforced by ON DELETE CASCADE foreign keys).
#[tokio::test]
async fn org_purge_clears_notifications_and_soft_deleted_org_is_excluded() {
    let test = common::setup().await;
    let alice = admin(&test, "notif_alice").await;
    let (org_b, _ws_b) = common::organization(&test.store, "Disposable Org").await;
    let store_b = test.for_org(&org_b).expect("org_b handle");
    store_b
        .execute_unchecked(&format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{org_b}', '{alice}', 'admin', {})",
            time_sql(T0)
        ))
        .await
        .expect("alice admin of org_b");

    let nid = new_id();
    seed_notif_and_outbox(&store_b, &org_b, &alice, &nid).await;

    let reader = NotificationReader {
        user_id: &alice,
        making: Making::with_password(),
    };
    let page = Paging {
        page: 0,
        per_page: NonZeroU32::new(50).expect("non-zero"),
    };
    assert_eq!(
        test.unread_notifications_of_user(reader)
            .await
            .expect("unread"),
        1
    );
    assert!(
        !test
            .notifications_kept_from(reader, &org_b)
            .await
            .expect("kept_from live org")
    );

    // Soft-delete org_b: excluded from inbox, unread count, read, and live pushes.
    let asked = store_b
        .ask_org_deletion(&alice, "Disposable Org", T0, T0 + 1_000)
        .await
        .expect("ask org deletion");
    assert!(matches!(asked, OrgDeletionAsked::Scheduled(_)), "{asked:?}");
    assert_eq!(
        test.unread_notifications_of_user(reader)
            .await
            .expect("unread after soft-delete"),
        0
    );
    assert_eq!(
        test.notifications_of_user(reader, page)
            .await
            .expect("list after soft-delete"),
        []
    );
    assert_eq!(
        test.read_notification(reader, &nid, T0 + 10)
            .await
            .expect("read after soft-delete"),
        None
    );
    assert!(
        test.notifications_kept_from(reader, &org_b)
            .await
            .expect("kept_from soft-deleted org")
    );

    // Purge org_b: both notifications and notification_outbox rows are removed.
    let purged = store_b
        .purge_organization(OrgPurger::Housekeeping, T0 + 2_000)
        .await
        .expect("purge org_b");
    assert!(purged.is_some());
    assert_notif_tables_empty(&test, &org_b, "after org purge").await;
    assert!(
        test.notifications_kept_from(reader, &org_b)
            .await
            .expect("kept_from purged org")
    );

    // Also prove FK ON DELETE CASCADE directly without explicit DELETE.
    let (org_c, _) = common::organization(&test.store, "Cascade Org").await;
    let store_c = test.for_org(&org_c).expect("org_c handle");
    seed_notif_and_outbox(&store_c, &org_c, &alice, &new_id()).await;
    for sql in [
        format!("UPDATE organizations SET default_workspace_id = NULL WHERE id = '{org_c}'"),
        format!("DELETE FROM workspaces WHERE org_id = '{org_c}'"),
        format!("DELETE FROM organizations WHERE id = '{org_c}'"),
    ] {
        test.system()
            .execute_unchecked(&sql)
            .await
            .expect("cascade delete org_c");
    }
    assert_notif_tables_empty(&test, &org_c, "on org delete cascade").await;
    test.teardown().await;
}

/// A1-2: Org, workspace, and board last-admin guards must ignore both pending-deletion
/// (`deleted_at IS NOT NULL`) and PIPA-suspended (`processing_suspended_at IS NOT NULL`) admins.
#[tokio::test]
async fn last_admin_guards_exclude_suspended_and_pending_deletion_admins() {
    let test = common::setup().await;
    let alice = admin(&test, "guard_alice").await;
    let bob = admin(&test, "guard_bob").await;
    let ws = common::workspace_of(&test, &[&alice, &bob]).await;
    test.execute_unchecked(&format!(
        "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{ws}' \
         AND user_id IN ('{alice}', '{bob}')"
    ))
    .await
    .expect("both workspace admins");

    let mut board = Container {
        id: new_id(),
        workspace_id: ws.clone(),
        visibility: ContainerVisibility::Private,
        title: "Guarded".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut board, &alice)
        .await
        .expect("board");
    test.save_member(&ContainerMember::new(&board.id, &bob, ContainerRole::Admin))
        .await
        .expect("bob board admin");
    assert!(
        test.has_other_workspace_admin(&ws, &alice)
            .await
            .expect("has other ws admin")
    );

    // Suspend bob (PIPA Art. 37): bob must not count as another org, workspace, or board admin.
    suspend_user(&test, &bob).await;
    assert_eq!(
        test.set_org_role(&alice, OrgRole::Member, &alice)
            .await
            .expect("demote org admin"),
        OrgRoleChange::LastAdmin
    );
    let standing = test
        .account_deletion_standing(&alice)
        .await
        .expect("standing");
    assert!(
        standing.sole_admin_of.iter().any(|o| o.id == test.org_id),
        "alice must be sole org admin when bob is suspended"
    );
    assert!(
        !test
            .has_other_workspace_admin(&ws, &alice)
            .await
            .expect("has other ws admin when suspended")
    );
    assert_eq!(
        test.change_workspace_role(
            &ws,
            &alice,
            (WorkspaceRole::Admin, WorkspaceRole::Member),
            &alice,
        )
        .await
        .expect("demote ws admin"),
        MembershipChange::LastAdmin
    );
    assert_eq!(
        test.remove_member(&board.id, &alice)
            .await
            .expect("remove board admin"),
        MemberChange::LastAdmin
    );

    // Clear suspension and mark bob pending deletion: still excluded for workspace & board.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET processing_suspended_at = NULL, processing_suspended_reason = NULL \
             WHERE id = '{bob}'"
        ))
        .await
        .expect("unsuspend bob");
    mark_user_pending_deletion(&test, &bob).await;
    assert!(
        !test
            .has_other_workspace_admin(&ws, &alice)
            .await
            .expect("has other ws admin when pending deletion")
    );
    assert_eq!(
        test.change_workspace_role(
            &ws,
            &alice,
            (WorkspaceRole::Admin, WorkspaceRole::Member),
            &alice,
        )
        .await
        .expect("demote ws admin pending del"),
        MembershipChange::LastAdmin
    );
    assert_eq!(
        test.remove_member(&board.id, &alice)
            .await
            .expect("remove board admin pending del"),
        MemberChange::LastAdmin
    );
    test.teardown().await;
}

struct EmbeddingFixtures {
    allowed: Vec<EmbeddingSource>,
    forbidden: Vec<EmbeddingSource>,
}

#[derive(Clone, Copy)]
pub(super) enum BoardFlavor {
    Live,
    Template,
}

pub(super) async fn seed_board_with_doc(
    test: &TestStore,
    ws: &str,
    alice: &str,
    flavor: BoardFlavor,
    tag: &str,
) -> (String, String) {
    let mut board = Container {
        id: new_id(),
        workspace_id: ws.to_owned(),
        visibility: ContainerVisibility::Open,
        is_template: matches!(flavor, BoardFlavor::Template),
        title: format!("{tag} Board"),
        ..Container::default()
    };
    test.insert_container(&mut board, alice)
        .await
        .expect("board");
    let card = insert_card_with_files(test, &board.id, alice, tag, "body", &[])
        .await
        .id;
    let fname = format!("{tag}.txt");
    let file = save_doc_file(
        test,
        &test.org_id,
        &board.id,
        &fname,
        &fname,
        ".txt",
        "doc text",
    )
    .await
    .id;
    (card, file)
}

async fn seed_embedding_fixtures(test: &TestStore, alice: &str) -> EmbeddingFixtures {
    let live_ws = common::workspace_of(test, &[alice]).await;
    let trash_ws = common::workspace_of(test, &[alice]).await;
    let (live_card, live_file) =
        seed_board_with_doc(test, &live_ws, alice, BoardFlavor::Live, "live").await;
    let (tpl_card, tpl_file) =
        seed_board_with_doc(test, &live_ws, alice, BoardFlavor::Template, "tpl").await;
    let (tws_card, tws_file) =
        seed_board_with_doc(test, &trash_ws, alice, BoardFlavor::Live, "tws").await;

    let mut trip = Container {
        id: new_id(),
        workspace_id: live_ws.clone(),
        kind: ContainerKind::Trip,
        visibility: ContainerVisibility::Open,
        title: "Trip".to_owned(),
        ..Container::default()
    };
    test.insert_container(&mut trip, alice).await.expect("trip");
    let mut trip_note = Block {
        id: new_id(),
        container_id: trip.id.clone(),
        block_type: BlockType::Page,
        title: "Trip Note".to_owned(),
        body: Some(plain_body("trip body")),
        fields: note_field_map(TripSectionKind::Overview, None),
        ..Block::default()
    };
    test.insert_block(&mut trip_note, alice)
        .await
        .expect("trip note");

    let live_root = test
        .ensure_workspace_root(&live_ws, alice)
        .await
        .expect("live dav root");
    let trash_root = test
        .ensure_workspace_root(&trash_ws, alice)
        .await
        .expect("trash dav root");
    let live_pdf = upload_dav_file(test, &live_root.id, "live.pdf", alice, 1).await;
    let trashed_pdf = upload_dav_file(test, &live_root.id, "deleted.pdf", alice, 2).await;
    let trashed_ws_pdf = upload_dav_file(test, &trash_root.id, "tws.pdf", alice, 3).await;
    for (node, text) in [
        (&live_pdf, "live page text"),
        (&trashed_pdf, "deleted node page text"),
        (&trashed_ws_pdf, "trashed ws page text"),
    ] {
        let pages = prepare_pages_for_storage(&[(1, text.to_owned())]);
        assert!(
            test.replace_library_pages(&node.id, &node.etag, &pages)
                .await
                .expect("replace pages"),
            "replace library pages must succeed"
        );
    }

    test.execute_unchecked(&format!(
        "UPDATE workspaces SET deleted_at = {} WHERE id = '{trash_ws}'",
        time_sql(T0)
    ))
    .await
    .expect("soft-delete workspace");
    soft_delete_dav_node(test, &trashed_pdf.id, alice).await;

    EmbeddingFixtures {
        allowed: vec![
            EmbeddingSource::Block(live_card),
            EmbeddingSource::File(live_file),
            EmbeddingSource::Page {
                dav_node_id: live_pdf.id,
                page_number: 1,
            },
        ],
        forbidden: vec![
            EmbeddingSource::Block(tpl_card),
            EmbeddingSource::File(tpl_file),
            EmbeddingSource::Block(trip_note.id),
            EmbeddingSource::Block(tws_card),
            EmbeddingSource::File(tws_file),
            EmbeddingSource::Page {
                dav_node_id: trashed_pdf.id,
                page_number: 1,
            },
            EmbeddingSource::Page {
                dav_node_id: trashed_ws_pdf.id,
                page_number: 1,
            },
        ],
    }
}

/// A1-3: Embedding discovery, backfill (`queue_after`), and claim (`source_text`) exclude
/// soft-deleted orgs, soft-deleted workspaces, soft-deleted DAV nodes, templates, builtins,
/// diaries, and trips.
#[tokio::test]
async fn embeddings_exclude_trashed_orgs_workspaces_dav_nodes_templates_and_trips() {
    let test = common::setup().await;
    let alice = admin(&test, "emb_alice").await;
    let fixtures = seed_embedding_fixtures(&test, &alice).await;

    let active = emb_model("audit-v1");
    activate_emb(&test, &test.org_id, &active).await;
    let taken: Vec<EmbeddingSource> = take_all(&test, &test.org_id)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    for allowed in &fixtures.allowed {
        assert!(taken.contains(allowed), "must include {allowed:?}");
    }
    for forbidden in &fixtures.forbidden {
        assert!(!taken.contains(forbidden), "must exclude {forbidden:?}");
    }

    test.system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET deleted_at = {} WHERE id = '{}'",
            time_sql(T0),
            test.org_id
        ))
        .await
        .expect("soft-delete org");
    let to_resolve = test
        .system()
        .embedding_orgs_to_resolve(EMB_NOW + 10_000, 100)
        .await
        .expect("to resolve");
    assert!(!to_resolve.contains(&test.org_id));
    let due = test
        .system()
        .embedding_orgs_due(EMB_NOW + 100_000, 100)
        .await
        .expect("due");
    assert!(
        due.iter()
            .filter(|o| o.org_id == test.org_id)
            .all(|o| !o.shared)
    );
    test.teardown().await;
}

/// A1-4: `Store::change_webhook_endpoint` enforces `require_org_webhooks` when enabling
/// or modifying delivery parameters of an enabled endpoint, while permitting disable,
/// description-only edits, and secret rotation after downgrade.
#[tokio::test]
async fn change_webhook_endpoint_enforces_entitlement_gate() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let alice = admin(&test, "wh_alice").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET can_use_org_webhooks = true, max_org_webhooks = 5 \
             WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("enable webhooks on plan");

    let ep = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET can_use_org_webhooks = false, max_org_webhooks = 0 \
             WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("downgrade plan");

    let is_over = |res: Result<_, StoreError>| {
        matches!(
            res,
            Err(StoreError::OverPlan(OverPlan::Limit(
                Capability::CanUseOrgWebhooks
            )))
        )
    };
    assert!(is_over(
        test.change_webhook_endpoint(
            &ep,
            EndpointChange {
                url: Some("https://new.example.com/hook"),
                ..EndpointChange::default()
            },
            &alice,
        )
        .await
    ));
    assert!(is_over(
        test.change_webhook_endpoint(
            &ep,
            EndpointChange {
                events: Some(&[WebhookEventType::CardUpdated]),
                ..EndpointChange::default()
            },
            &alice,
        )
        .await
    ));
    assert!(is_over(
        test.change_webhook_endpoint(
            &ep,
            EndpointChange {
                payload_format: Some(WebhookPayloadFormat::Slack),
                ..EndpointChange::default()
            },
            &alice,
        )
        .await
    ));
    let kept = test
        .change_webhook_endpoint(
            &ep,
            EndpointChange {
                url: Some("https://hooks.example.com/in"),
                description: Some("updated after downgrade"),
                events: Some(&[WebhookEventType::CardCreated]),
                payload_format: Some(WebhookPayloadFormat::Fvoci),
                ..EndpointChange::default()
            },
            &alice,
        )
        .await
        .expect("unchanged delivery config allowed")
        .expect("endpoint exists");
    assert_eq!(kept.description, "updated after downgrade");
    assert!(
        test.change_webhook_endpoint(
            &ep,
            EndpointChange {
                secret_sealed: Some("rotated"),
                ..EndpointChange::default()
            },
            &alice,
        )
        .await
        .expect("secret rotation allowed")
        .is_some()
    );
    assert_disable_and_reenable_gate(&test, &ep, &alice).await;
    test.teardown().await;
}

async fn assert_disable_and_reenable_gate(test: &TestStore, ep: &str, alice: &str) {
    let disabled = test
        .change_webhook_endpoint(
            ep,
            EndpointChange {
                enabled: Some(false),
                ..EndpointChange::default()
            },
            alice,
        )
        .await
        .expect("disable allowed")
        .expect("endpoint exists");
    assert!(
        !disabled.enabled,
        "disabling an existing webhook endpoint must succeed after downgrade"
    );
    let reenable = test
        .change_webhook_endpoint(
            ep,
            EndpointChange {
                enabled: Some(true),
                ..EndpointChange::default()
            },
            alice,
        )
        .await;
    assert!(
        matches!(
            reenable,
            Err(StoreError::OverPlan(OverPlan::Limit(
                Capability::CanUseOrgWebhooks
            )))
        ),
        "re-enabling a webhook endpoint must remain plan-gated after downgrade"
    );
}

/// Item 3: `Store::redeliver_webhook` enforces `require_org_webhooks` under `OrgPlan`,
/// rejecting manual redelivery of settled events after downgrade to a zero-allowance plan.
#[tokio::test]
async fn redeliver_webhook_enforces_entitlement_gate() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let alice = admin(&test, "wh_redel_alice").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET can_use_org_webhooks = true, max_org_webhooks = 5 \
             WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("enable webhooks");

    let ep = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let noted = test
        .note_webhook_test(&ep, &new_id(), &alice)
        .await
        .expect("note test")
        .expect("enabled");
    let claimed = test
        .system()
        .claim_webhook_deliveries(
            T0 + 100_000,
            T0 + 200_000,
            ClaimLimits {
                rows: 10,
                per_endpoint: 5,
                per_org: 5,
            },
        )
        .await
        .expect("claim");
    assert_eq!(claimed.len(), 1);
    let settled = test
        .system()
        .settle_webhook_delivery(
            &claimed[0],
            Attempt {
                at: T0 + 100_050,
                latency_ms: 10,
                status: Some(200),
                error: None,
            },
            T0 + 160_000,
            DeliveryLimits {
                max_attempts: 5,
                disable_after: 5,
            },
        )
        .await
        .expect("settle");
    assert_eq!(settled, Settled::Done);

    // Zero-allowance downgrade (`max_org_webhooks = 0`) rejects manual redelivery.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET can_use_org_webhooks = true, max_org_webhooks = 0 \
             WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("downgrade max=0");
    let err_zero = test
        .redeliver_webhook(&ep, &noted.event_id, 100, &alice)
        .await;
    assert!(
        matches!(
            err_zero,
            Err(StoreError::OverPlan(OverPlan::Limit(
                Capability::MaxOrgWebhooks
            )))
        ),
        "expected MaxOrgWebhooks, got {err_zero:?}"
    );

    // Feature-disabled downgrade (`can_use_org_webhooks = false`) also rejects redelivery.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET can_use_org_webhooks = false, max_org_webhooks = 0 \
             WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("downgrade flag=false");
    let err_off = test
        .redeliver_webhook(&ep, &noted.event_id, 100, &alice)
        .await;
    assert!(
        matches!(
            err_off,
            Err(StoreError::OverPlan(OverPlan::Limit(
                Capability::CanUseOrgWebhooks
            )))
        ),
        "expected CanUseOrgWebhooks, got {err_off:?}"
    );
    test.teardown().await;
}

/// Item 2: Private-board handover during account erasure skips suspended and
/// pending-deletion workspace admins, picking the oldest active direct admin or recording
/// `boards_without_admin` when no eligible successor exists.
#[tokio::test]
async fn private_board_handover_skips_suspended_and_pending_deletion_admins() {
    let test = common::setup().await;
    let org_admin = admin(&test, "ho_org_admin").await;
    let alice = common::user(&test, "ho_alice").await;
    let bob = common::user(&test, "ho_bob").await;
    let carol = common::user(&test, "ho_carol").await;
    let dave = common::user(&test, "ho_dave").await;

    // Workspace 1: Alice (sole board admin), Bob (older, suspended), Carol (newer, active).
    let ws1 = common::workspace_of(&test, &[&alice, &bob, &carol]).await;
    // Workspace 2: Alice (sole board admin), Bob (suspended), Dave (pending deletion).
    let ws2 = common::workspace_of(&test, &[&alice, &bob, &dave]).await;
    for (ws, uid, ts) in [
        (&ws1, &alice, T0),
        (&ws1, &bob, T0 + 1_000),
        (&ws1, &carol, T0 + 2_000),
        (&ws2, &alice, T0),
        (&ws2, &bob, T0 + 1_000),
        (&ws2, &dave, T0 + 2_000),
    ] {
        test.execute_unchecked(&format!(
            "UPDATE workspace_members SET role = 'admin', via_org_admin = false, created_at = {} \
             WHERE workspace_id = '{ws}' AND user_id = '{uid}'",
            time_sql(ts)
        ))
        .await
        .expect("set direct ws admin");
    }

    let mut b1 = Container {
        id: new_id(),
        workspace_id: ws1.clone(),
        visibility: ContainerVisibility::Private,
        title: "Handover To Carol".to_owned(),
        ..Container::default()
    };
    let mut b2 = Container {
        id: new_id(),
        workspace_id: ws2.clone(),
        visibility: ContainerVisibility::Private,
        title: "No Successor".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut b1, &alice)
        .await
        .expect("b1");
    test.insert_container_with_admin(&mut b2, &alice)
        .await
        .expect("b2");

    suspend_user(&test, &bob).await;
    mark_user_pending_deletion(&test, &dave).await;

    test.system()
        .begin_account_erasure_with_initiator(
            &alice,
            T0 + 5_000,
            Erasing::AtOnce,
            &ErasureInitiator::operator_web(&org_admin),
        )
        .await
        .expect("begin erasure");
    let left = test
        .erase_account_from_organization(&alice, Erasing::AtOnce)
        .await
        .expect("erase alice from org");

    assert_eq!(
        left.handed_over.len(),
        1,
        "exactly one private board must be handed over"
    );
    assert_eq!(left.handed_over[0].container_id, b1.id);
    assert_eq!(left.handed_over[0].heir_id, carol);
    assert_eq!(left.boards_without_admin, vec![b2.id.clone()]);

    let b1_members = test
        .get_members_for_container(&b1.id)
        .await
        .expect("b1 members");
    assert!(
        b1_members
            .iter()
            .any(|m| m.user_id == carol && m.role == ContainerRole::Admin),
        "carol must become b1 admin"
    );
    assert!(
        !b1_members.iter().any(|m| m.user_id == bob),
        "suspended bob must not inherit b1"
    );
    test.teardown().await;
}

async fn assert_in_flight_page_survives_ws_trash(
    test: &TestStore,
    alice: &str,
    trashed_ws: &str,
    in_flight: &fvoci_model::dav::DavNode,
) {
    let in_flight_pages = prepare_pages_for_storage(&[(1, "in-flight page text".to_owned())]);
    assert!(
        test.replace_library_pages(&in_flight.id, &in_flight.etag, &in_flight_pages)
            .await
            .expect("replace in trashed ws"),
        "replace_library_pages must succeed for an in-flight file in a trashed workspace"
    );
    assert!(
        take_all(test, &test.org_id).await.is_empty(),
        "embeddings must exclude trashed workspace pages while trashed"
    );
    test.restore_workspace(trashed_ws, alice)
        .await
        .expect("restore trashed workspace");
    let read = test
        .read_library_pages(
            alice,
            trashed_ws,
            &in_flight.id,
            PageRange::new(1, 5).expect("range"),
        )
        .await
        .expect("read restored pages")
        .expect("in-flight pages must be readable after restore");
    assert_eq!(read.total_pages, 1, "restored file must have 1 page");
    assert_eq!(
        read.pages[0].text, "in-flight page text",
        "restored page text must match in-flight ingest"
    );
    let emb_after: Vec<EmbeddingSource> = take_all(test, &test.org_id)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    assert!(
        emb_after.contains(&EmbeddingSource::Page {
            dav_node_id: in_flight.id.clone(),
            page_number: 1,
        }),
        "restored in-flight page must be eligible for embedding"
    );
}

/// B1-6, Item 7 & N1: `Store::find_stale_analyzer_nodes` excludes soft-deleted `dav_nodes`,
/// soft-deleted workspaces, and soft-deleted organizations; `Store::replace_library_pages`
/// rejects soft-deleted `dav_nodes` while allowing in-flight extracts for a trashed workspace
/// so restoring that workspace preserves readable pages and re-queues them for embedding.
#[tokio::test]
async fn find_stale_analyzer_nodes_excludes_soft_deleted_nodes_and_orgs() {
    let test = common::setup().await;
    let alice = admin(&test, "stale_alice").await;
    let ws = common::workspace_of(&test, &[&alice]).await;
    let trashed_ws = common::workspace_of(&test, &[&alice]).await;
    let root = test.ensure_workspace_root(&ws, &alice).await.expect("root");
    let trashed_root = test
        .ensure_workspace_root(&trashed_ws, &alice)
        .await
        .expect("trashed root");
    let live = upload_dav_file(&test, &root.id, "live.pdf", &alice, 10).await;
    let deleted = upload_dav_file(&test, &root.id, "gone.pdf", &alice, 11).await;
    let in_trashed_ws = upload_dav_file(&test, &trashed_root.id, "tws.pdf", &alice, 12).await;
    let in_flight = upload_dav_file(&test, &trashed_root.id, "inflight.pdf", &alice, 13).await;

    let pages = prepare_pages_for_storage(&[(1, "text".to_owned())]);
    let next_ver = pages[0].analyzer_version + 1;
    for node in [&live, &deleted, &in_trashed_ws] {
        assert!(
            test.replace_library_pages(&node.id, &node.etag, &pages)
                .await
                .expect("write pages")
        );
    }
    test.execute_unchecked("UPDATE library_ingest_jobs SET status = 'done'")
        .await
        .expect("mark initial ingest jobs done");
    activate_emb(&test, &test.org_id, &emb_model("stale-inflight-v1")).await;
    let _ = take_all(&test, &test.org_id).await;

    soft_delete_dav_node(&test, &deleted.id, &alice).await;
    assert_eq!(
        test.trash_workspace(&trashed_ws, &alice)
            .await
            .expect("trash workspace"),
        WorkspaceTrashing::Done
    );

    let stale = test
        .system()
        .find_stale_analyzer_nodes(next_ver, 50)
        .await
        .expect("find stale");
    let ids: Vec<&str> = stale.iter().map(|n| n.dav_node_id.as_str()).collect();
    assert_eq!(ids, vec![live.id.as_str()]);

    assert!(
        !test
            .replace_library_pages(&deleted.id, &deleted.etag, &pages)
            .await
            .expect("replace deleted node"),
        "replace_library_pages must refuse soft-deleted DAV nodes"
    );
    assert_in_flight_page_survives_ws_trash(&test, &alice, &trashed_ws, &in_flight).await;

    test.system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET deleted_at = {} WHERE id = '{}'",
            time_sql(T0),
            test.org_id
        ))
        .await
        .expect("soft-delete org");
    let after_org_del = test
        .system()
        .find_stale_analyzer_nodes(next_ver, 50)
        .await
        .expect("find stale after org delete");
    assert!(after_org_del.is_empty(), "{after_org_del:?}");
    test.teardown().await;
}
