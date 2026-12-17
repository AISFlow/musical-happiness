//! Store integration tests for the 6-tier entitlement model: seeded catalog, exact
//! binary-unit flat & per-seat pool scaling, Auto-Snap Pricing Invariant, DB CHECK
//! constraints, 1-seat capability preservation, personal space isolation, downgrade
//! non-eviction safety, statutory mail exemption across all 6 tiers & billing modes,
//! per-seat product daily stats utilization, and per-organization `trash_retention_days`
//! purge enforcement.

use fvoci_model::product_stats::{ProductStatBucket, ProductStatMetric, UtcDay};
use fvoci_model::{
    BillingMode, Block, BlockType, Capability, Container, EntitlementGrantRequest, EntitlementMode,
    EntitlementOverrides, FileRecord, InvalidBillingSelection, Limit, MailKind,
    OperatorAuditChannel, OperatorAuditOutcome, OrgRole, Tier, new_id,
};
use fvoci_store::testing::time_sql;
use fvoci_store::{
    MailPayload, NewMail, NewOperatorAudit, OverPlan, PlanGrant, PlanGrantOutcome, StoreError,
    Tenant, WorkspaceTrashing,
};

use crate::common::{self, TestStore};

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;
const TIB: u64 = 1024 * GIB;
const T0: i64 = 1_800_000_000_000;
const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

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
        detail: serde_json::json!({}).into(),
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

async fn grant_ok(
    test: &TestStore,
    actor: &str,
    req: EntitlementGrantRequest,
) -> fvoci_store::OrgPlan {
    match apply_grant(test, actor, req).await {
        PlanGrantOutcome::Granted(plan) => *plan,
        other => panic!("expected Granted, got {other:?}"),
    }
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
        let plan = grant_ok(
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

    let plan = grant_ok(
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

    grant_ok(
        &test,
        &op,
        EntitlementGrantRequest {
            tier: Some(Tier::Free),
            reason: "back to free".to_owned(),
            ..EntitlementGrantRequest::default()
        },
    )
    .await;
    // Requesting per_seat with omitted tier on a FREE org is rejected with InvalidBilling.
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
    grant_ok(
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
    grant_ok(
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
        grant_ok(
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

#[derive(Clone, Copy)]
enum TrashWorkspace {
    Include,
    Omit,
}

#[derive(Clone, Copy)]
enum ExpectedState {
    Kept,
    Purged,
}

struct RetentionSeed {
    org_id: String,
    live_board: String,
    orphan_file: String,
    trashed_board: String,
    trashed_block: String,
    trashed_ws: Option<String>,
}

async fn seed_extra_trashed_workspace(
    test: &TestStore,
    org_id: &str,
    scoped: &fvoci_store::Store,
    owner: &str,
    mode: TrashWorkspace,
) -> Option<String> {
    if matches!(mode, TrashWorkspace::Omit) {
        return None;
    }
    test.system()
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'admin' WHERE org_id = '{org_id}' AND user_id = '{owner}'"
        ))
        .await
        .expect("promote org admin");
    let extra_id = new_id();
    scoped
        .create_workspace(&fvoci_model::Workspace {
            id: extra_id.clone(),
            title: "Doomed WS".to_owned(),
            ..fvoci_model::Workspace::default()
        })
        .await
        .expect("extra ws");
    assert_eq!(
        scoped
            .trash_workspace(&extra_id, owner)
            .await
            .expect("trash ws"),
        WorkspaceTrashing::Done,
        "extra workspace should move into trash"
    );
    Some(extra_id)
}

async fn stamp_seed_at(test: &TestStore, seed: &RetentionSeed, ts: i64) {
    let t = time_sql(ts);
    let mut stmts = vec![
        format!(
            "UPDATE deleted_containers SET deleted_at = {t} WHERE id = '{}'",
            seed.trashed_board
        ),
        format!(
            "UPDATE deleted_blocks SET deleted_at = {t} WHERE id = '{}'",
            seed.trashed_block
        ),
        format!(
            "UPDATE files SET unreferenced_at = {t} WHERE id = '{}'",
            seed.orphan_file
        ),
    ];
    if let Some(ws) = &seed.trashed_ws {
        stmts.push(format!(
            "UPDATE workspaces SET deleted_at = {t} WHERE id = '{ws}'"
        ));
    }
    for stmt in stmts {
        test.system().execute_unchecked(&stmt).await.expect("stamp");
    }
}

async fn seed_trash(
    test: &TestStore,
    org_id: &str,
    ws_id: &str,
    owner: &str,
    trash_ws: TrashWorkspace,
) -> RetentionSeed {
    let scoped = test.for_org(org_id).expect("org scope");
    let live_board_id = new_id();
    let mut live_board = Container {
        id: live_board_id.clone(),
        workspace_id: ws_id.to_owned(),
        title: "Live".to_owned(),
        ..Container::default()
    };
    scoped
        .insert_container(&mut live_board, owner)
        .await
        .expect("live board");

    let trashed_block = new_id();
    let mut card = Block {
        id: trashed_block.clone(),
        container_id: live_board_id.clone(),
        block_type: BlockType::Card,
        title: "Old Card".to_owned(),
        ..Block::default()
    };
    scoped.insert_block(&mut card, owner).await.expect("card");
    scoped
        .delete_block(&trashed_block, owner)
        .await
        .expect("delete card");

    let orphan_file = new_id();
    scoped
        .save_file_record(&FileRecord {
            id: orphan_file.clone(),
            container_id: live_board_id.clone(),
            stored_name: "orphan.txt".to_owned(),
            path: format!("{org_id}/orphan.txt"),
            name: "orphan.txt".to_owned(),
            extension: ".txt".to_owned(),
            size: 128,
            created_at: T0,
            ..FileRecord::default()
        })
        .await
        .expect("file");

    let trashed_board = new_id();
    let mut doomed_board = Container {
        id: trashed_board.clone(),
        workspace_id: ws_id.to_owned(),
        title: "Trashed".to_owned(),
        ..Container::default()
    };
    scoped
        .insert_container(&mut doomed_board, owner)
        .await
        .expect("doomed board");
    scoped
        .delete_container(&trashed_board, owner)
        .await
        .expect("delete board");

    let trashed_ws = seed_extra_trashed_workspace(test, org_id, &scoped, owner, trash_ws).await;
    let seed = RetentionSeed {
        org_id: org_id.to_owned(),
        live_board: live_board_id,
        orphan_file,
        trashed_board,
        trashed_block,
        trashed_ws,
    };
    stamp_seed_at(test, &seed, T0).await;
    seed
}

async fn run_due_purges(test: &TestStore, now: i64, fallback_days: i64) {
    let fallback_ms = fallback_days * DAY_MS;
    test.system()
        .purge_trash_due(now, fallback_ms)
        .await
        .expect("purge trash due");
    for (org_id, ws_id) in test
        .system()
        .workspaces_to_purge_due(now, fallback_ms)
        .await
        .expect("workspaces to purge due")
    {
        test.for_org(&org_id)
            .expect("org")
            .purge_workspace_due(&ws_id, now, fallback_ms)
            .await
            .expect("purge workspace due");
    }
    test.system()
        .collect_unreferenced_files_due(now, fallback_ms)
        .await
        .expect("collect unreferenced due");
}

async fn assert_seed(test: &TestStore, seed: &RetentionSeed, want: ExpectedState, label: &str) {
    let kept = matches!(want, ExpectedState::Kept);
    let scoped = test.for_org(&seed.org_id).expect("org");
    assert_eq!(
        scoped
            .get_deleted_container(&seed.trashed_board)
            .await
            .is_ok(),
        kept,
        "{label}: board"
    );
    assert_eq!(
        scoped.get_deleted_block(&seed.trashed_block).await.is_ok(),
        kept,
        "{label}: block"
    );
    assert_eq!(
        scoped
            .get_file_record(&seed.live_board, "orphan.txt")
            .await
            .is_ok(),
        kept,
        "{label}: file"
    );
    if let Some(ws_id) = &seed.trashed_ws {
        let exists = test
            .system()
            .workspaces_to_purge(i64::MAX)
            .await
            .expect("list trashed ws")
            .iter()
            .any(|(_, id)| id == ws_id);
        assert_eq!(exists, kept, "{label}: workspace");
    }
}

async fn grant_retention_org(
    test: &TestStore,
    op: &str,
    org_id: &str,
    tier: Tier,
    days: Option<u32>,
) -> i64 {
    let req = EntitlementGrantRequest {
        tier: Some(tier),
        overrides: EntitlementOverrides {
            trash_retention_days: days,
            ..EntitlementOverrides::default()
        },
        reason: format!("set {tier}"),
        ..EntitlementGrantRequest::default()
    }
    .checked()
    .expect("valid grant");
    let a = audit(op, org_id, &req.reason);
    let outcome = test
        .for_org(org_id)
        .expect("org")
        .grant_plan(&PlanGrant {
            grant: &req,
            granted_by: Some(op),
            audit: &a,
        })
        .await
        .expect("grant");
    let PlanGrantOutcome::Granted(plan) = outcome else {
        panic!("expected Granted, got {outcome:?}");
    };
    plan.granted_at
}

/// Under `entitlements = on`, trash and unreferenced-file cleanup enforce each org's
/// resolved `trash_retention_days`; switching `on -> off` grants a full server-default
/// grace window before purging items previously held indefinitely.
#[tokio::test]
async fn per_org_trash_retention_enforces_tier_overrides_personal_and_indefinite() {
    use ExpectedState::{Kept, Purged};
    use TrashWorkspace::{Include, Omit};

    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let unset = test.scoped(Tenant::Unset);
    let op = common::user(&test, "retention_op").await;

    let (edu_org, edu_ws) = common::organization(&unset, "edu-org").await;
    let (ent_org, ent_ws) = common::organization(&unset, "ent-org").await;
    let (ent_ov_org, ent_ov_ws) = common::organization(&unset, "ent-ov-org").await;
    let (own_space, own_ws) = common::in_own_space(&test, &op).await;

    grant_retention_org(&test, &op, &edu_org, Tier::Edu, None).await;
    grant_retention_org(&test, &op, &ent_org, Tier::Enterprise, None).await;
    grant_retention_org(&test, &op, &ent_ov_org, Tier::Enterprise, Some(30)).await;

    let edu_a = common::user(&test.for_org(&edu_org).expect("edu"), "edu_a").await;
    let ent_a = common::user(&test.for_org(&ent_org).expect("ent"), "ent_a").await;
    let ov_a = common::user(&test.for_org(&ent_ov_org).expect("ov"), "ov_a").await;

    let free = seed_trash(&test, &test.org_id, &test.workspace_id, &op, Include).await;
    let edu = seed_trash(&test, &edu_org, &edu_ws, &edu_a, Include).await;
    let ent = seed_trash(&test, &ent_org, &ent_ws, &ent_a, Include).await;
    let ov = seed_trash(&test, &ent_ov_org, &ent_ov_ws, &ov_a, Include).await;
    let own_org = own_space.tenant().org_id().expect("own org id");
    let own = seed_trash(&test, &own_org, &own_ws, &op, Omit).await;

    // At T0 + 8d: FREE (7d) and Personal (7d) are purged; EDU (14d) & ENTERPRISE stay.
    run_due_purges(&test, T0 + 8 * DAY_MS, 30).await;
    assert_seed(&test, &free, Purged, "FREE 8d").await;
    assert_seed(&test, &own, Purged, "Personal 8d").await;
    assert_seed(&test, &edu, Kept, "EDU 8d").await;
    assert_seed(&test, &ent, Kept, "ENT 8d").await;
    assert_seed(&test, &ov, Kept, "ENT(30d) 8d").await;

    // At T0 + 400d: EDU (14d) & ENTERPRISE(30d) are purged; ENTERPRISE (NULL) stays.
    run_due_purges(&test, T0 + 400 * DAY_MS, 30).await;
    assert_seed(&test, &edu, Purged, "EDU 400d").await;
    assert_seed(&test, &ov, Purged, "ENT(30d) 400d").await;
    assert_seed(&test, &ent, Kept, "ENT indefinite 400d").await;

    // Switching On -> Off at T0 + 400d keeps ent for a 30d grace window, then purges at +431d.
    test.set_entitlement_mode(EntitlementMode::Off);
    run_due_purges(&test, T0 + 400 * DAY_MS, 30).await;
    assert_seed(&test, &ent, Kept, "On->Off grace 400d").await;
    run_due_purges(&test, T0 + 431 * DAY_MS, 30).await;
    assert_seed(&test, &ent, Purged, "On->Off after grace").await;

    test.teardown().await;
}

/// Switching `off -> on` grants a non-retroactive grace window equal to each org's/personal
/// space's resolved `trash_retention_days` so 15-day-old items survive the switch.
#[tokio::test]
async fn entitlement_mode_off_to_on_grants_non_retroactive_grace_window() {
    use ExpectedState::{Kept, Purged};
    use TrashWorkspace::{Include, Omit};

    let test = common::setup().await;
    let op = common::user(&test, "switch_op").await;
    let (own_space, own_ws) = common::in_own_space(&test, &op).await;
    let own_org = own_space.tenant().org_id().expect("own org id");

    let free = seed_trash(&test, &test.org_id, &test.workspace_id, &op, Include).await;
    let own = seed_trash(&test, &own_org, &own_ws, &op, Omit).await;

    // Observe `off` at T0 + 15d (items are 15d old < 30d server default -> kept).
    let t_switch = T0 + 15 * DAY_MS;
    run_due_purges(&test, t_switch, 30).await;
    assert_seed(&test, &free, Kept, "FREE off 15d").await;
    assert_seed(&test, &own, Kept, "Personal off 15d").await;

    // Switch Off -> On at T_switch: items >7d old must still be KEPT during the 7d grace window.
    test.set_entitlement_mode(EntitlementMode::On);
    run_due_purges(&test, t_switch, 30).await;
    assert_seed(&test, &free, Kept, "FREE Off->On").await;
    assert_seed(&test, &own, Kept, "Personal Off->On").await;

    // After 8d (past 7d grace), both FREE and personal items are purged.
    run_due_purges(&test, t_switch + 8 * DAY_MS, 30).await;
    assert_seed(&test, &free, Purged, "FREE switch+8d").await;
    assert_seed(&test, &own, Purged, "Personal switch+8d").await;

    test.teardown().await;
}

/// Downgrading from ENTERPRISE (`NULL`) or `TEAM_PRO` (`365d`) to FREE (`7d`) stamps
/// `retention_lowered_at` so 100-day-old trash survives until 7 days after the downgrade.
#[tokio::test]
async fn plan_downgrade_grants_non_retroactive_trash_retention_grace_window() {
    use ExpectedState::{Kept, Purged};
    use TrashWorkspace::Include;

    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let unset = test.scoped(Tenant::Unset);
    let op = common::user(&test, "downgrade_op").await;

    let (ent_org, ent_ws) = common::organization(&unset, "dg-ent").await;
    let (tp_org, tp_ws) = common::organization(&unset, "dg-tp").await;
    grant_retention_org(&test, &op, &ent_org, Tier::Enterprise, None).await;
    grant_retention_org(&test, &op, &tp_org, Tier::TeamPro, None).await;
    let ent_a = common::user(&test.for_org(&ent_org).expect("ent"), "dg_ea").await;
    let tp_a = common::user(&test.for_org(&tp_org).expect("tp"), "dg_ta").await;

    let ent = seed_trash(&test, &ent_org, &ent_ws, &ent_a, Include).await;
    let tp = seed_trash(&test, &tp_org, &tp_ws, &tp_a, Include).await;

    // Downgrade both orgs to FREE (7d) and stamp their trashed items 100d before downgrade.
    let t1 = grant_retention_org(&test, &op, &ent_org, Tier::Free, None).await;
    let t2 = grant_retention_org(&test, &op, &tp_org, Tier::Free, None).await;
    let t_dg = t1.max(t2);
    stamp_seed_at(&test, &ent, t_dg - 100 * DAY_MS).await;
    stamp_seed_at(&test, &tp, t_dg - 100 * DAY_MS).await;

    // Immediately after downgrade (and at +6d): 100d-old items stay protected by the 7d grace.
    run_due_purges(&test, t_dg, 30).await;
    assert_seed(&test, &ent, Kept, "ENT->FREE 0d").await;
    assert_seed(&test, &tp, Kept, "TP->FREE 0d").await;
    run_due_purges(&test, t_dg + 6 * DAY_MS, 30).await;
    assert_seed(&test, &ent, Kept, "ENT->FREE +6d").await;
    assert_seed(&test, &tp, Kept, "TP->FREE +6d").await;

    // At T_downgrade + 8d: grace elapsed -> both are purged.
    run_due_purges(&test, t_dg + 8 * DAY_MS, 30).await;
    assert_seed(&test, &ent, Purged, "ENT->FREE +8d").await;
    assert_seed(&test, &tp, Purged, "TP->FREE +8d").await;

    test.teardown().await;
}
