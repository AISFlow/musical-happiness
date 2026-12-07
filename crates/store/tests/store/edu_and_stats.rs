//! Store integration tests for Wave 24C: webhook plan limit (`max_org_webhooks`),
//! form badge toggle + capability, cursor-based audit export (`can_export_audit_log`),
//! EDU self-service anti-Sybil & digest-only storage, and de-identified daily product
//! statistics (`k >= 5` suppression, idempotence, and diary isolation).

use fvoci_model::product_stats::{
    OrgActivitySurface, ProductStatBucket, ProductStatMetric, UtcDay,
};
use fvoci_model::{
    AuditAction, Capability, Container, ContainerKind, ContainerVisibility, DiaryDate, DiaryMaking,
    ENTRIES_PER_DIARY, EntitlementMode, FileRecord, MailKind, MailOutcome, NewDiaryEntry,
    OrganizationPatch, Tier, WebhookEventType, new_id,
};
use fvoci_store::{
    EduConfirmOutcome, EduRequestOutcome, EduRequestRefusal, EduVerificationRequest, EndpointMade,
    MailClaim, MailPayload, MailRenewal, NewEndpointRow, NewMail, OverPlan, Store, StoreError,
    Tenant, testing::time_sql,
};

use crate::common;

const T0: i64 = 1_796_515_200_000; // 2026-12-06T00:00:00Z
const DAY_MS: i64 = 86_400_000;

fn utc_day(text: &str) -> UtcDay {
    text.parse().expect("valid UTC day")
}

/// Tables that have at most one row per organization in `tenancy_tables`.
pub(crate) fn is_one_of_each_table(table: &str) -> bool {
    matches!(
        table,
        "organizations"
            | "oidc_providers"
            | "oidc_former_providers"
            | "oidc_pending_providers"
            | "edu_verification_requests"
            | "edu_verifications"
    )
}

/// Populates one row per organization in `edu_verification_requests` and `edu_verifications`
/// so `tenancy_tables` verifies `org_wall` on each (`org_daily_activity` is already populated
/// by the intake form submission in `something_in_every_table`).
pub(crate) async fn seed_for_tenancy(store: &Store, user_id: &str) {
    let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let t = time_sql(T0);
    let exp = time_sql(T0 + 86_400_000);
    store
        .execute_unchecked(&format!(
            "INSERT INTO edu_verification_requests (user_id, address_digest, created_at, expires_at) \
             VALUES ('{user_id}', '{digest}', {t}, {exp}) ON CONFLICT (org_id) DO NOTHING"
        ))
        .await
        .expect("edu_verification_requests row");
    store
        .execute_unchecked(&format!(
            "INSERT INTO edu_verifications (user_id, address_digest, verified_at) \
             VALUES ('{user_id}', '{digest}', {t}) ON CONFLICT (org_id) DO NOTHING"
        ))
        .await
        .expect("edu_verifications row");
}

async fn make_admin(store: &Store, user_id: &str) {
    store
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'admin' WHERE user_id = '{user_id}'"
        ))
        .await
        .expect("org admin");
}

async fn verify_user_email(store: &Store, user_id: &str) {
    store
        .system()
        .execute_unchecked(&format!(
            "UPDATE users SET email_verified_at = {} WHERE id = '{user_id}'",
            time_sql(T0)
        ))
        .await
        .expect("email verified");
}

fn new_webhook(id: &str) -> NewEndpointRow<'_> {
    NewEndpointRow {
        id,
        workspace_id: None,
        url: "https://hooks.example.com/in",
        description: "",
        events: &[WebhookEventType::CardCreated],
        payload_format: fvoci_model::WebhookPayloadFormat::Fvoci,
        secret_sealed: "sealed",
    }
}

#[tokio::test]
async fn webhook_creation_enforces_max_org_webhooks_at_the_limit() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let admin = common::user(&test, "hookadmin").await;
    make_admin(&test, &admin).await;

    // FREE, EDU, and EDU_PRO do not include org webhooks (`can_use_org_webhooks = false`).
    let first = new_id();
    for tier in ["free", "edu", "edu_pro"] {
        set_tier(&test, &test.org_id, tier).await;
        let refused = test
            .create_webhook_endpoint(new_webhook(&first), &admin)
            .await
            .expect_err("webhooks refused without capability");
        assert!(
            matches!(
                refused,
                StoreError::OverPlan(OverPlan::Limit(Capability::CanUseOrgWebhooks))
            ),
            "{tier}: {refused:?}"
        );
    }

    // TEAM enables org webhooks; an explicit `max_org_webhooks = 2` override caps at 2.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET tier = 'team', max_org_webhooks = 2 WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("team tier with override");
    let made1 = test
        .create_webhook_endpoint(new_webhook(&first), &admin)
        .await
        .expect("first webhook fits");
    assert!(matches!(made1, EndpointMade::Made(_)));
    let second = new_id();
    let made2 = test
        .create_webhook_endpoint(new_webhook(&second), &admin)
        .await
        .expect("second webhook fits");
    assert!(matches!(made2, EndpointMade::Made(_)));
    let third = new_id();
    let refused3 = test
        .create_webhook_endpoint(new_webhook(&third), &admin)
        .await
        .expect_err("third webhook refused at cap");
    assert!(
        matches!(
            refused3,
            StoreError::OverPlan(OverPlan::Limit(Capability::MaxOrgWebhooks))
        ),
        "{refused3:?}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn audit_export_requires_capability_records_action_and_streams_with_cursor() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let admin = common::user(&test, "auditadmin").await;
    make_admin(&test, &admin).await;

    // FREE lacks `can_export_audit_log`.
    let refused = test
        .begin_org_audit_export(&admin)
        .await
        .expect_err("FREE cannot export");
    assert!(
        matches!(
            refused,
            StoreError::OverPlan(OverPlan::Limit(Capability::CanExportAuditLog))
        ),
        "{refused:?}"
    );

    // TEAM_PRO grants `can_export_audit_log` (FREE, EDU, TEAM do not).
    set_tier(&test, &test.org_id, "team_pro").await;

    // Generate several org audit records before export.
    for toggle in [false, true, false, true] {
        test.update_organization(
            &OrganizationPatch {
                public_links: Some(toggle),
                ..OrganizationPatch::default()
            },
            &admin,
        )
        .await
        .expect("policy toggle");
    }

    let cutoff = test
        .begin_org_audit_export(&admin)
        .await
        .expect("export begins");

    // Stream with a tiny page size (2) to verify cursor pagination terminates and collects all.
    let mut all = Vec::new();
    let mut cursor = None;
    loop {
        let page = test
            .org_audit_export_page(&admin, &cutoff, cursor.as_ref(), 2)
            .await
            .expect("page");
        if page.is_empty() {
            break;
        }
        let last = page.last().expect("non-empty");
        cursor = Some(fvoci_store::AuditExportCutoff {
            created_at: last.created_at,
            id: last.id.clone(),
        });
        let full = page.len() == 2;
        all.extend(page);
        if !full {
            break;
        }
    }
    assert!(all.len() >= 5, "got {} records", all.len());
    assert_eq!(
        all.last().map(|r| r.action),
        Some(AuditAction::OrgAuditExported),
        "export action itself is recorded"
    );
    test.teardown().await;
}

async fn request_edu(
    store: &Store,
    org_id: &str,
    user_id: &str,
    address_digest: &str,
    recipient: &str,
) -> EduRequestOutcome {
    let payload = MailPayload::new(r#"{"language":"en"}"#.to_owned());
    store
        .request_edu_verification(EduVerificationRequest {
            org_id,
            user_id,
            address_digest,
            max_orgs: 2,
            now: T0,
            mail: NewMail {
                id: &new_id(),
                kind: MailKind::EduVerification,
                recipient,
                user_id: Some(user_id),
                org_id: Some(org_id),
                payload: &payload,
                now: T0,
            },
        })
        .await
        .expect("edu request")
}

async fn verify_edu_org(
    store: &Store,
    fence: &fvoci_store::ServerFence,
    org_id: &str,
    user_id: &str,
    digest: &str,
    token: &str,
) -> EduConfirmOutcome {
    let req = request_edu(store, org_id, user_id, digest, "secret-student@mit.edu").await;
    assert_eq!(
        req,
        EduRequestOutcome::Queued,
        "edu verification must queue"
    );
    let claimed = store
        .claim_mail(
            fence,
            &MailClaim {
                now: T0,
                lease_until: T0 + 60_000,
                lanes: &fvoci_model::MailLane::ALL,
                passing_orgs: &[],
                passing: &[],
            },
        )
        .await
        .expect("claim")
        .expect("edu mail claimed");
    assert_eq!(
        claimed.kind,
        MailKind::EduVerification,
        "claimed mail must be edu verification"
    );
    let renewed = store
        .renew_edu_verification_link_for(fence, &claimed, token, T0)
        .await
        .expect("renew");
    assert!(
        matches!(renewed, MailRenewal::Renewed(_)),
        "edu verification link must renew"
    );
    store
        .finish_mail(&claimed, MailOutcome::Sent, None, T0)
        .await
        .expect("finish");
    let left: Vec<String> = store
        .system()
        .texts_unchecked("SELECT recipient FROM mail_outbox WHERE kind = 'edu_verification'")
        .await
        .expect("outbox recipients");
    assert!(
        left.iter().all(String::is_empty),
        "academic email must not remain in mail_outbox: {left:?}"
    );
    store
        .complete_edu_verification(token, 2, T0 + 1_000)
        .await
        .expect("complete")
}

#[tokio::test]
async fn edu_self_service_enforces_verified_email_free_only_anti_sybil_and_no_raw_email() {
    let test = common::setup().await;
    let (_lock, fence) = crate::mail_outbox::server_lock(&test).await;
    let unset = test.scoped(Tenant::Unset);
    let user_a = common::user(&test, "edu_a").await;
    make_admin(&test, &user_a).await;

    let digest1 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let digest2 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let digest3 = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

    // 1. Unverified account email is refused.
    assert_eq!(
        request_edu(&test, &test.org_id, &user_a, digest1, "student@snu.ac.kr").await,
        EduRequestOutcome::Refused(EduRequestRefusal::AccountEmailUnverified)
    );

    verify_user_email(&test, &user_a).await;

    // 2. First two orgs for user_a (different academic digests) succeed.
    assert_eq!(
        verify_edu_org(&test, &fence, &test.org_id, &user_a, digest1, "tok-1").await,
        EduConfirmOutcome::Upgraded {
            org_id: test.org_id.clone()
        }
    );
    assert_eq!(test.org_plan().await.expect("plan").tier, Tier::Edu);

    let (org2, _) = common::organization(&unset, "org2").await;
    let s2 = test.for_org(&org2).expect("org2");
    s2.execute_unchecked(&format!(
        "INSERT INTO organization_members (org_id, user_id, role, created_at) \
         VALUES ('{org2}', '{user_a}', 'admin', {})",
        time_sql(T0)
    ))
    .await
    .expect("admin org2");
    assert_eq!(
        verify_edu_org(&test, &fence, &org2, &user_a, digest2, "tok-2").await,
        EduConfirmOutcome::Upgraded {
            org_id: org2.clone()
        }
    );

    // 3. Third org for user_a (even with fresh digest3) is refused by per-user cap.
    let (org3, _) = common::organization(&unset, "org3").await;
    let s3 = test.for_org(&org3).expect("org3");
    s3.execute_unchecked(&format!(
        "INSERT INTO organization_members (org_id, user_id, role, created_at) \
         VALUES ('{org3}', '{user_a}', 'admin', {})",
        time_sql(T0)
    ))
    .await
    .expect("admin org3");
    assert_eq!(
        request_edu(&test, &org3, &user_a, digest3, "third@ox.ac.uk").await,
        EduRequestOutcome::Refused(EduRequestRefusal::UserCapReached)
    );

    // 4. Per-address cap: user_b verifies org3 with digest1 (2nd), user_c refused on org4 (3rd).
    let user_b = common::user(&s3, "edu_b").await;
    make_admin(&s3, &user_b).await;
    verify_user_email(&test, &user_b).await;
    assert_eq!(
        verify_edu_org(&test, &fence, &org3, &user_b, digest1, "tok-3").await,
        EduConfirmOutcome::Upgraded {
            org_id: org3.clone()
        }
    );

    let (org4, _) = common::organization(&unset, "org4").await;
    let s4 = test.for_org(&org4).expect("org4");
    let user_c = common::user(&s4, "edu_c").await;
    make_admin(&s4, &user_c).await;
    verify_user_email(&test, &user_c).await;
    assert_eq!(
        request_edu(&test, &org4, &user_c, digest1, "shared@mit.edu").await,
        EduRequestOutcome::Refused(EduRequestRefusal::AddressCapReached)
    );

    // 5. EDU_PRO, TEAM, TEAM_PRO, and ENTERPRISE orgs are never eligible for EDU self-service.
    for paid in ["edu_pro", "team", "team_pro", "enterprise"] {
        test.system()
            .execute_unchecked(&format!(
                "UPDATE org_entitlements SET tier = '{paid}' WHERE org_id = '{org4}'"
            ))
            .await
            .expect("paid tier");
        assert_eq!(
            request_edu(&test, &org4, &user_c, digest3, "fresh@pku.edu.cn").await,
            EduRequestOutcome::Refused(EduRequestRefusal::NotEligible),
            "{paid}"
        );
    }
    test.teardown().await;
}

#[tokio::test]
async fn edu_mail_given_up_scrubs_recipient_and_check_constraint_enforces_it() {
    let test = common::setup().await;
    let (_lock, fence) = crate::mail_outbox::server_lock(&test).await;
    let admin = common::user(&test, "edu_expire").await;
    make_admin(&test, &admin).await;
    verify_user_email(&test, &admin).await;

    let digest = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
    assert_eq!(
        request_edu(&test, &test.org_id, &admin, digest, "expire-me@mit.edu").await,
        EduRequestOutcome::Queued
    );

    // Pruning past expiry marks the open EDU row `given_up` and clears `recipient`.
    let pruned = test
        .prune_mail_outbox_batch(&fence, T0 + 1_000, T0 + 2_000)
        .await
        .expect("prune given_up");
    assert_eq!(pruned.given_up.get(&MailKind::EduVerification), Some(&1));

    let rows = test
        .system()
        .texts_unchecked(
            "SELECT outcome || ':' || recipient FROM mail_outbox WHERE kind = 'edu_verification'",
        )
        .await
        .expect("read outbox");
    assert_eq!(rows, ["given_up:"], "recipient must be empty on given_up");

    // Re-queue an open EDU mail and verify the SQL CHECK rejects any finished EDU row that
    // leaves `recipient` non-empty.
    assert_eq!(
        request_edu(&test, &test.org_id, &admin, digest, "must-scrub@mit.edu").await,
        EduRequestOutcome::Queued
    );
    let bad_update = test
        .system()
        .execute_unchecked(
            "UPDATE mail_outbox SET outcome = 'given_up', outcome_at = now() \
             WHERE kind = 'edu_verification' AND outcome IS NULL",
        )
        .await;
    assert!(
        bad_update.is_err(),
        "mail_outbox_recipient_check must reject finished edu_verification with non-empty recipient"
    );

    test.teardown().await;
}

#[tokio::test]
async fn product_daily_stats_enforces_k_suppression_idempotence_and_no_identifiers() {
    let test = common::setup().await;
    let unset = test.scoped(Tenant::Unset);
    let day = utc_day("2026-12-06");

    // Start with 4 live shared orgs total (test.org_id + 3 more): below k=5, so suppressed!
    let mut extra_orgs = Vec::new();
    for i in 0..3 {
        let (org_id, _) = common::organization(&unset, &format!("small-{i}")).await;
        extra_orgs.push(org_id);
    }
    test.compute_product_daily_stats(day, 50 * 1024 * 1024 * 1024)
        .await
        .expect("compute stats < 5");
    let rows_below = test.product_daily_stats(day).await.expect("list");
    let free_below = rows_below
        .iter()
        .find(|r| r.metric == ProductStatMetric::OrgsByTier && r.bucket == ProductStatBucket::Free)
        .expect("free tier row");
    assert_eq!(free_below.count, None, "4 organizations must be suppressed");
    assert!(
        rows_below.iter().all(|r| r.count.is_none_or(|c| c >= 5)),
        "no cell may ever store 1..=4"
    );

    // Add a 5th FREE org and record MCP activity on all 5 orgs: now both reach k = 5!
    let (org5, _) = common::organization(&unset, "fifth").await;
    extra_orgs.push(org5);
    test.record_org_daily_activity(OrgActivitySurface::Mcp, T0)
        .await
        .expect("mcp activity");
    for org_id in &extra_orgs {
        test.for_org(org_id)
            .expect("org")
            .record_org_daily_activity(OrgActivitySurface::Mcp, T0)
            .await
            .expect("mcp activity");
    }

    test.compute_product_daily_stats(day, 50 * 1024 * 1024 * 1024)
        .await
        .expect("compute stats == 5");
    let first_run = test.product_daily_stats(day).await.expect("list 1");
    let free_five = first_run
        .iter()
        .find(|r| r.metric == ProductStatMetric::OrgsByTier && r.bucket == ProductStatBucket::Free)
        .expect("free row");
    assert_eq!(free_five.count, Some(5));
    let mcp_five = first_run
        .iter()
        .find(|r| {
            r.metric == ProductStatMetric::ActiveOrgsMcp && r.bucket == ProductStatBucket::All
        })
        .expect("mcp row");
    assert_eq!(mcp_five.count, Some(5));

    // Re-running the same day is strictly idempotent.
    test.compute_product_daily_stats(day, 50 * 1024 * 1024 * 1024)
        .await
        .expect("rerun same day");
    let second_run = test.product_daily_stats(day).await.expect("list 2");
    assert_eq!(first_run, second_run, "rerun changes nothing");

    // Verify table has ONLY the four columns (day, metric, bucket, count) and CHECK refuses < 5.
    let cols = test
        .system()
        .texts_unchecked(
            "SELECT column_name::text FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = 'product_daily_stats' \
             ORDER BY ordinal_position",
        )
        .await
        .expect("columns");
    assert_eq!(cols, ["day", "metric", "bucket", "count"]);
    let bad = test
        .system()
        .execute_unchecked(
            "INSERT INTO product_daily_stats (day, metric, bucket, count) \
             VALUES ('2026-12-07', 'edu_conversions', 'all', 4)",
        )
        .await;
    assert!(bad.is_err(), "database CHECK must reject count < 5");

    test.teardown().await;
}

#[tokio::test]
async fn product_daily_stats_applies_secondary_suppression_against_subtraction() {
    let test = common::setup().await;
    let unset = test.scoped(Tenant::Unset);
    let day = utc_day("2026-12-06");

    // Exact 1 FREE (`test.org_id`) + 5 TEAM shared orgs.
    for i in 0..5 {
        let (org_id, _) = common::organization(&unset, &format!("team-{i}")).await;
        test.system()
            .execute_unchecked(&format!(
                "UPDATE org_entitlements SET tier = 'team' WHERE org_id = '{org_id}'"
            ))
            .await
            .expect("team tier");
    }

    test.compute_product_daily_stats(day, 50 * 1024 * 1024 * 1024)
        .await
        .expect("compute stats");
    let rows = test.product_daily_stats(day).await.expect("list");

    let storage_0_25 = rows
        .iter()
        .find(|r| {
            r.metric == ProductStatMetric::StorageUtilization
                && r.bucket == ProductStatBucket::Pct0To25
        })
        .expect("storage 0_25 row");
    assert_eq!(
        storage_0_25.count,
        Some(6),
        "all 6 orgs sit in 0_25 (hidden sum = 0)"
    );

    // Every `orgs_by_tier` bucket must be suppressed (`None`): TEAM (5) is secondary-suppressed
    // because the suppressed FREE cell has count 1 (< 5), preventing 6 - 5 = 1 subtraction.
    for row in rows
        .iter()
        .filter(|r| r.metric == ProductStatMetric::OrgsByTier)
    {
        assert_eq!(
            row.count, None,
            "orgs_by_tier must hide TEAM alongside FREE to prevent subtraction: {row:?}"
        );
    }

    // Place 300 bytes in the 1 FREE org and compute with a 1000-byte ceiling so FREE lands in
    // `25_50` while the 5 TEAM orgs stay in `0_25`: StorageUtilization must also suppress `0_25`.
    let owner = common::user(&test, "storage_owner").await;
    let board_id = new_id();
    let mut board = Container {
        id: board_id.clone(),
        workspace_id: test.workspace_id.clone(),
        title: "Storage".to_owned(),
        ..Container::default()
    };
    test.insert_container(&mut board, &owner)
        .await
        .expect("create board");
    test.save_file_record(&FileRecord {
        id: new_id(),
        container_id: board_id,
        stored_name: "a.txt".to_owned(),
        path: "a.txt".to_owned(),
        name: "a.txt".to_owned(),
        extension: ".txt".to_owned(),
        size: 300,
        created_at: T0,
        ..FileRecord::default()
    })
    .await
    .expect("seed file");
    test.compute_product_daily_stats(day, 1_000)
        .await
        .expect("compute stats with file");
    let rows_split = test.product_daily_stats(day).await.expect("list split");
    for row in rows_split.iter().filter(|r| {
        matches!(
            r.metric,
            ProductStatMetric::OrgsByTier | ProductStatMetric::StorageUtilization
        )
    }) {
        assert_eq!(
            row.count, None,
            "neither partition may leak the 1 FREE org: {row:?}"
        );
    }

    test.teardown().await;
}

#[tokio::test]
async fn product_daily_stats_excludes_personal_spaces_diaries_and_prunes_old_activity() {
    let test = common::setup().await;
    let day = utc_day("2026-12-06");

    // Create 5 personal spaces and write a diary + entry in one, then attempt to record
    // activity on every personal space: zero rows may be written, and personal spaces must
    // not count toward any product_daily_stats metric.
    for i in 0..5 {
        let user_id = common::user(&test, &format!("personal_{i}")).await;
        let (personal_store, personal_ws) = common::in_own_space(&test, &user_id).await;
        if i == 0 {
            let diary = Container {
                id: new_id(),
                workspace_id: personal_ws.clone(),
                kind: ContainerKind::Diary,
                visibility: ContainerVisibility::Private,
                title: "My Journal".to_owned(),
                ..Container::default()
            };
            let made = personal_store
                .create_diary(diary, &user_id, DiaryMaking::Another)
                .await
                .expect("create diary");
            let date: DiaryDate = "2026-12-06".parse().expect("diary date");
            let entry = NewDiaryEntry {
                date: "2026-12-06".to_owned(),
                mood: None,
                weather: String::new(),
                place: String::new(),
            };
            personal_store
                .create_diary_entry(&made.diary.id, date, entry, ENTRIES_PER_DIARY, &user_id)
                .await
                .expect("create diary entry");
        }
        personal_store
            .record_org_daily_activity(OrgActivitySurface::Mcp, T0)
            .await
            .expect("personal mcp no-op");
        personal_store
            .record_org_daily_activity(OrgActivitySurface::Forms, T0)
            .await
            .expect("personal forms no-op");
    }

    let personal_rows = test
        .system()
        .texts_unchecked(
            "SELECT a.org_id::text FROM org_daily_activity AS a \
             JOIN organizations AS o ON o.id = a.org_id WHERE o.kind <> 'shared'",
        )
        .await
        .expect("check personal activity");
    assert!(
        personal_rows.is_empty(),
        "personal spaces must never record org_daily_activity: {personal_rows:?}"
    );

    // Only 1 shared org (`test.org_id`) exists alongside the 5 personal spaces -> every
    // cell must remain suppressed (`None`).
    test.compute_product_daily_stats(day, 50 * 1024 * 1024 * 1024)
        .await
        .expect("compute stats");
    let rows = test.product_daily_stats(day).await.expect("list");
    assert!(
        rows.iter().all(|r| r.count.is_none()),
        "personal spaces must be excluded from all metrics: {rows:?}"
    );

    // Retention pruning: record shared activity across 4 days and prune strictly before
    // `today - 2` (`2026-12-04`): only `2026-12-03` is removed.
    for offset in [3, 2, 1, 0] {
        test.record_org_daily_activity(OrgActivitySurface::Mcp, T0 - offset * DAY_MS)
            .await
            .expect("shared activity");
    }
    let removed = test
        .prune_org_daily_activity(utc_day("2026-12-04"))
        .await
        .expect("prune");
    assert_eq!(removed, 1, "only day < 2026-12-04 should be pruned");
    let kept = test
        .system()
        .texts_unchecked("SELECT day::text FROM org_daily_activity ORDER BY day ASC")
        .await
        .expect("remaining days");
    assert_eq!(kept, ["2026-12-04", "2026-12-05", "2026-12-06"]);

    test.teardown().await;
}

async fn set_tier(store: &Store, org_id: &str, tier: &str) {
    store
        .system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET tier = '{tier}' WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("set tier");
}

async fn claim_next_mail(
    store: &Store,
    fence: &fvoci_store::ServerFence,
    now: i64,
) -> fvoci_store::ClaimedMail {
    store
        .claim_mail(
            fence,
            &MailClaim {
                now,
                lease_until: now + 60_000,
                lanes: &fvoci_model::MailLane::ALL,
                passing_orgs: &[],
                passing: &[],
            },
        )
        .await
        .expect("claim")
        .expect("mail claimed")
}

#[tokio::test]
async fn audit_export_stops_paging_when_admin_or_plan_revoked_mid_stream() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let (admin, other) = (
        common::user(&test, "stream_admin").await,
        common::user(&test, "stream_other").await,
    );
    make_admin(&test, &admin).await;
    make_admin(&test, &other).await;
    set_tier(&test, &test.org_id, "team_pro").await;
    for toggle in [false, true, false] {
        test.update_organization(
            &OrganizationPatch {
                public_links: Some(toggle),
                ..OrganizationPatch::default()
            },
            &admin,
        )
        .await
        .expect("audit record");
    }

    let cutoff = test.begin_org_audit_export(&admin).await.expect("begin");
    let page1 = test
        .org_audit_export_page(&admin, &cutoff, None, 2)
        .await
        .expect("page 1");
    assert_eq!(page1.len(), 2, "first page returns 2 rows");
    let after1 = fvoci_store::AuditExportCutoff {
        created_at: page1[1].created_at,
        id: page1[1].id.clone(),
    };

    // Demoting `admin` mid-stream stops page 2 immediately.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET is_admin = true WHERE id = '{other}'"
        ))
        .await
        .expect("other is instance admin");
    assert_eq!(
        test.set_org_role(&admin, fvoci_model::OrgRole::Member, &other)
            .await
            .expect("demote admin"),
        fvoci_store::OrgRoleChange::Done,
        "admin must actually be demoted"
    );
    let revoked = test
        .org_audit_export_page(&admin, &cutoff, Some(&after1), 2)
        .await
        .expect_err("revoked admin must not read further pages");
    assert!(revoked.is_not_found(), "expected NotFound, got {revoked:?}");

    // Downgrading the organization's plan mid-stream also stops further pages.
    let cutoff2 = test.begin_org_audit_export(&other).await.expect("begin 2");
    let p1 = test
        .org_audit_export_page(&other, &cutoff2, None, 2)
        .await
        .expect("second page 1");
    let after_p1 = fvoci_store::AuditExportCutoff {
        created_at: p1[1].created_at,
        id: p1[1].id.clone(),
    };
    set_tier(&test, &test.org_id, "free").await;
    let downgraded = test
        .org_audit_export_page(&other, &cutoff2, Some(&after_p1), 2)
        .await
        .expect_err("downgraded org must stop audit export paging");
    assert!(
        matches!(
            downgraded,
            StoreError::OverPlan(OverPlan::Limit(Capability::CanExportAuditLog))
        ),
        "expected CanExportAuditLog OverPlan, got {downgraded:?}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn superseded_edu_mail_cannot_overwrite_replacement_request_token() {
    let test = common::setup().await;
    let (_lock, fence) = crate::mail_outbox::server_lock(&test).await;
    let admin = common::user(&test, "edu_superseded").await;
    make_admin(&test, &admin).await;
    verify_user_email(&test, &admin).await;

    let d1 = "1111111111111111111111111111111111111111111111111111111111111111";
    let d2 = "2222222222222222222222222222222222222222222222222222222222222222";
    assert_eq!(
        request_edu(&test, &test.org_id, &admin, d1, "first@mit.edu").await,
        EduRequestOutcome::Queued
    );
    let claimed1 = claim_next_mail(&test, &fence, T0).await;

    // Simulate an active-lease EPQ race where `edu_verification_requests` already holds a
    // newer replacement `token_mail_id` before `claimed1` sees its outbox withdrawal:
    // `token_mail_id = mail.id` must refuse to stamp `stale-tok`.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE edu_verification_requests SET token_mail_id = '{}' WHERE org_id = '{}'",
            new_id(),
            test.org_id
        ))
        .await
        .expect("point request to newer mail");
    assert_eq!(
        test.renew_edu_verification_link_for(&fence, &claimed1, "stale-tok", T0 + 1)
            .await
            .expect("stale renew under active lease"),
        MailRenewal::Withdrawn,
        "older mail must never stamp its token hash onto a replacement request"
    );

    // Real replacement via `request_edu_verification` also withdraws `claimed1` and binds `mail2`.
    assert_eq!(
        request_edu(&test, &test.org_id, &admin, d2, "second@stanford.edu").await,
        EduRequestOutcome::Queued
    );
    assert_eq!(
        test.renew_edu_verification_link_for(&fence, &claimed1, "stale-tok", T0 + 1)
            .await
            .expect("stale renew"),
        MailRenewal::NotHeld,
        "withdrawn first mail must not renew"
    );
    assert_eq!(
        test.complete_edu_verification("stale-tok", 2, T0 + 2)
            .await
            .expect("stale confirm"),
        EduConfirmOutcome::Invalid
    );

    // Complete the replacement request and verify `d2` (not `d1`) was recorded.
    let claimed2 = claim_next_mail(&test, &fence, T0 + 2).await;
    assert!(matches!(
        test.renew_edu_verification_link_for(&fence, &claimed2, "fresh-tok", T0 + 2)
            .await
            .expect("renew second"),
        MailRenewal::Renewed(_)
    ));
    assert_eq!(
        test.complete_edu_verification("fresh-tok", 2, T0 + 3)
            .await
            .expect("complete second"),
        EduConfirmOutcome::Upgraded {
            org_id: test.org_id.clone()
        }
    );
    let recorded = test
        .system()
        .texts_unchecked(&format!(
            "SELECT address_digest FROM edu_verifications WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("read digest");
    assert_eq!(recorded, [d2], "must record replacement address digest");
    test.teardown().await;
}

#[tokio::test]
async fn downgraded_org_with_hide_form_badge_true_can_still_rename() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let admin = common::user(&test, "badge_admin").await;
    make_admin(&test, &admin).await;

    set_tier(&test, &test.org_id, "team_pro").await;
    let enabled = test
        .update_organization(
            &OrganizationPatch {
                hide_form_badge: Some(true),
                ..OrganizationPatch::default()
            },
            &admin,
        )
        .await
        .expect("enable hide_form_badge on team");
    assert!(enabled.hide_form_badge, "stored hide_form_badge is true");

    // Downgraded to FREE: renaming while resending unchanged `hide_form_badge: Some(true)`
    // succeeds, while turning it off and back on (`false -> true`) is still refused.
    set_tier(&test, &test.org_id, "free").await;
    let renamed = test
        .update_organization(
            &OrganizationPatch {
                name: Some("Renamed After Downgrade".to_owned()),
                hide_form_badge: Some(true),
                ..OrganizationPatch::default()
            },
            &admin,
        )
        .await
        .expect("renaming with unchanged hide_form_badge=true must succeed");
    assert_eq!(renamed.name, "Renamed After Downgrade");
    assert!(renamed.hide_form_badge);
    assert!(!renamed.can_hide_form_badge);

    let off = test
        .update_organization(
            &OrganizationPatch {
                hide_form_badge: Some(false),
                ..OrganizationPatch::default()
            },
            &admin,
        )
        .await
        .expect("turning hide_form_badge off is always allowed");
    assert!(!off.hide_form_badge);

    let refused = test
        .update_organization(
            &OrganizationPatch {
                hide_form_badge: Some(true),
                ..OrganizationPatch::default()
            },
            &admin,
        )
        .await
        .expect_err("re-enabling hide_form_badge on FREE must be refused");
    assert!(
        matches!(
            refused,
            StoreError::OverPlan(OverPlan::Limit(Capability::CanHideFormBadge))
        ),
        "expected CanHideFormBadge OverPlan, got {refused:?}"
    );
    test.teardown().await;
}
