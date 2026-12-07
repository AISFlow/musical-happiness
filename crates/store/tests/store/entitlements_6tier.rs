//! Store integration tests for Wave 24A-2: 6-tier seeded catalog, exact binary-unit
//! flat & per-seat pool scaling, Auto-Snap Pricing Invariant, DB CHECK constraints,
//! 1-seat capability preservation, personal space isolation, downgrade non-eviction
//! safety, statutory mail exemption across all 6 tiers & billing modes, and per-seat
//! product daily stats utilization.

use fvoci_model::product_stats::{ProductStatBucket, ProductStatMetric, UtcDay};
use fvoci_model::{
    BillingMode, Capability, Container, EntitlementGrantRequest, EntitlementMode, FileRecord,
    InvalidBillingSelection, Limit, MailKind, OperatorAuditChannel, OperatorAuditOutcome, OrgRole,
    Tier, new_id,
};
use fvoci_store::{
    MailPayload, NewMail, NewOperatorAudit, OverPlan, PlanGrant, PlanGrantOutcome, StoreError,
    Tenant,
};

use crate::common::{self, TestStore};

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;
const TIB: u64 = 1024 * GIB;
const T0: i64 = 1_800_000_000_000;

fn audit<'a>(actor: &'a str, org_id: &'a str, reason: &'a str) -> NewOperatorAudit<'a> {
    NewOperatorAudit {
        actor_user_id: Some(actor),
        actor_channel: OperatorAuditChannel::WebAdmin,
        client_ip: "",
        user_agent: "",
        action: "grant_entitlements",
        subject_user_id: None,
        target_org_id: Some(org_id),
        reason,
        outcome: OperatorAuditOutcome::Succeeded,
        detail: serde_json::json!({}),
        created_at: T0,
    }
}

async fn apply_grant(
    test: &TestStore,
    actor: &str,
    req: EntitlementGrantRequest,
) -> PlanGrantOutcome {
    let grant = req.checked().expect("valid request");
    let a = audit(actor, &test.org_id, &grant.reason);
    test.grant_plan(&PlanGrant {
        grant: &grant,
        granted_by: Some(actor),
        audit: &a,
    })
    .await
    .expect("grant_plan")
}

/// Verifies `FREE` and `EDU` seeded rows in `entitlement_tiers` plus personal space isolation.
#[tokio::test]
async fn seeded_free_edu_and_personal_isolation_hold() {
    let test = common::setup().await;
    let rows = test.entitlement_tiers().await.expect("tiers");
    let tiers: Vec<Tier> = rows.iter().map(|r| r.tier).collect();
    assert_eq!(tiers, Tier::ALL);

    let find = |t: Tier| rows.iter().find(|r| r.tier == t).expect("tier row");
    let free = find(Tier::Free);
    assert_eq!(free.per_seat, None);
    assert_eq!(free.values.max_members, Limit::AtMost(3));
    assert_eq!(free.values.max_storage_bytes, Limit::AtMost(2 * GIB));
    assert_eq!(free.values.max_file_bytes, Limit::AtMost(50 * MIB));
    assert_eq!(free.values.workspace_mail_per_month, Limit::AtMost(300));
    assert_eq!(free.values.form_submissions_per_month, Limit::AtMost(200));
    assert_eq!(free.values.trash_retention_days, Some(7));
    assert_eq!(free.values.max_api_tokens_per_member, Limit::AtMost(1));
    assert_eq!(free.values.max_org_webhooks, Limit::AtMost(0));
    assert!(!free.values.can_use_org_webhooks && !free.values.can_use_board_automations);
    assert!(!free.values.can_use_byok_embeddings && !free.values.can_use_hosted_embeddings);

    let edu = find(Tier::Edu);
    assert_eq!(edu.per_seat, None);
    assert_eq!(edu.values.max_members, Limit::AtMost(5));
    assert_eq!(edu.values.max_storage_bytes, Limit::AtMost(10 * GIB));
    assert_eq!(edu.values.max_file_bytes, Limit::AtMost(250 * MIB));
    assert_eq!(edu.values.workspace_mail_per_month, Limit::AtMost(1_000));
    assert_eq!(edu.values.form_submissions_per_month, Limit::AtMost(1_000));
    assert_eq!(edu.values.trash_retention_days, Some(14));
    assert!(edu.values.can_use_byok_embeddings && edu.values.can_use_hwp_rag);
    assert!(edu.values.can_ingest_doi_arxiv && edu.values.can_use_fsrs);
    assert!(!edu.values.can_use_hosted_embeddings && !edu.values.can_edit_hwp_studio);

    let user = common::user(&test, "space_owner").await;
    let (own_space, _) = common::in_own_space(&test, &user).await;
    let own = own_space
        .org_plan()
        .await
        .expect("own plan")
        .resolve(EntitlementMode::On);
    assert_eq!(own.max_storage_bytes, Limit::AtMost(2 * GIB));
    assert_eq!(own.max_file_bytes, Limit::AtMost(50 * MIB));
    assert_eq!(own.trash_retention_days, Some(7));
    assert_eq!(own.max_members, Limit::Unlimited);
    assert_eq!(own.workspace_mail_per_month, Limit::Unlimited);
    assert_eq!(own.form_submissions_per_month, Limit::Unlimited);
    assert!(!own.can_use_hosted_embeddings && !own.can_require_sso);
    assert!(!own.can_use_org_webhooks && !own.can_manage_enterprise_policies);

    test.teardown().await;
}

/// Verifies `EDU_PRO`, `TEAM`, `TEAM_PRO`, and `ENTERPRISE` seeded rows in `entitlement_tiers`.
#[tokio::test]
async fn seeded_paid_tiers_match_exact_pools_and_capabilities() {
    let test = common::setup().await;
    let rows = test.entitlement_tiers().await.expect("tiers");
    let find = |t: Tier| rows.iter().find(|r| r.tier == t).expect("tier row");

    let edu_pro = find(Tier::EduPro);
    assert_eq!(edu_pro.per_seat.expect("edu_pro").break_even_seats, 7);
    assert_eq!(edu_pro.values.max_members, Limit::Unlimited);
    assert_eq!(edu_pro.values.max_storage_bytes, Limit::AtMost(300 * GIB));
    assert_eq!(edu_pro.values.max_file_bytes, Limit::AtMost(5 * GIB));
    assert_eq!(
        edu_pro.values.workspace_mail_per_month,
        Limit::AtMost(10_000)
    );
    assert_eq!(
        edu_pro.values.form_submissions_per_month,
        Limit::AtMost(10_000)
    );
    assert_eq!(edu_pro.values.trash_retention_days, Some(180));
    assert!(edu_pro.values.can_hide_form_badge && edu_pro.values.can_export_audit_log);
    assert!(edu_pro.values.can_use_hosted_embeddings && edu_pro.values.can_edit_hwp_studio);
    assert!(edu_pro.values.can_seal_revisions);
    assert!(!edu_pro.values.can_use_board_automations && !edu_pro.values.can_use_org_webhooks);
    assert!(!edu_pro.values.can_require_sso && !edu_pro.values.can_manage_enterprise_policies);

    let team = find(Tier::Team);
    assert_eq!(team.per_seat.expect("team").break_even_seats, 5);
    assert_eq!(team.values.max_members, Limit::Unlimited);
    assert_eq!(team.values.max_storage_bytes, Limit::AtMost(500 * GIB));
    assert_eq!(team.values.workspace_mail_per_month, Limit::AtMost(20_000));
    assert_eq!(
        team.values.form_submissions_per_month,
        Limit::AtMost(20_000)
    );
    assert_eq!(team.values.trash_retention_days, Some(90));
    assert!(team.values.can_use_board_automations && team.values.can_use_org_webhooks);
    assert_eq!(team.values.max_org_webhooks, Limit::Unlimited);
    assert!(!team.values.can_export_audit_log && !team.values.can_seal_revisions);
    assert!(!team.values.can_require_sso && !team.values.can_manage_enterprise_policies);

    let team_pro = find(Tier::TeamPro);
    assert_eq!(team_pro.per_seat.expect("team_pro").break_even_seats, 6);
    assert_eq!(team_pro.values.max_members, Limit::Unlimited);
    assert_eq!(team_pro.values.max_storage_bytes, Limit::AtMost(TIB));
    assert_eq!(
        team_pro.values.workspace_mail_per_month,
        Limit::AtMost(50_000)
    );
    assert_eq!(
        team_pro.values.form_submissions_per_month,
        Limit::AtMost(50_000)
    );
    assert_eq!(team_pro.values.trash_retention_days, Some(365));
    assert!(team_pro.values.can_require_sso && team_pro.values.can_export_audit_log);
    assert!(team_pro.values.can_seal_revisions && team_pro.values.can_use_board_automations);
    assert!(team_pro.values.can_use_org_webhooks);
    assert!(!team_pro.values.can_manage_enterprise_policies);
    assert!(!team_pro.values.can_enforce_private_embeddings);

    let ent = find(Tier::Enterprise);
    assert_eq!(ent.per_seat, None);
    assert_eq!(ent.values.max_members, Limit::Unlimited);
    assert_eq!(ent.values.max_storage_bytes, Limit::AtMost(3 * TIB));
    assert_eq!(ent.values.max_file_bytes, Limit::AtMost(5 * GIB));
    assert_eq!(ent.values.workspace_mail_per_month, Limit::Unlimited);
    assert_eq!(ent.values.form_submissions_per_month, Limit::Unlimited);
    assert_eq!(ent.values.trash_retention_days, None);
    assert!(ent.values.can_require_sso && ent.values.can_manage_enterprise_policies);
    assert!(ent.values.can_enforce_private_embeddings);

    test.teardown().await;
}

struct PerSeatCase {
    tier: Tier,
    max_seats: u32,
    storage_step: u64,
    mail_step: u64,
    flat_storage: u64,
    flat_mail: u64,
}

async fn assert_tier_per_seat_and_snap(test: &TestStore, op: &str, case: &PerSeatCase) {
    let tier = case.tier;
    for seats in [1_u32, case.max_seats] {
        let outcome = apply_grant(
            test,
            op,
            EntitlementGrantRequest {
                tier: Some(tier),
                billing_mode: Some(BillingMode::PerSeat),
                licensed_seats: Some(seats),
                reason: format!("set {tier} {seats} seats"),
                ..EntitlementGrantRequest::default()
            },
        )
        .await;
        let PlanGrantOutcome::Granted(plan) = outcome else {
            panic!("expected Granted, got {outcome:?}");
        };
        assert_eq!(
            (plan.tier, plan.billing_mode, plan.licensed_seats),
            (tier, BillingMode::PerSeat, Some(seats)),
            "per-seat billing stored for {tier}"
        );
        let resolved = plan.resolve(EntitlementMode::On);
        let n = u64::from(seats);
        assert_eq!(
            resolved.max_members,
            Limit::AtMost(n),
            "seat cap matches {seats}"
        );
        assert_eq!(
            resolved.max_storage_bytes,
            Limit::AtMost((n * case.storage_step).min(case.flat_storage)),
            "storage scales per seat for {tier}"
        );
        assert_eq!(
            resolved.workspace_mail_per_month,
            Limit::AtMost((n * case.mail_step).min(case.flat_mail)),
            "mail scales per seat for {tier}"
        );
        assert_eq!(
            resolved.form_submissions_per_month,
            Limit::AtMost((n * case.mail_step).min(case.flat_mail)),
            "forms scale per seat for {tier}"
        );
        assert_eq!(
            (
                resolved.can_require_sso,
                resolved.can_export_audit_log,
                resolved.can_use_board_automations,
                resolved.can_use_org_webhooks,
                resolved.can_seal_revisions,
            ),
            (
                plan.tier_values.can_require_sso,
                plan.tier_values.can_export_audit_log,
                plan.tier_values.can_use_board_automations,
                plan.tier_values.can_use_org_webhooks,
                plan.tier_values.can_seal_revisions,
            ),
            "1-seat paid org keeps 100% of tier capabilities on {tier}"
        );
    }

    let snapped = apply_grant(
        test,
        op,
        EntitlementGrantRequest {
            tier: Some(tier),
            billing_mode: Some(BillingMode::PerSeat),
            licensed_seats: Some(case.max_seats + 1),
            reason: format!("auto-snap {tier}"),
            ..EntitlementGrantRequest::default()
        },
    )
    .await;
    let PlanGrantOutcome::Granted(plan) = snapped else {
        panic!("expected snapped Granted, got {snapped:?}");
    };
    assert_eq!(
        (plan.billing_mode, plan.licensed_seats),
        (BillingMode::Flat, None),
        "auto-snap converts {tier} at break-even to flat"
    );
    let resolved = plan.resolve(EntitlementMode::On);
    assert_eq!(
        resolved.max_members,
        Limit::Unlimited,
        "snapped flat has unlimited members on {tier}"
    );
    assert_eq!(
        resolved.max_storage_bytes,
        Limit::AtMost(case.flat_storage),
        "snapped flat storage on {tier}"
    );
    assert_eq!(
        resolved.workspace_mail_per_month,
        Limit::AtMost(case.flat_mail),
        "snapped flat mail on {tier}"
    );
}

/// Verifies per-seat pool scaling formulas, 1-seat full capability preservation, Auto-Snap
/// at break-even, and DB CHECK rejection of invalid billing combinations.
#[tokio::test]
async fn per_seat_scaling_auto_snap_and_db_checks_hold() {
    let test = common::setup().await;
    let op = common::user(&test, "op").await;

    for case in [
        PerSeatCase {
            tier: Tier::EduPro,
            max_seats: 6,
            storage_step: 40 * GIB,
            mail_step: 1_500,
            flat_storage: 300 * GIB,
            flat_mail: 10_000,
        },
        PerSeatCase {
            tier: Tier::Team,
            max_seats: 4,
            storage_step: 50 * GIB,
            mail_step: 2_500,
            flat_storage: 500 * GIB,
            flat_mail: 20_000,
        },
        PerSeatCase {
            tier: Tier::TeamPro,
            max_seats: 5,
            storage_step: 120 * GIB,
            mail_step: 6_000,
            flat_storage: TIB,
            flat_mail: 50_000,
        },
    ] {
        assert_tier_per_seat_and_snap(&test, &op, &case).await;
    }

    // Requesting per_seat with omitted tier on a FREE org is rejected with InvalidBilling.
    let _ = apply_grant(
        &test,
        &op,
        EntitlementGrantRequest {
            tier: Some(Tier::Free),
            reason: "back to free".to_owned(),
            ..EntitlementGrantRequest::default()
        },
    )
    .await;
    let invalid = apply_grant(
        &test,
        &op,
        EntitlementGrantRequest {
            tier: None,
            billing_mode: Some(BillingMode::PerSeat),
            licensed_seats: Some(2),
            reason: "bad per-seat on free".to_owned(),
            ..EntitlementGrantRequest::default()
        },
    )
    .await;
    assert_eq!(
        invalid,
        PlanGrantOutcome::InvalidBilling(InvalidBillingSelection::UnsupportedTier(Tier::Free))
    );

    for bad_sql in [
        "UPDATE org_entitlements SET tier = 'free', billing_mode = 'per_seat', licensed_seats = 2",
        "UPDATE org_entitlements SET tier = 'edu', billing_mode = 'per_seat', licensed_seats = 2",
        "UPDATE org_entitlements SET tier = 'enterprise', billing_mode = 'per_seat', licensed_seats = 2",
        "UPDATE org_entitlements SET tier = 'team', billing_mode = 'flat', licensed_seats = 3",
        "UPDATE org_entitlements SET tier = 'team', billing_mode = 'per_seat', licensed_seats = NULL",
        "UPDATE org_entitlements SET tier = 'team', billing_mode = 'per_seat', licensed_seats = 0",
    ] {
        assert!(
            test.system()
                .execute_unchecked(&format!("{bad_sql} WHERE org_id = '{}'", test.org_id))
                .await
                .is_err(),
            "CHECK must reject: {bad_sql}"
        );
    }

    test.teardown().await;
}

/// Downgrading an org below headcount evicts zero members while direct `add_organization_member`
/// refuses new additions with `max_members`.
#[tokio::test]
async fn downgrade_below_headcount_preserves_members_and_blocks_direct_add() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let op = common::user(&test, "founder").await;
    let _ = apply_grant(
        &test,
        &op,
        EntitlementGrantRequest {
            tier: Some(Tier::Team),
            billing_mode: Some(BillingMode::Flat),
            reason: "start on team flat".to_owned(),
            ..EntitlementGrantRequest::default()
        },
    )
    .await;
    let mut member_ids = vec![op.clone()];
    for i in 1..8 {
        member_ids.push(common::user(&test, &format!("team_member_{i}")).await);
    }
    assert_eq!(member_ids.len(), 8);

    // Downgrade to TEAM per_seat(3): all 8 existing members stay intact!
    let _ = apply_grant(
        &test,
        &op,
        EntitlementGrantRequest {
            tier: Some(Tier::Team),
            billing_mode: Some(BillingMode::PerSeat),
            licensed_seats: Some(3),
            reason: "reduce seats".to_owned(),
            ..EntitlementGrantRequest::default()
        },
    )
    .await;
    for uid in &member_ids {
        assert!(
            test.is_organization_member(uid)
                .await
                .expect("check member")
        );
    }

    // Direct member add refuses a 9th member with `MaxMembers`.
    let ninth = common::user(&test.scoped(Tenant::Unset), "ninth_direct").await;
    let refused = test
        .add_organization_member(&ninth, OrgRole::Member)
        .await
        .expect_err("direct add refused above cap");
    assert!(
        matches!(
            refused,
            StoreError::OverPlan(OverPlan::Limit(Capability::MaxMembers))
        ),
        "{refused:?}"
    );

    test.teardown().await;
}

/// `StatutoryOrSecurity` mail remains exempt across all 6 tiers and both billing modes even
/// when `workspace_mail_per_month` is overridden to 0.
#[tokio::test]
async fn statutory_mail_stays_exempt_across_all_6_tiers_and_billing_modes() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let op = common::user(&test, "mail_op").await;

    let cases = [
        (Tier::Free, BillingMode::Flat, None),
        (Tier::Edu, BillingMode::Flat, None),
        (Tier::EduPro, BillingMode::PerSeat, Some(1)),
        (Tier::EduPro, BillingMode::Flat, None),
        (Tier::Team, BillingMode::PerSeat, Some(1)),
        (Tier::Team, BillingMode::Flat, None),
        (Tier::TeamPro, BillingMode::PerSeat, Some(1)),
        (Tier::TeamPro, BillingMode::Flat, None),
        (Tier::Enterprise, BillingMode::Flat, None),
    ];

    for (tier, billing_mode, licensed_seats) in cases {
        let overrides = fvoci_model::EntitlementOverrides {
            workspace_mail_per_month: Some(0),
            ..fvoci_model::EntitlementOverrides::default()
        };
        let _ = apply_grant(
            &test,
            &op,
            EntitlementGrantRequest {
                tier: Some(tier),
                billing_mode: Some(billing_mode),
                licensed_seats,
                overrides,
                reason: format!("mail test {tier} {billing_mode}"),
                ..EntitlementGrantRequest::default()
            },
        )
        .await;
        let payload = MailPayload::new("{}".to_owned());
        let id_inv = new_id();
        let held_inv = test
            .queue_mail(&[NewMail {
                id: &id_inv,
                kind: MailKind::Invitation,
                recipient: "a@example.com",
                user_id: None,
                org_id: Some(&test.org_id),
                payload: &payload,
                now: T0,
            }])
            .await
            .expect("queue invitation");
        assert_eq!(held_inv, [MailKind::Invitation], "{tier} {billing_mode}");

        for (statutory, org_id) in [
            (MailKind::PasswordReset, None),
            (MailKind::EmailVerification, None),
            (MailKind::EduVerification, Some(test.org_id.as_str())),
            (MailKind::FormQuota, Some(test.org_id.as_str())),
        ] {
            let id = new_id();
            let held = test
                .queue_mail(&[NewMail {
                    id: &id,
                    kind: statutory,
                    recipient: "b@example.com",
                    user_id: Some(&op),
                    org_id,
                    payload: &payload,
                    now: T0,
                }])
                .await
                .expect("queue statutory");
            assert!(held.is_empty(), "{tier} {billing_mode} {statutory:?}");
        }
    }

    test.teardown().await;
}

/// Product daily stats accepts `edu_pro` and `team_pro` buckets and computes per-seat
/// storage utilization against the scaled per-seat cap rather than the flat cap.
#[tokio::test]
async fn product_stats_supports_new_tier_buckets_and_per_seat_utilization() {
    let test = common::setup().await;
    let unset = test.scoped(Tenant::Unset);
    let day: UtcDay = "2026-12-06".parse().expect("day");

    // Put 5 shared orgs on `team_pro per_seat(1)` (120 GiB cap) and seed 100 GiB file in each:
    // 100 / 120 = 83% -> `75_90` bucket (whereas against flat 1 TiB it would be `0_25`).
    let mut orgs = vec![(test.org_id.clone(), test.workspace_id.clone())];
    for i in 0..4 {
        orgs.push(common::organization(&unset, &format!("tp-{i}")).await);
    }
    for (idx, (org_id, ws_id)) in orgs.iter().enumerate() {
        test.system()
            .execute_unchecked(&format!(
                "UPDATE org_entitlements SET tier = 'team_pro', billing_mode = 'per_seat', \
                 licensed_seats = 1 WHERE org_id = '{org_id}'"
            ))
            .await
            .expect("set team_pro 1 seat");
        let scoped = test.for_org(org_id).expect("org");
        let owner = common::user(&scoped, &format!("u_tp_{idx}")).await;
        let board_id = new_id();
        let mut board = Container {
            id: board_id.clone(),
            workspace_id: ws_id.clone(),
            title: "Files".to_owned(),
            ..Container::default()
        };
        scoped
            .insert_container(&mut board, &owner)
            .await
            .expect("board");
        scoped
            .save_file_record(&FileRecord {
                id: new_id(),
                container_id: board_id,
                stored_name: "big.bin".to_owned(),
                path: "big.bin".to_owned(),
                name: "big.bin".to_owned(),
                extension: ".bin".to_owned(),
                size: i64::try_from(100 * GIB).expect("fits i64"),
                created_at: T0,
                ..FileRecord::default()
            })
            .await
            .expect("file");
    }

    test.compute_product_daily_stats(day, 5 * TIB)
        .await
        .expect("compute stats");
    let rows = test.product_daily_stats(day).await.expect("list");
    let tp = rows
        .iter()
        .find(|r| {
            r.metric == ProductStatMetric::OrgsByTier && r.bucket == ProductStatBucket::TeamPro
        })
        .expect("team_pro bucket");
    assert_eq!(tp.count, Some(5));
    let util = rows
        .iter()
        .find(|r| {
            r.metric == ProductStatMetric::StorageUtilization
                && r.bucket == ProductStatBucket::Pct75To90
        })
        .expect("75_90 utilization bucket");
    assert_eq!(
        util.count,
        Some(5),
        "per-seat 120 GiB cap puts 100 GiB in 75_90: {rows:?}"
    );

    test.teardown().await;
}
