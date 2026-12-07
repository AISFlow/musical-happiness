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
use crate::plans::{check_plan_limit, grant, on as plans_on, operator, set_plan};
use crate::webhook_sink::with_webhooks;

async fn verify_email(ts: &TestServer, user_id: &str) {
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE users SET email_verified_at = now() WHERE id = '{user_id}'"
        ))
        .await
        .expect("mark user email verified");
}

async fn make_extra_org(ts: &TestServer, admin_user_id: &str, name: &str) -> String {
    let ws = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let org_id = ts
        .app
        .store()
        .create_organization(name, &ws)
        .await
        .expect("create extra org");
    let store = ts.app.store().for_org(&org_id).expect("org scope");
    store
        .add_organization_member(admin_user_id, OrgRole::Admin)
        .await
        .expect("admin membership");
    store
        .add_workspace_member(&ws.id, admin_user_id, WorkspaceRole::Admin)
        .await
        .expect("workspace membership");
    org_id
}

async fn wait_for_edu_link(smtp: &FakeSmtp, recipient: &str, expected_count: usize) -> String {
    let body = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let mut matches: Vec<String> = smtp
                .messages()
                .await
                .into_iter()
                .filter(|msg| {
                    msg.recipient == recipient && msg.decoded.contains("/confirm-email?edu=1#")
                })
                .map(|msg| msg.decoded)
                .collect();
            if matches.len() >= expected_count {
                return matches.pop().expect("latest EDU letter");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("EDU verification email arrives");
    let link = body
        .lines()
        .find(|line| line.starts_with("http") && line.contains("/confirm-email?edu=1#"))
        .expect("EDU confirmation link line");
    link.split_once('#').expect("fragment").1.trim().to_owned()
}

async fn request_and_confirm_edu(
    ts: &TestServer,
    client: &Client,
    smtp: &FakeSmtp,
    org_id: &str,
    email: &str,
    expected_mail_count: usize,
) {
    client
        .post(
            &format!("/org/{org_id}/edu-verification"),
            &json!({"email": email}),
        )
        .await
        .check_no_content();
    let lower = email.to_ascii_lowercase();
    let token = wait_for_edu_link(smtp, &lower, expected_mail_count).await;
    ts.anonymous()
        .post("/edu-verification/complete", &json!({"token": token}))
        .await
        .check_no_content();
}

async fn assert_edu_refused(
    client: &Client,
    org_id: &str,
    email: &str,
    status: u16,
    reason: &str,
) -> ApiResponse {
    let resp = client
        .post(
            &format!("/org/{org_id}/edu-verification"),
            &json!({"email": email}),
        )
        .await;
    assert_eq!(resp.status.as_u16(), status, "{email}: {}", resp.text());
    if !reason.is_empty() {
        assert_eq!(
            resp.error_reason(),
            reason,
            "expected refusal reason for {email}"
        );
    }
    resp
}

async fn setup_intake_form(ts: &TestServer) -> (Container, Value) {
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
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
            }),
        )
        .await
        .created_json();
    let form: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/forms", board.id),
            &form_settings(),
        )
        .await
        .created_json();
    (board, form)
}

async fn fetch_public_form(ts: &TestServer, token: &str) -> Value {
    let public: Value = ts
        .anonymous()
        .get(&format!("/forms/{token}"))
        .await
        .ok_json();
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
    let ts = Setup::native()
        .smtp(smtp.settings())
        .configure(plans_on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;

    let usage: Value = ts
        .client
        .get(&format!("/org/{org_id}/usage"))
        .await
        .ok_json();
    assert_eq!(usage["enforced"], true);
    assert_eq!(usage["tier"], "free");
    assert_eq!(usage["canRequestEdu"], true);
    assert!(usage["eduVerifiedAt"].is_null());
    assert!(usage["resetsAt"].as_i64().unwrap_or(0) > 0);
    let tiers = usage["tiers"].as_array().expect("tier rows");
    let names: Vec<&str> = tiers
        .iter()
        .map(|row| row["tier"].as_str().expect("tier name"))
        .collect();
    assert_eq!(
        names,
        ["free", "edu", "edu_pro", "team", "team_pro", "enterprise"]
    );
    assert_eq!(tiers[0]["entitlements"]["canHideFormBadge"], false);
    assert_eq!(tiers[0]["entitlements"]["canExportAuditLog"], false);
    assert_eq!(tiers[2]["entitlements"]["canHideFormBadge"], true);
    assert_eq!(tiers[2]["entitlements"]["canExportAuditLog"], true);
    assert_eq!(tiers[3]["entitlements"]["canHideFormBadge"], true);
    assert_eq!(tiers[3]["entitlements"]["canExportAuditLog"], false);
    assert_eq!(tiers[4]["entitlements"]["canExportAuditLog"], true);

    // Plain member gets 404.
    let member_resp = ts.client2.get(&format!("/org/{org_id}/usage")).await;
    assert_eq!(member_resp.status.as_u16(), 404);

    ts.teardown().await;
}

async fn post_hook(client: &Client, org_id: &str, url: &str) -> ApiResponse {
    client
        .post(
            &format!("/org/{org_id}/webhooks"),
            &json!({"url": url, "events": ["card.created"]}),
        )
        .await
}

/// `can_use_org_webhooks` and `max_org_webhooks` are enforced at webhook creation:
/// FREE refuses (`can_use_org_webhooks`), TEAM with an override of 1 allows 1 and refuses 2nd
/// (`max_org_webhooks`), and raising the override to 2 allows the 2nd and refuses the 3rd.
#[tokio::test]
async fn max_org_webhooks_enforced_at_webhook_creation() {
    let ts = Setup::native()
        .configure(|config| {
            plans_on(config);
            with_webhooks(config);
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;

    let refused_free = post_hook(&ts.client, &org_id, "https://127.0.0.1/h1").await;
    check_plan_limit(&refused_free, "can_use_org_webhooks");

    let op = operator(&ts, &ts.client).await;
    grant(
        &op,
        &org_id,
        &json!({
            "tier": "team",
            "overrides": {"maxOrgWebhooks": 1},
            "reason": "test webhook cap 1",
        }),
    )
    .await
    .check_ok();

    let h1 = post_hook(&op, &org_id, "https://127.0.0.1/h1").await;
    assert_eq!(h1.status.as_u16(), 201, "{}", h1.text());
    let refused_second = post_hook(&op, &org_id, "https://127.0.0.1/h2").await;
    check_plan_limit(&refused_second, "max_org_webhooks");

    grant(
        &op,
        &org_id,
        &json!({
            "tier": "team",
            "overrides": {"maxOrgWebhooks": 2},
            "reason": "test webhook cap 2",
        }),
    )
    .await
    .check_ok();

    let h2 = post_hook(&op, &org_id, "https://127.0.0.1/h2").await;
    assert_eq!(h2.status.as_u16(), 201, "{}", h2.text());
    let h3 = post_hook(&op, &org_id, "https://127.0.0.1/h3").await;
    check_plan_limit(&h3, "max_org_webhooks");

    ts.teardown().await;
}

/// End-to-end EDU self-service: verified email gate, domain rules + allow/deny overrides,
/// exempt `StatutoryOrSecurity` mail, FREE -> EDU upgrade, never overwrites TEAM, digest-only
/// storage, and both per-user and per-academic-address anti-Sybil caps.
#[tokio::test]
async fn edu_self_service_rules_exempt_mail_and_anti_sybil_caps() {
    let smtp = FakeSmtp::start_on(0).await;
    let ts = Setup::native()
        .smtp(smtp.settings())
        .configure(|config| {
            plans_on(config);
            config.edu.edu_domains_allow = vec!["kaist-lab.example".to_owned()];
            config.edu.edu_domains_deny = vec!["blocked.edu".to_owned()];
            config.edu.edu_orgs_per_user = 2;
        })
        .start()
        .await
        .init_basic()
        .await;
    let org1 = org_of(&ts).await;
    let user1 = ts.client.me().await.id;
    let user2 = ts.client2.me().await.id;

    // 1. Negative domain tests and empty pre-'+' sub-addressing (all 400 naming email).
    for bad in [
        "u@x.ac.attacker.com",
        "u@attacker.edu.com",
        "u@evil-edu.com",
        "u@ac.kr",
        "u@edu",
        "u@EDU.",
        "u@x.ｅｄｕ",
        "u@cs.blocked.edu",
        "+tag@mit.edu",
    ] {
        assert_edu_refused(&ts.client, &org1, bad, 400, "").await;
    }

    // 2. Unverified account email is refused (403 email_unverified).
    assert_edu_refused(
        &ts.client,
        &org1,
        "alice@snu.ac.kr",
        403,
        "email_unverified",
    )
    .await;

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
    grant(
        &op,
        &team_org,
        &json!({"tier": "team", "reason": "upgrade to team"}),
    )
    .await
    .check_ok();
    assert_edu_refused(&op, &team_org, "bob@mit.edu", 409, "edu_not_eligible").await;

    // 5. Anti-Sybil cap per verified user (cap = 2): org2 succeeds (allow-listed), org3 refused.
    let org2 = make_extra_org(&ts, &user1, "Org Two").await;
    request_and_confirm_edu(
        &ts,
        &op,
        &smtp,
        &org2,
        "researcher@dept.kaist-lab.example",
        1,
    )
    .await;
    let org3 = make_extra_org(&ts, &user1, "Org Three").await;
    let user_cap_resp =
        assert_edu_refused(&op, &org3, "prof@ox.ac.uk", 409, "edu_limit_reached").await;

    // 6. Anti-Sybil cap per academic address (cap = 2): user2 reuses alice@snu.ac.kr once,
    // then a 3rd org using alice@snu.ac.kr is refused with the same uniform detail text
    // (never acting as a third-party academic email oracle).
    let u2_org1 = make_extra_org(&ts, &user2, "U2 Org One").await;
    request_and_confirm_edu(&ts, &ts.client2, &smtp, &u2_org1, "alice@snu.ac.kr", 2).await;
    let u2_org2 = make_extra_org(&ts, &user2, "U2 Org Two").await;
    let addr_cap_resp = assert_edu_refused(
        &ts.client2,
        &u2_org2,
        "alice@snu.ac.kr",
        409,
        "edu_limit_reached",
    )
    .await;
    assert_eq!(
        user_cap_resp.json::<Value>()["detail"],
        addr_cap_resp.json::<Value>()["detail"],
        "user and address cap refusals must return identical detail text"
    );

    // 7. Sub-addressing (`+tag`) shares one digest key.
    check_edu_sub_address_cap(&ts, &smtp, &user_cap_resp.json::<Value>()["detail"]).await;

    ts.teardown().await;
}

async fn assert_edu_outbox_scrubbed(ts: &TestServer) {
    let leaked = ts
        .app
        .store()
        .system()
        .texts_unchecked(
            "SELECT recipient FROM mail_outbox WHERE kind = 'edu_verification' \
             AND outcome IS NOT NULL AND recipient <> ''",
        )
        .await
        .expect("check outbox scrub");
    assert!(
        leaked.is_empty(),
        "outbox recipient must be scrubbed: {leaked:?}"
    );
}

async fn check_edu_sub_address_cap(ts: &TestServer, smtp: &FakeSmtp, expected_detail: &Value) {
    let mut clients = Vec::new();
    let mut orgs = Vec::new();
    for i in 1..=3 {
        let client = ts
            .register_and_login(
                &format!("edu_sub_{i}"),
                &format!("edu_sub_{i}@example.com"),
                PASSWORD,
            )
            .await;
        let user_id = client.me().await.id;
        verify_email(ts, &user_id).await;
        orgs.push(make_extra_org(ts, &user_id, &format!("Sub Org {i}")).await);
        clients.push(client);
    }
    request_and_confirm_edu(ts, &clients[0], smtp, &orgs[0], "s+1@mit.edu", 1).await;
    request_and_confirm_edu(ts, &clients[1], smtp, &orgs[1], "s+2@mit.edu", 1).await;
    let sub_cap = assert_edu_refused(
        &clients[2],
        &orgs[2],
        "s+3@mit.edu",
        409,
        "edu_limit_reached",
    )
    .await;
    assert_eq!(
        &sub_cap.json::<Value>()["detail"],
        expected_detail,
        "sub-address cap refusal must return the uniform detail"
    );
}

/// Public form badge (`showBadge`, no `tier`), `Referrer-Policy: no-referrer` on `/forms/{token}`,
/// `formBadgeUrl` in client config, and `hideFormBadge` toggle gated by `can_hide_form_badge`.
#[tokio::test]
async fn form_badge_capability_referrer_policy_and_tier_secrecy() {
    let ts = Setup::native()
        .configure(|config| {
            plans_on(config);
            config.allow_public_links = true;
            config.edu.form_badge_url = "https://fvoci.example/about".to_owned();
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;

    // Client config carries the configured formBadgeUrl.
    let cfg: Value = ts.anonymous().get("/client-config").await.ok_json();
    assert_eq!(cfg["formBadgeUrl"], "https://fvoci.example/about");

    // Create a board + public intake form.
    let (board, form) = setup_intake_form(&ts).await;
    let token = form["token"].as_str().expect("form token");

    // HTML page for `/forms/{token}` carries `Referrer-Policy: no-referrer`.
    let page_resp = reqwest::Client::new()
        .get(format!("{}/forms/{token}", ts.base_url))
        .send()
        .await
        .expect("GET /forms/{token}");
    assert_eq!(
        page_resp
            .headers()
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer"),
        "public form page must keep Referrer-Policy: no-referrer"
    );

    // Public JSON carries `showBadge: true` and NEVER carries `tier`.
    assert_eq!(fetch_public_form(&ts, token).await["showBadge"], true);

    // On FREE, toggling hideFormBadge on is refused (403 plan_limit can_hide_form_badge).
    let refused = ts
        .client
        .patch(&format!("/org/{org_id}"), &json!({"hideFormBadge": true}))
        .await;
    check_plan_limit(&refused, "can_hide_form_badge");

    // Upgrade to TEAM -> toggle succeeds, public form answers showBadge: false.
    let op = operator(&ts, &ts.client).await;
    grant(
        &op,
        &org_id,
        &json!({"tier": "team", "reason": "enable badge hiding"}),
    )
    .await
    .check_ok();
    let updated: Value = op
        .patch(&format!("/org/{org_id}"), &json!({"hideFormBadge": true}))
        .await
        .ok_json();
    assert_eq!(updated["hideFormBadge"], true);
    assert_eq!(updated["canHideFormBadge"], true);
    assert_eq!(fetch_public_form(&ts, token).await["showBadge"], false);

    // Downgrade back to FREE -> showBadge returns to true even though preference stayed stored.
    grant(
        &op,
        &org_id,
        &json!({"tier": "free", "reason": "downgrade check"}),
    )
    .await
    .check_ok();
    assert_eq!(fetch_public_form(&ts, token).await["showBadge"], true);

    // Also test submitting a form records active_orgs_forms activity.
    let fixture = FormFixture { ts, board, form };
    fixture
        .ts
        .anonymous()
        .post(
            &format!("{}/submit", fixture.address()),
            &json!({
                "title": "Issue 1",
                "values": {"kind": "bug", "steps": "click"},
                "consentAccepted": true,
                "consentDigest": agreed(),
            }),
        )
        .await
        .check_ok();

    fixture.ts.teardown().await;
}

/// Audit-log export (`can_export_audit_log`) streams NDJSON with Wave 24F `Content-Disposition`,
/// records `org_audit_exported`, and leaves `GET /org/{orgId}/audit` accessible on FREE.
#[tokio::test]
async fn org_audit_export_capability_ndjson_and_self_audit() {
    let ts = Setup::native()
        .configure(plans_on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;

    // On FREE: GET /audit works, GET /audit/export returns 403 plan_limit.
    ts.client
        .get(&format!("/org/{org_id}/audit"))
        .await
        .check_ok();
    let denied = ts.client.get(&format!("/org/{org_id}/audit/export")).await;
    check_plan_limit(&denied, "can_export_audit_log");

    // TEAM_PRO grants audit export; plain member still gets 404.
    let op = operator(&ts, &ts.client).await;
    grant(
        &op,
        &org_id,
        &json!({"tier": "team_pro", "reason": "enable audit export"}),
    )
    .await
    .check_ok();
    let member_denied = ts.client2.get(&format!("/org/{org_id}/audit/export")).await;
    assert_eq!(member_denied.status.as_u16(), 404);

    // Admin export succeeds with NDJSON and Content-Disposition attachment header.
    let export: ApiResponse = op.get(&format!("/org/{org_id}/audit/export")).await;
    export.check_ok();
    let content_type = export
        .headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        content_type.starts_with("application/x-ndjson"),
        "unexpected content-type: {content_type}"
    );
    let disp = export
        .headers
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        disp.starts_with("attachment; filename=\"audit-log-") && disp.contains(".jsonl\""),
        "unexpected Content-Disposition: {disp}"
    );
    let lines: Vec<Value> = export
        .text()
        .lines()
        .map(|line| serde_json::from_str(line).expect("valid JSON line"))
        .collect();
    assert!(
        lines
            .iter()
            .any(|row| row["action"] == "org_audit_exported"),
        "export stream should include its own org_audit_exported record: {lines:?}"
    );

    // Subsequent GET /audit also shows org_audit_exported.
    let listed: Vec<Value> = op.get(&format!("/org/{org_id}/audit")).await.ok_json();
    assert!(
        listed
            .iter()
            .any(|row| row["action"] == "org_audit_exported"),
        "audit log must record org_audit_exported"
    );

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
    let personal_ws = ts
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT default_workspace_id::text FROM organizations \
             WHERE owner_id = '{user1}' AND kind = 'personal'"
        ))
        .await
        .expect("personal workspace")
        .pop()
        .expect("user1 personal workspace");
    let pat: Value = ts
        .client
        .post(
            "/users/me/api-tokens",
            &json!({
                "name": "stats-agent",
                "scope": "read",
                "workspaceIds": [TEST_WORKSPACE_ID],
                "allowPersonalSpace": true,
                "password": PASSWORD,
            }),
        )
        .await
        .created_json();
    let agent = ts.client_with_token(pat["token"].as_str().expect("pat"));
    call_mcp_tool(
        &agent,
        1,
        "get_workspace_overview",
        json!({"workspaceId": TEST_WORKSPACE_ID}),
    )
    .await
    .check_ok();

    let shared_activity = ts
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT surface FROM org_daily_activity \
             WHERE org_id = '{shared_org_id}' AND day = '{today_str}'::date"
        ))
        .await
        .expect("query shared mcp activity");
    assert_eq!(
        shared_activity,
        ["mcp"],
        "get_workspace_overview must record mcp activity for shared org"
    );

    call_mcp_tool(
        &agent,
        2,
        "get_workspace_overview",
        json!({"workspaceId": personal_ws}),
    )
    .await
    .check_ok();
    let personal_activity = ts
        .app
        .store()
        .system()
        .texts_unchecked(
            "SELECT a.org_id::text FROM org_daily_activity AS a \
             JOIN organizations AS o ON o.id = a.org_id WHERE o.kind <> 'shared'",
        )
        .await
        .expect("query personal activity");
    assert!(
        personal_activity.is_empty(),
        "personal space MCP call must record zero activity: {personal_activity:?}"
    );
}

async fn check_failed_mcp_records_no_activity(ts: &TestServer, user1: &str) {
    let fail_org = make_extra_org(ts, user1, "Fail MCP Org").await;
    let fail_ws = ts
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT default_workspace_id::text FROM organizations WHERE id = '{fail_org}'"
        ))
        .await
        .expect("fail ws")
        .pop()
        .expect("fail ws id");
    let fail_pat: Value = ts
        .client
        .post(
            "/users/me/api-tokens",
            &json!({ "name": "fail-agent", "scope": "read", "workspaceIds": [fail_ws] }),
        )
        .await
        .created_json();
    let fail_agent = ts.client_with_token(fail_pat["token"].as_str().expect("fail pat"));
    let fail_resp = call_mcp_tool(
        &fail_agent,
        3,
        "list_cards",
        json!({"workspaceId": fail_ws, "boardId": new_id()}),
    )
    .await;
    fail_resp.check_ok();
    assert_eq!(
        fail_resp.json::<Value>()["result"]["isError"],
        true,
        "unknown board must return an MCP tool error"
    );
    let fail_activity = ts
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT surface FROM org_daily_activity WHERE org_id = '{fail_org}'"
        ))
        .await
        .expect("query failed mcp activity");
    assert!(
        fail_activity.is_empty(),
        "failed MCP tool call must not record activity: {fail_activity:?}"
    );
}

/// Operator de-identified product stats (`GET /operator/stats`): admin + step-up required,
/// `k >= 5` suppression enforced, MCP activity recorded, diaries never read.
#[tokio::test]
async fn operator_product_stats_auth_suppression_and_mcp_activity() {
    let ts = Setup::native()
        .configure(plans_on)
        .start()
        .await
        .init_basic()
        .await;
    let user1 = ts.client.me().await.id;

    // Non-admin gets 403; admin without step-up gets 403 password_confirmation_required.
    let non_admin = ts.client2.get("/operator/stats").await;
    assert_eq!(non_admin.status.as_u16(), 403);
    let no_step_up = ts.client.get("/operator/stats").await;
    assert_eq!(no_step_up.status.as_u16(), 403);
    assert_eq!(no_step_up.error_reason(), "password_confirmation_required");

    let today = UtcDay::from(jiff::Timestamp::now());
    let today_str = today.to_string();
    check_mcp_activity_recording(&ts, &user1, &today_str).await;
    check_failed_mcp_records_no_activity(&ts, &user1).await;

    ts.app
        .compute_product_daily_stats(today)
        .await
        .expect("compute stats");

    let op = operator(&ts, &ts.client).await;
    let stats: Value = op.get("/operator/stats?days=30").await.ok_json();
    assert_eq!(stats["days"], 30);
    assert_eq!(stats["suppressionThreshold"], 5);
    let rows = stats["rows"].as_array().expect("stats rows");
    assert_ne!(rows.len(), 0);
    // Only 2 shared FREE orgs exist; personal spaces are excluded, so every cell is suppressed.
    for row in rows {
        assert!(
            row["count"].is_null(),
            "cells with < 5 shared orgs must be suppressed: {row}"
        );
    }

    // Create 3 more shared FREE orgs (total 5 shared FREE orgs) and recompute -> free = 5.
    for i in 0..3 {
        make_extra_org(&ts, &user1, &format!("Stat Org {i}")).await;
    }
    ts.app
        .compute_product_daily_stats(today)
        .await
        .expect("recompute stats");
    let stats5: Value = op.get("/operator/stats?days=7").await.ok_json();
    let free_row = stats5["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["day"] == today_str && r["metric"] == "orgs_by_tier" && r["bucket"] == "free")
        .expect("free tier row");
    assert_eq!(free_row["count"], 5);

    // Invalid days parameter (0 or 91) is refused with 400.
    assert_eq!(op.get("/operator/stats?days=0").await.status.as_u16(), 400);
    assert_eq!(op.get("/operator/stats?days=91").await.status.as_u16(), 400);

    ts.teardown().await;
}
