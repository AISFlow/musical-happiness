//! Regression tests for Phase 2 Axis 1 SQL/PIPA remediation (items A1-1..A1-6, B1-1..B1-6).

mod coderabbit;
mod embeddings;
mod tokens;

use std::num::NonZeroU32;

use fvoci_model::paper::PageRange;
use fvoci_model::{
    Block, BlockType, Capability, Container, ContainerKind, ContainerRole, ContainerVisibility,
    EntitlementMode, LoginOrigin, OrgRole, Session, TripSectionKind, WebhookEventType,
    WebhookPayloadFormat, WorkspaceRole, new_id, note_field_map,
};
use fvoci_store::embeddings::EmbeddingSource;
use fvoci_store::paper::prepare_pages_for_storage;
use fvoci_store::testing::time_sql;
use fvoci_store::{
    Attempt, ClaimLimits, DeliveryLimits, EndpointChange, Erasing, ErasureInitiator, Making,
    MemberChange, MembershipChange, NotificationReader, OrgDeletionAsked, OrgPurger, OrgRoleChange,
    Paging, Settled, Store, WorkspaceTrashing,
};

use crate::attachment_search::{insert_card_with_files, plain_body, save_doc_file};
use crate::calls::{over_plan, read, run};
use crate::common::{self, TestStore};
use crate::embeddings::{NOW as EMB_NOW, activate as activate_emb, model as emb_model, take_all};
use crate::paper_rag::upload_dav_file;
use crate::rows::{member, save_members, users};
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
    let session = Session {
        id: new_id(),
        user_id: user_id.to_owned(),
        created_at: now,
        last_used_at: now,
        expires_at: now + 86_400_000,
        login,
        ..Session::default()
    };
    let created = store.create_session(&session, digest, &user.password_hash);
    let is_created = created.await.expect("asked");
    assert!(is_created, "a session of an active user");
    session.id
}

/// Sets the columns of the row with the identifier, past every wall.
async fn mark(test: &TestStore, table: &str, id: &str, set: &str) {
    let update = format!("UPDATE {table} SET {set} WHERE id = '{id}'");
    assert_eq!(run(&test.system(), update).await, 1, "a row of {table}");
}

async fn suspend_user(test: &TestStore, user_id: &str) {
    let at = time_sql(T0);
    let set = format!("processing_suspended_at = {at}, processing_suspended_reason = 'pipa'");
    mark(test, "users", user_id, &set).await;
}

async fn mark_user_pending_deletion(test: &TestStore, user_id: &str) {
    let (at, after) = (time_sql(T0), time_sql(T0 + 86_400_000));
    let set = format!("deleted_at = {at}, delete_after = {after}");
    mark(test, "users", user_id, &set).await;
}

async fn soft_delete(test: &TestStore, table: &str, id: &str) {
    let set = format!("deleted_at = {}", time_sql(T0));
    mark(test, table, id, &set).await;
}

async fn soft_delete_dav_node(test: &TestStore, node_id: &str, actor_id: &str) {
    let (at, deletion) = (time_sql(T0), new_id());
    let set = format!("deleted_at = {at}, deleted_by = '{actor_id}', deletion_id = '{deletion}'");
    mark(test, "dav_nodes", node_id, &set).await;
}

/// Puts a notification of the user in the organization, and one that is yet to be sent.
async fn seed_notif_and_outbox(store: &Store, org_id: &str, user_id: &str) -> String {
    let [id, source, block, container] = [new_id(), new_id(), new_id(), new_id()];
    let at = time_sql(T0);
    let of = format!("'{org_id}', '{user_id}', 'mention', '{source}', '{block}', '{container}'");
    let columns = "org_id, recipient_id, kind, source_id, block_id, container_id";
    for insert in [
        format!(
            "INSERT INTO notifications (id, {columns}, created_at, updated_at, times, doers, \
             counted) VALUES ('{id}', {of}, {at}, {at}, 1, '[]', '[]')"
        ),
        format!("INSERT INTO notification_outbox ({columns}, seq, due_at) VALUES ({of}, 1, {at})"),
    ] {
        assert_eq!(run(store, insert).await, 1, "seeded");
    }
    id
}

/// How many rows the organization has of the notifications, and of those to be sent.
async fn notifications_left(test: &TestStore, org_id: &str) -> [Vec<String>; 2] {
    let system = test.system();
    let count = async |table: &str| {
        let count = format!("SELECT count(*)::text FROM {table} WHERE org_id = '{org_id}'");
        read(&system, count).await
    };
    [
        count("notifications").await,
        count("notification_outbox").await,
    ]
}

/// A1-1: Soft-deleted organizations are excluded from notification reads/counts/push checks,
/// and purging an organization removes both `notifications` and `notification_outbox` rows
/// (also enforced by ON DELETE CASCADE foreign keys).
#[tokio::test]
async fn org_purge_clears_notifications_and_soft_deleted_org_is_excluded() {
    let test = common::setup().await;
    let alice = admin(&test, "notif_alice").await;
    let (org_b, _) = common::organization(&test, "Disposable Org").await;
    let store_b = test.for_org(&org_b).expect("org_b handle");
    join_as_admin(&store_b, &org_b, &alice).await;
    let notification = seed_notif_and_outbox(&store_b, &org_b, &alice).await;
    let reader = NotificationReader {
        user_id: &alice,
        making: Making::with_password(),
    };
    // How many are unread, and whether those of `org_b` are kept from Alice.
    let seen = async || {
        let unread = test.unread_notifications_of_user(reader).await;
        let is_kept = test.notifications_kept_from(reader, &org_b).await;
        (unread.expect("unread"), is_kept.expect("asked"))
    };
    assert_eq!(seen().await, (1, false), "of a live organization");

    // Soft-delete org_b: excluded from inbox, unread count, read, and live pushes.
    let asked = store_b.ask_org_deletion(&alice, "Disposable Org", T0, T0 + 1_000);
    let asked = asked.await.expect("ask org deletion");
    assert!(matches!(asked, OrgDeletionAsked::Scheduled(_)), "{asked:?}");
    assert_eq!(seen().await, (0, true), "soft-deleted");
    let page = Paging {
        page: 0,
        per_page: NonZeroU32::new(50).expect("non-zero"),
    };
    let listed = test.notifications_of_user(reader, page).await;
    assert_eq!(listed.expect("listed"), []);
    let opened = test.read_notification(reader, &notification, T0 + 10).await;
    assert_eq!(opened.expect("asked"), None);

    // Purge org_b: both notifications and notification_outbox rows are removed.
    let purged = store_b.purge_organization(OrgPurger::Housekeeping, T0 + 2_000);
    assert!(purged.await.expect("purge org_b").is_some());
    let left = notifications_left(&test, &org_b).await;
    assert_eq!(left, [["0"]; 2], "after org purge");
    assert_eq!(seen().await, (0, true), "purged");

    // Also prove FK ON DELETE CASCADE directly without explicit DELETE.
    let (org_c, _) = common::organization(&test, "Cascade Org").await;
    let store_c = test.for_org(&org_c).expect("org_c handle");
    seed_notif_and_outbox(&store_c, &org_c, &alice).await;
    mark(
        &test,
        "organizations",
        &org_c,
        "default_workspace_id = NULL",
    )
    .await;
    for (table, column) in [("workspaces", "org_id"), ("organizations", "id")] {
        let delete = format!("DELETE FROM {table} WHERE {column} = '{org_c}'");
        assert_eq!(run(&test.system(), delete).await, 1, "{table}");
    }
    let left = notifications_left(&test, &org_c).await;
    assert_eq!(left, [["0"]; 2], "on org delete cascade");
}

/// Makes the user an administrator of the store's organization.
pub(super) async fn join_as_admin(store: &Store, org_id: &str, user_id: &str) {
    let at = time_sql(T0);
    let join = format!(
        "INSERT INTO organization_members (org_id, user_id, role, created_at) \
         VALUES ('{org_id}', '{user_id}', 'admin', {at})"
    );
    assert_eq!(run(store, join).await, 1, "a member");
}

/// Stores a private board of the workspace that the user administers.
async fn private_board(test: &Store, workspace_id: &str, user_id: &str) -> String {
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        title: "Guarded".to_owned(),
        ..Container::default()
    };
    let stored = test.insert_container_with_admin(&mut board, user_id).await;
    stored.expect("the board is stored");
    board.id
}

/// A1-2: Org, workspace, and board last-admin guards must ignore both pending-deletion
/// (`deleted_at IS NOT NULL`) and PIPA-suspended (`processing_suspended_at IS NOT NULL`) admins.
#[tokio::test]
async fn last_admin_guards_exclude_suspended_and_pending_deletion_admins() {
    let test = common::setup().await;
    let alice = admin(&test, "guard_alice").await;
    let bob = admin(&test, "guard_bob").await;
    let ws = common::workspace_of(&test, &[&alice, &bob]).await;
    let promote = format!(
        "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{ws}' \
         AND user_id IN ('{alice}', '{bob}')"
    );
    assert_eq!(run(&test, promote).await, 2, "both workspace admins");
    let board = private_board(&test, &ws, &alice).await;
    save_members(&test, &[member(&board, &bob, ContainerRole::Admin)]).await;
    let has_other = async || {
        let has_other = test.has_other_workspace_admin(&ws, &alice).await;
        has_other.expect("asked")
    };
    assert!(has_other().await, "bob is an administrator too");

    // Bob must not count as another admin of the organization, the workspace or the board.
    for state in ["suspended", "pending deletion"] {
        if state == "suspended" {
            suspend_user(&test, &bob).await;
            let demoted = test.set_org_role(&alice, OrgRole::Member, &alice).await;
            assert_eq!(demoted.expect("asked"), OrgRoleChange::LastAdmin);
            let standing = test.account_deletion_standing(&alice).await;
            let sole = standing.expect("standing").sole_admin_of;
            let is_sole = sole.iter().any(|org| org.id == test.org_id);
            assert!(is_sole, "alice is the only one that counts");
        } else {
            let unsuspend = "processing_suspended_at = NULL, processing_suspended_reason = NULL";
            mark(&test, "users", &bob, unsuspend).await;
            mark_user_pending_deletion(&test, &bob).await;
        }
        assert!(!has_other().await, "{state}");
        let to_member = (WorkspaceRole::Admin, WorkspaceRole::Member);
        let demoted = test.change_workspace_role(&ws, &alice, to_member, &alice);
        let demoted = demoted.await.expect("asked");
        assert_eq!(demoted, MembershipChange::LastAdmin, "{state}");
        let removed = test.remove_member(&board, &alice).await;
        assert_eq!(removed.expect("asked"), MemberChange::LastAdmin, "{state}");
    }
}

#[derive(Clone, Copy)]
pub(super) enum BoardFlavor {
    Live,
    Template,
}

pub(super) async fn seed_board_with_doc(
    test: &Store,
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
    let stored = test.insert_container(&mut board, alice).await;
    stored.expect("board");
    let card = insert_card_with_files(test, &board.id, alice, tag, "body", &[]).await;
    let org = test.tenant().org_id().expect("an organization");
    let name = format!("{tag}.txt");
    let file = save_doc_file(test, &org, &board.id, &name, &name, ".txt", "doc text").await;
    (card.id, file.id)
}

/// A page of a trip, which is a note.
async fn trip_note(test: &TestStore, ws: &str, alice: &str) -> String {
    let mut trip = Container {
        id: new_id(),
        workspace_id: ws.to_owned(),
        kind: ContainerKind::Trip,
        visibility: ContainerVisibility::Open,
        title: "Trip".to_owned(),
        ..Container::default()
    };
    let stored = test.insert_container(&mut trip, alice).await;
    stored.expect("trip");
    let mut note = [Block {
        id: new_id(),
        container_id: trip.id,
        block_type: BlockType::Page,
        title: "Trip Note".to_owned(),
        body: Some(plain_body("trip body")),
        fields: note_field_map(TripSectionKind::Overview, None),
        ..Block::default()
    }];
    common::insert_blocks(test, &mut note, alice).await;
    let [note] = note;
    note.id
}

fn first_page(dav_node_id: &str) -> EmbeddingSource {
    EmbeddingSource::Page {
        dav_node_id: dav_node_id.to_owned(),
        page_number: 1,
    }
}

/// What is embedded, and what is not, of two workspaces: one of them is in the trash.
async fn seed_embedding_fixtures(test: &TestStore, alice: &str) -> [Vec<EmbeddingSource>; 2] {
    let live_ws = common::workspace_of(test, &[alice]).await;
    let trash_ws = common::workspace_of(test, &[alice]).await;
    let (mut allowed, mut forbidden) = (Vec::new(), Vec::new());
    for (ws, flavor, tag) in [
        (&live_ws, BoardFlavor::Live, "live"),
        (&live_ws, BoardFlavor::Template, "tpl"),
        (&trash_ws, BoardFlavor::Live, "tws"),
    ] {
        let (card, file) = seed_board_with_doc(test, ws, alice, flavor, tag).await;
        let of_it = [EmbeddingSource::Block(card), EmbeddingSource::File(file)];
        let to = if tag == "live" {
            &mut allowed
        } else {
            &mut forbidden
        };
        to.extend(of_it);
    }
    let note = trip_note(test, &live_ws, alice).await;
    forbidden.push(EmbeddingSource::Block(note));
    for (ws, name, seed) in [
        (&live_ws, "live.pdf", 1),
        (&live_ws, "deleted.pdf", 2),
        (&trash_ws, "tws.pdf", 3),
    ] {
        let root = test.ensure_workspace_root(ws, alice).await.expect("a root");
        let file = upload_dav_file(test, &root.id, name, alice, seed).await;
        let pages = prepare_pages_for_storage(&[(1, format!("page text of {name}"))]);
        let replaced = test.replace_library_pages(&file.id, &file.etag, &pages);
        assert!(replaced.await.expect("asked"), "the pages of {name}");
        if name == "deleted.pdf" {
            soft_delete_dav_node(test, &file.id, alice).await;
        }
        let to = if name == "live.pdf" {
            &mut allowed
        } else {
            &mut forbidden
        };
        to.push(first_page(&file.id));
    }
    soft_delete(test, "workspaces", &trash_ws).await;
    [allowed, forbidden]
}

/// What is waiting to be embedded.
async fn taken(test: &TestStore) -> Vec<EmbeddingSource> {
    let jobs = take_all(test, &test.org_id).await;
    jobs.into_iter().map(|job| job.source).collect()
}

/// A1-3: Embedding discovery, backfill (`queue_after`), and claim (`source_text`) exclude
/// soft-deleted orgs, soft-deleted workspaces, soft-deleted DAV nodes, templates, builtins,
/// diaries, and trips.
#[tokio::test]
async fn embeddings_exclude_trashed_orgs_workspaces_dav_nodes_templates_and_trips() {
    let test = common::setup().await;
    let alice = admin(&test, "emb_alice").await;
    let [allowed, forbidden] = seed_embedding_fixtures(&test, &alice).await;
    assert_eq!((allowed.len(), forbidden.len()), (3, 7));
    activate_emb(&test, &test.org_id, &emb_model("audit-v1")).await;
    let taken = taken(&test).await;
    for source in &allowed {
        assert!(taken.contains(source), "must include {source:?}");
    }
    for source in &forbidden {
        assert!(!taken.contains(source), "must exclude {source:?}");
    }

    soft_delete(&test, "organizations", &test.org_id).await;
    let system = test.system();
    let to_resolve = system.embedding_orgs_to_resolve(EMB_NOW + 10_000, 100);
    let to_resolve = to_resolve.await.expect("to resolve");
    assert!(!to_resolve.contains(&test.org_id), "a deleted one");
    let due = system.embedding_orgs_due(EMB_NOW + 100_000, 100).await;
    let mut due = due.expect("due").into_iter();
    let is_due = due.any(|org| org.org_id == test.org_id && org.shared);
    assert!(!is_due, "a deleted one");
}

/// Sets what the plan of the test's organization says of webhooks.
async fn webhooks_on_plan(test: &TestStore, can_use: &str, most: u32) {
    let org_id = &test.org_id;
    let plan = format!(
        "UPDATE org_entitlements SET can_use_org_webhooks = {can_use}, max_org_webhooks = {most} \
         WHERE org_id = '{org_id}'"
    );
    assert_eq!(run(&test.system(), plan).await, 1, "a plan");
}

/// A1-4: `Store::change_webhook_endpoint` enforces `require_org_webhooks` when enabling
/// or modifying delivery parameters of an enabled endpoint, while permitting disable,
/// description-only edits, and secret rotation after downgrade.
#[tokio::test]
async fn change_webhook_endpoint_enforces_entitlement_gate() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let alice = admin(&test, "wh_alice").await;
    webhooks_on_plan(&test, "true", 5).await;
    let id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    webhooks_on_plan(&test, "false", 0).await;
    let change = async |change: EndpointChange<'_>| {
        let changed = test.change_webhook_endpoint(&id, change, &alice).await;
        changed.map(|endpoint| endpoint.expect("endpoint exists"))
    };
    let enable = EndpointChange {
        enabled: Some(true),
        ..EndpointChange::default()
    };
    for (what, over) in [
        (
            "another address",
            EndpointChange {
                url: Some("https://new.example.com/hook"),
                ..EndpointChange::default()
            },
        ),
        (
            "other events",
            EndpointChange {
                events: Some(&[WebhookEventType::CardUpdated]),
                ..EndpointChange::default()
            },
        ),
        (
            "another format",
            EndpointChange {
                payload_format: Some(WebhookPayloadFormat::Slack),
                ..EndpointChange::default()
            },
        ),
    ] {
        over_plan(change(over).await, Capability::CanUseOrgWebhooks, what);
    }
    let unchanged = EndpointChange {
        url: Some("https://hooks.example.com/in"),
        description: Some("updated after downgrade"),
        events: Some(&[WebhookEventType::CardCreated]),
        payload_format: Some(WebhookPayloadFormat::Fvoci),
        ..EndpointChange::default()
    };
    let kept = change(unchanged).await.expect("the same deliveries");
    assert_eq!(kept.description, "updated after downgrade");
    let rotate = EndpointChange {
        secret_sealed: Some("rotated"),
        ..EndpointChange::default()
    };
    change(rotate).await.expect("secret rotation allowed");
    let disable = EndpointChange {
        enabled: Some(false),
        ..EndpointChange::default()
    };
    let disabled = change(disable).await.expect("disable allowed");
    assert!(!disabled.enabled, "it is disabled after a downgrade");
    let enabled = change(enable).await;
    over_plan(enabled, Capability::CanUseOrgWebhooks, "enabled again");
}

/// Item 3: `Store::redeliver_webhook` enforces `require_org_webhooks` under `OrgPlan`,
/// rejecting manual redelivery of settled events after downgrade to a zero-allowance plan.
#[tokio::test]
async fn redeliver_webhook_enforces_entitlement_gate() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let alice = admin(&test, "wh_redel_alice").await;
    webhooks_on_plan(&test, "true", 5).await;
    let id = endpoint(&test, &alice, &[WebhookEventType::CardCreated]).await;
    let noted = test.note_webhook_test(&id, &new_id(), &alice).await;
    let noted = noted.expect("note test").expect("enabled");
    let system = test.system();
    let limits = ClaimLimits {
        rows: 10,
        per_endpoint: 5,
        per_org: 5,
    };
    let claimed = system.claim_webhook_deliveries(T0 + 100_000, T0 + 200_000, limits);
    let claimed = claimed.await.expect("claim");
    assert_eq!(claimed.len(), 1);
    let attempt = Attempt {
        at: T0 + 100_050,
        latency_ms: 10,
        status: Some(200),
        error: None,
    };
    let limits = DeliveryLimits {
        max_attempts: 5,
        disable_after: 5,
    };
    let settled = system.settle_webhook_delivery(&claimed[0], attempt, T0 + 160_000, limits);
    assert_eq!(settled.await.expect("settle"), Settled::Done);

    // A downgrade to no webhooks, and one that takes the feature, reject manual redelivery.
    for (can_use, over) in [
        ("true", Capability::MaxOrgWebhooks),
        ("false", Capability::CanUseOrgWebhooks),
    ] {
        webhooks_on_plan(&test, can_use, 0).await;
        let sent = test.redeliver_webhook(&id, &noted.event_id, 100, &alice);
        over_plan(sent.await, over, "sent again");
    }
}

/// Item 2: Private-board handover during account erasure skips suspended and
/// pending-deletion workspace admins, picking the oldest active direct admin or recording
/// `boards_without_admin` when no eligible successor exists.
#[tokio::test]
async fn private_board_handover_skips_suspended_and_pending_deletion_admins() {
    let test = common::setup().await;
    let org_admin = admin(&test, "ho_org_admin").await;
    let names = ["ho_alice", "ho_bob", "ho_carol", "ho_dave"];
    let [alice, bob, carol, dave] = users(&test, names).await;
    // Workspace 1: Alice (sole board admin), Bob (older, suspended), Carol (newer, active).
    // Workspace 2: Alice (sole board admin), Bob (suspended), Dave (pending deletion).
    let mut boards = Vec::new();
    for last in [&carol, &dave] {
        let admins = [&*alice, &*bob, &**last];
        let ws = common::workspace_of(&test, &admins).await;
        for (user_id, joined) in admins.iter().zip([T0, T0 + 1_000, T0 + 2_000]) {
            let at = time_sql(joined);
            let promote = format!(
                "UPDATE workspace_members SET role = 'admin', via_org_admin = false, \
                 created_at = {at} WHERE workspace_id = '{ws}' AND user_id = '{user_id}'"
            );
            assert_eq!(run(&test, promote).await, 1, "a direct admin");
        }
        boards.push(private_board(&test, &ws, &alice).await);
    }
    suspend_user(&test, &bob).await;
    mark_user_pending_deletion(&test, &dave).await;

    let initiator = ErasureInitiator::operator_web(&org_admin);
    let (at_once, system) = (Erasing::AtOnce, test.system());
    let begun =
        system.begin_account_erasure_with_initiator(&alice, T0 + 5_000, at_once, &initiator);
    begun.await.expect("begin erasure");
    let left = test.erase_account_from_organization(&alice, at_once).await;
    let left = left.expect("erase alice from org");
    let handed = left.handed_over.iter();
    let handed: Vec<_> = handed
        .map(|board| (&board.container_id, &board.heir_id))
        .collect();
    assert_eq!(handed, [(&boards[0], &carol)], "one board is handed over");
    assert_eq!(left.boards_without_admin, boards[1..]);
    let members = test.get_members_for_container(&boards[0]).await;
    let members = members.expect("its members");
    let role_of = |user_id: &str| {
        let member = members.iter().find(|member| member.user_id == user_id);
        member.map(|member| member.role)
    };
    assert_eq!(role_of(&carol), Some(ContainerRole::Admin));
    assert_eq!(role_of(&bob), None, "suspended, bob does not inherit it");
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
    let mut nodes = Vec::new();
    for (ws, name, seed) in [
        (&ws, "live.pdf", 10),
        (&ws, "gone.pdf", 11),
        (&trashed_ws, "tws.pdf", 12),
        (&trashed_ws, "inflight.pdf", 13),
    ] {
        let root = test.ensure_workspace_root(ws, &alice).await.expect("root");
        nodes.push(upload_dav_file(&test, &root.id, name, &alice, seed).await);
    }
    let [live, deleted, in_trashed_ws, in_flight] = &nodes[..] else {
        panic!("four files");
    };
    let write = async |node: &fvoci_model::dav::DavNode, text: &str| {
        let pages = prepare_pages_for_storage(&[(1, text.to_owned())]);
        let written = test.replace_library_pages(&node.id, &node.etag, &pages);
        written.await.expect("asked")
    };
    for node in [live, deleted, in_trashed_ws] {
        assert!(write(node, "text").await, "the pages are written");
    }
    let next_version = prepare_pages_for_storage(&[(1, "text".to_owned())])[0].analyzer_version + 1;
    run(&test, "UPDATE library_ingest_jobs SET status = 'done'").await;
    activate_emb(&test, &test.org_id, &emb_model("stale-inflight-v1")).await;
    taken(&test).await;
    soft_delete_dav_node(&test, &deleted.id, &alice).await;
    let trashed = test.trash_workspace(&trashed_ws, &alice).await;
    assert_eq!(trashed.expect("trashed"), WorkspaceTrashing::Done);

    let stale = async || {
        let system = test.system();
        let stale = system.find_stale_analyzer_nodes(next_version, 50).await;
        let stale = stale.expect("find stale").into_iter();
        stale.map(|node| node.dav_node_id).collect::<Vec<_>>()
    };
    assert_eq!(stale().await, std::slice::from_ref(&live.id));
    let is_written = write(deleted, "text").await;
    assert!(!is_written, "a deleted file takes no pages");

    // What was read of a file while its workspace went to the trash is kept, embedded only
    // once the workspace is back, and read then.
    let is_written = write(in_flight, "in-flight page text").await;
    assert!(is_written, "a file of a trashed workspace takes its pages");
    assert_eq!(taken(&test).await, [], "nothing is embedded in the trash");
    let restored = test.restore_workspace(&trashed_ws, &alice).await;
    restored.expect("restore trashed workspace");
    let range = PageRange::new(1, 5).expect("range");
    let kept = test.read_library_pages(&alice, &trashed_ws, &in_flight.id, range);
    let kept = kept.await.expect("read").expect("readable after restore");
    let texts: Vec<&str> = kept.pages.iter().map(|page| &*page.text).collect();
    assert_eq!((kept.total_pages, texts), (1, vec!["in-flight page text"]));
    let is_queued = taken(&test).await.contains(&first_page(&in_flight.id));
    assert!(is_queued, "it is embedded after the restore");

    soft_delete(&test, "organizations", &test.org_id).await;
    assert_eq!(stale().await, [""; 0], "of a deleted organization");
}
