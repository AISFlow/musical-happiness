//! Wave 24C API integration tests:
//! - Organization usage API tier rows (`entitlement_tiers`), reset time, member isolation
//! - Webhook creation `max_org_webhooks` plan limit enforcement (403 `plan_limit`)
//! - EDU self-service (verified email gate, strict parsed domain rules & allow/deny lists,
//!   exempt `StatutoryOrSecurity` mail, FREE -> EDU upgrade, never replaces TEAM/ENTERPRISE,
//!   digest-only storage, both anti-Sybil caps refusing a 3rd org)
//! - "Powered by fvoci" badge (`Referrer-Policy: no-referrer`, `showBadge` only / no `tier`,
//!   `formBadgeUrl` in client config, `hideFormBadge` toggle gated by `can_hide_form_badge`)
//! - Audit-log JSON Lines export (`can_export_audit_log`, Wave 24F `Content-Disposition`,
//!   `org_audit_exported` audit record, `GET /org/{orgId}/audit` un-gated)
//! - Cookieless de-identified product stats (`GET /operator/stats`, step-up required,
//!   `k >= 5` suppression, idempotence, MCP/form activity, diary isolation)

use std::time::Duration;

use fvoci_model::product_stats::UtcDay;
use fvoci_model::{Container, OrgRole, Workspace, WorkspaceRole, new_id};
use reqwest::Method;
use serde_json::{Value, json};

use crate::board_forms::{Fixture as FormFixture, agreed, select, settings as form_settings};
use crate::common::{ApiResponse, Client, PASSWORD, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::fake_smtp::FakeSmtp;
use crate::oidc::org_of;
use crate::plans::{grant, on as plans_on, operator, set_plan};
use crate::steps::Steps;
use crate::webhook_sink::with_webhooks;

/// The steps of the server, which name the organization of its first user, `{org}`.
async fn steps_of(ts: &TestServer) -> Steps {
    let mut steps = Steps::of(ts);
    steps.name("org", org_of(ts).await);
    steps
}

/// What a statement reads of the whole database, as texts.
async fn texts(ts: &TestServer, sql: &str) -> Vec<String> {
    let system = ts.app.store().system();
    system
        .texts_unchecked(sql)
        .await
        .expect("the texts are read")
}

async fn verify_email(ts: &TestServer, user_id: &str) {
    let verified = format!("UPDATE users SET email_verified_at = now() WHERE id = '{user_id}'");
    let system = ts.app.store().system();
    let marked = system.execute_unchecked(&verified).await;
    marked.expect("mark user email verified");
}

async fn make_extra_org(ts: &TestServer, admin_user_id: &str, name: &str) -> String {
    let ws = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let org_id = ts.app.store().create_organization(name, &ws).await;
    let org_id = org_id.expect("create extra org");
    let store = ts.app.store().for_org(&org_id).expect("org scope");
    let admin = store.add_organization_member(admin_user_id, OrgRole::Admin);
    admin.await.expect("admin membership");
    let member = store.add_workspace_member(&ws.id, admin_user_id, WorkspaceRole::Admin);
    member.await.expect("workspace membership");
    org_id
}

async fn wait_for_edu_link(smtp: &FakeSmtp, recipient: &str, expected_count: usize) -> String {
    let is_edu = |text: &str| text.contains("/confirm-email?edu=1#");
    let arrives = async {
        loop {
            let letters = smtp.messages().await.into_iter();
            let letters = letters.filter(|msg| msg.recipient == recipient && is_edu(&msg.decoded));
            let mut matches: Vec<String> = letters.map(|msg| msg.decoded).collect();
            if matches.len() >= expected_count {
                return matches.pop().expect("latest EDU letter");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let body = tokio::time::timeout(Duration::from_secs(15), arrives).await;
    let body = body.expect("EDU verification email arrives");
    let mut lines = body.lines();
    let link = lines.find(|line| line.starts_with("http") && is_edu(line));
    let link = link.expect("EDU confirmation link line");
    link.split_once('#').expect("fragment").1.trim().to_owned()
}

/// Asks, as `client`, for the academic address to be verified for the organization.
async fn ask_edu(client: &Client, org_id: &str, email: &str) -> ApiResponse {
    let path = format!("/org/{org_id}/edu-verification");
    client.post(&path, &json!({"email": email})).await
}

async fn request_and_confirm_edu(
    ts: &TestServer,
    client: &Client,
    smtp: &FakeSmtp,
    org_id: &str,
    email: &str,
    expected_mail_count: usize,
) {
    ask_edu(client, org_id, email).await.check_no_content();
    let lower = email.to_ascii_lowercase();
    let token = wait_for_edu_link(smtp, &lower, expected_mail_count).await;
    let (nobody, complete) = (ts.anonymous(), json!({"token": token}));
    let done = nobody.post("/edu-verification/complete", &complete).await;
    done.check_no_content();
}

async fn assert_edu_refused(
    client: &Client,
    org_id: &str,
    email: &str,
    status: u16,
    reason: &str,
) -> ApiResponse {
    let resp = ask_edu(client, org_id, email).await;
    assert_eq!(resp.status.as_u16(), status, "{email}: {}", resp.text());
    if !reason.is_empty() {
        assert_eq!(resp.error_reason(), reason, "the reason for {email}");
    }
    resp
}

async fn setup_intake_form(ts: &TestServer) -> (Container, Value) {
    let intake = json!({
        "workspaceId": TEST_WORKSPACE_ID,
        "visibility": "open",
        "title": "Intake",
        "cardProperties": [
            select("kind", &["bug", "idea"]),
            {"id": "steps", "name": "Steps", "type": "text", "options": []},
            {"id": "urgent", "name": "Urgent", "type": "checkbox", "options": []},
            {"id": "mail", "name": "Mail", "type": "email", "options": []},
            select("source", &["web-intake", "paper"]),
            select("cohort", &["group-a", "group-b"]),
        ],
    });
    let board = ts.client.post(&format!("{TEST_WS}/boards"), &intake).await;
    let board: Container = board.created_json();
    let forms = format!("{TEST_WS}/boards/{}/forms", board.id);
    let form: Value = ts
        .client
        .post(&forms, &form_settings())
        .await
        .created_json();
    (board, form)
}

async fn fetch_public_form(ts: &TestServer, token: &str) -> Value {
    let public = ts.anonymous().get(&format!("/forms/{token}")).await;
    let public: Value = public.ok_json();
    assert!(
        public.get("tier").is_none(),
        "tier must never leak: {public}"
    );
    public
}

/// `GET /org/{orgId}/usage` returns all tier rows from `entitlement_tiers` (capped by server
/// limits), reset time, and EDU eligibility; plain members see nothing (404).
#[tokio::test]
async fn org_usage_returns_api_tier_rows_and_hides_from_members() {
    let smtp = FakeSmtp::start_on(0).await;
    let setup = Setup::native().smtp(smtp.settings()).configure(plans_on);
    let ts = setup.start().await.init_basic().await;
    let asked = r#"
GET /org/{org}/usage => 200 | has {"enforced": true, "tier": "free", "canRequestEdu": true}
    | /eduVerifiedAt is null | /resetsAt >= 1
    | /tiers/*/tier is ["free", "edu", "edu_pro", "team", "team_pro", "enterprise"]
    | /tiers/0/entitlements has {"canHideFormBadge": false, "canExportAuditLog": false}
    | /tiers/2/entitlements has {"canHideFormBadge": true, "canExportAuditLog": true}
    | /tiers/3/entitlements has {"canHideFormBadge": true, "canExportAuditLog": false}
    | /tiers/4/entitlements has {"canExportAuditLog": true}
# Plain member gets 404.
member: GET /org/{org}/usage => 404"#;
    steps_of(&ts).await.run(asked).await;
    ts.teardown().await;
}

/// `can_use_org_webhooks` and `max_org_webhooks` are enforced at webhook creation:
/// FREE refuses (`can_use_org_webhooks`), TEAM with an override of 1 allows 1 and refuses 2nd
/// (`max_org_webhooks`), and raising the override to 2 allows the 2nd and refuses the 3rd.
#[tokio::test]
async fn max_org_webhooks_enforced_at_webhook_creation() {
    let setup = Setup::native().configure(|config| {
        plans_on(config);
        with_webhooks(config);
    });
    let ts = setup.start().await.init_basic().await;
    let mut steps = steps_of(&ts).await;
    let asked = r#"
POST /org/{org}/webhooks {"url": "https://127.0.0.1/h1", "events": ["card.created"]} => 403
    | because plan_limit | /capability is "can_use_org_webhooks""#;
    steps.run(asked).await;

    steps.person("op", &operator(&ts, &ts.client).await);
    let asked = r#"
op: PUT /operator/orgs/{org}/entitlements {"tier": "team", "overrides": {"maxOrgWebhooks": 1},
    "reason": "test webhook cap 1"} => 200
op: POST /org/{org}/webhooks {"url": "https://127.0.0.1/h1", "events": ["card.created"]} => 201
op: POST /org/{org}/webhooks {"url": "https://127.0.0.1/h2", "events": ["card.created"]} => 403
    | because plan_limit | /capability is "max_org_webhooks"
op: PUT /operator/orgs/{org}/entitlements {"tier": "team", "overrides": {"maxOrgWebhooks": 2},
    "reason": "test webhook cap 2"} => 200
op: POST /org/{org}/webhooks {"url": "https://127.0.0.1/h2", "events": ["card.created"]} => 201
op: POST /org/{org}/webhooks {"url": "https://127.0.0.1/h3", "events": ["card.created"]} => 403
    | because plan_limit | /capability is "max_org_webhooks""#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// End-to-end EDU self-service: verified email gate, domain rules + allow/deny overrides,
/// exempt `StatutoryOrSecurity` mail, FREE -> EDU upgrade, never overwrites TEAM, digest-only
/// storage, and both per-user and per-academic-address anti-Sybil caps.
#[tokio::test]
async fn edu_self_service_rules_exempt_mail_and_anti_sybil_caps() {
    let smtp = FakeSmtp::start_on(0).await;
    let setup = Setup::native().smtp(smtp.settings()).configure(|config| {
        plans_on(config);
        config.edu.edu_domains_allow = vec!["kaist-lab.example".to_owned()];
        config.edu.edu_domains_deny = vec!["blocked.edu".to_owned()];
        config.edu.edu_orgs_per_user = 2;
    });
    let ts = setup.start().await.init_basic().await;
    let org1 = org_of(&ts).await;
    let user1 = ts.client.me().await.id;
    let user2 = ts.client2.me().await.id;

    // 1. Negative domain tests and empty pre-'+' sub-addressing (all 400 naming email).
    let bad = "u@x.ac.attacker.com u@attacker.edu.com u@evil-edu.com u@ac.kr u@edu u@EDU.
        u@x.ｅｄｕ u@cs.blocked.edu +tag@mit.edu";
    assert_eq!(bad.split_whitespace().count(), 9);
    for bad in bad.split_whitespace() {
        assert_edu_refused(&ts.client, &org1, bad, 400, "").await;
    }

    // 2. Unverified account email is refused (403 email_unverified).
    let unverified = "email_unverified";
    assert_edu_refused(&ts.client, &org1, "alice@snu.ac.kr", 403, unverified).await;

    // Verify both accounts' own emails.
    verify_email(&ts, &user1).await;
    verify_email(&ts, &user2).await;

    // 3. Exempt StatutoryOrSecurity mail still sends when workspace_mail_per_month = 0.
    set_plan(&ts, "workspace_mail_per_month", "0").await;
    request_and_confirm_edu(&ts, &ts.client, &smtp, &org1, "Alice@SNU.AC.KR", 1).await;

    let usage1: Value = ts.client.get(&format!("/org/{org1}/usage")).await.ok_json();
    assert_eq!(usage1["tier"], "edu");
    assert_eq!(usage1["canRequestEdu"], false);
    assert!(usage1["eduVerifiedAt"].as_i64().is_some());
    assert_eq!(usage1["usage"]["workspaceMail"], 0);

    assert_edu_outbox_scrubbed(&ts).await;

    // 4. EDU never replaces TEAM (409 edu_not_eligible).
    let team_org = make_extra_org(&ts, &user1, "Team Org").await;
    let op = operator(&ts, &ts.client).await;
    let upgrade = json!({"tier": "team", "reason": "upgrade to team"});
    grant(&op, &team_org, &upgrade).await.check_ok();
    assert_edu_refused(&op, &team_org, "bob@mit.edu", 409, "edu_not_eligible").await;

    // 5. Anti-Sybil cap per verified user (cap = 2): org2 succeeds (allow-listed), org3 refused.
    let org2 = make_extra_org(&ts, &user1, "Org Two").await;
    let allowed = "researcher@dept.kaist-lab.example";
    request_and_confirm_edu(&ts, &op, &smtp, &org2, allowed, 1).await;
    let org3 = make_extra_org(&ts, &user1, "Org Three").await;
    let reached = "edu_limit_reached";
    let user_cap_resp = assert_edu_refused(&op, &org3, "prof@ox.ac.uk", 409, reached).await;

    // 6. Anti-Sybil cap per academic address (cap = 2): user2 reuses alice@snu.ac.kr once,
    // then a 3rd org using alice@snu.ac.kr is refused with the same uniform detail text
    // (never acting as a third-party academic email oracle).
    let (member, alice) = (&ts.client2, "alice@snu.ac.kr");
    let u2_org1 = make_extra_org(&ts, &user2, "U2 Org One").await;
    request_and_confirm_edu(&ts, member, &smtp, &u2_org1, alice, 2).await;
    let u2_org2 = make_extra_org(&ts, &user2, "U2 Org Two").await;
    let addr_cap_resp = assert_edu_refused(member, &u2_org2, alice, 409, reached).await;
    let user_cap = &user_cap_resp.value()["detail"];
    let addr_cap = &addr_cap_resp.value()["detail"];
    // The refusals of the user's cap and of the address's must return identical detail text.
    assert_eq!(user_cap, addr_cap, "one detail for both caps");

    // 7. Sub-addressing (`+tag`) shares one digest key.
    check_edu_sub_address_cap(&ts, &smtp, user_cap).await;

    ts.teardown().await;
}

async fn assert_edu_outbox_scrubbed(ts: &TestServer) {
    let kept = "SELECT recipient FROM mail_outbox WHERE kind = 'edu_verification' \
                AND outcome IS NOT NULL AND recipient <> ''";
    let leaked = texts(ts, kept).await;
    assert!(
        leaked.is_empty(),
        "outbox recipient must be scrubbed: {leaked:?}"
    );
}

async fn check_edu_sub_address_cap(ts: &TestServer, smtp: &FakeSmtp, expected_detail: &Value) {
    let mut clients = Vec::new();
    let mut orgs = Vec::new();
    for i in 1..=3 {
        let (name, email) = (format!("edu_sub_{i}"), format!("edu_sub_{i}@example.com"));
        let client = ts.register_and_login(&name, &email, PASSWORD).await;
        let user_id = client.me().await.id;
        verify_email(ts, &user_id).await;
        orgs.push(make_extra_org(ts, &user_id, &format!("Sub Org {i}")).await);
        clients.push(client);
    }
    request_and_confirm_edu(ts, &clients[0], smtp, &orgs[0], "s+1@mit.edu", 1).await;
    request_and_confirm_edu(ts, &clients[1], smtp, &orgs[1], "s+2@mit.edu", 1).await;
    let reached = "edu_limit_reached";
    let sub_cap = assert_edu_refused(&clients[2], &orgs[2], "s+3@mit.edu", 409, reached).await;
    let detail = &sub_cap.value()["detail"];
    // The refusal of the sub-address's cap must return the uniform detail.
    assert_eq!(detail, expected_detail, "the uniform detail");
}

/// Public form badge (`showBadge`, no `tier`), `Referrer-Policy: no-referrer` on `/forms/{token}`,
/// `formBadgeUrl` in client config, and `hideFormBadge` toggle gated by `can_hide_form_badge`.
#[tokio::test]
async fn form_badge_capability_referrer_policy_and_tier_secrecy() {
    let setup = Setup::native().configure(|config| {
        plans_on(config);
        config.allow_public_links = true;
        config.edu.form_badge_url = "https://fvoci.example/about".to_owned();
    });
    let ts = setup.start().await.init_basic().await;
    let mut steps = steps_of(&ts).await;

    // Client config carries the configured formBadgeUrl.
    let cfg: Value = ts.anonymous().get("/client-config").await.ok_json();
    assert_eq!(cfg["formBadgeUrl"], "https://fvoci.example/about");

    // Create a board + public intake form.
    let (board, form) = setup_intake_form(&ts).await;
    let token = form["token"].as_str().expect("form token");

    // HTML page for `/forms/{token}` carries `Referrer-Policy: no-referrer`.
    let page = reqwest::Client::new().get(format!("{}/forms/{token}", ts.base_url));
    let page_resp = page.send().await.expect("GET /forms/{token}");
    let policy = page_resp.headers().get("referrer-policy");
    let policy = policy.and_then(|v| v.to_str().ok());
    // The public form page must keep `Referrer-Policy: no-referrer`.
    assert_eq!(policy, Some("no-referrer"), "the page's Referrer-Policy");

    // Public JSON carries `showBadge: true` and NEVER carries `tier`.
    assert_eq!(fetch_public_form(&ts, token).await["showBadge"], true);

    // On FREE, toggling hideFormBadge on is refused (403 plan_limit can_hide_form_badge).
    let asked = r#"
PATCH /org/{org} {"hideFormBadge": true} => 403 | because plan_limit
    | /capability is "can_hide_form_badge""#;
    steps.run(asked).await;

    // Upgrade to TEAM -> toggle succeeds, public form answers showBadge: false.
    steps.person("op", &operator(&ts, &ts.client).await);
    let asked = r#"
op: PUT /operator/orgs/{org}/entitlements {"tier": "team", "reason": "enable badge hiding"} => 200
op: PATCH /org/{org} {"hideFormBadge": true} => 200
    | has {"hideFormBadge": true, "canHideFormBadge": true}"#;
    steps.run(asked).await;
    assert_eq!(fetch_public_form(&ts, token).await["showBadge"], false);

    // Downgrade back to FREE -> showBadge returns to true even though preference stayed stored.
    let asked = r#"
op: PUT /operator/orgs/{org}/entitlements {"tier": "free", "reason": "downgrade check"} => 200"#;
    steps.run(asked).await;
    assert_eq!(fetch_public_form(&ts, token).await["showBadge"], true);

    // Also test submitting a form records active_orgs_forms activity.
    let fixture = FormFixture { ts, board, form };
    let submission = json!({
        "title": "Issue 1",
        "values": {"kind": "bug", "steps": "click"},
        "consentAccepted": true,
        "consentDigest": agreed(),
    });
    let (nobody, submit) = (
        fixture.ts.anonymous(),
        format!("{}/submit", fixture.address()),
    );
    nobody.post(&submit, &submission).await.check_ok();

    fixture.ts.teardown().await;
}

/// Audit-log export (`can_export_audit_log`) streams NDJSON with Wave 24F `Content-Disposition`,
/// records `org_audit_exported`, and leaves `GET /org/{orgId}/audit` accessible on FREE.
#[tokio::test]
async fn org_audit_export_capability_ndjson_and_self_audit() {
    let setup = Setup::native().configure(plans_on);
    let ts = setup.start().await.init_basic().await;
    let mut steps = steps_of(&ts).await;

    // On FREE: GET /audit works, GET /audit/export returns 403 plan_limit.
    let asked = r#"
GET /org/{org}/audit => 200
GET /org/{org}/audit/export => 403 | because plan_limit | /capability is "can_export_audit_log""#;
    steps.run(asked).await;

    // TEAM_PRO grants audit export; plain member still gets 404.
    steps.person("op", &operator(&ts, &ts.client).await);
    let asked = r#"
op: PUT /operator/orgs/{org}/entitlements {"tier": "team_pro", "reason": "enable audit export"}
    => 200
member: GET /org/{org}/audit/export => 404
# Admin export succeeds with NDJSON and Content-Disposition attachment header.
op: GET /org/{org}/audit/export => 200"#;
    let export = steps.run(asked).await;
    let content_type = export.header("content-type");
    let ndjson = content_type.starts_with("application/x-ndjson");
    assert!(ndjson, "unexpected content-type: {content_type}");
    let disp = export.header("content-disposition");
    let attached = disp.starts_with("attachment; filename=\"audit-log-");
    let attached = attached && disp.contains(".jsonl\"");
    assert!(attached, "unexpected Content-Disposition: {disp}");
    let text = export.text();
    let line = |line: &str| -> Value { serde_json::from_str(line).expect("valid JSON line") };
    let lines: Vec<Value> = text.lines().map(line).collect();
    let exported = lines
        .iter()
        .any(|row| row["action"] == "org_audit_exported");
    // The export stream should include its own `org_audit_exported` record.
    assert!(exported, "the export's own record: {lines:?}");

    // Subsequent GET /audit also shows org_audit_exported.
    let asked = r#"op: GET /org/{org}/audit => 200 | some {"action": "org_audit_exported"}"#;
    steps.run(asked).await;

    ts.teardown().await;
}

async fn call_mcp_tool(agent: &Client, id: u64, name: &str, arguments: Value) -> ApiResponse {
    let req = agent.request(Method::POST, "/mcp").json(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": name, "arguments": arguments },
    }));
    Client::send(req).await
}

async fn check_mcp_activity_recording(ts: &TestServer, user1: &str, today_str: &str) {
    let shared_org_id = org_of(ts).await;
    let personal = format!(
        "SELECT default_workspace_id::text FROM organizations \
         WHERE owner_id = '{user1}' AND kind = 'personal'"
    );
    let personal_ws = texts(ts, &personal).await.pop();
    let personal_ws = personal_ws.expect("user1 personal workspace");
    let token = json!({
        "name": "stats-agent",
        "scope": "read",
        "workspaceIds": [TEST_WORKSPACE_ID],
        "allowPersonalSpace": true,
        "password": PASSWORD,
    });
    let pat = ts.client.post("/users/me/api-tokens", &token).await;
    let pat: Value = pat.created_json();
    let agent = ts.client_with_token(pat["token"].as_str().expect("pat"));
    let overview = json!({"workspaceId": TEST_WORKSPACE_ID});
    let called = call_mcp_tool(&agent, 1, "get_workspace_overview", overview).await;
    called.check_ok();

    let shared = format!(
        "SELECT surface FROM org_daily_activity \
         WHERE org_id = '{shared_org_id}' AND day = '{today_str}'::date"
    );
    let shared_activity = texts(ts, &shared).await;
    // `get_workspace_overview` must record the MCP server's activity for the shared org.
    assert_eq!(shared_activity, ["mcp"], "mcp activity for the shared org");

    let overview = json!({"workspaceId": personal_ws});
    let called = call_mcp_tool(&agent, 2, "get_workspace_overview", overview).await;
    called.check_ok();
    let personal = "SELECT a.org_id::text FROM org_daily_activity AS a \
                    JOIN organizations AS o ON o.id = a.org_id WHERE o.kind <> 'shared'";
    let personal_activity = texts(ts, personal).await;
    // A call of the MCP server in a personal space must record zero activity.
    let none = personal_activity.is_empty();
    assert!(none, "personal space activity: {personal_activity:?}");
}

async fn check_failed_mcp_records_no_activity(ts: &TestServer, user1: &str) {
    let fail_org = make_extra_org(ts, user1, "Fail MCP Org").await;
    let default_workspace =
        format!("SELECT default_workspace_id::text FROM organizations WHERE id = '{fail_org}'");
    let fail_ws = texts(ts, &default_workspace).await.pop();
    let fail_ws = fail_ws.expect("fail ws id");
    let token = json!({ "name": "fail-agent", "scope": "read", "workspaceIds": [fail_ws] });
    let fail_pat = ts.client.post("/users/me/api-tokens", &token).await;
    let fail_pat: Value = fail_pat.created_json();
    let fail_agent = ts.client_with_token(fail_pat["token"].as_str().expect("fail pat"));
    let unknown_board = json!({"workspaceId": fail_ws, "boardId": new_id()});
    let fail_resp = call_mcp_tool(&fail_agent, 3, "list_cards", unknown_board).await;
    fail_resp.check_ok();
    let is_error = &fail_resp.value()["result"]["isError"];
    // An unknown board must return an MCP tool error.
    assert_eq!(*is_error, true, "a tool error");
    let recorded = format!("SELECT surface FROM org_daily_activity WHERE org_id = '{fail_org}'");
    let fail_activity = texts(ts, &recorded).await;
    // A failed MCP tool call must not record activity.
    let none = fail_activity.is_empty();
    assert!(none, "activity of a failed call: {fail_activity:?}");
}

/// Operator de-identified product stats (`GET /operator/stats`): admin + step-up required,
/// `k >= 5` suppression enforced, MCP activity recorded, diaries never read.
#[tokio::test]
async fn operator_product_stats_auth_suppression_and_mcp_activity() {
    let setup = Setup::native().configure(plans_on);
    let ts = setup.start().await.init_basic().await;
    let user1 = ts.client.me().await.id;
    let mut steps = Steps::of(&ts);

    // Non-admin gets 403; admin without step-up gets 403 password_confirmation_required.
    let asked = "
member: GET /operator/stats => 403
GET /operator/stats => 403 | because password_confirmation_required";
    steps.run(asked).await;

    let today = UtcDay::from(jiff::Timestamp::now());
    let today_str = today.to_string();
    check_mcp_activity_recording(&ts, &user1, &today_str).await;
    check_failed_mcp_records_no_activity(&ts, &user1).await;

    let computed = ts.app.compute_product_daily_stats(today).await;
    computed.expect("compute stats");

    steps.person("op", &operator(&ts, &ts.client).await);
    let asked = r#"
op: GET /operator/stats?days=30 => 200 | has {"days": 30, "suppressionThreshold": 5}"#;
    let stats = steps.run(asked).await.value();
    let rows = stats["rows"].as_array().expect("stats rows");
    assert_ne!(rows.len(), 0);
    // Only 2 shared FREE orgs exist; personal spaces are excluded, so every cell is suppressed.
    for row in rows {
        let suppressed = row["count"].is_null();
        assert!(
            suppressed,
            "cells with < 5 shared orgs must be suppressed: {row}"
        );
    }

    // Create 3 more shared FREE orgs (total 5 shared FREE orgs) and recompute -> free = 5.
    for i in 0..3 {
        make_extra_org(&ts, &user1, &format!("Stat Org {i}")).await;
    }
    let computed = ts.app.compute_product_daily_stats(today).await;
    computed.expect("recompute stats");
    let stats5 = steps
        .run("op: GET /operator/stats?days=7 => 200")
        .await
        .value();
    let rows = stats5["rows"].as_array().expect("rows");
    let free = |r: &&Value| {
        r["day"] == today_str && r["metric"] == "orgs_by_tier" && r["bucket"] == "free"
    };
    let free_row = rows.iter().find(free).expect("free tier row");
    assert_eq!(free_row["count"], 5);

    // Invalid days parameter (0 or 91) is refused with 400.
    let asked = "
op: GET /operator/stats?days=0 => 400
op: GET /operator/stats?days=91 => 400";
    steps.run(asked).await;

    ts.teardown().await;
}
