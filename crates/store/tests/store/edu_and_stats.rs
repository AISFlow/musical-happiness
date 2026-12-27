//! Store integration tests for Wave 24C: webhook plan limit (`max_org_webhooks`),
//! form badge toggle + capability, cursor-based audit export (`can_export_audit_log`),
//! EDU self-service anti-Sybil & digest-only storage, and de-identified daily product
//! statistics (`k >= 5` suppression, idempotence, and diary isolation).

use std::collections::HashMap;

use fvoci_model::product_stats::{
    OrgActivitySurface, ProductStatBucket, ProductStatMetric, UtcDay,
};
use fvoci_model::{
    AuditAction, Capability, Container, ContainerKind, ContainerVisibility, DiaryDate, DiaryMaking,
    ENTRIES_PER_DIARY, EntitlementMode, FileRecord, MailKind, MailLane, MailOutcome, NewDiaryEntry,
    OrgRole, OrganizationPatch, Tier, WebhookEventType, WebhookPayloadFormat, new_id,
};
use fvoci_store::{
    AuditExportCutoff, ClaimedMail, EduConfirmOutcome, EduRequestOutcome, EduRequestRefusal,
    EduVerificationRequest, EndpointMade, MailClaim, MailPayload, MailRenewal, NewEndpointRow,
    NewMail, OrgRoleChange, ServerFence, Store, Tenant, testing::time_sql,
};

use crate::calls::{not_found, over_plan, read, run};
use crate::common::{self, TestStore};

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
    let (digest, at, ends) = ("01".repeat(32), time_sql(T0), time_sql(T0 + DAY_MS));
    for (table, columns, times) in [
        (
            "edu_verification_requests",
            "created_at, expires_at",
            format!("{at}, {ends}"),
        ),
        ("edu_verifications", "verified_at", at.clone()),
    ] {
        let insert = format!(
            "INSERT INTO {table} (user_id, address_digest, {columns}) \
             VALUES ('{user_id}', '{digest}', {times}) ON CONFLICT (org_id) DO NOTHING"
        );
        run(store, insert).await;
    }
}

/// Makes an administrator of the store's organization, whose address is verified if asked.
pub(crate) async fn admin(store: &Store, name: &str) -> String {
    let user_id = common::user(store, name).await;
    let admin = "UPDATE organization_members SET role = 'admin'";
    run(store, format!("{admin} WHERE user_id = '{user_id}'")).await;
    user_id
}

pub(crate) async fn verify_address(store: &Store, user_id: &str) {
    let at = time_sql(T0);
    let verify = format!("UPDATE users SET email_verified_at = {at} WHERE id = '{user_id}'");
    run(&store.system(), verify).await;
}

/// Puts the organization on the plan: its tier, and what else is `set`.
async fn set_plan(store: &Store, org_id: &str, tier: &str, set: &str) {
    let plan =
        format!("UPDATE org_entitlements SET tier = '{tier}'{set} WHERE org_id = '{org_id}'");
    assert_eq!(run(&store.system(), plan).await, 1, "a plan");
}

#[tokio::test]
async fn webhook_creation_enforces_max_org_webhooks_at_the_limit() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let admin = admin(&test, "hookadmin").await;
    let create = async || {
        let id = new_id();
        let endpoint = NewEndpointRow {
            id: &id,
            workspace_id: None,
            url: "https://hooks.example.com/in",
            description: "",
            events: &[WebhookEventType::CardCreated],
            payload_format: WebhookPayloadFormat::Fvoci,
            secret_sealed: "sealed",
        };
        let made = test.create_webhook_endpoint(endpoint, &admin).await;
        made.map(|made| matches!(made, EndpointMade::Made(_)))
    };
    // FREE, EDU, and EDU_PRO do not include org webhooks (`can_use_org_webhooks = false`).
    for tier in ["free", "edu", "edu_pro"] {
        set_plan(&test, &test.org_id, tier, "").await;
        over_plan(create().await, Capability::CanUseOrgWebhooks, tier);
    }
    // TEAM enables org webhooks; an explicit `max_org_webhooks = 2` override caps at 2.
    set_plan(&test, &test.org_id, "team", ", max_org_webhooks = 2").await;
    for made in ["the first", "the second"] {
        assert!(create().await.expect("a webhook fits"), "{made}");
    }
    over_plan(create().await, Capability::MaxOrgWebhooks, "the third");
}

/// Changes the organization's policy of public links each time, which its audit log records.
async fn toggle_links(test: &TestStore, admin: &str, toggles: &[bool]) {
    for toggle in toggles {
        let patch = OrganizationPatch {
            public_links: Some(*toggle),
            ..OrganizationPatch::default()
        };
        let changed = test.update_organization(&patch, admin).await;
        changed.expect("policy toggle");
    }
}

#[tokio::test]
async fn audit_export_requires_capability_records_action_and_streams_with_cursor() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let admin = admin(&test, "auditadmin").await;
    // FREE lacks `can_export_audit_log`; TEAM_PRO grants it.
    let begun = test.begin_org_audit_export(&admin).await;
    over_plan(begun, Capability::CanExportAuditLog, "free");
    set_plan(&test, &test.org_id, "team_pro", "").await;
    toggle_links(&test, &admin, &[false, true, false, true]).await;
    let begun = test.begin_org_audit_export(&admin).await;
    let cutoff = begun.expect("export begins");

    // Stream with a tiny page size (2) to verify cursor pagination terminates and collects all.
    let (mut all, mut cursor) = (Vec::new(), None);
    loop {
        let page = test.org_audit_export_page(&admin, &cutoff, cursor.as_ref(), 2);
        let page = page.await.expect("page");
        cursor = page.last().map(|last| AuditExportCutoff {
            created_at: last.created_at,
            id: last.id.clone(),
        });
        let is_full = page.len() == 2;
        all.extend(page.into_iter().map(|record| record.action));
        if !is_full {
            break;
        }
    }
    assert!(all.len() >= 5, "got {} records", all.len());
    let exported = Some(&AuditAction::OrgAuditExported);
    assert_eq!(all.last(), exported, "export action itself is recorded");
}

#[tokio::test]
async fn audit_export_stops_paging_when_admin_or_plan_revoked_mid_stream() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let first = admin(&test, "stream_admin").await;
    let other = admin(&test, "stream_other").await;
    set_plan(&test, &test.org_id, "team_pro", "").await;
    toggle_links(&test, &first, &[false, true, false]).await;
    // Begins an export and reads its first page: the export, and where the next page begins.
    let begin = async |user_id: &str| {
        let cutoff = test.begin_org_audit_export(user_id).await.expect("begin");
        let page = test.org_audit_export_page(user_id, &cutoff, None, 2).await;
        let page = page.expect("page 1");
        assert_eq!(page.len(), 2, "first page returns 2 rows");
        let after = AuditExportCutoff {
            created_at: page[1].created_at,
            id: page[1].id.clone(),
        };
        (cutoff, after)
    };

    // Demoting `first` mid-stream stops page 2 immediately.
    let (cutoff, after) = begin(&first).await;
    let instance_admin = format!("UPDATE users SET is_admin = true WHERE id = '{other}'");
    run(&test.system(), instance_admin).await;
    let demoted = test.set_org_role(&first, OrgRole::Member, &other).await;
    assert_eq!(demoted.expect("demoted"), OrgRoleChange::Done);
    let page = test.org_audit_export_page(&first, &cutoff, Some(&after), 2);
    not_found(page.await);

    // Downgrading the organization's plan mid-stream also stops further pages.
    let (cutoff, after) = begin(&other).await;
    set_plan(&test, &test.org_id, "free", "").await;
    let page = test.org_audit_export_page(&other, &cutoff, Some(&after), 2);
    over_plan(page.await, Capability::CanExportAuditLog, "downgraded");
}

async fn request_edu(
    store: &Store,
    org_id: &str,
    user_id: &str,
    address_digest: &str,
    recipient: &str,
) -> EduRequestOutcome {
    let request = [org_id, user_id, address_digest, recipient];
    request_edu_at(store, request, T0).await
}

/// Asks for the plan for schools at `now`: the organization, who asks, and the digest of
/// the school's address and the address.
pub(crate) async fn request_edu_at(
    store: &Store,
    [org_id, user_id, address_digest, recipient]: [&str; 4],
    now: i64,
) -> EduRequestOutcome {
    let payload = MailPayload::new(r#"{"language":"en"}"#.to_owned());
    let mail = NewMail {
        id: &new_id(),
        kind: MailKind::EduVerification,
        recipient,
        user_id: Some(user_id),
        org_id: Some(org_id),
        payload: &payload,
        now,
    };
    let request = EduVerificationRequest {
        org_id,
        user_id,
        address_digest,
        max_orgs: 2,
        now,
        mail,
    };
    let answer = store.request_edu_verification(request).await;
    answer.expect("edu request")
}

pub(crate) async fn claim_next_mail(store: &Store, fence: &ServerFence, now: i64) -> ClaimedMail {
    let claim = MailClaim {
        now,
        lease_until: now + 60_000,
        lanes: &MailLane::ALL,
        passing_orgs: &[],
        passing: &[],
    };
    let claimed = store.claim_mail(fence, &claim).await.expect("claim");
    claimed.expect("mail claimed")
}

/// Asks for the plan for schools, sends the mail with the token, and follows its link: how
/// that ends.
async fn verify_edu_org(
    test: &TestStore,
    fence: &ServerFence,
    [org_id, user_id, digest, token]: [&str; 4],
) -> EduConfirmOutcome {
    let asked = request_edu(test, org_id, user_id, digest, "secret-student@mit.edu").await;
    assert_eq!(asked, EduRequestOutcome::Queued, "for {org_id}");
    let claimed = claim_next_mail(test, fence, T0).await;
    assert_eq!(claimed.kind, MailKind::EduVerification, "for {org_id}");
    let renewed = test.renew_edu_verification_link_for(fence, &claimed, token, T0);
    let renewed = renewed.await.expect("renew");
    assert!(matches!(renewed, MailRenewal::Renewed(_)), "for {org_id}");
    let finished = test
        .finish_mail(&claimed, MailOutcome::Sent, None, T0)
        .await;
    finished.expect("finish");
    let left = "SELECT recipient FROM mail_outbox WHERE kind = 'edu_verification'";
    let left = read(&test.system(), left).await;
    let is_scrubbed = left.iter().all(String::is_empty);
    assert!(is_scrubbed, "no academic address stays: {left:?}");
    let completed = test.complete_edu_verification(token, 2, T0 + 1_000).await;
    completed.expect("complete")
}

/// The outcome of a request that is refused.
const fn refused(why: EduRequestRefusal) -> EduRequestOutcome {
    EduRequestOutcome::Refused(why)
}

#[tokio::test]
async fn edu_self_service_enforces_verified_email_free_only_anti_sybil_and_no_raw_email() {
    let test = common::setup().await;
    let (_lock, fence) = crate::mail_outbox::server_lock(&test).await;
    let unset = test.scoped(Tenant::Unset);
    let user_a = admin(&test, "edu_a").await;
    let [first, second, third] = ["a", "b", "c"].map(|digit| digit.repeat(64));
    let org = &test.org_id;
    let upgraded = |org_id: &str| EduConfirmOutcome::Upgraded {
        org_id: org_id.to_owned(),
    };

    // 1. Unverified account email is refused.
    let asked = request_edu(&test, org, &user_a, &first, "student@snu.ac.kr").await;
    assert_eq!(asked, refused(EduRequestRefusal::AccountEmailUnverified));
    verify_address(&test, &user_a).await;

    // 2. First two orgs for user_a (different academic digests) succeed.
    let ended = verify_edu_org(&test, &fence, [org, &user_a, &first, "tok-1"]).await;
    assert_eq!(ended, upgraded(org));
    assert_eq!(test.org_plan().await.expect("plan").tier, Tier::Edu);
    let mut others = Vec::new();
    for name in ["org2", "org3", "org4"] {
        let (org_id, _) = common::organization(&unset, name).await;
        others.push(org_id);
    }
    let [org2, org3, org4] = &others[..] else {
        panic!("three more: {others:?}");
    };
    for org_id in [org2, org3] {
        let store = test.for_org(org_id).expect("an organization");
        let at = time_sql(T0);
        let join = format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{org_id}', '{user_a}', 'admin', {at})"
        );
        run(&store, join).await;
    }
    let ended = verify_edu_org(&test, &fence, [org2, &user_a, &second, "tok-2"]).await;
    assert_eq!(ended, upgraded(org2));

    // 3. Third org for user_a (even with a fresh digest) is refused by per-user cap.
    let asked = request_edu(&test, org3, &user_a, &third, "third@ox.ac.uk").await;
    assert_eq!(asked, refused(EduRequestRefusal::UserCapReached));

    // 4. Per-address cap: user_b verifies org3 with the first digest (2nd), user_c refused on
    // org4 (3rd).
    let user_b = admin(&test.for_org(org3).expect("org3"), "edu_b").await;
    let user_c = admin(&test.for_org(org4).expect("org4"), "edu_c").await;
    for user_id in [&user_b, &user_c] {
        verify_address(&test, user_id).await;
    }
    let ended = verify_edu_org(&test, &fence, [org3, &user_b, &first, "tok-3"]).await;
    assert_eq!(ended, upgraded(org3));
    let asked = request_edu(&test, org4, &user_c, &first, "shared@mit.edu").await;
    assert_eq!(asked, refused(EduRequestRefusal::AddressCapReached));

    // 5. EDU_PRO, TEAM, TEAM_PRO, and ENTERPRISE orgs are never eligible for EDU self-service.
    for paid in ["edu_pro", "team", "team_pro", "enterprise"] {
        set_plan(&test, org4, paid, "").await;
        let asked = request_edu(&test, org4, &user_c, &third, "fresh@pku.edu.cn").await;
        assert_eq!(asked, refused(EduRequestRefusal::NotEligible), "{paid}");
    }
}

#[tokio::test]
async fn edu_mail_given_up_scrubs_recipient_and_check_constraint_enforces_it() {
    let test = common::setup().await;
    let (_lock, fence) = crate::mail_outbox::server_lock(&test).await;
    let admin = admin(&test, "edu_expire").await;
    verify_address(&test, &admin).await;
    let digest = "d".repeat(64);
    let asked = request_edu(&test, &test.org_id, &admin, &digest, "expire-me@mit.edu").await;
    assert_eq!(asked, EduRequestOutcome::Queued);

    // Pruning past expiry marks the open EDU row `given_up` and clears `recipient`.
    let pruned = test.prune_mail_outbox_batch(&fence, T0 + 1_000, T0 + 2_000);
    let pruned = pruned.await.expect("prune given_up").given_up;
    assert_eq!(pruned.get(&MailKind::EduVerification), Some(&1));
    let left =
        "SELECT outcome || ':' || recipient FROM mail_outbox WHERE kind = 'edu_verification'";
    let left = read(&test.system(), left).await;
    assert_eq!(left, ["given_up:"], "recipient must be empty on given_up");

    // Re-queue an open EDU mail and verify the SQL CHECK rejects any finished EDU row that
    // leaves `recipient` non-empty.
    let asked = request_edu(&test, &test.org_id, &admin, &digest, "must-scrub@mit.edu").await;
    assert_eq!(asked, EduRequestOutcome::Queued);
    let finish = "UPDATE mail_outbox SET outcome = 'given_up', outcome_at = now() \
                  WHERE kind = 'edu_verification' AND outcome IS NULL";
    let finished = test.system().execute_unchecked(finish).await;
    assert!(finished.is_err(), "mail_outbox_recipient_check rejects it");
}

#[tokio::test]
async fn superseded_edu_mail_cannot_overwrite_replacement_request_token() {
    let test = common::setup().await;
    let (_lock, fence) = crate::mail_outbox::server_lock(&test).await;
    let admin = admin(&test, "edu_superseded").await;
    verify_address(&test, &admin).await;
    let (org, digests) = (&test.org_id, ["1", "2"].map(|digit| digit.repeat(64)));
    let asked = request_edu(&test, org, &admin, &digests[0], "first@mit.edu").await;
    assert_eq!(asked, EduRequestOutcome::Queued);
    let older = claim_next_mail(&test, &fence, T0).await;
    let renew = async |mail: &ClaimedMail, token: &str, now: i64| {
        let renewed = test.renew_edu_verification_link_for(&fence, mail, token, now);
        renewed.await.expect("asked")
    };

    // Simulate an active-lease EPQ race where `edu_verification_requests` already holds a
    // newer replacement `token_mail_id` before `older` sees its outbox withdrawal:
    // `token_mail_id = mail.id` must refuse to stamp `stale-tok`.
    let newer = new_id();
    let point = format!(
        "UPDATE edu_verification_requests SET token_mail_id = '{newer}' WHERE org_id = '{org}'"
    );
    assert_eq!(run(&test.system(), point).await, 1);
    let renewed = renew(&older, "stale-tok", T0 + 1).await;
    assert_eq!(renewed, MailRenewal::Withdrawn, "under an active lease");

    // Real replacement via `request_edu_verification` also withdraws `older` and binds its own.
    let asked = request_edu(&test, org, &admin, &digests[1], "second@stanford.edu").await;
    assert_eq!(asked, EduRequestOutcome::Queued);
    let renewed = renew(&older, "stale-tok", T0 + 1).await;
    assert_eq!(renewed, MailRenewal::NotHeld, "it was withdrawn");
    let confirmed = test.complete_edu_verification("stale-tok", 2, T0 + 2);
    let confirmed = confirmed.await.expect("stale confirm");
    assert_eq!(confirmed, EduConfirmOutcome::Invalid);

    // Complete the replacement request and verify the second digest (not the first) was recorded.
    let replacement = claim_next_mail(&test, &fence, T0 + 2).await;
    let renewed = renew(&replacement, "fresh-tok", T0 + 2).await;
    assert!(matches!(renewed, MailRenewal::Renewed(_)), "the second");
    let confirmed = test.complete_edu_verification("fresh-tok", 2, T0 + 3);
    let upgraded = EduConfirmOutcome::Upgraded {
        org_id: org.clone(),
    };
    assert_eq!(confirmed.await.expect("complete second"), upgraded);
    let recorded = format!("SELECT address_digest FROM edu_verifications WHERE org_id = '{org}'");
    let recorded = read(&test.system(), recorded).await;
    assert_eq!(recorded, digests[1..], "the replacement's address");
}

type Cells = HashMap<(ProductStatMetric, ProductStatBucket), Option<i64>>;

/// Computes the day's statistics, with what the server gives an organization to store.
async fn compute(test: &TestStore, ceiling: u64) -> Cells {
    let day = utc_day("2026-12-06");
    let computed = test.compute_product_daily_stats(day, ceiling).await;
    computed.expect("compute stats");
    let rows = test.product_daily_stats(day).await.expect("list");
    let cells = rows.iter().map(|row| ((row.metric, row.bucket), row.count));
    let cells: Cells = cells.collect();
    assert_eq!(cells.len(), rows.len(), "a cell of each: {rows:?}");
    cells
}

const CEILING: u64 = 50 * 1024 * 1024 * 1024;
const FREE_ORGS: (ProductStatMetric, ProductStatBucket) =
    (ProductStatMetric::OrgsByTier, ProductStatBucket::Free);

#[tokio::test]
async fn product_daily_stats_enforces_k_suppression_idempotence_and_no_identifiers() {
    let test = common::setup().await;
    let unset = test.scoped(Tenant::Unset);
    // Start with 4 live shared orgs total (test.org_id + 3 more): below k=5, so suppressed!
    let mut extra_orgs = Vec::new();
    for name in ["small-0", "small-1", "small-2"] {
        extra_orgs.push(common::organization(&unset, name).await.0);
    }
    let below = compute(&test, CEILING).await;
    assert_eq!(below[&FREE_ORGS], None, "4 organizations are suppressed");
    let is_safe = below.values().flatten().all(|count| *count >= 5);
    assert!(is_safe, "no cell may ever store 1..=4: {below:?}");

    // Add a 5th FREE org and record MCP activity on all 5 orgs: now both reach k = 5!
    extra_orgs.push(common::organization(&unset, "fifth").await.0);
    extra_orgs.push(test.org_id.clone());
    for org_id in &extra_orgs {
        let store = test.for_org(org_id).expect("org");
        let recorded = store.record_org_daily_activity(OrgActivitySurface::Mcp, T0);
        recorded.await.expect("mcp activity");
    }
    let first_run = compute(&test, CEILING).await;
    let mcp = (ProductStatMetric::ActiveOrgsMcp, ProductStatBucket::All);
    assert_eq!([first_run[&FREE_ORGS], first_run[&mcp]], [Some(5); 2]);
    // Re-running the same day is strictly idempotent.
    let second_run = compute(&test, CEILING).await;
    assert_eq!(first_run, second_run, "rerun changes nothing");

    // Verify table has ONLY the four columns (day, metric, bucket, count) and CHECK refuses < 5.
    let columns = "SELECT column_name::text FROM information_schema.columns \
                   WHERE table_schema = current_schema() AND table_name = 'product_daily_stats' \
                   ORDER BY ordinal_position";
    let columns = read(&test.system(), columns).await;
    assert_eq!(columns, ["day", "metric", "bucket", "count"]);
    let four = "INSERT INTO product_daily_stats (day, metric, bucket, count) \
                VALUES ('2026-12-07', 'edu_conversions', 'all', 4)";
    let inserted = test.system().execute_unchecked(four).await;
    assert!(inserted.is_err(), "database CHECK must reject count < 5");
}

/// Asserts that no cell of the metric tells its count.
#[track_caller]
fn is_hidden(cells: &Cells, metric: ProductStatMetric) {
    let of_metric = cells.iter().filter(|((of, _), _)| *of == metric);
    let mut counts = of_metric.map(|(_, count)| count).peekable();
    assert!(counts.peek().is_some(), "{metric:?} has cells");
    assert!(counts.all(Option::is_none), "{metric:?}: {cells:?}");
}

#[tokio::test]
async fn product_daily_stats_applies_secondary_suppression_against_subtraction() {
    let test = common::setup().await;
    let unset = test.scoped(Tenant::Unset);
    // Exact 1 FREE (`test.org_id`) + 5 TEAM shared orgs.
    for index in 0..5 {
        let (org_id, _) = common::organization(&unset, &format!("team-{index}")).await;
        set_plan(&test, &org_id, "team", "").await;
    }
    let cells = compute(&test, CEILING).await;
    let nearly_empty = ProductStatBucket::Pct0To25;
    let stored = cells[&(ProductStatMetric::StorageUtilization, nearly_empty)];
    assert_eq!(stored, Some(6), "all 6 sit in 0_25 (hidden sum = 0)");
    // Every `orgs_by_tier` bucket must be suppressed (`None`): TEAM (5) is secondary-suppressed
    // because the suppressed FREE cell has count 1 (< 5), preventing 6 - 5 = 1 subtraction.
    is_hidden(&cells, ProductStatMetric::OrgsByTier);

    // Place 300 bytes in the 1 FREE org and compute with a 1000-byte ceiling so FREE lands in
    // `25_50` while the 5 TEAM orgs stay in `0_25`: StorageUtilization must also suppress `0_25`.
    let owner = common::user(&test, "storage_owner").await;
    let mut board = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        title: "Storage".to_owned(),
        ..Container::default()
    };
    let created = test.insert_container(&mut board, &owner).await;
    created.expect("create board");
    let file = FileRecord {
        id: new_id(),
        container_id: board.id,
        stored_name: "a.txt".to_owned(),
        path: "a.txt".to_owned(),
        name: "a.txt".to_owned(),
        extension: ".txt".to_owned(),
        size: 300,
        created_at: T0,
        ..FileRecord::default()
    };
    test.save_file_record(&file).await.expect("seed file");
    let cells = compute(&test, 1_000).await;
    for metric in [
        ProductStatMetric::OrgsByTier,
        ProductStatMetric::StorageUtilization,
    ] {
        is_hidden(&cells, metric);
    }
}

/// Writes a diary with an entry in the space.
async fn write_diary(own: &Store, workspace_id: String, user_id: &str) {
    let diary = Container {
        id: new_id(),
        workspace_id,
        kind: ContainerKind::Diary,
        visibility: ContainerVisibility::Private,
        title: "My Journal".to_owned(),
        ..Container::default()
    };
    let made = own.create_diary(diary, user_id, DiaryMaking::Another).await;
    let diary = made.expect("create diary").diary.id;
    let day = "2026-12-06";
    let date: DiaryDate = day.parse().expect("diary date");
    let entry = NewDiaryEntry {
        date: day.to_owned(),
        mood: None,
        weather: String::new(),
        place: String::new(),
    };
    let made = own.create_diary_entry(&diary, date, entry, ENTRIES_PER_DIARY, user_id);
    made.await.expect("create diary entry");
}

#[tokio::test]
async fn product_daily_stats_excludes_personal_spaces_diaries_and_prunes_old_activity() {
    let test = common::setup().await;
    // Create 5 personal spaces and write a diary + entry in one, then attempt to record
    // activity on every personal space: zero rows may be written, and personal spaces must
    // not count toward any product_daily_stats metric.
    for index in 0..5 {
        let user_id = common::user(&test, &format!("personal_{index}")).await;
        let (own, workspace_id) = common::in_own_space(&test, &user_id).await;
        if index == 0 {
            write_diary(&own, workspace_id, &user_id).await;
        }
        for surface in [OrgActivitySurface::Mcp, OrgActivitySurface::Forms] {
            let recorded = own.record_org_daily_activity(surface, T0).await;
            recorded.expect("a no-op");
        }
    }
    let personal = "SELECT a.org_id::text FROM org_daily_activity AS a \
                    JOIN organizations AS o ON o.id = a.org_id WHERE o.kind <> 'shared'";
    let personal = read(&test.system(), personal).await;
    assert_eq!(personal, [""; 0], "no activity of a personal space");
    // Only 1 shared org (`test.org_id`) exists alongside the 5 personal spaces -> every
    // cell must remain suppressed (`None`).
    let cells = compute(&test, CEILING).await;
    let is_hidden = !cells.is_empty() && cells.values().all(Option::is_none);
    assert!(is_hidden, "personal spaces are in no metric: {cells:?}");

    // Retention pruning: record shared activity across 4 days and prune strictly before
    // `today - 2` (`2026-12-04`): only `2026-12-03` is removed.
    for offset in [3, 2, 1, 0] {
        let at = T0 - offset * DAY_MS;
        let recorded = test.record_org_daily_activity(OrgActivitySurface::Mcp, at);
        recorded.await.expect("shared activity");
    }
    let removed = test.prune_org_daily_activity(utc_day("2026-12-04")).await;
    assert_eq!(removed.expect("prune"), 1, "only day < 2026-12-04");
    let kept = "SELECT day::text FROM org_daily_activity ORDER BY day ASC";
    let kept = read(&test.system(), kept).await;
    assert_eq!(kept, ["2026-12-04", "2026-12-05", "2026-12-06"]);
}

#[tokio::test]
async fn downgraded_org_with_hide_form_badge_true_can_still_rename() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let admin = admin(&test, "badge_admin").await;
    let update = async |name: Option<&str>, hide_form_badge: bool| {
        let patch = OrganizationPatch {
            name: name.map(str::to_owned),
            hide_form_badge: Some(hide_form_badge),
            ..OrganizationPatch::default()
        };
        test.update_organization(&patch, &admin).await
    };
    set_plan(&test, &test.org_id, "team_pro", "").await;
    let enabled = update(None, true).await.expect("the badge is hidden");
    assert!(enabled.hide_form_badge, "stored hide_form_badge is true");

    // Downgraded to FREE: renaming while resending unchanged `hide_form_badge: Some(true)`
    // succeeds, while turning it off and back on (`false -> true`) is still refused.
    set_plan(&test, &test.org_id, "free", "").await;
    let renamed = update(Some("Renamed After Downgrade"), true).await;
    let renamed = renamed.expect("renaming with an unchanged badge");
    assert_eq!(renamed.name, "Renamed After Downgrade");
    let badge = (renamed.hide_form_badge, renamed.can_hide_form_badge);
    assert_eq!(badge, (true, false));
    let off = update(None, false).await.expect("it is always turned off");
    assert!(!off.hide_form_badge);
    let again = update(None, true).await;
    over_plan(again, Capability::CanHideFormBadge, "on again");
}
