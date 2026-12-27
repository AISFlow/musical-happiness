//! Store integration tests for the 6-tier entitlement model: seeded catalog, exact
//! binary-unit flat & per-seat pool scaling, Auto-Snap Pricing Invariant, DB CHECK
//! constraints, 1-seat capability preservation, personal space isolation, downgrade
//! non-eviction safety, statutory mail exemption across all 6 tiers & billing modes,
//! per-seat product daily stats utilization, and per-organization `trash_retention_days`
//! purge enforcement.

use fvoci_model::product_stats::{ProductStatBucket, ProductStatMetric, UtcDay};
use fvoci_model::{
    BillingMode, BlockType, Capability, Container, EntitlementGrantRequest, EntitlementMode,
    EntitlementOverrides, Entitlements, EntitlementsView, FileRecord, InvalidBillingSelection,
    Limit, MailKind, OperatorAuditChannel, OperatorAuditOutcome, OrgRole, PerSeatScaling, Tier,
    Workspace, new_id,
};
use fvoci_store::testing::time_sql;
use fvoci_store::{
    MailPayload, NewMail, NewOperatorAudit, OrgPlan, OverPlan, PlanGrant, PlanGrantOutcome, Store,
    StoreError, Tenant, WorkspaceTrashing,
};

use crate::calls::run;
use crate::common::{self, TestStore};
use crate::rows::new_block;

use Fate::{Kept, Purged};

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;
const TIB: u64 = 1024 * GIB;
const T0: i64 = 1_800_000_000_000;
const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

/// The plan of the tier, billed as it is by default.
fn to(tier: Tier) -> EntitlementGrantRequest {
    EntitlementGrantRequest {
        tier: Some(tier),
        reason: format!("to {tier}"),
        ..EntitlementGrantRequest::default()
    }
}

/// The plan of the tier, billed flat (`None`) or for so many seats.
fn billed(tier: Tier, seats: Option<u32>) -> EntitlementGrantRequest {
    let mode = seats.map_or(BillingMode::Flat, |_| BillingMode::PerSeat);
    EntitlementGrantRequest {
        billing_mode: Some(mode),
        licensed_seats: seats,
        ..to(tier)
    }
}

/// An operator who grants plans.
struct Plans {
    test: TestStore,
    op: String,
}

impl std::ops::Deref for Plans {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Plans {
    async fn start(mode: EntitlementMode) -> Self {
        let test = common::setup().await;
        test.set_entitlement_mode(mode);
        let op = common::user(&test, "op").await;
        Self { test, op }
    }

    async fn ask(&self, org_id: &str, request: EntitlementGrantRequest) -> PlanGrantOutcome {
        let grant = request.checked().expect("valid request");
        let audit = NewOperatorAudit {
            actor_user_id: Some(&self.op),
            actor_channel: OperatorAuditChannel::WebAdmin,
            client_ip: "",
            user_agent: "",
            action: "grant_entitlements",
            subject_user_id: None,
            target_org_id: Some(org_id),
            reason: &grant.reason,
            outcome: OperatorAuditOutcome::Succeeded,
            detail: serde_json::json!({}).into(),
            created_at: T0,
        };
        let grant = PlanGrant {
            grant: &grant,
            granted_by: Some(&self.op),
            audit: &audit,
        };
        let store = self.for_org(org_id).expect("an organization");
        store.grant_plan(&grant).await.expect("asked")
    }

    async fn grant_to(&self, org_id: &str, request: EntitlementGrantRequest) -> OrgPlan {
        match self.ask(org_id, request).await {
            PlanGrantOutcome::Granted(plan) => *plan,
            other => panic!("expected Granted, got {other:?}"),
        }
    }

    async fn grant(&self, request: EntitlementGrantRequest) -> OrgPlan {
        self.grant_to(&self.org_id, request).await
    }
}

/// The capabilities that are switched on, as the API names them, sorted.
fn switched_on(values: Entitlements) -> Vec<String> {
    let view = serde_json::to_value(EntitlementsView::from(values)).expect("json");
    let named = view.as_object().expect("an object").iter();
    let on = named.filter(|(_, value)| value.as_bool() == Some(true));
    let mut on: Vec<String> = on.map(|(name, _)| name.clone()).collect();
    on.sort();
    on
}

/// What a tier has of what is counted: members, bytes of storage and of a file, messages
/// and forms a month, tokens of a member, webhooks, and days in the trash; `None` for no
/// limit.
type Counted = [Option<u64>; 8];

fn counted(values: &Entitlements) -> Counted {
    [
        values.max_members.get(),
        values.max_storage_bytes.get(),
        values.max_file_bytes.get(),
        values.workspace_mail_per_month.get(),
        values.form_submissions_per_month.get(),
        values.max_api_tokens_per_member.get(),
        values.max_org_webhooks.get(),
        values.trash_retention_days.map(u64::from),
    ]
}

const FREE: Counted = [
    Some(3),
    Some(2 * GIB),
    Some(50 * MIB),
    Some(300),
    Some(200),
    Some(1),
    Some(0),
    Some(7),
];
const EDU: Counted = [
    Some(5),
    Some(10 * GIB),
    Some(250 * MIB),
    Some(1_000),
    Some(1_000),
    Some(2),
    Some(0),
    Some(14),
];

/// A paid tier: storage, mail and forms alike, webhooks and days in the trash.
const fn paid(
    storage: u64,
    monthly: Option<u64>,
    webhooks: Option<u64>,
    days: Option<u64>,
) -> Counted {
    let file = Some(5 * GIB);
    [
        None,
        Some(storage),
        file,
        monthly,
        monthly,
        None,
        webhooks,
        days,
    ]
}

/// What a seat adds, up to where the flat price is as low: the seats of that, and a
/// seat's storage in GiB and messages (as many forms).
const fn seats(break_even_seats: u32, storage: u64, monthly: u64) -> PerSeatScaling {
    PerSeatScaling {
        break_even_seats,
        storage_bytes: storage * GIB,
        mail_per_month: monthly,
        forms_per_month: monthly,
    }
}

/// Verifies the seeded rows of all six tiers in `entitlement_tiers`, every number and every
/// capability of each, plus personal space isolation.
#[tokio::test]
async fn seeded_tiers_match_exact_pools_and_capabilities_and_personal_isolation_holds() {
    const EVERYDAY: &str = "canIngestDoiArxiv canUseByokEmbeddings canUseFsrs canUseHwpRag";
    const PAID: &str = "canEditHwpStudio canHideFormBadge canUseHostedEmbeddings";
    const TEAMS: &str = "canUseBoardAutomations canUseOrgWebhooks";
    const SEALED: &str = "canExportAuditLog canSealRevisions";
    const ENTERPRISE: &str = "canEnforcePrivateEmbeddings canManageEnterprisePolicies";
    let plans = Plans::start(EntitlementMode::Off).await;
    let rows = plans.entitlement_tiers().await.expect("tiers");
    let tiers: Vec<Tier> = rows.iter().map(|row| row.tier).collect();
    assert_eq!(tiers, Tier::ALL);
    let (ten, twenty, fifty) = (Some(10_000), Some(20_000), Some(50_000));
    for (tier, values, per_seat, on) in [
        (Tier::Free, FREE, None, &[][..]),
        (Tier::Edu, EDU, None, &[EVERYDAY]),
        (
            Tier::EduPro,
            paid(300 * GIB, ten, Some(0), Some(180)),
            Some(seats(7, 40, 1_500)),
            &[EVERYDAY, PAID, SEALED],
        ),
        (
            Tier::Team,
            paid(500 * GIB, twenty, None, Some(90)),
            Some(seats(5, 50, 2_500)),
            &[EVERYDAY, PAID, TEAMS],
        ),
        (
            Tier::TeamPro,
            paid(TIB, fifty, None, Some(365)),
            Some(seats(6, 120, 6_000)),
            &[EVERYDAY, PAID, TEAMS, SEALED, "canRequireSso"],
        ),
        (
            Tier::Enterprise,
            paid(3 * TIB, None, None, None),
            None,
            &[EVERYDAY, PAID, TEAMS, SEALED, "canRequireSso", ENTERPRISE],
        ),
    ] {
        let row = rows.iter().find(|row| row.tier == tier).expect("a row");
        assert_eq!(counted(&row.values), values, "{tier}");
        assert_eq!(row.per_seat, per_seat, "{tier}");
        let mut on: Vec<&str> = on.iter().flat_map(|names| names.split(' ')).collect();
        on.sort_unstable();
        assert_eq!(switched_on(row.values), on, "{tier}");
    }

    let (own_space, _) = common::in_own_space(&plans, &plans.op).await;
    let own = own_space.org_plan().await.expect("own plan");
    let own = own.resolve(EntitlementMode::On);
    // Its storage, files and trash are the free tier's; nothing else of it is counted.
    let [_, storage, file, _, _, _, _, days] = FREE;
    let bounded = [None, storage, file, None, None, None, None, days];
    assert_eq!(counted(&own), bounded, "one's own space");
    for not_theirs in [
        "canUseHostedEmbeddings",
        "canRequireSso",
        "canUseOrgWebhooks",
        "canManageEnterprisePolicies",
    ] {
        let on = switched_on(own);
        assert!(!on.iter().any(|name| name == not_theirs), "{on:?}");
    }
}

/// Verifies per-seat pool scaling formulas, 1-seat full capability preservation, Auto-Snap
/// at break-even, and DB CHECK rejection of invalid billing combinations.
#[tokio::test]
async fn per_seat_scaling_auto_snap_and_db_checks_hold() {
    let plans = Plans::start(EntitlementMode::Off).await;
    for (tier, most, per_seat, flat) in [
        (Tier::EduPro, 6, (40 * GIB, 1_500), (300 * GIB, 10_000)),
        (Tier::Team, 4, (50 * GIB, 2_500), (500 * GIB, 20_000)),
        (Tier::TeamPro, 5, (120 * GIB, 6_000), (TIB, 50_000)),
    ] {
        // At break-even the seats snap to the flat price, which has no cap of members.
        for (seats, stored) in [(1, Some(1)), (most, Some(most)), (most + 1, None)] {
            let what = format!("{tier} for {seats} seats");
            let plan = plans.grant(billed(tier, Some(seats))).await;
            let mode = stored.map_or(BillingMode::Flat, |_| BillingMode::PerSeat);
            let billing = (plan.tier, plan.billing_mode, plan.licensed_seats);
            assert_eq!(billing, (tier, mode, stored), "{what}");
            let resolved = plan.resolve(EntitlementMode::On);
            let members = Limit::of(stored.map(u64::from));
            assert_eq!(resolved.max_members, members, "{what}");
            let scaled = |step: u64, flat: u64| {
                let scaled = stored.map_or(flat, |seats| (u64::from(seats) * step).min(flat));
                Limit::AtMost(scaled)
            };
            let storage = scaled(per_seat.0, flat.0);
            assert_eq!(resolved.max_storage_bytes, storage, "{what}");
            let monthly = scaled(per_seat.1, flat.1);
            assert_eq!(resolved.workspace_mail_per_month, monthly, "{what}");
            assert_eq!(resolved.form_submissions_per_month, monthly, "{what}");
            let of_tier = switched_on(plan.tier_values);
            assert_eq!(switched_on(resolved), of_tier, "{what}: every capability");
        }
    }

    plans.grant(to(Tier::Free)).await;
    // Requesting per_seat with omitted tier on a FREE org is rejected with InvalidBilling.
    let request = EntitlementGrantRequest {
        tier: None,
        ..billed(Tier::Free, Some(2))
    };
    let unsupported = InvalidBillingSelection::UnsupportedTier(Tier::Free);
    let refused = plans.ask(&plans.org_id, request).await;
    assert_eq!(refused, PlanGrantOutcome::InvalidBilling(unsupported));

    let org_id = &plans.org_id;
    for (tier, billing_mode, seats) in [
        ("free", "per_seat", "2"),
        ("edu", "per_seat", "2"),
        ("enterprise", "per_seat", "2"),
        ("team", "flat", "3"),
        ("team", "per_seat", "NULL"),
        ("team", "per_seat", "0"),
    ] {
        let change = format!(
            "UPDATE org_entitlements SET tier = '{tier}', billing_mode = '{billing_mode}', \
             licensed_seats = {seats} WHERE org_id = '{org_id}'"
        );
        let answer = plans.system().execute_unchecked(&change).await;
        assert!(answer.is_err(), "CHECK must reject: {change}");
    }
}

/// Downgrading an org below headcount evicts zero members while direct `add_organization_member`
/// refuses new additions with `max_members`.
#[tokio::test]
async fn downgrade_below_headcount_preserves_members_and_blocks_direct_add() {
    let plans = Plans::start(EntitlementMode::On).await;
    plans.grant(billed(Tier::Team, None)).await;
    let mut members = vec![plans.op.clone()];
    for index in 1..8 {
        members.push(common::user(&plans, &format!("team_member_{index}")).await);
    }
    // Downgrade to TEAM per_seat(3): all 8 existing members stay intact!
    plans.grant(billed(Tier::Team, Some(3))).await;
    assert_eq!(members.len(), 8);
    for user_id in &members {
        let is_member = plans.is_organization_member(user_id).await;
        assert!(is_member.expect("asked"), "{user_id} stays");
    }
    // Direct member add refuses a 9th member with `MaxMembers`.
    let ninth = common::user(&plans.scoped(Tenant::Unset), "ninth_direct").await;
    let refused = plans.add_organization_member(&ninth, OrgRole::Member).await;
    let over = OverPlan::Limit(Capability::MaxMembers);
    assert!(
        matches!(&refused, Err(StoreError::OverPlan(refused)) if refused == &over),
        "{refused:?}"
    );
}

/// `StatutoryOrSecurity` mail remains exempt across all 6 tiers and both billing modes even
/// when `workspace_mail_per_month` is overridden to 0.
#[tokio::test]
async fn statutory_mail_stays_exempt_across_all_6_tiers_and_billing_modes() {
    let plans = Plans::start(EntitlementMode::On).await;
    let payload = MailPayload::new("{}".to_owned());
    let org_id = Some(plans.org_id.as_str());
    for (tier, seats) in [
        (Tier::Free, None),
        (Tier::Edu, None),
        (Tier::EduPro, Some(1)),
        (Tier::EduPro, None),
        (Tier::Team, Some(1)),
        (Tier::Team, None),
        (Tier::TeamPro, Some(1)),
        (Tier::TeamPro, None),
        (Tier::Enterprise, None),
    ] {
        let no_mail = EntitlementGrantRequest {
            overrides: EntitlementOverrides {
                workspace_mail_per_month: Some(0),
                ..EntitlementOverrides::default()
            },
            ..billed(tier, seats)
        };
        plans.grant(no_mail).await;
        for (kind, user_id, org_id, held) in [
            (MailKind::Invitation, None, org_id, true),
            (MailKind::PasswordReset, Some(&*plans.op), None, false),
            (MailKind::EmailVerification, Some(&plans.op), None, false),
            (MailKind::EduVerification, Some(&plans.op), org_id, false),
            (MailKind::FormQuota, Some(&plans.op), org_id, false),
        ] {
            let mail = NewMail {
                id: &new_id(),
                kind,
                recipient: "a@example.com",
                user_id,
                org_id,
                payload: &payload,
                now: T0,
            };
            let queued = plans.queue_mail(&[mail]).await.expect("queued");
            let expected: &[MailKind] = if held { &[kind] } else { &[] };
            assert_eq!(queued, expected, "{tier} for {seats:?} seats: {kind:?}");
        }
    }
}

/// Stores a board of the workspace.
async fn board(store: &Store, workspace_id: &str, owner: &str) -> String {
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        title: "Files".to_owned(),
        ..Container::default()
    };
    let stored = store.insert_container(&mut board, owner).await;
    stored.expect("the board is stored");
    board.id
}

/// Stores a file of the board that nothing shows.
async fn file(store: &Store, board_id: &str, name: &str, size: u64) -> String {
    let org_id = store.tenant().org_id().expect("an organization");
    let record = FileRecord {
        id: new_id(),
        container_id: board_id.to_owned(),
        stored_name: name.to_owned(),
        path: format!("{org_id}/{name}"),
        name: name.to_owned(),
        extension: ".bin".to_owned(),
        size: i64::try_from(size).expect("fits i64"),
        created_at: T0,
        ..FileRecord::default()
    };
    let saved = store.save_file_record(&record).await;
    saved.expect("the file is stored");
    record.id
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
    for index in 0..4 {
        orgs.push(common::organization(&unset, &format!("tp-{index}")).await);
    }
    let one_seat = "UPDATE org_entitlements SET tier = 'team_pro', billing_mode = 'per_seat', \
                    licensed_seats = 1";
    for (org_id, workspace) in &orgs {
        let of_it = format!("{one_seat} WHERE org_id = '{org_id}'");
        assert_eq!(run(&test.system(), of_it).await, 1);
        let store = test.for_org(org_id).expect("org");
        let owner = common::user(&store, &format!("u{}", &new_id()[24..])).await;
        let board = board(&store, workspace, &owner).await;
        file(&store, &board, "big.bin", 100 * GIB).await;
    }

    let computed = test.compute_product_daily_stats(day, 5 * TIB).await;
    computed.expect("compute stats");
    let rows = test.product_daily_stats(day).await.expect("list");
    for (metric, bucket) in [
        (ProductStatMetric::OrgsByTier, ProductStatBucket::TeamPro),
        (
            ProductStatMetric::StorageUtilization,
            ProductStatBucket::Pct75To90,
        ),
    ] {
        let mut of_metric = rows.iter().filter(|row| row.metric == metric);
        let row = of_metric.find(|row| row.bucket == bucket);
        assert_eq!(row.expect("the bucket").count, Some(5), "{rows:?}");
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Fate {
    Kept,
    Purged,
}

/// What lies in the trash of an organization, or is shown by nothing: a board, a card, a
/// file, and a workspace but in somebody's own space.
struct Trash {
    store: Store,
    system: Store,
    live_board: String,
    file: String,
    board: String,
    card: String,
    workspace: Option<String>,
}

impl Trash {
    /// Stamps everything as put there at the time.
    async fn stamp(&self, at: i64) {
        let at = time_sql(at);
        for (table, column, id) in [
            ("deleted_containers", "deleted_at", Some(&self.board)),
            ("deleted_blocks", "deleted_at", Some(&self.card)),
            ("files", "unreferenced_at", Some(&self.file)),
            ("workspaces", "deleted_at", self.workspace.as_ref()),
        ] {
            if let Some(id) = id {
                let stamp = format!("UPDATE {table} SET {column} = {at} WHERE id = '{id}'");
                assert_eq!(run(&self.system, stamp).await, 1, "{table}");
            }
        }
    }

    /// Asserts that everything is there still, or that all of it is gone.
    async fn is(&self, fate: Fate, what: &str) {
        let kept = fate == Fate::Kept;
        let board = self.store.get_deleted_container(&self.board).await;
        assert_eq!(board.is_ok(), kept, "{what}: board");
        let card = self.store.get_deleted_block(&self.card).await;
        assert_eq!(card.is_ok(), kept, "{what}: block");
        let file = self.store.get_file_record(&self.live_board, "orphan.txt");
        assert_eq!(file.await.is_ok(), kept, "{what}: file");
        if let Some(workspace) = &self.workspace {
            let trashed = self.system.workspaces_to_purge(i64::MAX).await;
            let mut trashed = trashed.expect("listed").into_iter();
            let is_there = trashed.any(|(_, id)| &id == workspace);
            assert_eq!(is_there, kept, "{what}: workspace");
        }
    }
}

impl Plans {
    /// Fills the trash of the organization at [`T0`], with a workspace if it is shared.
    async fn fill_trash(&self, store: Store, workspace: &str, owner: &str) -> Trash {
        let live_board = board(&store, workspace, owner).await;
        let mut card = [new_block(&live_board, "", BlockType::Card)];
        common::insert_blocks(&store, &mut card, owner).await;
        common::delete_blocks(&store, &card, owner).await;
        let file = file(&store, &live_board, "orphan.txt", 128).await;
        let trashed = board(&store, workspace, owner).await;
        let deleted = store.delete_container(&trashed, owner).await;
        deleted.expect("the board is deleted");
        let org_id = store.tenant().org_id().expect("an organization");
        let promote = format!(
            "UPDATE organization_members SET role = 'admin' WHERE org_id = '{org_id}' \
             AND user_id = '{owner}'"
        );
        let plan = store.org_plan().await.expect("a plan");
        let doomed = if plan.kind == fvoci_model::OrgKind::Personal {
            None
        } else {
            run(&self.system(), promote).await;
            let doomed = Workspace {
                id: new_id(),
                title: "Doomed WS".to_owned(),
                ..Workspace::default()
            };
            let created = store.create_workspace(&doomed).await;
            created.expect("another workspace");
            let trashing = store.trash_workspace(&doomed.id, owner).await;
            let trashing = trashing.expect("asked");
            assert_eq!(trashing, WorkspaceTrashing::Done, "into the trash");
            Some(doomed.id)
        };
        let [card] = card;
        let trash = Trash {
            store,
            system: self.system(),
            live_board,
            file,
            board: trashed,
            card: card.id,
            workspace: doomed,
        };
        trash.stamp(T0).await;
        trash
    }

    /// The trash of the test's organization, and of the operator's own space.
    async fn shared_and_own(&self) -> [Trash; 2] {
        let shared = self.store.clone();
        let shared = self.fill_trash(shared, &self.workspace_id, &self.op).await;
        let (own, workspace) = common::in_own_space(self, &self.op).await;
        [shared, self.fill_trash(own, &workspace, &self.op).await]
    }

    /// The trash of a new organization of the tier, whose days in the trash are its own if
    /// it is given some.
    async fn trash_of(&self, name: &str, tier: Tier, days: Option<u32>) -> Trash {
        let unset = self.scoped(Tenant::Unset);
        let (org_id, workspace) = common::organization(&unset, name).await;
        let request = EntitlementGrantRequest {
            overrides: EntitlementOverrides {
                trash_retention_days: days,
                ..EntitlementOverrides::default()
            },
            ..to(tier)
        };
        self.grant_to(&org_id, request).await;
        let store = self.for_org(&org_id).expect("an organization");
        let owner = common::user(&store, name).await;
        self.fill_trash(store, &workspace, &owner).await
    }

    /// Purges what is due at the time; a server without plans keeps the trash 30 days.
    async fn purge(&self, now: i64) {
        let fallback = 30 * DAY_MS;
        let system = self.system();
        let purged = system.purge_trash_due(now, fallback).await;
        purged.expect("the trash is purged");
        let due = system.workspaces_to_purge_due(now, fallback).await;
        for (org_id, workspace) in due.expect("the workspaces that are due") {
            let store = self.for_org(&org_id).expect("an organization");
            let purged = store.purge_workspace_due(&workspace, now, fallback).await;
            purged.expect("the workspace is purged");
        }
        let collected = system.collect_unreferenced_files_due(now, fallback).await;
        collected.expect("the files are collected");
    }
}

/// Under `entitlements = on`, trash and unreferenced-file cleanup enforce each org's
/// resolved `trash_retention_days`; switching `on -> off` grants a full server-default
/// grace window before purging items previously held indefinitely.
#[tokio::test]
async fn per_org_trash_retention_enforces_tier_overrides_personal_and_indefinite() {
    let plans = Plans::start(EntitlementMode::On).await;
    let [free, own] = plans.shared_and_own().await;
    let edu = plans.trash_of("edu-org", Tier::Edu, None).await;
    let ent = plans.trash_of("ent-org", Tier::Enterprise, None).await;
    let ent_30 = plans.trash_of("ent-ov-org", Tier::Enterprise, Some(30));
    let ent_30 = ent_30.await;

    // At T0 + 8d: FREE (7d) and Personal (7d) are purged; EDU (14d) & ENTERPRISE stay.
    plans.purge(T0 + 8 * DAY_MS).await;
    free.is(Purged, "FREE 8d").await;
    own.is(Purged, "Personal 8d").await;
    edu.is(Kept, "EDU 8d").await;
    ent.is(Kept, "ENT 8d").await;
    ent_30.is(Kept, "ENT(30d) 8d").await;

    // At T0 + 400d: EDU (14d) & ENTERPRISE(30d) are purged; ENTERPRISE (NULL) stays.
    plans.purge(T0 + 400 * DAY_MS).await;
    edu.is(Purged, "EDU 400d").await;
    ent_30.is(Purged, "ENT(30d) 400d").await;
    ent.is(Kept, "ENT indefinite 400d").await;

    // Switching On -> Off at T0 + 400d keeps ent for a 30d grace window, then purges at +431d.
    plans.set_entitlement_mode(EntitlementMode::Off);
    plans.purge(T0 + 400 * DAY_MS).await;
    ent.is(Kept, "On->Off grace 400d").await;
    plans.purge(T0 + 431 * DAY_MS).await;
    ent.is(Purged, "On->Off after grace").await;
}

/// Switching `off -> on` grants a non-retroactive grace window equal to each org's/personal
/// space's resolved `trash_retention_days` so 15-day-old items survive the switch.
#[tokio::test]
async fn entitlement_mode_off_to_on_grants_non_retroactive_grace_window() {
    let plans = Plans::start(EntitlementMode::Off).await;
    let both = plans.shared_and_own().await;
    let switched = T0 + 15 * DAY_MS;
    for (mode, now, fate, what) in [
        // Observe `off` at T0 + 15d (items are 15d old < 30d server default -> kept).
        (EntitlementMode::Off, switched, Kept, "off 15d"),
        // Items >7d old must still be KEPT during the 7d grace window of the switch.
        (EntitlementMode::On, switched, Kept, "Off->On"),
        // After 8d (past 7d grace), both FREE and personal items are purged.
        (EntitlementMode::On, switched + 8 * DAY_MS, Purged, "+8d"),
    ] {
        plans.set_entitlement_mode(mode);
        plans.purge(now).await;
        for (trash, whose) in both.iter().zip(["FREE", "Personal"]) {
            trash.is(fate, &format!("{whose} {what}")).await;
        }
    }
}

/// Downgrading from ENTERPRISE (`NULL`) or `TEAM_PRO` (`365d`) to FREE (`7d`) stamps
/// `retention_lowered_at` so 100-day-old trash survives until 7 days after the downgrade.
#[tokio::test]
async fn plan_downgrade_grants_non_retroactive_trash_retention_grace_window() {
    let plans = Plans::start(EntitlementMode::On).await;
    let both = [
        plans.trash_of("dg-ent", Tier::Enterprise, None).await,
        plans.trash_of("dg-tp", Tier::TeamPro, None).await,
    ];
    // Downgrade both orgs to FREE (7d) and stamp their trashed items 100d before downgrade.
    let mut lowered = 0;
    for trash in &both {
        let org_id = trash.store.tenant().org_id().expect("an organization");
        let plan = plans.grant_to(&org_id, to(Tier::Free)).await;
        lowered = lowered.max(plan.granted_at);
    }
    for trash in &both {
        trash.stamp(lowered - 100 * DAY_MS).await;
    }
    // Immediately after downgrade (and at +6d): 100d-old items stay protected by the 7d grace;
    // at +8d it has elapsed, and both are purged.
    for (days, fate) in [(0, Kept), (6, Kept), (8, Purged)] {
        plans.purge(lowered + days * DAY_MS).await;
        for (trash, tier) in both.iter().zip(["ENT", "TP"]) {
            trash.is(fate, &format!("{tier}->FREE +{days}d")).await;
        }
    }
}
