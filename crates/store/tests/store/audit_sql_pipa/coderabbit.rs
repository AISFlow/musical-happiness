//! Regression tests for PR #427 `CodeRabbit` review findings (review 6351908368):
//! - Finding 1 [Major]: ingest jobs skipped while org or DAV node is soft-deleted and
//!   revived to `pending` (`attempts = 0`) on `cancel_org_deletion` / `restore_deleted_dav_node`
//! - Finding 2 [Minor]: `create_webhook_endpoint_for_session` locks `Users` before `Session`
//! - Finding 3 [Minor]: `operator_set_processing_suspended` invalidates personal-space
//!   visibility revision on both suspend and resume
//! - Finding 4 [Minor]: `upsert_calendar_feed_token` checks `new.now.max(scope.now_millis())`
//!   for post-lock session expiry
//! - Finding 5 [Minor]: final notification COUNT, list, read, and triage queries enforce
//!   live-organization `EXISTS` directly

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use fvoci_model::dav::DavWriteGuard;
use fvoci_model::paper::{IngestStatus, PageRange};
use fvoci_model::{
    Container, ContainerKind, ContainerVisibility, EntitlementMode, NotificationFilter,
    PublicLinkChange, Session, WebhookEventType, WebhookPayloadFormat, new_id,
};
use fvoci_store::dav::{DavRestoreOutcome, DavTrashTarget};
use fvoci_store::paper::prepare_pages_for_storage;
use fvoci_store::testing::time_sql;
use fvoci_store::{
    CalendarFeedIssuance, EndpointMade, Making, NewCalendarFeedToken, NewEndpointRow,
    NotificationReader, OrgDeletionAsked, Paging, PasskeyStepUpFailure, Store, SuspensionAction,
    SuspensionOutcome,
};

use super::{T0, make_session};
use crate::common::{self, TestStore};
use crate::dav::mkcol;
use crate::paper_rag::upload_dav_file;
use crate::webhooks::admin;

async fn job_state(test: &TestStore, dav_node_id: &str) -> (String, i32) {
    let rows = test
        .system()
        .texts_unchecked(&format!(
            "SELECT status || ':' || attempts::text FROM library_ingest_jobs \
             WHERE dav_node_id = '{dav_node_id}'"
        ))
        .await
        .expect("read job state");
    let raw = rows.first().expect("job row exists");
    let (status, attempts) = raw.split_once(':').expect("status:attempts");
    (
        status.to_owned(),
        attempts.parse::<i32>().expect("integer attempts"),
    )
}

async fn assert_extract_and_read(
    store: &Store,
    alice: &str,
    ws: &str,
    job: &fvoci_store::paper::ClaimedIngestJob,
    text: &str,
) {
    let pages = prepare_pages_for_storage(&[(1, text.to_owned())]);
    assert!(
        store
            .replace_library_pages(&job.dav_node_id, &job.node_etag, &pages)
            .await
            .expect("replace_library_pages"),
        "replace_library_pages must succeed after revive"
    );
    assert!(
        store
            .complete_library_ingest_job(job, 1, None)
            .await
            .expect("complete job"),
        "complete_library_ingest_job must succeed"
    );
    let read = store
        .read_library_pages(
            alice,
            ws,
            &job.dav_node_id,
            PageRange::new(1, 5).expect("range"),
        )
        .await
        .expect("read_library_pages")
        .expect("revived pages readable");
    assert_eq!(read.total_pages, 1, "expected 1 extracted page");
    assert_eq!(read.pages[0].text, text, "extracted page text must match");
}

/// Finding 1 (org deletion): ingest jobs for a soft-deleted org are never claimed while
/// deleted; an already-claimed job that hits `replace_library_pages -> false` (whether
/// left `running` or reaped to `dead_letter`) is revived to `pending` (`attempts = 0`)
/// by `cancel_org_deletion` and then extracts `library_pages`.
#[tokio::test]
async fn org_deletion_cancel_revives_stale_and_dead_letter_ingest_jobs() {
    let test = common::setup().await;
    let alice = admin(&test, "cr_f1_org_alice").await;
    let (org_b, ws_b) = common::organization(&test.store, "Revivable Ingest Org").await;
    let store_b = test.for_org(&org_b).expect("org_b handle");
    store_b
        .execute_unchecked(&format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{org_b}', '{alice}', 'admin', {})",
            time_sql(T0)
        ))
        .await
        .expect("alice admin of org_b");
    common::works_in(&store_b, &ws_b, &alice).await;
    let root_b = store_b
        .ensure_workspace_root(&ws_b, &alice)
        .await
        .expect("root_b");

    let running_pdf = upload_dav_file(&store_b, &root_b.id, "running.pdf", &alice, 71).await;
    let dead_pdf = upload_dav_file(&store_b, &root_b.id, "dead.pdf", &alice, 72).await;
    let base = test.clock().now_millis().max(T0);
    let pre_claimed = test
        .system()
        .claim_library_ingest_jobs(base + 1_000, base + 10_000, 10)
        .await
        .expect("pre-claim running and dead");
    assert_eq!(pre_claimed.len(), 2);

    // Upload a third PDF that stays pending when org deletion is scheduled.
    let pending_pdf = upload_dav_file(&store_b, &root_b.id, "pending.pdf", &alice, 73).await;

    let asked = store_b
        .ask_org_deletion(&alice, "Revivable Ingest Org", base, base + 86_400_000)
        .await
        .expect("schedule org deletion");
    assert!(matches!(asked, OrgDeletionAsked::Scheduled(_)));

    // In-flight worker hits replace_library_pages -> false while org is soft-deleted.
    let pages = prepare_pages_for_storage(&[(1, "blocked while deleted".to_owned())]);
    assert!(
        !store_b
            .replace_library_pages(&running_pdf.id, &running_pdf.etag, &pages)
            .await
            .expect("replace while org deleted"),
        "replace_library_pages must return false while org is soft-deleted"
    );

    // Simulate dead_pdf reaching max_attempts and reaping to dead_letter while deleted.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE library_ingest_jobs SET attempts = max_attempts \
             WHERE dav_node_id = '{}'",
            dead_pdf.id
        ))
        .await
        .expect("bump dead_pdf attempts");
    let while_deleted = test
        .system()
        .claim_library_ingest_jobs(base + 20_000, base + 30_000, 10)
        .await
        .expect("claim while org deleted");
    assert!(
        while_deleted.is_empty(),
        "jobs in a soft-deleted org must not be claimed"
    );
    assert_eq!(
        job_state(&test, &running_pdf.id).await,
        ("running".to_owned(), 1)
    );
    assert_eq!(
        job_state(&test, &dead_pdf.id).await,
        ("dead_letter".to_owned(), 5)
    );
    assert_eq!(
        job_state(&test, &pending_pdf.id).await,
        ("pending".to_owned(), 0)
    );

    // Cancel org deletion -> running and dead_letter jobs revive to pending (attempts = 0).
    let cancel_at = base + 40_000;
    assert!(
        store_b
            .cancel_org_deletion(&alice, cancel_at)
            .await
            .expect("cancel org deletion"),
        "cancel_org_deletion must succeed"
    );
    for id in [&running_pdf.id, &dead_pdf.id, &pending_pdf.id] {
        assert_eq!(job_state(&test, id).await, ("pending".to_owned(), 0));
    }

    let revived = test
        .system()
        .claim_library_ingest_jobs(cancel_at + 1_000, cancel_at + 60_000, 10)
        .await
        .expect("claim revived org jobs");
    assert_eq!(revived.len(), 3);
    for job in &revived {
        assert_eq!(job.attempts, 1);
        assert_extract_and_read(&store_b, &alice, &ws_b, job, "revived org page").await;
    }
    test.teardown().await;
}

/// Finding 1 (DAV trash): ingest jobs for soft-deleted DAV files/subtrees are not claimed
/// while trashed; already-claimed or dead-lettered jobs are revived to `pending`
/// (`attempts = 0`) on `restore_deleted_dav_node` and then write `library_pages`.
#[tokio::test]
async fn restore_deleted_dav_node_revives_stale_and_dead_letter_ingest_jobs() {
    let test = common::setup().await;
    let alice = admin(&test, "cr_f1_dav_alice").await;
    let ws = common::workspace_of(&test, &[&alice]).await;
    let root = test.ensure_workspace_root(&ws, &alice).await.expect("root");
    let folder_id = mkcol(&test, &root.id, &alice, "papers").await;

    let running_pdf = upload_dav_file(&test, &folder_id, "running.pdf", &alice, 81).await;
    let dead_pdf = upload_dav_file(&test, &folder_id, "dead.pdf", &alice, 82).await;
    let base = test.clock().now_millis().max(T0);
    let pre_claimed = test
        .system()
        .claim_library_ingest_jobs(base + 1_000, base + 10_000, 10)
        .await
        .expect("pre-claim dav jobs");
    assert_eq!(pre_claimed.len(), 2);

    let pending_pdf = upload_dav_file(&test, &folder_id, "pending.pdf", &alice, 83).await;

    // Soft-delete the whole folder subtree.
    test.delete_dav_node(&folder_id, &alice, &DavWriteGuard::default())
        .await
        .expect("soft-delete folder");

    let pages = prepare_pages_for_storage(&[(1, "blocked while trashed".to_owned())]);
    assert!(
        !test
            .replace_library_pages(&running_pdf.id, &running_pdf.etag, &pages)
            .await
            .expect("replace trashed node"),
        "replace_library_pages must return false while DAV node is soft-deleted"
    );

    test.system()
        .execute_unchecked(&format!(
            "UPDATE library_ingest_jobs SET attempts = max_attempts \
             WHERE dav_node_id = '{}'",
            dead_pdf.id
        ))
        .await
        .expect("bump dead_pdf attempts");
    let while_trashed = test
        .system()
        .claim_library_ingest_jobs(base + 20_000, base + 30_000, 10)
        .await
        .expect("claim while trashed");
    assert!(
        while_trashed.is_empty(),
        "jobs for soft-deleted DAV nodes must not be claimed"
    );
    assert_eq!(
        job_state(&test, &running_pdf.id).await,
        ("running".to_owned(), 1)
    );
    assert_eq!(
        job_state(&test, &dead_pdf.id).await,
        ("dead_letter".to_owned(), 5)
    );
    assert_eq!(
        job_state(&test, &pending_pdf.id).await,
        ("pending".to_owned(), 0)
    );

    let restored = test
        .restore_deleted_dav_node(
            DavTrashTarget::Workspace {
                workspace_id: &ws,
                also_personal_of: None,
            },
            &folder_id,
        )
        .await
        .expect("restore folder");
    assert!(matches!(restored, DavRestoreOutcome::Restored(_)));

    for id in [&running_pdf.id, &dead_pdf.id, &pending_pdf.id] {
        assert_eq!(job_state(&test, id).await, ("pending".to_owned(), 0));
        let info = test.get_library_ingest_info(id).await.expect("ingest info");
        assert_eq!(info.status, IngestStatus::Pending);
    }

    let claim_at = test.clock().now_millis().max(base + 40_000) + 1_000;
    let revived = test
        .system()
        .claim_library_ingest_jobs(claim_at, claim_at + 60_000, 10)
        .await
        .expect("claim revived dav jobs");
    assert_eq!(revived.len(), 3);
    for job in &revived {
        assert_eq!(job.attempts, 1);
        assert_extract_and_read(&test, &alice, &ws, job, "revived dav page").await;
    }
    test.teardown().await;
}

/// Finding 2: `create_webhook_endpoint_for_session` acquires `LockRank::Users` (`KeyShare`)
/// before `LockRank::Session` (`Share`) and `LockRank::OrgPlan`, matching
/// `Organization -> Users -> Session -> OrgPlan` without violating debug lock-order checks.
#[tokio::test]
async fn create_webhook_endpoint_for_session_respects_user_before_session_lock_order() {
    let test = common::setup().await;
    let alice = admin(&test, "cr_f2_alice").await;
    let now = test.clock().now_millis();
    let sess = make_session(&test, &alice, "cr-f2-sess-digest", None, now).await;

    test.system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET require_passkey = true, require_passkey_at = {} \
             WHERE id = '{}'",
            time_sql(now - 1_000),
            test.org_id
        ))
        .await
        .expect("enable require_passkey");
    test.set_entitlement_mode(EntitlementMode::On);
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET tier = 'enterprise', max_org_webhooks = 5 \
             WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("enable enterprise webhook entitlements");

    let id = new_id();
    let events = [WebhookEventType::CardCreated];
    let row = NewEndpointRow {
        id: &id,
        workspace_id: None,
        url: "https://hooks.example.com/lock-order",
        description: "lock order test",
        events: &events,
        payload_format: WebhookPayloadFormat::Fvoci,
        secret_sealed: "sealed",
    };
    // Exercises Organization -> Users -> Session -> OrgPlan (missing passkey step-up).
    let refused = test
        .create_webhook_endpoint_for_session(row, &alice, &sess)
        .await
        .expect("create with passkey required");
    assert_eq!(
        refused,
        EndpointMade::PasskeyStepUpRequired(PasskeyStepUpFailure::Missing)
    );

    // Register a mature passkey and step up `sess`, exercising the full
    // Organization -> Users (KeyShare) -> Session (Share) -> OrgPlan -> INSERT path.
    let passkey_id = new_id();
    test.system()
        .execute_unchecked(&format!(
            "INSERT INTO user_passkeys (id, user_id, credential_id, public_key, algorithm, \
             sign_count, transports, label, backup_eligible, backup_state, made_by_step_up, \
             created_at) VALUES ('{passkey_id}', '{alice}', '\\x010203', '\\x040506', -7, \
             0, '[]'::jsonb, 'Key', false, false, 'passkey', {})",
            time_sql(now - 10_000)
        ))
        .await
        .expect("seed passkey");
    test.system()
        .execute_unchecked(&format!(
            "UPDATE sessions SET stepped_up_at = {}, step_up_method = 'passkey', \
             step_up_passkey_id = '{passkey_id}' WHERE id = '{sess}'",
            time_sql(now)
        ))
        .await
        .expect("step up session");
    let made = test
        .create_webhook_endpoint_for_session(row, &alice, &sess)
        .await
        .expect("create with stepped-up passkey session");
    assert!(matches!(made, EndpointMade::Made(_)));
    test.teardown().await;
}

/// Finding 3: `operator_set_processing_suspended` invalidates the target user's personal-
/// space visibility revision on BOTH suspend and resume (without disturbing unrelated shared
/// organizations), flipping `shared_container` `Some -> None -> Some`.
#[tokio::test]
async fn processing_suspension_invalidates_personal_space_visibility_on_suspend_and_resume() {
    let test = common::setup().await;
    let _other_admin = admin(&test, "cr_f3_admin").await;
    let alice = common::user(&test, "cr_f3_alice").await;
    let (own_store, own_ws) = common::in_own_space(&test, &alice).await;
    let own_org_id = own_store.tenant().org_id().expect("personal space org id");

    test.system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET public_links = true WHERE id = '{own_org_id}'"
        ))
        .await
        .expect("enable public_links on own space");
    let mut board = Container {
        id: new_id(),
        workspace_id: own_ws,
        kind: ContainerKind::Board,
        visibility: ContainerVisibility::Private,
        title: "Personal Shared".to_owned(),
        ..Container::default()
    };
    own_store
        .insert_container_with_admin(&mut board, &alice)
        .await
        .expect("create own board");
    let token = own_store
        .set_public_link(&board.id, PublicLinkChange::On, &new_id(), &alice)
        .await
        .expect("share own board")
        .token;

    assert!(
        test.shared_container(&board.id, &token)
            .await
            .expect("baseline shared_container")
            .is_some()
    );
    let own_v0 = own_store.visibility_version().await;
    let shared_v0 = test.visibility_version().await;

    // Suspend from a non-system org handle: must still find personal space and bump revision.
    let suspended = test
        .operator_set_processing_suspended(
            &alice,
            SuspensionAction::Suspend {
                reason: "PIPA Art. 37",
            },
            T0,
            None,
        )
        .await
        .expect("suspend");
    assert!(matches!(suspended, SuspensionOutcome::Applied(_)));
    let own_v1 = own_store.visibility_version().await;
    assert_ne!(
        own_v1, own_v0,
        "personal-space visibility version must increment on suspend"
    );
    assert_eq!(
        test.visibility_version().await,
        shared_v0,
        "unrelated shared org visibility version must stay unchanged on suspend"
    );
    assert!(
        test.shared_container(&board.id, &token)
            .await
            .expect("suspended shared_container")
            .is_none()
    );

    // Resume: must increment personal-space visibility version again so cached false clears.
    let resumed = test
        .operator_set_processing_suspended(&alice, SuspensionAction::Resume, T0 + 1_000, None)
        .await
        .expect("resume");
    assert!(matches!(resumed, SuspensionOutcome::Applied(_)));
    let own_v2 = own_store.visibility_version().await;
    assert_ne!(
        own_v2, own_v1,
        "personal-space visibility version must increment on resume"
    );
    assert_eq!(
        test.visibility_version().await,
        shared_v0,
        "unrelated shared org visibility version must stay unchanged on resume"
    );
    assert!(
        test.shared_container(&board.id, &token)
            .await
            .expect("resumed shared_container")
            .is_some()
    );
    test.teardown().await;
}

/// Finding 4: `upsert_calendar_feed_token` validates session expiry against
/// `new.now.max(scope.now_millis())` after locking the user row, refusing issuance if the
/// session expired while waiting for the lock.
#[tokio::test]
async fn calendar_feed_upsert_checks_post_lock_clock_for_session_expiry() {
    let test = common::setup().await;
    let alice = common::user(&test, "cr_f4_alice").await;
    let clock_ms = Arc::new(AtomicI64::new(T0));
    let clock_reader = Arc::clone(&clock_ms);
    test.clock()
        .set_source(move || clock_reader.load(Ordering::SeqCst));

    let user = test.get_user_by_id(&alice).await.expect("user exists");
    let sess_id = new_id();
    let session = Session {
        id: sess_id.clone(),
        user_id: alice.clone(),
        created_at: T0,
        last_used_at: T0,
        expires_at: T0 + 5_000,
        ..Session::default()
    };
    assert!(
        test.create_session(&session, "cr-f4-sess-dig", &user.password_hash)
            .await
            .expect("create session")
    );

    // Advance the store clock past session expiry while passing a stale pre-lock `new.now`.
    clock_ms.store(T0 + 10_000, Ordering::SeqCst);
    let token_hash = "1111111111111111111111111111111111111111111111111111111111111111";
    let refused = test
        .upsert_calendar_feed_token(NewCalendarFeedToken {
            user_id: &alice,
            session_id: &sess_id,
            session_token_digest: "cr-f4-sess-dig",
            token_hash,
            now: T0 + 1_000,
        })
        .await
        .expect("upsert with expired post-lock clock");
    assert_eq!(refused, CalendarFeedIssuance::SessionEnded);
    assert!(
        test.calendar_feed_status(&alice)
            .await
            .expect("status")
            .is_none()
    );
    test.teardown().await;
}

/// Finding 5: Final notification COUNT, list, mark-read, and triage UPDATE queries enforce
/// a live-organization `EXISTS` guard directly so soft-deleted org notifications are never
/// returned or mutated.
#[tokio::test]
async fn notification_triage_and_reads_enforce_live_org_predicate() {
    let test = common::setup().await;
    let alice = admin(&test, "cr_f5_alice").await;
    let (org_b, _ws_b) = common::organization(&test.store, "Deleted Notif Org").await;
    let store_b = test.for_org(&org_b).expect("org_b handle");
    store_b
        .execute_unchecked(&format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{org_b}', '{alice}', 'admin', {})",
            time_sql(T0)
        ))
        .await
        .expect("alice admin of org_b");

    let nid_unread = new_id();
    let nid_read = new_id();
    for (nid, read_at) in [(&nid_unread, "NULL".to_owned()), (&nid_read, time_sql(T0))] {
        let (src, blk, ctr, at) = (new_id(), new_id(), new_id(), time_sql(T0));
        store_b
            .execute_unchecked(&format!(
                "INSERT INTO notifications (id, org_id, recipient_id, kind, source_id, block_id, \
                 container_id, created_at, updated_at, read_at, times, doers, counted) VALUES \
                 ('{nid}', '{org_b}', '{alice}', 'mention', '{src}', '{blk}', '{ctr}', \
                 {at}, {at}, {read_at}, 1, '[]', '[]')"
            ))
            .await
            .expect("seed notification");
    }

    let asked = store_b
        .ask_org_deletion(&alice, "Deleted Notif Org", T0, T0 + 86_400_000)
        .await
        .expect("schedule deletion");
    assert!(matches!(asked, OrgDeletionAsked::Scheduled(_)));

    let reader = NotificationReader {
        user_id: &alice,
        making: Making::with_password(),
    };
    let page = Paging {
        page: 1,
        per_page: NonZeroU32::new(20).expect("non-zero"),
    };
    assert_eq!(
        test.unread_notifications_of_user(reader)
            .await
            .expect("unread count"),
        0
    );
    assert_eq!(
        test.notifications_found(reader, NotificationFilter::INBOX, page)
            .await
            .expect("inbox list")
            .len(),
        0,
        "inbox list must exclude soft-deleted org"
    );
    assert_eq!(
        test.read_notification(reader, &nid_unread, T0 + 100)
            .await
            .expect("read one"),
        None
    );
    assert!(
        test.read_notifications_of_user(reader, T0 + 100, T0 + 100)
            .await
            .expect("bulk read")
            .is_empty()
    );
    assert_eq!(
        test.archive_notification(reader, &nid_unread, T0 + 100)
            .await
            .expect("archive one"),
        None
    );
    assert_eq!(
        test.unread_notification(reader, &nid_read)
            .await
            .expect("unread one"),
        None
    );
    assert_eq!(
        test.unarchive_notification(reader, &nid_read)
            .await
            .expect("unarchive one"),
        None
    );
    assert!(
        test.archive_read_notifications(reader, T0 + 100)
            .await
            .expect("bulk archive")
            .is_empty()
    );
    test.teardown().await;
}
