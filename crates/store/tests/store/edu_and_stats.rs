//! Store integration tests for Wave 24C: webhook plan limit (`max_org_webhooks`),
//! form badge toggle + capability, cursor-based audit export (`can_export_audit_log`),
//! EDU self-service anti-Sybil & digest-only storage, and de-identified daily product
//! statistics (`k >= 5` suppression, idempotence, and diary isolation).

use fvoci_model::{
    AuditAction, Capability, EntitlementMode, MailKind, MailOutcome, OrgActivitySurface,
    OrganizationPatch, ProductStatBucket, ProductStatMetric, Tier, WebhookEventType, new_id,
};
use fvoci_store::{
    EduConfirmOutcome, EduRequestOutcome, EduVerificationRequest, EndpointMade, MailClaim,
    MailPayload, MailRenewal, NewEndpointRow, NewMail, OverPlan, Store, StoreError, Tenant,
    testing::time_sql,
};

use crate::common;

const T0: i64 = 1_796_515_200_000; // 2026-12-06T00:00:00Z
const DAY: &str = "2026-12-06";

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
        secret_sealed: "sealed",
    }
}

#[tokio::test]
async fn webhook_creation_enforces_max_org_webhooks_at_the_limit() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let admin = common::user(&test, "hookadmin").await;
    make_admin(&test, &admin).await;

    // FREE tier grants 1 webhook endpoint.
    let first = new_id();
    let made = test
        .create_webhook_endpoint(new_webhook(&first), &admin)
        .await
        .expect("first webhook fits FREE");
    assert!(matches!(made, EndpointMade::Made(_)));

    let second = new_id();
    let refused = test
        .create_webhook_endpoint(new_webhook(&second), &admin)
        .await
        .expect_err("second webhook refused on FREE");
    assert!(
        matches!(
            refused,
            StoreError::OverPlan(OverPlan::Limit(Capability::MaxOrgWebhooks))
        ),
        "{refused:?}"
    );

    // Upgrade to EDU (limit 2): second succeeds, third refused.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET tier = 'edu' WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("edu tier");
    let made2 = test
        .create_webhook_endpoint(new_webhook(&second), &admin)
        .await
        .expect("second webhook fits EDU");
    assert!(matches!(made2, EndpointMade::Made(_)));
    let third = new_id();
    let refused3 = test
        .create_webhook_endpoint(new_webhook(&third), &admin)
        .await
        .expect_err("third webhook refused on EDU");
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

    // TEAM grants `can_export_audit_log`.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET tier = 'team' WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("team tier");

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
            .org_audit_export_page(&cutoff, cursor.as_ref(), 2)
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
        EduRequestOutcome::AccountEmailUnverified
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
        EduRequestOutcome::UserCapReached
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
        EduRequestOutcome::AddressCapReached
    );

    // 5. TEAM and ENTERPRISE orgs are never eligible for EDU self-service.
    for paid in ["team", "enterprise"] {
        test.system()
            .execute_unchecked(&format!(
                "UPDATE org_entitlements SET tier = '{paid}' WHERE org_id = '{org4}'"
            ))
            .await
            .expect("paid tier");
        assert_eq!(
            request_edu(&test, &org4, &user_c, digest3, "fresh@pku.edu.cn").await,
            EduRequestOutcome::NotEligible,
            "{paid}"
        );
    }
    test.teardown().await;
}

#[tokio::test]
async fn product_daily_stats_enforces_k_suppression_idempotence_and_no_identifiers() {
    let test = common::setup().await;
    let unset = test.scoped(Tenant::Unset);

    // Start with 4 live non-system orgs total (test.org_id + 3 more): below k=5, so suppressed!
    let mut extra_orgs = Vec::new();
    for i in 0..3 {
        let (org_id, _) = common::organization(&unset, &format!("small-{i}")).await;
        extra_orgs.push(org_id);
    }
    test.compute_product_daily_stats(DAY, 50 * 1024 * 1024 * 1024)
        .await
        .expect("compute stats < 5");
    let rows_below = test.product_daily_stats(DAY).await.expect("list");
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

    test.compute_product_daily_stats(DAY, 50 * 1024 * 1024 * 1024)
        .await
        .expect("compute stats == 5");
    let first_run = test.product_daily_stats(DAY).await.expect("list 1");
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
    test.compute_product_daily_stats(DAY, 50 * 1024 * 1024 * 1024)
        .await
        .expect("rerun same day");
    let second_run = test.product_daily_stats(DAY).await.expect("list 2");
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
