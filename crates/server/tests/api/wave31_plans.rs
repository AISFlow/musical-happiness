//! Wave 31 (A4 + W3) API integration tests:
//! - Server-owned plan quote endpoints (`POST /org/{orgId}/plan-quote` and
//!   `POST /operator/plan-quote`) and per-tier `supportsPerSeat` / `allowsAlphaEarlyAdopter` flags
//! - Server-owned `OrgUsage.meters[]` (with `form_grace` regression) and `OrgUsage.eduStatus`
//! - Cursor + search (`q`) pagination on `GET /org/{orgId}/members` with exact microsecond keys
//! - Operator pending org deletions list (`GET /operator/organizations/pending-deletions`)

use std::time::Duration;

use fvoci_model::entitlements::{EduStatus, MeterState, PlanQuote};
use fvoci_model::org_deletion::PendingOrgDeletionPage;
use fvoci_model::org_members::OrgMembersPage;
use fvoci_model::{BillingMode, Capability, OrgRole, OrgUsage, UserWorkspace, Workspace, new_id};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::fake_smtp::FakeSmtp;
use crate::oidc::org_of;
use crate::passkeys::with_password_step_up;
use crate::plans::{grant, on as plans_on, operator};
use crate::steps::Steps;

const GIB: u64 = 1024 * 1024 * 1024;

/// Where the operator lists the organizations that are to be deleted.
const PENDING: &str = "/operator/organizations/pending-deletions";

/// The quotes that are refused, and after the arrow the place each is refused at.
const REFUSED_QUOTES: &str = r#"{"tier": "free", "billingMode": "per_seat", "seats": 2} -> /billingMode
{"tier": "team", "billingMode": "per_seat", "seats": 0} -> /seats
{"tier": "team", "billingMode": "flat", "seats": 2} -> /seats
{"tier": "team", "billingMode": "per_seat"} -> /seats"#;

/// The queries of the members of `{org}` that are refused; `{long}` is an overlong `q`.
const REFUSED_MEMBERS: &str = r#"
GET /org/{org}/members?perPage=0 => 400 | /errors/0/parameter is "perPage"
GET /org/{org}/members?perPage=1001 => 400 | /errors/0/parameter is "perPage"
GET /org/{org}/members?cursor=not-a-cursor => 400 | /errors/0/parameter is "cursor"
GET /org/{org}/members?page=0 => 400 | /errors/0/parameter is "page"
GET /org/{org}/members?q=%00 => 400 | /errors/0/parameter is "q"
GET /org/{org}/members?q={long} => 400 | /errors/0/parameter is "q""#;

/// Runs a statement as the system does.
async fn execute(ts: &TestServer, sql: &str) {
    let done = ts.app.store().system().execute_unchecked(sql).await;
    done.expect("the statement runs");
}

/// The usage of the organization as `client` reads it.
async fn usage_of(client: &Client, org_id: &str) -> OrgUsage {
    client.get(&format!("/org/{org_id}/usage")).await.ok_json()
}

async fn verify_email(ts: &TestServer, user_id: &str) {
    let verified = format!("UPDATE users SET email_verified_at = now() WHERE id = '{user_id}'");
    execute(ts, &verified).await;
}

async fn wait_for_edu_token(smtp: &FakeSmtp, recipient: &str) -> String {
    let edu = |text: &str| text.contains("/confirm-email?edu=1#");
    let arrives = async {
        loop {
            let mut messages = smtp.messages().await.into_iter();
            if let Some(msg) = messages.find(|m| m.recipient == recipient && edu(&m.decoded)) {
                return msg.decoded;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let body = tokio::time::timeout(Duration::from_secs(15), arrives).await;
    let body = body.expect("EDU verification email arrives");
    let linked = |line: &&str| line.starts_with("http") && edu(line);
    let link = body.lines().find(linked);
    let link = link.expect("EDU link line");
    link.split_once('#').expect("fragment").1.trim().to_owned()
}

async fn issue_pat(client: &Client, workspace_id: &str) -> String {
    let pat = json!({"name": "wave31-pat", "scope": "write", "workspaceIds": [workspace_id]});
    let issued = client.post("/users/me/api-tokens", &pat).await;
    let resp: Value = issued.created_json();
    resp["token"].as_str().expect("pat secret").to_owned()
}

async fn assert_quote_endpoint(client: &Client, path: &str) {
    let seats = |seats: u32| json!({"tier": "team", "billingMode": "per_seat", "seats": seats});
    let per_seat: PlanQuote = client.post(path, &seats(3)).await.ok_json();
    assert_eq!(per_seat.billing_mode, BillingMode::PerSeat, "{path}");
    assert_eq!(per_seat.licensed_seats, Some(3), "{path}");
    assert!(!per_seat.snapped_to_flat, "{path} should not snap at 3");
    assert_eq!(per_seat.break_even_seats, Some(5), "{path}");
    let scaled = per_seat.entitlements;
    assert_eq!(scaled.max_members, Some(3), "{path}");
    assert_eq!(scaled.max_storage_bytes, Some(150 * GIB), "{path}");
    assert_eq!(scaled.form_submissions_per_month, Some(7_500), "{path}");
    assert_eq!(scaled.workspace_mail_per_month, Some(7_500), "{path}");

    let snapped: PlanQuote = client.post(path, &seats(5)).await.ok_json();
    assert_eq!(snapped.billing_mode, BillingMode::Flat, "{path}");
    assert_eq!(snapped.licensed_seats, None, "{path}");
    assert!(snapped.snapped_to_flat, "{path} should snap at 5");
    assert_eq!(snapped.break_even_seats, Some(5), "{path}");
    assert_eq!(snapped.entitlements.max_members, None, "{path}");
    // The server's storage ceiling bounds the quote.
    let storage = snapped.entitlements.max_storage_bytes;
    assert_eq!(storage, Some(300 * GIB), "{path}: the ceiling");

    for refused in REFUSED_QUOTES.lines() {
        let (body, pointer) = refused.split_once(" -> ").expect("a quote and a place");
        let body: Value = serde_json::from_str(body).expect("the JSON of a quote");
        let resp = client.post(path, &body).await;
        resp.check_status(StatusCode::BAD_REQUEST);
        let value = resp.value();
        assert_eq!(value["errors"][0]["pointer"], pointer, "{path}");
        let detail = value["detail"].as_str().unwrap_or("");
        // The detail must refer to seats, not licensedSeats.
        let licensed = detail.contains("licensedSeats");
        assert!(!licensed, "{path} detail names licensedSeats: {detail:?}");
    }
}

#[tokio::test]
async fn plan_quote_endpoints_normalize_auto_snap_ceilings_and_flags() {
    let setup = Setup::local_mode().configure(|cfg| {
        plans_on(cfg);
        // Set server storage ceiling below Team flat (500 GiB) to prove ceilings cap quotes.
        cfg.max_org_storage_bytes = 300 * GIB;
    });
    let ts = setup.start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let admin_name = ts.client.me().await.username;
    let unstepped = ts.login(&admin_name, PASSWORD).await;
    let op = operator(&ts, &ts.client).await;

    // 1. Both OrgUsage.tiers and OperatorOrgEntitlements.tiers carry per-tier flags.
    let usage = usage_of(&op, &org_id).await;
    let op_view = format!("/operator/orgs/{org_id}/entitlements");
    let op_view: Value = op.get(&op_view).await.ok_json();
    assert_eq!(usage.tiers.len(), 6, "six tiers in usage catalog");
    for row in &usage.tiers {
        let tier = row.tier.as_str();
        let expected = matches!(tier, "edu_pro" | "team" | "team_pro");
        assert_eq!(row.supports_per_seat, expected, "usage perSeat {tier}");
        let alpha = row.allows_alpha_early_adopter;
        assert_eq!(alpha, expected, "usage allowsAlphaEarlyAdopter {tier}");
    }
    let op_tiers = op_view["tiers"].as_array().expect("operator tiers");
    assert_eq!(op_tiers.len(), 6, "six tiers in operator catalog");
    for row in op_tiers {
        let tier = row["tier"].as_str().expect("tier");
        let expected = matches!(tier, "edu_pro" | "team" | "team_pro");
        assert_eq!(row["supportsPerSeat"], expected, "op perSeat {tier}");
        assert_eq!(row["allowsAlphaEarlyAdopter"], expected, "op alpha {tier}");
    }

    // 2. Org-admin and operator quote endpoints agree on per-seat scaling, auto-snap, and ceilings.
    assert_quote_endpoint(&op, &format!("/org/{org_id}/plan-quote")).await;
    assert_quote_endpoint(&op, "/operator/plan-quote").await;

    // 3. Authorization boundaries: plain org member gets 404 on org quote & 403 on operator quote;
    //    un-stepped-up admin gets 403 on operator quote; PAT gets 403 on both.
    let mut steps = Steps::of(&ts);
    steps.person("unstepped", &unstepped);
    steps.name("org", &org_id);
    let asked = r#"
member: POST /org/{org}/plan-quote {"tier": "team", "billingMode": "flat"} => 404
member, unstepped: POST /operator/plan-quote {"tier": "team", "billingMode": "flat"} => 403"#;
    steps.run(asked).await;

    let pat = issue_pat(&op, ROOT_WORKSPACE_ID).await;
    steps.person("pat", &ts.client_with_token(&pat));
    let asked = r#"
pat: POST /org/{org}/plan-quote {"tier": "team", "billingMode": "flat"} => 403
    | because token_forbidden_endpoint
pat: POST /operator/plan-quote {"tier": "team", "billingMode": "flat"} => 403
    | because token_forbidden_endpoint"#;
    steps.run(asked).await;

    ts.teardown().await;
}

async fn assert_form_grace_meters(ts: &TestServer, org_id: &str, period: &str) {
    // FREE forms cap is 200 with form_grace(200) = 20 (hard cap = 220).
    // Usage inside grace (200, 210) MUST report state Near, NOT Over.
    for (count, expected_state, expected_pct) in [
        (159_i64, MeterState::Ok, 79_u8),
        (160, MeterState::Near, 80),
        (199, MeterState::Near, 99),
        (200, MeterState::Near, 100),
        (210, MeterState::Near, 100),
        (220, MeterState::Over, 100),
        (221, MeterState::Blocked, 100),
    ] {
        let seeded = format!(
            "INSERT INTO org_usage (org_id, period_ym, form_submissions, workspace_mail) \
             VALUES ('{org_id}', '{period}', {count}, 0) \
             ON CONFLICT (org_id, period_ym) DO UPDATE SET form_submissions = EXCLUDED.form_submissions"
        );
        execute(ts, &seeded).await;
        let usage = usage_of(&ts.client, org_id).await;
        let forms = Capability::FormSubmissionsPerMonth;
        let forms = usage.meters.iter().find(|m| m.capability == forms);
        let forms = forms.expect("forms meter");
        let used = u64::try_from(count).expect("non-negative count");
        assert_eq!(forms.used, used, "forms.used for count={count}");
        assert_eq!(forms.limit, Some(200), "FREE forms cap");
        assert_eq!(forms.percent, Some(expected_pct), "count={count}");
        // The state of the forms meter (cap=200, grace=20).
        assert_eq!(forms.state, expected_state, "state for count={count}");
    }
}

#[tokio::test]
async fn org_usage_meters_respect_form_grace_and_edu_status_transitions() {
    let smtp = FakeSmtp::start_on(0).await;
    let setup = Setup::native().smtp(smtp.settings()).configure(plans_on);
    let ts = setup.start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let admin = ts.client.me().await;
    verify_email(&ts, &admin.id).await;

    // 1. Initial FREE org: eduStatus is requestable, 4 meters present.
    let initial = usage_of(&ts.client, &org_id).await;
    let requestable = EduStatus::Requestable;
    assert_eq!(initial.edu_status, requestable, "initial FREE eduStatus");
    assert_eq!(initial.meters.len(), 4, "four metered capabilities");

    // 2. Regression: forms meter respects form_grace.
    assert_form_grace_meters(&ts, &org_id, &initial.period).await;

    // 3. Request EDU verification -> eduStatus becomes Pending.
    let edu = format!("/org/{org_id}/edu-verification");
    let requested = json!({"email": "researcher@snu.ac.kr"});
    ts.client.post(&edu, &requested).await.check_no_content();
    let pending = usage_of(&ts.client, &org_id).await;
    assert_eq!(pending.edu_status, EduStatus::Pending, "after request");

    // 4. Confirm EDU verification -> eduStatus becomes Verified.
    let token = wait_for_edu_token(&smtp, "researcher@snu.ac.kr").await;
    ts.anonymous()
        .post("/edu-verification/complete", &json!({"token": token}))
        .await
        .check_no_content();
    let verified = usage_of(&ts.client, &org_id).await;
    assert_eq!(verified.tier.as_str(), "edu", "upgraded to edu");
    assert_eq!(verified.edu_status, EduStatus::Verified, "verified status");
    let verified_at = verified.edu_verified_at;
    assert!(verified_at.is_some(), "verified timestamp recorded");

    // 5. Upgrade to TEAM -> eduStatus becomes None.
    let op = operator(&ts, &ts.client).await;
    let to_team = json!({"tier": "team", "billingMode": "flat", "reason": "upgrade"});
    grant(&op, &org_id, &to_team).await.check_ok();
    let upgraded = usage_of(&op, &org_id).await;
    assert_eq!(upgraded.edu_status, EduStatus::None, "TEAM has none");

    ts.teardown().await;
    smtp.stop().await;
}

#[tokio::test]
async fn org_members_cursor_pagination_search_and_validation() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let u1 = ts.client.me().await.id;
    let u2 = ts.client2.me().await.id;

    // Add a third member with a distinct structured name and wildcard custom name.
    let u3_client = ts
        .register_and_login("member3", "secret-three@example.test", PASSWORD)
        .await;
    let u3 = u3_client.me().await.id;
    let mut steps = Steps::of(&ts);
    steps.person("third", &u3_client);
    steps.name("org", &org_id);
    steps.name("u3", &u3);
    let named = r#"third: PATCH /users/me {"firstName": "지민", "lastName": "박",
    "latinFirstName": "Jimin", "latinLastName": "Park", "customName": "50%_team"} => 200"#;
    steps.run(named).await;

    // Place two members 1 us apart with reversed UUID order so ms truncation would fail.
    let smaller = u2.clone().min(u3.clone());
    let larger = u2.max(u3);
    for (uid, ts_sql) in [
        (&u1, "2026-06-01 00:00:00.000000+00"),
        (&larger, "2026-06-01 00:00:00.222221+00"),
        (&smaller, "2026-06-01 00:00:00.222222+00"),
    ] {
        let placed = format!(
            "UPDATE organization_members SET created_at = '{ts_sql}'::timestamptz \
             WHERE org_id = '{org_id}' AND user_id = '{uid}'"
        );
        execute(&ts, &placed).await;
    }

    // Walk cursor pages of size 1.
    let mut ids = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let url = match &cursor {
            Some(c) => format!("/org/{org_id}/members?perPage=1&cursor={c}"),
            None => format!("/org/{org_id}/members?perPage=1"),
        };
        let page: OrgMembersPage = ts.client.get(&url).await.ok_json();
        assert!(page.members.len() <= 1, "perPage=1 cap");
        ids.extend(page.members.into_iter().map(|m| m.user_id));
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(ids, vec![u1, larger, smaller], "microsecond cursor order");

    // Search matches structured Korean/Latin names (both orders) and literal `%_`, never email.
    let found = "박지민 박%20지민 jimin Park%20Jimin Jimin%20Park 50%25_";
    let found: Vec<&str> = found.split(' ').collect();
    let asked = r#"GET /org/{org}/members?q={q} => 200 | /members/*/userId is ["{u3}"]"#;
    steps.each("q", &found, asked).await;
    let email = "GET /org/{org}/members?q=secret-three => 200 | /members is []";
    steps.run(email).await;

    steps.name("long", "a".repeat(201));
    steps.run(REFUSED_MEMBERS).await;

    ts.teardown().await;
}

async fn seed_pending_org_deletions(
    ts: &TestServer,
    op: &Client,
    admin_id: &str,
) -> (String, String, String) {
    let make_org = |name: &'static str| async move {
        let ws: UserWorkspace = op.post("/org", &json!({"name": name})).await.created_json();
        ws.org_id
    };
    let org_a = make_org("Delete Alpha").await;
    let org_b = make_org("Delete Beta").await;
    // Create the 3rd org via the store so `op` stays within the 3-org-per-account limit.
    let ws = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let store = ts.app.store();
    let org_cancelled = store.create_organization("Cancel Me", &ws).await;
    let org_cancelled = org_cancelled.expect("create cancelled org");
    let scope = store.for_org(&org_cancelled).expect("cancelled org scope");
    let admin = OrgRole::Admin;
    let added = scope.add_organization_member(admin_id, admin).await;
    added.expect("add admin to cancelled org");

    for (oid, name) in [
        (&org_a, "Delete Alpha"),
        (&org_b, "Delete Beta"),
        (&org_cancelled, "Cancel Me"),
    ] {
        let at = format!("/org/{oid}/deletion");
        let named = json!({"organizationName": name});
        op.post(&at, &named).await.check_ok();
    }
    let cancelled = format!("/users/me/organization-deletions/{org_cancelled}");
    op.delete(&cancelled).await.check_no_content();

    let (smaller, larger) = (org_a.clone().min(org_b.clone()), org_a.max(org_b));
    // Place larger UUID 1 microsecond earlier than smaller UUID.
    for (oid, ts_sql) in [
        (&larger, "2026-08-01 00:00:00.111111+00"),
        (&smaller, "2026-08-01 00:00:00.111112+00"),
    ] {
        let placed = format!(
            "UPDATE organizations SET purge_after = '{ts_sql}'::timestamptz WHERE id = '{oid}'"
        );
        execute(ts, &placed).await;
    }
    (larger, smaller, org_cancelled)
}

async fn assert_erased_requester_omitted(ts: &TestServer, op: &Client) {
    let doomed_requester = ts
        .register_and_login("doomedreq", "doomedreq@example.test", PASSWORD)
        .await;
    let doomed_id = doomed_requester.me().await.id;
    let doomed_stepped = with_password_step_up(ts, &doomed_requester).await;
    let named = json!({"name": "Erased Requester Org"});
    let doomed_ws: UserWorkspace = doomed_stepped.post("/org", &named).await.created_json();
    let deletion = format!("/org/{}/deletion", doomed_ws.org_id);
    let named = json!({"organizationName": "Erased Requester Org"});
    doomed_stepped.post(&deletion, &named).await.check_ok();
    let erased = format!(
        "UPDATE users SET deleted_at = now(), erase_started_at = now(), erased_at = now() \
         WHERE id = '{doomed_id}'"
    );
    execute(ts, &erased).await;
    let raw_after: Value = op.get(&format!("{PENDING}?limit=50")).await.ok_json();
    let entries = raw_after["entries"].as_array().expect("entries array");
    let doomed = |entry: &&Value| entry["orgId"] == doomed_ws.org_id;
    let erased_entry = entries.iter().find(doomed);
    let erased_entry = erased_entry.expect("scheduled org still listed");
    // An erased requester must omit requestedBy.
    let requested_by = erased_entry.get("requestedBy");
    assert!(requested_by.is_none(), "requestedBy stays: {erased_entry}");
}

#[tokio::test]
async fn operator_list_pending_org_deletions_pages_and_enforces_auth() {
    let setup = Setup::local_mode();
    let setup = setup.configure(|cfg| "open".clone_into(&mut cfg.org_creation));
    let ts = setup.start().await.init_basic().await;
    let org_live = org_of(&ts).await;
    let admin = ts.client.me().await;
    let unstepped = ts.login(&admin.username, PASSWORD).await;
    let op = with_password_step_up(&ts, &ts.client).await;
    let (larger, smaller, org_cancelled) = seed_pending_org_deletions(&ts, &op, &admin.id).await;

    // Walk cursor pages with limit=1.
    let admin_id = admin.id;
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let url = match &cursor {
            Some(c) => format!("{PENDING}?limit=1&cursor={c}"),
            None => format!("{PENDING}?limit=1"),
        };
        let raw: Value = op.get(&url).await.ok_json();
        // The nextCursor key is always serialized (string or null).
        let page_object = raw.as_object().expect("page object");
        let keyed = page_object.contains_key("nextCursor");
        assert!(keyed, "nextCursor key is always serialized");
        let page: PendingOrgDeletionPage = serde_json::from_value(raw).expect("decode page");
        assert!(page.entries.len() <= 1, "limit=1 cap");
        for entry in page.entries {
            assert!(entry.requested_at > 0, "requestedAt positive");
            assert!(entry.purge_due_at > 0, "purgeDueAt positive");
            let requester = entry.requested_by.as_deref();
            assert_eq!(requester, Some(admin_id.as_str()), "the requester");
            seen.push(entry.org_id);
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    // Ordered soonest purgeDueAt first; the live and the cancelled one are excluded.
    let excluded = format!("live ({org_live}) and cancelled ({org_cancelled}) excluded");
    assert_eq!(seen, vec![larger, smaller], "{excluded}");

    let mut steps = Steps::of(&ts);
    steps.person("op", &op).person("unstepped", &unstepped);
    steps.name("pending", PENDING);
    let asked = r#"
# Parameter validation.
op: GET {pending}?limit=0 => 400 | /errors/0/parameter is "limit"
op: GET {pending}?limit=201 => 400 | /errors/0/parameter is "limit"
op: GET {pending}?cursor=bad => 400 | /errors/0/parameter is "cursor"
# Auth enforcement: un-stepped-up admin 403, non-admin 403, PAT 403.
unstepped, member: GET {pending} => 403"#;
    steps.run(asked).await;
    let pat = issue_pat(&op, ROOT_WORKSPACE_ID).await;
    let pat_resp = ts.client_with_token(&pat).get(PENDING).await;
    pat_resp.check_status(StatusCode::FORBIDDEN);
    let reason = pat_resp.error_reason();
    assert_eq!(reason, "token_forbidden_endpoint", "PAT forbidden");

    assert_erased_requester_omitted(&ts, &op).await;

    ts.teardown().await;
}

#[tokio::test]
async fn org_api_tokens_include_owner_identity_for_member_not_on_first_page() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let member_client = ts
        .register_and_login("latejoiner", "latejoiner@example.test", PASSWORD)
        .await;
    let member_id = member_client.me().await.id;
    let named = json!({"customName": "Late Joiner", "nameShown": "custom_name"});
    member_client.patch("/users/me", &named).await.check_ok();

    let _pat = issue_pat(&member_client, ROOT_WORKSPACE_ID).await;

    // Even when the admin only loads page 1 of size 1 (excluding `latejoiner`), the org
    // API-token payload carries `ownerUsername` and `ownerDisplayName` directly.
    let first_page = format!("/org/{org_id}/members?perPage=1");
    let first_page: OrgMembersPage = ts.client.get(&first_page).await.ok_json();
    let absent = first_page.members.iter().all(|m| m.user_id != member_id);
    assert!(absent, "latejoiner is not on page 1");

    let tokens = format!("/org/{org_id}/api-tokens");
    let tokens: Value = ts.client.get(&tokens).await.ok_json();
    let list = tokens.as_array().expect("tokens array");
    assert_eq!(list.len(), 1, "one member token listed");
    // Both are present directly on the token.
    assert_eq!(list[0]["ownerUsername"], "latejoiner", "ownerUsername");
    assert_eq!(list[0]["ownerDisplayName"], "Late Joiner", "shown name");

    ts.teardown().await;
}
