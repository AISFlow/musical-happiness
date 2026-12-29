//! `OpenCode` provider, written approvals, operator endpoints, session header, free-tier
//! 403 handling, membership-only enforcement (guests/public-link/open-wiki/diary blocked),
//! and atomic withdrawal tests.

use fvoci_model::ai::{
    BoardAiAutofillResult, BoardAiAutofillStatus, OpencodePlan, OperatorOpencodeApproval,
};
use fvoci_model::{
    AiAssistResult, AiProvider, AiTestOutcome, OrgAiSettingsView, OrgAiTestResult, UserWorkspace,
};
use fvoci_server::config::Configuration;
use fvoci_server::config::ai::AiSettings;
use fvoci_store::SYSTEM_ORG_ID;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::ai::{a_card, with_key};
use crate::common::{Client, ROOT_WS, Setup, TestServer};
use crate::fake_openai::{FakeOpenAi, OPENAI_DELTAS};
use crate::oidc::org_of;
use crate::plans::operator;
use crate::steps::Steps;

const OPENCODE_SERVICE_KEY: &str = "oc-service-account-0123456789abcdefwxyz";

/// Turns `OpenCode` on for `{org}` with the service key, on the pay-as-you-go plan.
const TURNED_ON: &str = r#"PUT /org/{org}/ai {"enabled": true, "provider": "opencode",
    "opencodePlan": "pay_as_you_go", "model": "gpt-5", "apiKey": "{key}"}"#;

async fn start_opencode_server(fake: &FakeOpenAi) -> (TestServer, String) {
    let ai = AiSettings {
        opencode_api_url: fake.url.clone(),
        ..AiSettings::default()
    };
    let opened = |cfg: &mut Configuration| {
        with_key(cfg);
        "open".clone_into(&mut cfg.org_creation);
        cfg.allow_public_links = true;
    };
    let setup = Setup::local_mode().ai(ai).configure(opened);
    let ts = setup.start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    (ts, org_id)
}

/// The steps of a server about the organization `{org}`, with the service key as `{key}`.
fn steps_of(ts: &TestServer, org_id: &str) -> Steps {
    let mut steps = Steps::of(ts);
    steps.name("org", org_id);
    steps.name_redacted("key", OPENCODE_SERVICE_KEY);
    steps
}

async fn create_second_org(
    ts: &TestServer,
    username: &str,
    name: &str,
) -> (Client, String, String) {
    let mut steps = Steps::of(ts);
    steps.name("user", username);
    steps.name("name", name);
    let entered = r#"
nobody: POST /register {"username": "{user}", "email": "{user}@example.com",
    "password": "{password}", "organizationName": "{name}"} => 201
nobody: POST /login {"email": "{user}@example.com", "password": "{password}"} => 204"#;
    let login = steps.run(entered).await;
    let client = ts.client_with_token(&login.session_cookie().expect("session cookie"));
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    let mut workspaces = workspaces.into_iter();
    let shared = workspaces.find(|w| w.kind == fvoci_model::OrgKind::Shared);
    let shared = shared.expect("shared workspace");
    (client, shared.org_id, format!("/w/{}", shared.id))
}

async fn assist(
    client: &Client,
    card: &crate::ai::Place,
    conversation_id: Option<&str>,
) -> crate::common::ApiResponse {
    let mut body =
        json!({"containerId": card.container, "blockId": card.block, "action": "summarize"});
    if let Some(conv) = conversation_id {
        body["conversationId"] = json!(conv);
    }
    client.post(&format!("{}/ai/assist", card.ws), &body).await
}

async fn assert_free_tier_403(steps: &mut Steps, card: &crate::ai::Place, fake: &FakeOpenAi) {
    fake.forbid_model("free-model-1");
    let tried = r#"op: POST /org/{org}/ai/test {"provider": "opencode",
    "opencodePlan": "pay_as_you_go", "model": "free-model-1", "apiKey": "{key}"} => 200"#;
    let tried: OrgAiTestResult = steps.run(tried).await.json();
    let forbidden = AiTestOutcome::ModelNotAllowed;
    assert_eq!(tried.outcome, forbidden, "what a free-tier 403 maps to");
    let session = fake.last().opencode_session;
    assert!(
        session.as_deref().is_some_and(|s| s.starts_with("ses_")),
        "OpenCode probe must send x-opencode-session"
    );

    let saved = r#"op: PUT /org/{org}/ai {"enabled": true, "provider": "opencode",
    "opencodePlan": "pay_as_you_go", "model": "free-model-1"} => 200"#;
    steps.run(saved).await;
    let blocked = assist(steps.client("op"), card, None).await;
    blocked.check_status(StatusCode::FORBIDDEN);
    let reason = blocked.error_reason();
    assert_eq!(reason, "ai_model_not_allowed", "of a free-tier 403");
}

#[tokio::test]
async fn instance_org_uses_opencode_plans_session_header_and_free_tier_403() {
    let fake = FakeOpenAi::start().await;
    let (ts, org_id) = start_opencode_server(&fake).await;
    let op = operator(&ts, &ts.client).await;
    let mut steps = steps_of(&ts, &org_id);
    steps.person("op", &op);

    // Operator GET reports instance org needs no approval; PUT returns 409 and audits.
    let op_view = "op: GET /operator/orgs/{org}/opencode-approval => 200";
    let op_view: OperatorOpencodeApproval = steps.run(op_view).await.json();
    assert!(op_view.is_instance_org && op_view.allowed && op_view.approval.is_none());
    let unneeded = r#"
op: PUT /operator/orgs/{org}/opencode-approval {"reference": "Not needed",
    "approvedOn": "2026-12-01", "reason": "testing instance org refusal"} => 409
op: GET /org/{org}/ai => 200"#;
    let initial: OrgAiSettingsView = steps.run(unneeded).await.json();
    assert!(initial.opencode_allowed);

    // Go plan -> /inference/go/openai/v1/chat/completions + consistent x-opencode-session.
    let saved = r#"op: PUT /org/{org}/ai {"enabled": true, "provider": "opencode",
    "opencodePlan": "go", "model": "glm-5", "apiKey": "{key}"} => 200"#;
    let saved: OrgAiSettingsView = steps.run(saved).await.json();
    assert_eq!(saved.provider, AiProvider::Opencode);
    assert_eq!(saved.opencode_plan, Some(OpencodePlan::Go));

    let card = a_card(&op, ROOT_WS).await;
    let r1: AiAssistResult = assist(&op, &card, Some("conv_abc123")).await.ok_json();
    assert_eq!(r1.result, OPENAI_DELTAS.concat().trim());
    let req1 = fake.last();
    assert_eq!(req1.path, "/inference/go/openai/v1/chat/completions");
    assert_eq!(
        req1.authorization.as_deref(),
        Some(format!("Bearer {OPENCODE_SERVICE_KEY}").as_str())
    );
    assert_eq!(req1.opencode_session.as_deref(), Some("ses_conv_abc123"));

    assist(&op, &card, Some("conv_abc123")).await.check_ok();
    let session = fake.last().opencode_session;
    assert_eq!(session.as_deref(), Some("ses_conv_abc123"));

    assist(&op, &card, None).await.check_ok();
    let s1 = fake.last().opencode_session.expect("session header");
    assist(&op, &card, None).await.check_ok();
    let s2 = fake.last().opencode_session.expect("session header");
    assert!(s1.starts_with("ses_") && s2.starts_with("ses_") && s1 != s2);

    // Pay-as-you-go -> /inference/openai/v1/chat/completions.
    let pay_as_you_go = r#"op: PUT /org/{org}/ai {"enabled": true, "provider": "opencode",
    "opencodePlan": "pay_as_you_go", "model": "claude-sonnet-4-5"} => 200"#;
    steps.run(pay_as_you_go).await;
    assist(&op, &card, Some("payg_1")).await.check_ok();
    assert_eq!(fake.last().path, "/inference/openai/v1/chat/completions");

    assert_free_tier_403(&mut steps, &card, &fake).await;
    ts.stop().await.expect("stop");
    fake.stop();
}

async fn assert_unapproved_refused(steps: &mut Steps, fake: &FakeOpenAi) {
    let before: OrgAiSettingsView = steps.run("cust: GET /org/{org}/ai => 200").await.json();
    assert!(!before.opencode_allowed, "unapproved org disallowed");
    let refused_save = format!(
        "cust: {TURNED_ON} => 403 | because ai_provider_not_allowed
cust: GET /org/{{org}}/ai => 200"
    );
    let after_refused: OrgAiSettingsView = steps.run(&refused_save).await.json();
    assert!(
        !after_refused.enabled && !after_refused.has_org_api_key,
        "refused save must store nothing"
    );

    let refused_test = r#"cust: POST /org/{org}/ai/test {"provider": "opencode",
    "opencodePlan": "pay_as_you_go", "model": "gpt-5", "apiKey": "{key}"}
    => 403 | because ai_provider_not_allowed"#;
    steps.run(refused_test).await;
    assert_eq!(fake.count(), 0, "unapproved test sends no request");
}

async fn assert_withdrawal_audited(ts: &TestServer, steps: &mut Steps) {
    let withdrawn = r#"op: DELETE /operator/orgs/{org}/opencode-approval
    {"reason": "Customer requested termination"} => 200"#;
    let withdrawn: OperatorOpencodeApproval = steps.run(withdrawn).await.json();
    assert!(
        !withdrawn.allowed && withdrawn.approval.is_none(),
        "withdrawal removes approval"
    );

    let ai_after: OrgAiSettingsView = steps.run("cust: GET /org/{org}/ai => 200").await.json();
    assert!(
        !ai_after.enabled && ai_after.provider == AiProvider::Anthropic,
        "withdrawal turns OpenCode off"
    );
    assert!(
        ai_after.opencode_plan.is_none() && !ai_after.has_org_api_key,
        "withdrawal removes key and plan"
    );
    let store = ts.app.store().for_org(steps.named("org"));
    let raw_row = store.expect("org store").org_ai_settings().await;
    let sealed = raw_row.expect("stored").sealed_api_key;
    assert_eq!(sealed, None, "sealed key cleared in DB");

    let audit_page = "op: GET /operator/registers/audit => 200";
    let audit_page: Value = steps.run(audit_page).await.json();
    let entries = audit_page["entries"].as_array().expect("entries");
    let actions = entries.iter().filter_map(|e| e["action"].as_str());
    let actions: Vec<&str> = actions.collect();
    assert!(actions.contains(&"set_opencode_approval"), "{actions:?}");
    let withdrew = actions.contains(&"withdraw_opencode_approval");
    assert!(withdrew, "{actions:?}");
    assert!(
        !audit_page.to_string().contains(OPENCODE_SERVICE_KEY),
        "service key never appears in audit"
    );
}

#[tokio::test]
async fn approval_lifecycle_expiry_and_atomic_withdrawal_with_audit_log() {
    let fake = FakeOpenAi::start().await;
    let (ts, _) = start_opencode_server(&fake).await;
    let (cust, cust_org_id, cust_ws) = create_second_org(&ts, "custadmin", "Approved Co").await;
    let card = a_card(&cust, &cust_ws).await;
    let mut steps = steps_of(&ts, &cust_org_id);
    steps.person("cust", &cust);
    steps.name("system", SYSTEM_ORG_ID);

    assert_unapproved_refused(&mut steps, &fake).await;

    // Operator endpoints require step-up and return 404 for system and personal orgs.
    let plain = "GET /operator/orgs/{org}/opencode-approval => 403";
    steps.run(plain).await;
    let op = operator(&ts, &ts.client).await;
    steps.person("op", &op);
    let system = "
op: GET /operator/orgs/{system}/opencode-approval => 404
cust: GET /users/me/workspaces => 200";
    let workspaces: Vec<UserWorkspace> = steps.run(system).await.json();
    let mut workspaces = workspaces.into_iter();
    let personal_org = workspaces.find(|w| w.kind == fvoci_model::OrgKind::Personal);
    steps.name("personal", personal_org.expect("personal org").org_id);
    let personal = "op: GET /operator/orgs/{personal}/opencode-approval => 404";
    steps.run(personal).await;

    // Grant active approval -> customer saves OpenCode and asks successfully.
    let granted = r#"op: PUT /operator/orgs/{org}/opencode-approval
    {"reference": "OpenCode Letter #2026-7", "approvedOn": "2026-01-01",
    "expiresOn": "2099-12-31", "reason": "Verified signed approval from OpenCode"} => 200"#;
    let granted: OperatorOpencodeApproval = steps.run(granted).await.json();
    assert!(granted.allowed && !granted.is_instance_org);
    steps.run(&format!("cust: {TURNED_ON} => 200")).await;
    assist(&cust, &card, Some("cust_conv")).await.check_ok();
    assert_eq!(fake.count(), 1);

    // Expiring approval stops requests immediately with zero outbound calls.
    let expired = r#"op: PUT /operator/orgs/{org}/opencode-approval
    {"reference": "OpenCode Letter #2026-7", "approvedOn": "2020-01-01",
    "expiresOn": "2020-12-31", "reason": "Backdated to expired date"} => 200"#;
    let expired: OperatorOpencodeApproval = steps.run(expired).await.json();
    assert!(!expired.allowed);
    let stopped = assist(&cust, &card, Some("cust_conv")).await;
    stopped.check_status(StatusCode::FORBIDDEN);
    assert_eq!(stopped.error_reason(), "ai_provider_not_allowed");
    assert_eq!(fake.count(), 1);

    // Withdrawal deletes approval, turns OpenCode off, removes sealed key, and logs audit.
    assert_withdrawal_audited(&ts, &mut steps).await;

    ts.stop().await.expect("stop");
    fake.stop();
}

#[tokio::test]
async fn guests_public_link_readers_and_outsiders_never_trigger_opencode() {
    let fake = FakeOpenAi::start().await;
    let (ts, org_id) = start_opencode_server(&fake).await;
    let admin = &ts.client;
    let mut steps = steps_of(&ts, &org_id);
    steps.run(&format!("{TURNED_ON} => 200")).await;
    let card = a_card(admin, ROOT_WS).await;
    steps.name("container", &card.container);
    steps.name("block", &card.block);

    // 1. Workspace guest gets 404 on /ai and /ai/assist and causes 0 OpenCode requests.
    let guest = ts.add_user("oc-guest").await;
    steps.name("guest-id", guest.me().await.id);
    steps.person("guest", &guest);
    let as_guest = r#"
PUT {root}/members/{guest-id} {"role": "guest"} => 200
guest: GET {root}/ai => 404"#;
    steps.run(as_guest).await;
    let refused = assist(&guest, &card, None).await;
    refused.check_status(StatusCode::NOT_FOUND);

    // 2. Public link reader (anonymous) cannot call AI endpoints.
    let share = r#"POST {root}/containers/{container}/public-link {"enabled": true} => 200"#;
    let share: Value = steps.run(share).await.json();
    assert!(share["enabled"].as_bool().unwrap_or(false));
    let unread = r#"nobody: POST {root}/ai/assist
    {"containerId": "{container}", "blockId": "{block}", "action": "summarize"} => 401"#;
    steps.run(unread).await;

    // 3. Foreign user from another organization cannot call this org's AI.
    let (outsider, _, _) = create_second_org(&ts, "outsider1", "Outside Org").await;
    let refused = assist(&outsider, &card, None).await;
    refused.check_status(StatusCode::NOT_FOUND);

    assert_eq!(
        fake.count(),
        0,
        "guests, public link readers, and outsiders must never cause an OpenCode request"
    );

    ts.stop().await.expect("stop");
    fake.stop();
}

/// How many entries of the operator's audit `page` refused `action`.
fn refused(page: &Value, action: &str) -> usize {
    let entries = page["entries"].as_array().expect("entries").iter();
    let refused = |entry: &&Value| entry["action"] == action && entry["outcome"] == "refused";
    entries.filter(refused).count()
}

#[tokio::test]
async fn malformed_operator_writes_are_audited_as_refused() {
    let fake = FakeOpenAi::start().await;
    let (ts, _) = start_opencode_server(&fake).await;
    let (_cust, cust_org_id, _) = create_second_org(&ts, "malformed", "Malformed Co").await;
    let op = operator(&ts, &ts.client).await;
    let mut steps = steps_of(&ts, &cust_org_id);
    steps.person("op", &op);

    let audit = "op: GET /operator/registers/audit => 200";
    let before: Value = steps.run(audit).await.json();
    let malformed = r#"
op: PUT /operator/orgs/{org}/opencode-approval
    {"reference": 7, "approvedOn": "2026-01-01", "reason": "typed wrong"} => 400
op: DELETE /operator/orgs/{org}/opencode-approval {"reason": ["not", "text"]} => 400"#;
    steps.run(malformed).await;
    let after: Value = steps.run(audit).await.json();
    for action in ["set_opencode_approval", "withdraw_opencode_approval"] {
        let (now, then) = (refused(&after, action), refused(&before, action));
        assert_eq!(now, then + 1, "{action}: {after}");
    }
    let state = "op: GET /operator/orgs/{org}/opencode-approval => 200";
    let state: OperatorOpencodeApproval = steps.run(state).await.json();
    assert!(!state.allowed && state.approval.is_none(), "{state:?}");

    ts.stop().await.expect("stop");
    fake.stop();
}

#[tokio::test]
async fn cards_waiting_in_an_autofill_ask_nothing_after_a_withdrawal() {
    let fake = FakeOpenAi::start().await;
    let (ts, _) = start_opencode_server(&fake).await;
    let (cust, cust_org_id, cust_ws) = create_second_org(&ts, "queued", "Queued Co").await;
    let op = operator(&ts, &ts.client).await;
    let mut steps = steps_of(&ts, &cust_org_id);
    steps.person("op", &op).person("cust", &cust);
    steps.name("place", &cust_ws);
    let queued = r#"
op: PUT /operator/orgs/{org}/opencode-approval {"reference": "OpenCode Letter #2026-9",
    "approvedOn": "2026-01-01", "reason": "Verified signed approval from OpenCode"} => 200
cust: PUT /org/{org}/ai {"enabled": true, "provider": "opencode", "opencodePlan": "go",
    "model": "gpt-5", "apiKey": "{key}"} => 200
cust: POST {place}/boards {"title": "Queue", "visibility": "private",
    "cardProperties": [{"id": "prop-summary", "name": "Summary", "type": "text"}]}
    => 201 | board=/id"#;
    steps.run(queued).await.json::<Value>();
    let mut card_ids = Vec::new();
    let card = r#"cust: POST {place}/boards/{board}/cards
    {"title": "Card {n}", "bodyMarkdown": "Something to sum up."} => 201 | card=/id"#;
    for n in 0..5 {
        steps.name("n", n.to_string());
        steps.run(card).await.json::<Value>();
        card_ids.push(steps.named("card").to_owned());
    }

    // Four cards are asked at once and held; the fifth waits for a place.
    fake.hold();
    let autofill = format!("{cust_ws}/boards/{}/ai-autofill", steps.named("board"));
    let asking = json!({"cardIds": card_ids, "propertyId": "prop-summary", "preset": "summary"});
    let asked = cust.post(&autofill, &asking);
    let withdrawn = async {
        let since = std::time::Instant::now();
        while fake.count() < 4 {
            let waited = since.elapsed() < std::time::Duration::from_secs(30);
            assert!(waited, "{}", fake.count());
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let revoked = r#"op: DELETE /operator/orgs/{org}/opencode-approval
    {"reason": "The letter was revoked"} => 200"#;
        steps.run(revoked).await;
        fake.release();
    };
    let (answered, ()) = tokio::join!(asked, withdrawn);
    let result: BoardAiAutofillResult = answered.ok_json();
    let items = result.items.iter();
    let statuses = items.map(|item| (item.status, item.reason.as_deref()));
    let statuses: Vec<_> = statuses.collect();
    let mut expected = vec![(BoardAiAutofillStatus::Updated, None); 4];
    expected.push((
        BoardAiAutofillStatus::Failed,
        Some("ai_provider_not_allowed"),
    ));
    assert_eq!(statuses, expected);
    assert_eq!(fake.count(), 4, "the fifth card asked nothing");

    ts.stop().await.expect("stop");
    fake.stop();
}
