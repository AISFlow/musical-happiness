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

use fvoci_model::dav::{DavNode, DavWriteGuard};
use fvoci_model::paper::{IngestStatus, PageRange};
use fvoci_model::{
    EntitlementMode, NotificationFilter, PublicLinkChange, Session, WebhookEventType,
    WebhookPayloadFormat, new_id,
};
use fvoci_store::dav::{DavRestoreOutcome, DavTrashTarget};
use fvoci_store::paper::{ClaimedIngestJob, prepare_pages_for_storage};
use fvoci_store::testing::time_sql;
use fvoci_store::{
    CalendarFeedIssuance, EndpointMade, Making, NewCalendarFeedToken, NewEndpointRow,
    NotificationReader, OrgDeletionAsked, Paging, PasskeyStepUpFailure, Store, SuspensionAction,
    SuspensionOutcome,
};

use super::{T0, join_as_admin, make_session, mark, private_board, seed_notif_and_outbox};
use crate::calls::{read, run};
use crate::common::{self, TestStore};
use crate::dav::mkcol;
use crate::paper_rag::upload_dav_file;
use crate::webhooks::admin;

/// Three papers in a folder that goes to the trash with them, or whose organization does:
/// what reads the first was at it, the second's last attempt ended with its worker, and
/// nobody has begun the third.
struct Papers<'a> {
    test: &'a TestStore,
    store: &'a Store,
    alice: &'a str,
    workspace: &'a str,
    files: [DavNode; 3],
    base: i64,
}

impl<'a> Papers<'a> {
    async fn upload(
        test: &'a TestStore,
        (store, workspace, alice): (&'a Store, &'a str, &'a str),
        folder_id: &str,
    ) -> Self {
        let upload =
            async |name: &str, seed| upload_dav_file(store, folder_id, name, alice, seed).await;
        let running = upload("running.pdf", 71).await;
        let dead = upload("dead.pdf", 72).await;
        let base = test.clock().now_millis().max(T0);
        let begun = claim(test, base + 1_000).await;
        assert_eq!(begun.len(), 2, "both are begun");
        Self {
            test,
            store,
            alice,
            workspace,
            files: [running, dead, upload("pending.pdf", 73).await],
            base,
        }
    }

    /// The status of each paper's job, and how often it was begun.
    async fn jobs(&self) -> Vec<String> {
        let mut jobs = Vec::new();
        for file in &self.files {
            let id = &file.id;
            let job = format!(
                "SELECT status || ':' || attempts::text FROM library_ingest_jobs \
                 WHERE dav_node_id = '{id}'"
            );
            jobs.extend(read(&self.test.system(), job).await);
        }
        jobs
    }

    async fn write(&self, id: &str, etag: &str, text: &str) -> bool {
        let pages = prepare_pages_for_storage(&[(1, text.to_owned())]);
        let written = self.store.replace_library_pages(id, etag, &pages).await;
        written.expect("asked")
    }

    /// Asserts that nothing of the papers is written or begun while they are deleted.
    async fn rest_while_deleted(&self) {
        let [running, dead, _] = &self.files;
        let is_written = self.write(&running.id, &running.etag, "blocked").await;
        assert!(!is_written, "no pages of what is deleted");
        // Simulate the second reaching max_attempts and reaping to dead_letter while deleted.
        let id = &dead.id;
        let last = format!(
            "UPDATE library_ingest_jobs SET attempts = max_attempts WHERE dav_node_id = '{id}'"
        );
        assert_eq!(run(&self.test.system(), last).await, 1, "a job");
        let begun = claim(self.test, self.base + 20_000).await;
        assert!(begun.is_empty(), "no job of what is deleted is begun");
        let jobs = self.jobs().await;
        assert_eq!(jobs, ["running:1", "dead_letter:5", "pending:0"], "at rest");
    }

    /// Asserts that all three begin anew once they are back, and that their pages are read.
    async fn begin_anew(&self) {
        assert_eq!(self.jobs().await, ["pending:0"; 3], "revived");
        for file in &self.files {
            let info = self.store.get_library_ingest_info(&file.id).await;
            let status = info.expect("ingest info").status;
            assert_eq!(status, IngestStatus::Pending, "revived");
        }
        let at = self.test.clock().now_millis().max(self.base + 40_000) + 1_000;
        let begun = claim(self.test, at).await;
        let attempts: Vec<i32> = begun.iter().map(|job| job.attempts).collect();
        assert_eq!(attempts, [1; 3], "each for the first time");
        for job in &begun {
            let id = &job.dav_node_id;
            let is_written = self.write(id, &job.node_etag, "revived page").await;
            assert!(is_written, "the pages are written");
            let done = self.store.complete_library_ingest_job(job, 1, None).await;
            assert!(done.expect("complete job"), "the job is done");
            let range = PageRange::new(1, 5).expect("range");
            let kept = self
                .store
                .read_library_pages(self.alice, self.workspace, id, range);
            let kept = kept.await.expect("read").expect("readable");
            let texts: Vec<&str> = kept.pages.iter().map(|page| &*page.text).collect();
            assert_eq!((kept.total_pages, texts), (1, vec!["revived page"]), "{id}");
        }
    }
}

/// The jobs that a worker begins at the time.
async fn claim(test: &TestStore, now: i64) -> Vec<ClaimedIngestJob> {
    let system = test.system();
    let claimed = system.claim_library_ingest_jobs(now, now + 9_000, 10).await;
    claimed.expect("claimed")
}

/// Finding 1 (org deletion): ingest jobs for a soft-deleted org are never claimed while
/// deleted; an already-claimed job that hits `replace_library_pages -> false` (whether
/// left `running` or reaped to `dead_letter`) is revived to `pending` (`attempts = 0`)
/// by `cancel_org_deletion` and then extracts `library_pages`.
#[tokio::test]
async fn org_deletion_cancel_revives_stale_and_dead_letter_ingest_jobs() {
    let test = common::setup().await;
    let alice = admin(&test, "cr_f1_org_alice").await;
    let (org_b, ws_b) = common::organization(&test, "Revivable").await;
    let store_b = test.for_org(&org_b).expect("org_b handle");
    join_as_admin(&store_b, &org_b, &alice).await;
    common::works_in(&store_b, &ws_b, &alice).await;
    let root = store_b.ensure_workspace_root(&ws_b, &alice).await;
    let root = root.expect("the root").id;
    let papers = Papers::upload(&test, (&store_b, &ws_b, &alice), &root).await;
    let (base, ends) = (papers.base, papers.base + 86_400_000);
    let asked = store_b
        .ask_org_deletion(&alice, "Revivable", base, ends)
        .await;
    assert!(matches!(asked, Ok(OrgDeletionAsked::Scheduled(_))));
    papers.rest_while_deleted().await;
    let cancelled = store_b.cancel_org_deletion(&alice, base + 40_000).await;
    assert!(cancelled.expect("asked"), "the deletion is cancelled");
    papers.begin_anew().await;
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
    let folder = mkcol(&test, &root.id, &alice, "papers").await;
    let papers = Papers::upload(&test, (&test.store, &ws, &alice), &folder).await;
    let guard = DavWriteGuard::default();
    let deleted = test.delete_dav_node(&folder, &alice, &guard).await;
    deleted.expect("soft-delete folder");
    papers.rest_while_deleted().await;
    let trash = DavTrashTarget::Workspace {
        workspace_id: &ws,
        also_personal_of: None,
    };
    let restored = test.restore_deleted_dav_node(trash, &folder).await;
    assert!(matches!(restored, Ok(DavRestoreOutcome::Restored(_))));
    papers.begin_anew().await;
}

/// Finding 2: `create_webhook_endpoint_for_session` acquires `LockRank::Users` (`KeyShare`)
/// before `LockRank::Session` (`Share`) and `LockRank::OrgPlan`, matching
/// `Organization -> Users -> Session -> OrgPlan` without violating debug lock-order checks.
#[tokio::test]
async fn create_webhook_endpoint_for_session_respects_user_before_session_lock_order() {
    let test = common::setup().await;
    let alice = admin(&test, "cr_f2_alice").await;
    let now = test.clock().now_millis();
    let session = make_session(&test, &alice, "cr-f2-sess-digest", None, now).await;
    let since = time_sql(now - 1_000);
    let require = format!("require_passkey = true, require_passkey_at = {since}");
    mark(&test, "organizations", &test.org_id, &require).await;
    test.set_entitlement_mode(EntitlementMode::On);
    let org_id = &test.org_id;
    let plan = format!(
        "UPDATE org_entitlements SET tier = 'enterprise', max_org_webhooks = 5 \
         WHERE org_id = '{org_id}'"
    );
    assert_eq!(run(&test.system(), plan).await, 1, "a plan");
    let id = new_id();
    let endpoint = NewEndpointRow {
        id: &id,
        workspace_id: None,
        url: "https://hooks.example.com/lock-order",
        description: "lock order test",
        events: &[WebhookEventType::CardCreated],
        payload_format: WebhookPayloadFormat::Fvoci,
        secret_sealed: "sealed",
    };
    // Exercises Organization -> Users -> Session -> OrgPlan (missing passkey step-up).
    let refused = test.create_webhook_endpoint_for_session(endpoint, &alice, &session);
    let refused = refused.await.expect("create with passkey required");
    let missing = EndpointMade::PasskeyStepUpRequired(PasskeyStepUpFailure::Missing);
    assert!(refused == missing, "a passkey is required");

    // Register a mature passkey and step up the session, exercising the full
    // Organization -> Users (KeyShare) -> Session (Share) -> OrgPlan -> INSERT path.
    let (passkey, before) = (new_id(), time_sql(now - 10_000));
    let register = format!(
        "INSERT INTO user_passkeys (id, user_id, credential_id, public_key, algorithm, \
         sign_count, transports, label, backup_eligible, backup_state, made_by_step_up, \
         created_at) VALUES ('{passkey}', '{alice}', '\\x010203', '\\x040506', -7, \
         0, '[]'::jsonb, 'Key', false, false, 'passkey', {before})"
    );
    run(&test.system(), register).await;
    let at = time_sql(now);
    let step_up = format!(
        "stepped_up_at = {at}, step_up_method = 'passkey', step_up_passkey_id = '{passkey}'"
    );
    mark(&test, "sessions", &session, &step_up).await;
    let made = test.create_webhook_endpoint_for_session(endpoint, &alice, &session);
    let made = made.await.expect("create with a stepped-up session");
    assert!(matches!(made, EndpointMade::Made(_)));
}

/// Finding 3: `operator_set_processing_suspended` invalidates the target user's personal-
/// space visibility revision on BOTH suspend and resume (without disturbing unrelated shared
/// organizations), flipping `shared_container` `Some -> None -> Some`.
#[tokio::test]
async fn processing_suspension_invalidates_personal_space_visibility_on_suspend_and_resume() {
    let test = common::setup().await;
    admin(&test, "cr_f3_admin").await;
    let alice = common::user(&test, "cr_f3_alice").await;
    let (own, own_ws) = common::in_own_space(&test, &alice).await;
    let own_org = own.tenant().org_id().expect("personal space org id");
    mark(&test, "organizations", &own_org, "public_links = true").await;
    let board = private_board(&own, &own_ws, &alice).await;
    let link = new_id();
    let shared = own.set_public_link(&board, PublicLinkChange::On, &link, &alice);
    let token = shared.await.expect("share own board").token;
    let is_shared = async || {
        let shared = test.shared_container(&board, &token).await;
        shared.expect("asked").is_some()
    };
    assert!(is_shared().await, "the board is shared");
    let of_shared_org = test.visibility_version().await;

    // From a non-system org handle: must still find personal space and bump its revision,
    // when it resumes too, so that the cached answer clears.
    let reason = "PIPA Art. 37";
    for (action, now, expected) in [
        (SuspensionAction::Suspend { reason }, T0, false),
        (SuspensionAction::Resume, T0 + 1_000, true),
    ] {
        let before = own.visibility_version().await;
        let applied = test.operator_set_processing_suspended(&alice, action, now, None);
        let applied = applied.await.expect("asked");
        assert!(matches!(applied, SuspensionOutcome::Applied(_)));
        assert_ne!(own.visibility_version().await, before, "at {now}");
        let unrelated = test.visibility_version().await;
        assert_eq!(unrelated, of_shared_org, "another organization's");
        assert_eq!(is_shared().await, expected, "at {now}");
    }
}

/// Finding 4: `upsert_calendar_feed_token` validates session expiry against
/// `new.now.max(scope.now_millis())` after locking the user row, refusing issuance if the
/// session expired while waiting for the lock.
#[tokio::test]
async fn calendar_feed_upsert_checks_post_lock_clock_for_session_expiry() {
    let test = common::setup().await;
    let alice = common::user(&test, "cr_f4_alice").await;
    let clock = Arc::new(AtomicI64::new(T0));
    let reader = Arc::clone(&clock);
    test.clock()
        .set_source(move || reader.load(Ordering::SeqCst));
    let user = test.get_user_by_id(&alice).await.expect("user exists");
    let session = Session {
        id: new_id(),
        user_id: alice.clone(),
        created_at: T0,
        last_used_at: T0,
        expires_at: T0 + 5_000,
        ..Session::default()
    };
    let created = test.create_session(&session, "cr-f4-sess-dig", &user.password_hash);
    assert!(created.await.expect("create session"));

    // Advance the store clock past session expiry while passing a stale pre-lock `new.now`.
    clock.store(T0 + 10_000, Ordering::SeqCst);
    let hash = "1".repeat(64);
    let token = NewCalendarFeedToken {
        user_id: &alice,
        session_id: &session.id,
        session_token_digest: "cr-f4-sess-dig",
        token_hash: &hash,
        now: T0 + 1_000,
    };
    let refused = test.upsert_calendar_feed_token(token).await;
    assert!(matches!(refused, Ok(CalendarFeedIssuance::SessionEnded)));
    let status = test.calendar_feed_status(&alice).await;
    assert!(status.expect("status").is_none());
}

/// Finding 5: Final notification COUNT, list, mark-read, and triage UPDATE queries enforce
/// a live-organization `EXISTS` guard directly so soft-deleted org notifications are never
/// returned or mutated.
#[tokio::test]
async fn notification_triage_and_reads_enforce_live_org_predicate() {
    let test = common::setup().await;
    let alice = admin(&test, "cr_f5_alice").await;
    let (org_b, _) = common::organization(&test, "Deleted").await;
    let store_b = test.for_org(&org_b).expect("org_b handle");
    join_as_admin(&store_b, &org_b, &alice).await;
    let unread = seed_notif_and_outbox(&store_b, &org_b, &alice).await;
    let opened = seed_notif_and_outbox(&store_b, &org_b, &alice).await;
    let read_at = format!("read_at = {}", time_sql(T0));
    mark(&test, "notifications", &opened, &read_at).await;
    let asked = store_b.ask_org_deletion(&alice, "Deleted", T0, T0 + 86_400_000);
    assert!(matches!(asked.await, Ok(OrgDeletionAsked::Scheduled(_))));

    let reader = NotificationReader {
        user_id: &alice,
        making: Making::with_password(),
    };
    let page = Paging {
        page: 0,
        per_page: NonZeroU32::new(20).expect("non-zero"),
    };
    let (inbox, now) = (NotificationFilter::INBOX, T0 + 100);
    let count = test.unread_notifications_of_user(reader).await;
    assert_eq!(count.expect("unread count"), 0);
    let found = test.notifications_found(reader, inbox, page).await;
    assert_eq!(found.expect("inbox list").len(), 0);
    for (what, answer) in [
        ("read", test.read_notification(reader, &unread, now).await),
        (
            "archive",
            test.archive_notification(reader, &unread, now).await,
        ),
        ("unread", test.unread_notification(reader, &opened).await),
        (
            "unarchive",
            test.unarchive_notification(reader, &opened).await,
        ),
    ] {
        assert_eq!(answer.expect(what), None, "{what}");
    }
    let all_read = test.read_notifications_of_user(reader, now, now).await;
    assert!(all_read.expect("bulk read").is_empty());
    let archived = test.archive_read_notifications(reader, now).await;
    assert!(archived.expect("bulk archive").is_empty());
}
