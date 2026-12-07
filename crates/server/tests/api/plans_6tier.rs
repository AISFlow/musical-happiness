//! API integration tests for Wave 24A-2:
//! - 6 tiers + orthogonal `billingMode` (`flat` | `per_seat`) + Auto-Snap Pricing Invariant
//! - 1-seat paid org capability non-degradation
//! - Unified `max_members` gate (invitation creation, invitation email send, join-acceptance,
//!   OIDC `auto_join`) + Downgrade Safety (P1 non-eviction invariant)
//! - Domain capability gates: `can_use_board_automations` (23A), `can_use_org_webhooks` +
//!   Slack/Discord presets + webhook test (23B + 27C), `can_require_sso` (`TEAM_PRO`+), and
//!   `can_manage_enterprise_policies` (multi-`IdP` on `ENTERPRISE`, 1 self-serve `IdP` on `TEAM_PRO`).

use fvoci_model::{Container, OrgRole};
use serde_json::{Value, json};

use crate::automations::triage;
use crate::board_forms::select;
use crate::common::{
    Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
};
use crate::fake_oidc::{FakeProvider, Person};
use crate::fake_smtp::FakeSmtp;
use crate::oidc::{Browser, Outcome, org_of, set_provider, with_key_and_private_addresses};
use crate::plans::{check_plan_limit, grant, on, operator};
use crate::sso::{Passwords, admin_through_provider, require_sso};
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
    let members_after: Vec<Value> = op.get(&format!("/org/{org_id}/members")).await.ok_json();
    assert_eq!(members_after.len(), 8, "zero members evicted on downgrade");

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

/// Board automations (`23A`): gated by `can_use_board_automations` (`TEAM`+, including 1-seat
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

/// Org webhooks & Slack/Discord presets (`23B` + `27C`): gated on `can_use_org_webhooks` and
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

/// OIDC SSO & multi-`IdP` (`27C`): `TEAM_PRO` (including 1-seat!) gets `can_require_sso` (1
/// self-serve `IdP` + SSO enforcement + verified domains) and refuses adding/switching to a 2nd
/// issuer with `can_manage_enterprise_policies`; `ENTERPRISE` allows multi-`IdP` transitions.
#[tokio::test]
async fn team_pro_gets_single_idp_sso_and_enterprise_unlocks_multi_idp() {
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
    let admin_sso = admin_through_provider(&ts, &idp1, &org_id).await;
    let op = operator(&ts, &ts.client).await;

    // TEAM still cannot enable SSO (`can_require_sso = false`).
    grant(&op, &org_id, &json!({"tier": "team", "reason": "team"}))
        .await
        .check_ok();
    check_plan_limit(
        &require_sso(&admin_sso, &org_id, &idp1, Passwords::Refused).await,
        "can_require_sso",
    );

    // 1-seat TEAM_PRO per_seat(1) enables SSO enforcement and verified domains!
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

    // TEAM_PRO attempting to configure a 2nd OIDC issuer (pending multi-IdP) gets 403
    // `can_manage_enterprise_policies`.
    let second_idp = json!({
        "issuer": idp2.issuer,
        "clientId": "second-client",
        "clientSecret": "second-secret",
        "autoJoin": true,
        "enabled": true,
        "ssoRequired": true,
    });
    let refused_multi = admin_sso
        .put(&format!("/org/{org_id}/oidc"), &second_idp)
        .await;
    check_plan_limit(&refused_multi, "can_manage_enterprise_policies");

    // Upgrading to ENTERPRISE unlocks configuring a 2nd OIDC issuer (saved as pending while enforced).
    grant(
        &op,
        &org_id,
        &json!({"tier": "enterprise", "reason": "multi-idp"}),
    )
    .await
    .check_ok();
    let saved: Value = admin_sso
        .put(&format!("/org/{org_id}/oidc"), &second_idp)
        .await
        .ok_json();
    assert_eq!(saved["pending"]["issuer"], json!(idp2.issuer));

    // Downgrading to FREE preserves active `ssoRequired: true` so security never weakens silently.
    grant(
        &op,
        &org_id,
        &json!({"tier": "free", "reason": "downgrade"}),
    )
    .await
    .check_ok();
    let current: Value = admin_sso
        .get(&format!("/org/{org_id}/oidc"))
        .await
        .ok_json();
    assert_eq!(current["ssoRequired"], json!(true));

    assert_one_seat_edu_pro_retains_audit_export(&ts, &op).await;
    ts.teardown().await;
    idp1.stop();
    idp2.stop();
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
