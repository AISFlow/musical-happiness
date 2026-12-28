//! API integration tests for the 6-tier entitlement model:
//! - 6 tiers + orthogonal `billingMode` (`flat` | `per_seat`) + Auto-Snap Pricing Invariant
//! - 1-seat paid org capability non-degradation
//! - Unified `max_members` gate (invitation creation, invitation email send, join-acceptance,
//!   OIDC `auto_join`) + Downgrade Safety (non-eviction invariant)
//! - Domain capability gates: `can_use_board_automations`, `can_use_org_webhooks` +
//!   Slack/Discord presets + webhook test, `can_require_sso` (`TEAM_PRO`+ with in-place
//!   single-`IdP` rotation and carry-over), and per-organization `trash_retention_days`.

use fvoci_model::{OrgRole, Workspace, new_id};
use serde_json::json;

use crate::automations::triage;
use crate::board_forms::select;
use crate::common::{PASSWORD, Setup, TestServer};
use crate::fake_oidc::{CLIENT_ID, CLIENT_SECRET, FakeProvider, Person};
use crate::fake_smtp::FakeSmtp;
use crate::oidc::{Browser, Outcome, org_of, set_provider, with_key_and_private_addresses};
use crate::plans::{check_plan_limit, on};
use crate::sso::{Passwords, admin_through_provider, require_sso};
use crate::sso_carry_over::{ADA, Visitor, held_page};
use crate::sso_pending::try_pending;
use crate::steps::Steps;
use crate::webhook_sink::with_webhooks;

const GIB: u64 = 1024 * 1024 * 1024;
const TIB: u64 = 1024 * GIB;

/// A server with plans, and its steps: the organization `{org}` has the plan at `{plan}`.
async fn started(setup: Setup) -> (TestServer, Steps) {
    let ts = setup.configure(on).start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("org", org_of(&ts).await);
    steps.name("plan", steps.filled("/operator/orgs/{org}/entitlements"));
    (ts, steps)
}

/// The first user, stepped up as the operator, sets the plan of the organization.
async fn grant(steps: &mut Steps, tier: &str) {
    steps.name("tier", tier);
    let asked = r#"
PUT {plan} {"tier": "{tier}", "reason": "check"} => 200"#;
    steps.run(asked).await;
}

/// As [`grant`], billed for the one seat it has.
async fn grant_one_seat(steps: &mut Steps, tier: &str) {
    steps.name("tier", tier);
    let asked = r#"
PUT {plan} {"tier": "{tier}", "billingMode": "per_seat", "licensedSeats": 1, "reason": "1-seat"} => 200"#;
    steps.run(asked).await;
}

/// Operator grant Auto-Snap Pricing Invariant, per-seat pool scaling over HTTP, and
/// 400 validation errors for invalid billing combinations.
#[tokio::test]
async fn operator_grants_auto_snap_per_seat_and_expose_6tier_catalog() {
    let setup = Setup::native().configure(|config| config.max_org_storage_bytes = 5 * TIB);
    let (ts, mut steps) = started(setup).await;
    steps.confirm_password(&ts, "").await;
    let flat_only = r#"PUT {plan} {"tier": "{tier}", "billingMode": "per_seat", "licensedSeats": 2, "reason": "bad"}
  => 400 | at /billingMode"#;
    let tiers = ["free", "edu", "enterprise"];
    steps.each("tier", &tiers, flat_only).await;
    steps.name("gib-150", (150 * GIB).to_string());
    let asked = r#"
PUT {plan} {"tier": "team", "billingMode": "per_seat", "reason": "missing seats"} => 400 | at /licensedSeats
PUT {plan} {"tier": "team", "billingMode": "per_seat", "licensedSeats": 0, "reason": "zero seats"} => 400
  | at /licensedSeats
PUT {plan} {"tier": "team", "billingMode": "flat", "licensedSeats": 3, "reason": "flat with seats"} => 400
  | at /licensedSeats
PUT {plan} {"tier": "team", "billingMode": "per_seat", "licensedSeats": 3, "reason": "3 seats"} => 200
  | /tier is "team" | /billingMode is "per_seat" | /licensedSeats is 3 | /tiers len 6 | /entitlements/maxMembers is 3
  | /entitlements/maxStorageBytes is {gib-150} | /entitlements/workspaceMailPerMonth is 7500
  | /entitlements/formSubmissionsPerMonth is 7500 | /entitlements/trashRetentionDays is 90
# Restating the current tier without `billingMode` preserves `per_seat` billing.
PUT {plan} {"tier": "team", "overrides": {"trashRetentionDays": 120}, "reason": "keep per_seat on same-tier grant"}
  => 200 | /tier is "team" | /billingMode is "per_seat" | /licensedSeats is 3 | /entitlements/maxMembers is 3
  | /entitlements/trashRetentionDays is 120"#;
    steps.run(asked).await;
    for (tier, seats, flat_storage) in [
        ("edu_pro", 7, 300 * GIB),
        ("team", 5, 500 * GIB),
        ("team_pro", 6, TIB),
    ] {
        steps.name("tier", tier);
        steps.name("seats", seats.to_string());
        steps.name("storage", flat_storage.to_string());
        let asked = r#"
PUT {plan} {"tier": "{tier}", "billingMode": "per_seat", "licensedSeats": {seats}, "reason": "snap {tier}"} => 200
  | /tier is "{tier}" | /billingMode is "flat" | /licensedSeats is null | /entitlements/maxMembers is null
  | /entitlements/maxStorageBytes is {storage}"#;
        steps.run(asked).await;
    }
    let asked = r#"
GET /org/{org}/usage => 200 | /tier is "team_pro" | /billingMode is "flat" | /licensedSeats is null | /tiers len 6
  | /tiers/2/perSeatBreakEvenSeats is 7 | /tiers/3/perSeatBreakEvenSeats is 5 | /tiers/4/perSeatBreakEvenSeats is 6"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Lets in the second user and six more by the link, each an editor of the board: the names
/// of all eight, the operator first.
async fn eight_members(ts: &TestServer, steps: &mut Steps) -> Vec<String> {
    let mut all = vec![String::new(), "member".to_owned()];
    let asked = r#"
member: POST /invitations/accept {"token": "{link}"} => 200"#;
    steps.run(asked).await;
    for more in 3..=8 {
        let name = format!("member{more}");
        steps.name("new", name.as_str());
        let asked = r#"
nobody: POST /invitations/accept {"token": "{link}", "account": {"username": "{new}", "email": "{new}@sample.com",
  "password": "{password}"}} => 200"#;
        steps.run(asked).await;
        steps.person(&name, &ts.login(&name, PASSWORD).await);
        all.push(name);
    }
    for name in &all[1..] {
        steps.name("editor", steps.client(name).me().await.id);
        let asked = r#"
POST {root}/containers/{board}/members {"containerId": "{board}", "userId": "{editor}", "role": "editor"} => 200"#;
        steps.run(asked).await;
    }
    all
}

/// Downgrade Safety (P1 Invariant) + Unified `max_members` Gate across invitation creation,
/// invitation email send, join-acceptance, and OIDC `auto_join`.
#[tokio::test]
async fn downgrade_evicts_zero_members_and_gates_invites_mail_and_joins() {
    let smtp = FakeSmtp::start_on(0).await;
    let fake = FakeProvider::start().await;
    let setup = Setup::native()
        .smtp(smtp.settings())
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(with_key_and_private_addresses);
    let (ts, mut steps) = started(setup).await;
    let org_id = steps.named("org").to_owned();
    set_provider(&ts, &org_id, &fake).await;
    steps.name_redacted("link", ts.member_link().await);
    let asked = r#"
POST {root}/boards {"visibility": "open", "minimumRole": "editor", "title": "Shared Board"} => 201 | board=/id"#;
    steps.run(asked).await;
    steps.confirm_password(&ts, "").await;
    let asked = r#"
PUT {plan} {"tier": "team", "billingMode": "flat", "reason": "scale to 8"} => 200"#;
    steps.run(asked).await;
    let all = eight_members(&ts, &mut steps).await;
    let asked = r#"
GET /org/{org}/usage => 200 | /usage/members is 8
PUT {plan} {"tier": "team", "billingMode": "per_seat", "licensedSeats": 3, "reason": "downgrade to 3 seats"} => 200"#;
    steps.run(asked).await;
    // Zero members are evicted on downgrade: each reads and writes on.
    let all = all.join(", ");
    let reads = format!("{all}: GET {{root}}/boards/{{board}}/cards => 200");
    let writes =
        format!(r#"{all}: POST {{root}}/boards/{{board}}/cards {{"title": "A card"}} => 201"#);
    steps.run(&reads).await;
    steps.run(&writes).await;
    let asked = r#"
GET /org/{org}/members => 200 | /members len 8
POST {root}/invitations {"role": "member"} => 403 | because plan_limit | /capability is "max_members"
POST {root}/invitations/mail {"token": "{link}", "recipients": ["newbie@example.test"]} => 403
  | because plan_limit | /capability is "max_members"
nobody: POST /invitations/accept {"token": "{link}", "account": {"username": "ninth", "email": "ninth@sample.com",
  "password": "{password}"}} => 403 | because plan_limit | /capability is "max_members""#;
    steps.run(asked).await;
    fake.sign_in_as(Person::new("sub-9th", "ninth-oidc@example.com"));
    assert_eq!(
        Browser::new(&ts, &fake).sign_in(&org_id).await,
        Outcome::Refused("plan-limit".to_owned()),
        "OIDC auto_join refuses 9th member when org is full"
    );
    let asked = r#"
PUT {plan} {"tier": "free", "reason": "downgrade to free"} => 200
member8: GET {root}/boards/{board}/cards => 200
PUT {plan} {"tier": "team", "billingMode": "flat", "reason": "upgrade back"} => 200
POST {root}/invitations {"role": "member"} => 201"#;
    steps.run(asked).await;
    ts.teardown().await;
    fake.stop();
}

/// Board automations: gated by `can_use_board_automations` (`TEAM`+, including 1-seat
/// `TEAM per_seat(1)`). Downgrading to `FREE`/`EDU_PRO` preserves existing rules, lets admins
/// list/disable/delete them, and refuses creating or re-enabling rules with `403 plan_limit`.
#[tokio::test]
async fn board_automations_gated_by_capability_and_preserved_on_downgrade() {
    let (ts, mut steps) = started(Setup::local_mode()).await;
    steps.confirm_password(&ts, "").await;
    let status = select("status", &["todo", "doing", "done"]);
    let properties = json!([status, select("kind", &["bug", "idea"])]);
    steps.name("properties", properties.to_string());
    steps.name("rule", triage().to_string());
    let asked = r#"
POST {ws}/boards {"visibility": "open", "title": "Automation Board", "cardProperties": {properties}} => 201 | board=/id"#;
    steps.run(asked).await;
    for tier in ["free", "edu", "edu_pro"] {
        grant(&mut steps, tier).await;
        let asked = r#"
POST {ws}/boards/{board}/automations {rule} => 403 | because plan_limit | /capability is "can_use_board_automations""#;
        steps.run(asked).await;
    }
    // 1-seat TEAM per_seat(1) retains 100% of TEAM capabilities -> creating rule succeeds!
    grant_one_seat(&mut steps, "team").await;
    let asked = r"
POST {ws}/boards/{board}/automations {rule} => 201 | made=/id";
    steps.run(asked).await;
    // Downgrade to FREE: rule is NEVER deleted, reading & disabling still work, re-enabling fails.
    grant(&mut steps, "free").await;
    let asked = r#"
GET {ws}/boards/{board}/automations => 200 | len 1
PATCH {ws}/boards/{board}/automations/{made} {"enabled": false} => 200 | /enabled is false
PATCH {ws}/boards/{board}/automations/{made} {"enabled": true} => 403 | because plan_limit
  | /capability is "can_use_board_automations"
DELETE {ws}/boards/{board}/automations/{made} => 204"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Org webhooks & Slack/Discord presets: gated on `can_use_org_webhooks` and
/// `max_org_webhooks` at both endpoint creation and endpoint test, including 1-seat `TEAM`.
#[tokio::test]
async fn org_webhooks_and_presets_gated_at_create_and_test() {
    let (ts, mut steps) = started(Setup::native().configure(with_webhooks)).await;
    steps.confirm_password(&ts, "").await;
    // FREE, EDU, EDU_PRO refuse standard, Slack, and Discord webhook creation.
    for (tier, format) in [("free", "fvoci"), ("edu", "slack"), ("edu_pro", "discord")] {
        grant(&mut steps, tier).await;
        steps.name("format", format);
        let asked = r#"
POST /org/{org}/webhooks {"url": "https://127.0.0.1/hook", "events": ["card.created"], "payloadFormat": "{format}"}
  => 403 | because plan_limit | /capability is "can_use_org_webhooks""#;
        steps.run(asked).await;
    }
    // 1-seat TEAM per_seat(1) allows creating Slack & Discord presets and testing them!
    grant_one_seat(&mut steps, "team").await;
    let asked = r#"
POST /org/{org}/webhooks {"url": "https://127.0.0.1/slack", "events": ["card.created"], "payloadFormat": "slack"}
  => 201 | hook=/endpoint/id
POST /org/{org}/webhooks/{hook}/test => 202"#;
    steps.run(asked).await;
    // Downgrade to FREE: endpoint stays visible, but testing it returns 403 `can_use_org_webhooks`.
    grant(&mut steps, "free").await;
    let asked = r#"
GET /org/{org}/webhooks => 200 | len 1
POST /org/{org}/webhooks/{hook}/test => 403 | because plan_limit | /capability is "can_use_org_webhooks""#;
    steps.run(asked).await;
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
    let setup = Setup::native()
        .trusting_oidc_provider(&idp1.certificate_der)
        .trusting_oidc_provider(&idp2.certificate_der)
        .configure(with_key_and_private_addresses);
    let (ts, mut steps) = started(setup).await;
    let verify = "UPDATE users SET email_verified_at = created_at WHERE email <> ''";
    let verified = ts.app.store().system().execute_unchecked(verify).await;
    verified.expect("verified emails");
    let org_id = steps.named("org").to_owned();
    set_provider(&ts, &org_id, &idp1).await;
    // Member Ada signs in through `idp1` before rotation so she can carry over afterward.
    idp1.sign_in_as(Person::new(ADA, "ada@old.example.com"));
    let ada_before = Visitor::new(&ts, &[&idp1, &idp2]);
    assert_eq!(ada_before.sign_in(&org_id).await, "/");
    let ada_id = ada_before.session(&ts).expect("ada session").me().await.id;
    let admin_sso = admin_through_provider(&ts, &idp1, &org_id).await;
    steps.person("by idp1", &admin_sso);
    steps.confirm_password(&ts, "").await;

    // FREE, EDU, EDU_PRO, and TEAM cannot enable SSO enforcement (`can_require_sso = false`).
    for tier in ["free", "edu", "edu_pro", "team"] {
        grant(&mut steps, tier).await;
        let refused = require_sso(&admin_sso, &org_id, &idp1, Passwords::Refused).await;
        check_plan_limit(&refused, "can_require_sso");
    }
    // 1-seat TEAM_PRO per_seat(1) enables SSO enforcement and verified domains.
    grant_one_seat(&mut steps, "team_pro").await;
    let required = require_sso(&admin_sso, &org_id, &idp1, Passwords::Refused).await;
    required.check_ok();
    let asked = r#"
by idp1: POST /org/{org}/oidc/domains {"domain": "teampro.example"} => 201"#;
    steps.run(asked).await;
    // TEAM_PRO rotates its single IdP in-place while `sso_required = true`: pending save,
    // pending trial, and former-provider account carry-over all succeed without disabling SSO.
    rotate_idp_in_place(&ts, &mut steps, &idp1, &idp2).await;
    // Existing member Ada carries her account over from `idp1` (former) to `idp2`.
    idp2.sign_in_as(Person::new("ada-at-idp2", "ada@new.example.com"));
    let ada_after = Visitor::new(&ts, &[&idp1, &idp2]);
    let landed = ada_after.sign_in(&org_id).await;
    assert_eq!(landed, held_page(&org_id), "an unknown identity is held");
    idp1.sign_in_as(Person::new(ADA, "ada@old.example.com"));
    let carried = ada_after.carry_over(&org_id).await;
    assert_eq!(carried, Ok("/".to_owned()), "the former provider's word");
    let carried = ada_after.session(&ts).expect("carried").me().await;
    assert_eq!(carried.id, ada_id, "Ada's original account");

    // Downgrading to FREE preserves active `ssoRequired: true` so security never weakens silently.
    grant(&mut steps, "free").await;
    steps
        .run("by idp2: GET /org/{org}/oidc => 200 | /ssoRequired is true")
        .await;
    assert_one_seat_edu_pro_retains_audit_export(&ts, &mut steps).await;
    ts.teardown().await;
    idp1.stop();
    idp2.stop();
}

/// `by idp1` saves the other provider, tries it, and goes on through it as `by idp2`.
async fn rotate_idp_in_place(
    ts: &TestServer,
    steps: &mut Steps,
    idp1: &FakeProvider,
    idp2: &FakeProvider,
) {
    for (name, value) in [
        ("idp1", idp1.issuer.as_str()),
        ("idp2", &idp2.issuer),
        ("client", CLIENT_ID),
    ] {
        steps.name(name, value);
    }
    steps.name_redacted("secret", CLIENT_SECRET);
    let asked = r#"
by idp1: PUT /org/{org}/oidc {"issuer": "{idp2}", "clientId": "{client}", "clientSecret": "{secret}", "autoJoin": true,
  "enabled": true, "ssoRequired": true} => 200 | /pending/issuer is "{idp2}""#;
    steps.run(asked).await;
    let org_id = steps.named("org");
    let tried = try_pending(ts, idp2, steps.client("by idp1"), org_id).await;
    let applied = format!("/org/{org_id}?oidc_pending=applied");
    assert_eq!(tried.location, applied, "the trial applies cleanly");
    let session = tried.token.expect("new SSO session");
    steps.person("by idp2", &ts.client_with_token(&session));
    let asked = r#"
by idp2: GET /org/{org}/oidc => 200 | /issuer is "{idp2}" | /ssoRequired is true | /former/issuer is "{idp1}""#;
    steps.run(asked).await;
}

/// Workspace listing exposes each organization's resolved `trashRetentionDays` (`null` for
/// indefinite ENTERPRISE, `7` for FREE/personal, server fallback when entitlements are off),
/// and server housekeeping enforces those exact per-organization retention rules.
#[tokio::test]
async fn workspace_listing_and_housekeeping_follow_per_org_trash_retention() {
    const DAY_MS: i64 = 86_400_000;
    let setup = Setup::native().configure(|config| config.trash_retention_days = 30);
    let (ts, mut steps) = started(setup).await;
    steps.confirm_password(&ts, "").await;
    // What is shared follows the plan, and the personal space stays at the 7 days of FREE.
    let asked = r#"
GET /users/me/workspaces => 200 | some {"kind": "shared", "trashRetentionDays": 7}
  | some {"kind": "personal", "trashRetentionDays": 7}
PUT {plan} {"tier": "edu", "reason": "edu"} => 200
GET /users/me/workspaces => 200 | some {"kind": "shared", "trashRetentionDays": 14}
  | some {"kind": "personal", "trashRetentionDays": 7} | no {"kind": "shared", "trashRetentionDays": 7}
PUT {plan} {"tier": "enterprise", "reason": "indefinite"} => 200
GET /users/me/workspaces => 200 | some {"kind": "shared", "trashRetentionDays": null}
  | some {"kind": "personal", "trashRetentionDays": 7} | no {"kind": "shared", "trashRetentionDays": 14}
PUT {plan} {"tier": "enterprise", "overrides": {"trashRetentionDays": 45}, "reason": "override retention"} => 200
GET /users/me/workspaces => 200 | some {"kind": "shared", "trashRetentionDays": 45}
  | some {"kind": "personal", "trashRetentionDays": 7} | no {"kind": "shared", "trashRetentionDays": null}
# Server housekeeping honors the active org's resolved retention (45d override): a trashed
# board stays at +40d and is purged at +46d.
POST {root}/boards {"title": "Retention Board", "visibility": "open"} => 201 | board=/id
DELETE {root}/containers/{board} => 204"#;
    steps.run(asked).await;
    let now = fvoci_server::auth::now_millis();
    let kept_at_40 = "GET {root}/trash/containers => 200 | len 1";
    let purged_at_46 = "GET {root}/trash/containers => 200 | is []";
    for (days, trash) in [(40, kept_at_40), (46, purged_at_46)] {
        let purged = ts.app.purge_trash(now + days * DAY_MS).await;
        purged.expect("the trash is purged");
        steps.run(trash).await;
    }
    ts.teardown().await;
}

/// The operator administers another organization, of one seat and `EDU_PRO`, and exports its
/// audit log.
async fn assert_one_seat_edu_pro_retains_audit_export(ts: &TestServer, steps: &mut Steps) {
    let workspace = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let store = ts.app.store();
    let extra_org = store.create_organization("EduPro 1Seat", &workspace).await;
    let extra_org = extra_org.expect("extra org");
    let me = steps.client("").me().await.id;
    let store = store.for_org(&extra_org).expect("org");
    let added = store.add_organization_member(&me, OrgRole::Admin).await;
    added.expect("admin");
    steps.name("org", extra_org);
    steps.name("plan", steps.filled("/operator/orgs/{org}/entitlements"));
    grant_one_seat(steps, "edu_pro").await;
    steps.run("GET /org/{org}/audit/export => 200").await;
}
