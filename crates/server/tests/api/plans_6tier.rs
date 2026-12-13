//! API integration tests for the 6-tier entitlement model:
//! - 6 tiers + orthogonal `billingMode` (`flat` | `per_seat`) + Auto-Snap Pricing Invariant
//! - 1-seat paid org capability non-degradation
//! - Unified `max_members` gate (invitation creation, invitation email send, join-acceptance,
//!   OIDC `auto_join`) + Downgrade Safety (non-eviction invariant)
//! - Domain capability gates: `can_use_board_automations`, `can_use_org_webhooks` +
//!   Slack/Discord presets + webhook test, `can_require_sso` (`TEAM_PRO`+ with in-place
//!   single-`IdP` rotation and carry-over), and per-organization `trash_retention_days`.

use fvoci_model::{Container, OrgKind, OrgRole, UserWorkspace};
use serde_json::{Value, json};

use crate::automations::triage;
use crate::board_forms::select;
use crate::common::{
    Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
};
use crate::fake_oidc::{CLIENT_ID, CLIENT_SECRET, FakeProvider, Person};
use crate::fake_smtp::FakeSmtp;
use crate::oidc::{Browser, Outcome, org_of, set_provider, with_key_and_private_addresses};
use crate::plans::{check_plan_limit, grant, on, operator};
use crate::sso::{Passwords, admin_through_provider, require_sso};
use crate::sso_carry_over::{ADA, Visitor, held_page};
use crate::sso_pending::try_pending;
use crate::webhook_sink::with_webhooks;

const GIB: u64 = 1024 * 1024 * 1024;
const TIB: u64 = 1024 * GIB;

async fn setup_board_for_automations(client: &Client) -> Container {
    client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID,
                "visibility": "open",
                "title": "Automation Board",
                "cardProperties": [
                    select("status", &["todo", "doing", "done"]),
                    select("kind", &["bug", "idea"]),
                ],
            }),
        )
        .await
        .created_json()
}

async fn assert_auto_snap_and_usage(op: &Client, org_id: &str) {
    for (tier, seats, flat_storage) in [
        ("edu_pro", 7, 300 * GIB),
        ("team", 5, 500 * GIB),
        ("team_pro", 6, TIB),
    ] {
        let snapped: Value = grant(
            op,
            org_id,
            &json!({
                "tier": tier,
                "billingMode": "per_seat",
                "licensedSeats": seats,
                "reason": format!("snap {tier}"),
            }),
        )
        .await
        .ok_json();
        assert_eq!(snapped["tier"], json!(tier), "snapped tier");
        assert_eq!(snapped["billingMode"], json!("flat"), "{snapped}");
        assert_eq!(snapped["licensedSeats"], Value::Null, "{snapped}");
        assert_eq!(
            snapped["entitlements"]["maxMembers"],
            Value::Null,
            "snapped maxMembers"
        );
        assert_eq!(
            snapped["entitlements"]["maxStorageBytes"],
            json!(flat_storage),
            "snapped flat storage"
        );
    }
    let usage: Value = op.get(&format!("/org/{org_id}/usage")).await.ok_json();
    assert_eq!(usage["tier"], json!("team_pro"), "usage tier");
    assert_eq!(usage["billingMode"], json!("flat"), "usage billingMode");
    assert_eq!(usage["licensedSeats"], Value::Null, "usage seats");
    let tiers = usage["tiers"].as_array().expect("6 tiers");
    assert_eq!(tiers.len(), 6, "6 tier catalog rows");
    assert_eq!(
        tiers[2]["perSeatBreakEvenSeats"],
        json!(7),
        "edu_pro break-even"
    );
    assert_eq!(
        tiers[3]["perSeatBreakEvenSeats"],
        json!(5),
        "team break-even"
    );
    assert_eq!(
        tiers[4]["perSeatBreakEvenSeats"],
        json!(6),
        "team_pro break-even"
    );
}

/// Operator grant Auto-Snap Pricing Invariant, per-seat pool scaling over HTTP, and
/// 400 validation errors for invalid billing combinations.
#[tokio::test]
async fn operator_grants_auto_snap_per_seat_and_expose_6tier_catalog() {
    let ts = Setup::native()
        .configure(|c| {
            on(c);
            c.max_org_storage_bytes = 5 * TIB;
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let op = operator(&ts, &ts.client).await;

    for flat_only in ["free", "edu", "enterprise"] {
        let bad = grant(
            &op,
            &org_id,
            &json!({
                "tier": flat_only,
                "billingMode": "per_seat",
                "licensedSeats": 2,
                "reason": "bad",
            }),
        )
        .await;
        bad.check_bad_request();
        assert_eq!(bad.refused_place().as_deref(), Some("/billingMode"));
    }

    for payload in [
        json!({"tier": "team", "billingMode": "per_seat", "reason": "missing seats"}),
        json!({"tier": "team", "billingMode": "per_seat", "licensedSeats": 0, "reason": "zero seats"}),
        json!({"tier": "team", "billingMode": "flat", "licensedSeats": 3, "reason": "flat with seats"}),
    ] {
        let bad = grant(&op, &org_id, &payload).await;
        bad.check_bad_request();
        assert_eq!(bad.refused_place().as_deref(), Some("/licensedSeats"));
    }

    let team_3: Value = grant(
        &op,
        &org_id,
        &json!({
            "tier": "team",
            "billingMode": "per_seat",
            "licensedSeats": 3,
            "reason": "3 seats",
        }),
    )
    .await
    .ok_json();
    assert_eq!(team_3["tier"], json!("team"));
    assert_eq!(team_3["billingMode"], json!("per_seat"));
    assert_eq!(team_3["licensedSeats"], json!(3));
    assert_eq!(team_3["entitlements"]["maxMembers"], json!(3));
    assert_eq!(team_3["entitlements"]["maxStorageBytes"], json!(150 * GIB));
    assert_eq!(
        team_3["entitlements"]["workspaceMailPerMonth"],
        json!(7_500)
    );
    assert_eq!(
        team_3["entitlements"]["formSubmissionsPerMonth"],
        json!(7_500)
    );
    assert_eq!(team_3["entitlements"]["trashRetentionDays"], json!(90));
    assert_eq!(team_3["tiers"].as_array().expect("tiers").len(), 6);

    // Restating the current tier without `billingMode` preserves `per_seat` billing.
    let same_tier_override: Value = grant(
        &op,
        &org_id,
        &json!({
            "tier": "team",
            "overrides": {"trashRetentionDays": 120},
            "reason": "keep per_seat on same-tier grant",
        }),
    )
    .await
    .ok_json();
    assert_eq!(same_tier_override["tier"], json!("team"));
    assert_eq!(same_tier_override["billingMode"], json!("per_seat"));
    assert_eq!(same_tier_override["licensedSeats"], json!(3));
    assert_eq!(same_tier_override["entitlements"]["maxMembers"], json!(3));
    assert_eq!(
        same_tier_override["entitlements"]["trashRetentionDays"],
        json!(120)
    );

    assert_auto_snap_and_usage(&op, &org_id).await;
    ts.teardown().await;
}

async fn assert_full_org_blocks_all_member_paths(
    ts: &TestServer,
    op: &Client,
    fake: &FakeProvider,
    org_id: &str,
    pre_link: &str,
) {
    let root_ws = format!("/w/{ROOT_WORKSPACE_ID}");
    let new_invite = op
        .post(
            &format!("{root_ws}/invitations"),
            &json!({"role": "member"}),
        )
        .await;
    check_plan_limit(&new_invite, "max_members");

    let send_mail = op
        .post(
            &format!("{root_ws}/invitations/mail"),
            &json!({"token": pre_link, "recipients": ["newbie@example.test"]}),
        )
        .await;
    check_plan_limit(&send_mail, "max_members");

    let join = ts
        .anonymous()
        .post(
            "/invitations/accept",
            &json!({
                "token": pre_link,
                "account": {"username": "ninth", "email": "ninth@sample.com", "password": PASSWORD},
            }),
        )
        .await;
    check_plan_limit(&join, "max_members");

    fake.sign_in_as(Person::new("sub-9th", "ninth-oidc@example.com"));
    assert_eq!(
        Browser::new(ts, fake).sign_in(org_id).await,
        Outcome::Refused("plan-limit".to_owned()),
        "OIDC auto_join refuses 9th member when org is full"
    );
}

async fn join_extra_members(
    ts: &TestServer,
    op: &Client,
    link: &str,
    board_id: &str,
    count: usize,
) -> Vec<Client> {
    ts.client2
        .post("/invitations/accept", &json!({"token": link}))
        .await
        .check_ok();
    let mut clients = vec![op.clone(), ts.client2.clone()];
    for idx in 3..=(2 + count) {
        let username = format!("member{idx}");
        ts.anonymous()
            .post(
                "/invitations/accept",
                &json!({
                    "token": link,
                    "account": {
                        "username": username,
                        "email": format!("member{idx}@sample.com"),
                        "password": PASSWORD,
                    },
                }),
            )
            .await
            .check_ok();
        clients.push(ts.login(&username, PASSWORD).await);
    }
    let members_url = format!("/w/{ROOT_WORKSPACE_ID}/containers/{board_id}/members");
    for client in &clients[1..] {
        let user = client.me().await;
        op.post(
            &members_url,
            &json!({"containerId": board_id, "userId": user.id, "role": "editor"}),
        )
        .await
        .check_ok();
    }
    clients
}

/// Downgrade Safety (P1 Invariant) + Unified `max_members` Gate across invitation creation,
/// invitation email send, join-acceptance, and OIDC `auto_join`.
#[tokio::test]
async fn downgrade_evicts_zero_members_and_gates_invites_mail_and_joins() {
    let smtp = FakeSmtp::start_on(0).await;
    let fake = FakeProvider::start().await;
    let ts = Setup::native()
        .smtp(smtp.settings())
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(|c| {
            on(c);
            with_key_and_private_addresses(c);
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let root_ws = format!("/w/{ROOT_WORKSPACE_ID}");
    let board: Container = ts
        .client
        .post(
            &format!("{root_ws}/boards"),
            &json!({
                "workspaceId": ROOT_WORKSPACE_ID,
                "visibility": "open",
                "minimumRole": "editor",
                "title": "Shared Board",
            }),
        )
        .await
        .created_json();
    let pre_link = ts.member_link().await;
    let op = operator(&ts, &ts.client).await;

    grant(
        &op,
        &org_id,
        &json!({"tier": "team", "billingMode": "flat", "reason": "scale to 8"}),
    )
    .await
    .check_ok();
    let member_clients = join_extra_members(&ts, &op, &pre_link, &board.id, 6).await;
    let usage_before: Value = op.get(&format!("/org/{org_id}/usage")).await.ok_json();
    assert_eq!(usage_before["usage"]["members"], json!(8));

    grant(
        &op,
        &org_id,
        &json!({
            "tier": "team",
            "billingMode": "per_seat",
            "licensedSeats": 3,
            "reason": "downgrade to 3 seats",
        }),
    )
    .await
    .check_ok();

    for (idx, client) in member_clients.iter().enumerate() {
        client
            .get(&format!("{root_ws}/boards/{}/cards", board.id))
            .await
            .check_ok();
        client
            .post(
                &format!("{root_ws}/boards/{}/cards", board.id),
                &json!({"title": format!("Card by member {}", idx + 1)}),
            )
            .await
            .check_created();
    }
    let members_after: Value = op.get(&format!("/org/{org_id}/members")).await.ok_json();
    assert_eq!(
        members_after["members"].as_array().expect("members").len(),
        8,
        "zero members evicted on downgrade"
    );

    assert_full_org_blocks_all_member_paths(&ts, &op, &fake, &org_id, &pre_link).await;

    grant(
        &op,
        &org_id,
        &json!({"tier": "free", "reason": "downgrade to free"}),
    )
    .await
    .check_ok();
    member_clients[7]
        .get(&format!("{root_ws}/boards/{}/cards", board.id))
        .await
        .check_ok();

    grant(
        &op,
        &org_id,
        &json!({"tier": "team", "billingMode": "flat", "reason": "upgrade back"}),
    )
    .await
    .check_ok();
    op.post(
        &format!("/w/{ROOT_WORKSPACE_ID}/invitations"),
        &json!({"role": "member"}),
    )
    .await
    .check_created();

    ts.teardown().await;
    fake.stop();
}

/// Board automations: gated by `can_use_board_automations` (`TEAM`+, including 1-seat
/// `TEAM per_seat(1)`). Downgrading to `FREE`/`EDU_PRO` preserves existing rules, lets admins
/// list/disable/delete them, and refuses creating or re-enabling rules with `403 plan_limit`.
#[tokio::test]
async fn board_automations_gated_by_capability_and_preserved_on_downgrade() {
    let ts = Setup::local_mode()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let op = operator(&ts, &ts.client).await;
    let board = setup_board_for_automations(&op).await;
    let rules_url = format!("{TEST_WS}/boards/{}/automations", board.id);

    // FREE, EDU, and EDU_PRO refuse rule creation with `can_use_board_automations`.
    for tier in ["free", "edu", "edu_pro"] {
        grant(&op, &org_id, &json!({"tier": tier, "reason": "check"}))
            .await
            .check_ok();
        let refused = op.post(&rules_url, &triage()).await;
        check_plan_limit(&refused, "can_use_board_automations");
    }

    // 1-seat TEAM per_seat(1) retains 100% of TEAM capabilities -> creating rule succeeds!
    grant(
        &op,
        &org_id,
        &json!({
            "tier": "team",
            "billingMode": "per_seat",
            "licensedSeats": 1,
            "reason": "1-seat team",
        }),
    )
    .await
    .check_ok();
    let created: Value = op.post(&rules_url, &triage()).await.created_json();
    let rule_id = created["id"].as_str().expect("rule id");
    let item_url = format!("{rules_url}/{rule_id}");

    // Downgrade to FREE: rule is NEVER deleted, reading & disabling still work, re-enabling fails.
    grant(
        &op,
        &org_id,
        &json!({"tier": "free", "reason": "downgrade"}),
    )
    .await
    .check_ok();
    let listed: Vec<Value> = op.get(&rules_url).await.ok_json();
    assert_eq!(listed.len(), 1, "existing rule preserved on downgrade");
    let disabled: Value = op
        .patch(&item_url, &json!({"enabled": false}))
        .await
        .ok_json();
    assert_eq!(disabled["enabled"], json!(false));
    let reenable = op.patch(&item_url, &json!({"enabled": true})).await;
    check_plan_limit(&reenable, "can_use_board_automations");
    op.delete(&item_url).await.check_no_content();

    ts.teardown().await;
}

/// Org webhooks & Slack/Discord presets: gated on `can_use_org_webhooks` and
/// `max_org_webhooks` at both endpoint creation and endpoint test, including 1-seat `TEAM`.
#[tokio::test]
async fn org_webhooks_and_presets_gated_at_create_and_test() {
    let ts = Setup::native()
        .configure(|c| {
            on(c);
            with_webhooks(c);
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let op = operator(&ts, &ts.client).await;
    let hooks_url = format!("/org/{org_id}/webhooks");

    // FREE, EDU, EDU_PRO refuse standard, Slack, and Discord webhook creation.
    for (tier, format) in [("free", "fvoci"), ("edu", "slack"), ("edu_pro", "discord")] {
        grant(&op, &org_id, &json!({"tier": tier, "reason": "check"}))
            .await
            .check_ok();
        let refused = op
            .post(
                &hooks_url,
                &json!({
                    "url": "https://127.0.0.1/hook",
                    "events": ["card.created"],
                    "payloadFormat": format,
                }),
            )
            .await;
        check_plan_limit(&refused, "can_use_org_webhooks");
    }

    // 1-seat TEAM per_seat(1) allows creating Slack & Discord presets and testing them!
    grant(
        &op,
        &org_id,
        &json!({
            "tier": "team",
            "billingMode": "per_seat",
            "licensedSeats": 1,
            "reason": "1-seat team webhooks",
        }),
    )
    .await
    .check_ok();
    let slack: Value = op
        .post(
            &hooks_url,
            &json!({
                "url": "https://127.0.0.1/slack",
                "events": ["card.created"],
                "payloadFormat": "slack",
            }),
        )
        .await
        .created_json();
    let hook_id = slack["endpoint"]["id"].as_str().expect("hook id");
    let test_delivery = op.post_empty(&format!("{hooks_url}/{hook_id}/test")).await;
    assert_eq!(test_delivery.status, reqwest::StatusCode::ACCEPTED);

    // Downgrade to FREE: endpoint stays visible, but testing it returns 403 `can_use_org_webhooks`.
    grant(
        &op,
        &org_id,
        &json!({"tier": "free", "reason": "downgrade"}),
    )
    .await
    .check_ok();
    let listed: Vec<Value> = op.get(&hooks_url).await.ok_json();
    assert_eq!(listed.len(), 1);
    let refused_test = op.post_empty(&format!("{hooks_url}/{hook_id}/test")).await;
    check_plan_limit(&refused_test, "can_use_org_webhooks");

    ts.teardown().await;
}

/// OIDC SSO and in-place single-`IdP` rotation: `FREE`/`EDU`/`EDU_PRO`/`TEAM` get
/// `403 plan_limit` (`can_require_sso`) on SSO enforcement, while `TEAM_PRO` (including
/// 1-seat) enables `sso_required`, claims verified domains, and rotates its single `IdP`
/// in-place via pending provider trial + former-provider carry-over without turning SSO off.
#[tokio::test]
async fn team_pro_gets_single_idp_sso_and_in_place_rotation_while_sso_required() {
    let idp1 = FakeProvider::start().await;
    let idp2 = FakeProvider::start().await;
    let ts = Setup::native()
        .trusting_oidc_provider(&idp1.certificate_der)
        .trusting_oidc_provider(&idp2.certificate_der)
        .configure(|c| {
            on(c);
            with_key_and_private_addresses(c);
        })
        .start()
        .await
        .init_basic()
        .await;
    ts.app
        .store()
        .system()
        .execute_unchecked("UPDATE users SET email_verified_at = created_at WHERE email <> ''")
        .await
        .expect("verified emails");
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &idp1).await;
    // Member Ada signs in through `idp1` before rotation so she can carry over afterward.
    idp1.sign_in_as(Person::new(ADA, "ada@old.example.com"));
    let ada_before = Visitor::new(&ts, &[&idp1, &idp2]);
    assert_eq!(ada_before.sign_in(&org_id).await, "/");
    let ada_id = ada_before.session(&ts).expect("ada session").me().await.id;
    let admin_sso = admin_through_provider(&ts, &idp1, &org_id).await;
    let op = operator(&ts, &ts.client).await;

    // FREE, EDU, EDU_PRO, and TEAM cannot enable SSO enforcement (`can_require_sso = false`).
    for tier in ["free", "edu", "edu_pro", "team"] {
        grant(&op, &org_id, &json!({"tier": tier, "reason": tier}))
            .await
            .check_ok();
        check_plan_limit(
            &require_sso(&admin_sso, &org_id, &idp1, Passwords::Refused).await,
            "can_require_sso",
        );
    }

    // 1-seat TEAM_PRO per_seat(1) enables SSO enforcement and verified domains.
    grant(
        &op,
        &org_id,
        &json!({
            "tier": "team_pro",
            "billingMode": "per_seat",
            "licensedSeats": 1,
            "reason": "1-seat team_pro sso",
        }),
    )
    .await
    .check_ok();
    require_sso(&admin_sso, &org_id, &idp1, Passwords::Refused)
        .await
        .check_ok();
    admin_sso
        .post(
            &format!("/org/{org_id}/oidc/domains"),
            &json!({"domain": "teampro.example"}),
        )
        .await
        .check_created();

    // TEAM_PRO rotates its single IdP in-place while `sso_required = true`: pending save,
    // pending trial, and former-provider account carry-over all succeed without disabling SSO.
    let admin_new =
        rotate_idp_in_place_and_carry_over(&ts, &admin_sso, &org_id, &idp1, &idp2, &ada_id).await;

    // Downgrading to FREE preserves active `ssoRequired: true` so security never weakens silently.
    grant(
        &op,
        &org_id,
        &json!({"tier": "free", "reason": "downgrade"}),
    )
    .await
    .check_ok();
    let current: Value = admin_new
        .get(&format!("/org/{org_id}/oidc"))
        .await
        .ok_json();
    assert_eq!(current["ssoRequired"], json!(true));

    assert_one_seat_edu_pro_retains_audit_export(&ts, &op).await;
    ts.teardown().await;
    idp1.stop();
    idp2.stop();
}

async fn rotate_idp_in_place_and_carry_over(
    ts: &TestServer,
    admin_sso: &Client,
    org_id: &str,
    idp1: &FakeProvider,
    idp2: &FakeProvider,
    ada_id: &str,
) -> Client {
    let second_idp = json!({
        "issuer": idp2.issuer,
        "clientId": CLIENT_ID,
        "clientSecret": CLIENT_SECRET,
        "autoJoin": true,
        "enabled": true,
        "ssoRequired": true,
    });
    let saved: Value = admin_sso
        .put(&format!("/org/{org_id}/oidc"), &second_idp)
        .await
        .ok_json();
    assert_eq!(
        saved["pending"]["issuer"],
        json!(idp2.issuer),
        "pending provider should store new issuer"
    );
    let tried = try_pending(ts, idp2, admin_sso, org_id).await;
    assert_eq!(
        tried.location,
        format!("/org/{org_id}?oidc_pending=applied"),
        "pending provider trial should apply cleanly"
    );
    let admin_new = ts.client_with_token(&tried.token.expect("new SSO session"));
    let rotated: Value = admin_new
        .get(&format!("/org/{org_id}/oidc"))
        .await
        .ok_json();
    assert_eq!(
        rotated["issuer"],
        json!(idp2.issuer),
        "active issuer should rotate to idp2"
    );
    assert_eq!(
        rotated["ssoRequired"],
        json!(true),
        "ssoRequired stays active across rotation"
    );
    assert_eq!(
        rotated["former"]["issuer"],
        json!(idp1.issuer),
        "former provider should retain idp1 for carry-over"
    );

    // Existing member Ada carries her account over from `idp1` (former) to `idp2`.
    idp2.sign_in_as(Person::new("ada-at-idp2", "ada@new.example.com"));
    let ada_after = Visitor::new(ts, &[idp1, idp2]);
    assert_eq!(
        ada_after.sign_in(org_id).await,
        held_page(org_id),
        "unknown idp2 identity should land on held carry-over page"
    );
    idp1.sign_in_as(Person::new(ADA, "ada@old.example.com"));
    assert_eq!(
        ada_after.carry_over(org_id).await,
        Ok("/".to_owned()),
        "former-provider carry-over should succeed"
    );
    assert_eq!(
        ada_after.session(ts).expect("carried").me().await.id,
        ada_id,
        "carried-over session should keep Ada's original account"
    );
    admin_new
}

/// Workspace listing exposes each organization's resolved `trashRetentionDays` (`null` for
/// indefinite ENTERPRISE, `7` for FREE/personal, server fallback when entitlements are off),
/// and server housekeeping enforces those exact per-organization retention rules.
#[tokio::test]
async fn workspace_listing_and_housekeeping_follow_per_org_trash_retention() {
    const DAY_MS: i64 = 86_400_000;
    let ts = Setup::native()
        .configure(|c| {
            on(c);
            c.trash_retention_days = 30;
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let op = operator(&ts, &ts.client).await;

    let listed =
        async |c: &Client| -> Vec<UserWorkspace> { c.get("/users/me/workspaces").await.ok_json() };
    let check_retention = |workspaces: &[UserWorkspace], shared_want: Option<u32>| {
        let shared = workspaces
            .iter()
            .find(|w| w.kind == OrgKind::Shared)
            .expect("shared ws");
        let personal = workspaces
            .iter()
            .find(|w| w.kind == OrgKind::Personal)
            .expect("personal ws");
        assert_eq!(shared.trash_retention_days, shared_want, "shared retention");
        assert_eq!(
            personal.trash_retention_days,
            Some(7),
            "personal stays FREE 7d"
        );
    };

    check_retention(&listed(&op).await, Some(7));
    grant(&op, &org_id, &json!({"tier": "edu", "reason": "edu"}))
        .await
        .check_ok();
    check_retention(&listed(&op).await, Some(14));
    grant(
        &op,
        &org_id,
        &json!({"tier": "enterprise", "reason": "indefinite"}),
    )
    .await
    .check_ok();
    check_retention(&listed(&op).await, None);
    grant(
        &op,
        &org_id,
        &json!({
            "tier": "enterprise",
            "overrides": {"trashRetentionDays": 45},
            "reason": "override retention",
        }),
    )
    .await
    .check_ok();
    let workspaces = listed(&op).await;
    check_retention(&workspaces, Some(45));
    let shared_ws_id = workspaces
        .iter()
        .find(|w| w.kind == OrgKind::Shared)
        .expect("shared ws")
        .id
        .clone();

    // Server housekeeping honors the active org's resolved retention (45d override):
    // a trashed board stays at +40d and is purged at +46d.
    let board: Value = op
        .post(
            &format!("/w/{shared_ws_id}/boards"),
            &json!({"title": "Retention Board", "visibility": "open"}),
        )
        .await
        .created_json();
    let board_id = board["id"].as_str().expect("board id");
    op.delete(&format!("/w/{shared_ws_id}/containers/{board_id}"))
        .await
        .check_no_content();
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("millis");
    ts.app
        .purge_trash(now + 40 * DAY_MS)
        .await
        .expect("purge 40d");
    let trash_40: Value = op
        .get(&format!("/w/{shared_ws_id}/trash/containers"))
        .await
        .ok_json();
    assert_eq!(trash_40.as_array().map(Vec::len), Some(1), "kept at 40d");
    ts.app
        .purge_trash(now + 46 * DAY_MS)
        .await
        .expect("purge 46d");
    let trash_46: Value = op
        .get(&format!("/w/{shared_ws_id}/trash/containers"))
        .await
        .ok_json();
    assert_eq!(trash_46.as_array().map(Vec::len), Some(0), "purged at 46d");

    ts.teardown().await;
}

async fn assert_one_seat_edu_pro_retains_audit_export(ts: &TestServer, op: &Client) {
    let extra_org = ts
        .app
        .store()
        .create_organization(
            "EduPro 1Seat",
            &fvoci_model::Workspace {
                id: fvoci_model::new_id(),
                ..fvoci_model::Workspace::default()
            },
        )
        .await
        .expect("extra org");
    let me = op.me().await;
    ts.app
        .store()
        .for_org(&extra_org)
        .expect("org")
        .add_organization_member(&me.id, OrgRole::Admin)
        .await
        .expect("admin");
    grant(
        op,
        &extra_org,
        &json!({
            "tier": "edu_pro",
            "billingMode": "per_seat",
            "licensedSeats": 1,
            "reason": "1-seat edu_pro",
        }),
    )
    .await
    .check_ok();
    op.get(&format!("/org/{extra_org}/audit/export"))
        .await
        .check_ok();
}
