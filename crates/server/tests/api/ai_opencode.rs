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

const OPENCODE_SERVICE_KEY: &str = "oc-service-account-0123456789abcdefwxyz";

async fn start_opencode_server(fake: &FakeOpenAi) -> (TestServer, String) {
    let ts = Setup::local_mode()
        .ai(AiSettings {
            opencode_api_url: fake.url.clone(),
            ..AiSettings::default()
        })
        .configure(|cfg: &mut Configuration| {
            with_key(cfg);
            "open".clone_into(&mut cfg.org_creation);
            cfg.allow_public_links = true;
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    (ts, org_id)
}

async fn create_second_org(
    ts: &TestServer,
    username: &str,
    name: &str,
) -> (Client, String, String) {
    let email = format!("{username}@example.com");
    let reg = ts
        .anonymous()
        .post(
            "/register",
            &json!({
                "username": username,
                "email": email,
                "password": crate::common::PASSWORD,
                "organizationName": name,
            }),
        )
        .await;
    reg.check_created();
    let login = ts
        .anonymous()
        .post(
            "/login",
            &json!({
                "email": email,
                "password": crate::common::PASSWORD,
            }),
        )
        .await;
    login.check_no_content();
    let client = ts.client_with_token(&login.session_cookie().expect("session cookie"));
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    let shared = workspaces
        .into_iter()
        .find(|w| w.kind == fvoci_model::OrgKind::Shared)
        .expect("shared workspace");
    (client, shared.org_id, format!("/w/{}", shared.id))
}

async fn assist(
    client: &Client,
    card: &crate::ai::Place,
    conversation_id: Option<&str>,
) -> crate::common::ApiResponse {
    let mut body = json!({
        "containerId": card.container,
        "blockId": card.block,
        "action": "summarize",
    });
    if let Some(conv) = conversation_id {
        body["conversationId"] = json!(conv);
    }
    client.post(&format!("{}/ai/assist", card.ws), &body).await
}

async fn assert_free_tier_403(
    client: &Client,
    org_id: &str,
    card: &crate::ai::Place,
    fake: &FakeOpenAi,
) {
    fake.forbid_model("free-model-1");
    let tried: OrgAiTestResult = client
        .post(
            &format!("/org/{org_id}/ai/test"),
            &json!({
                "provider": "opencode",
                "opencodePlan": "pay_as_you_go",
                "model": "free-model-1",
                "apiKey": OPENCODE_SERVICE_KEY,
            }),
        )
        .await
        .ok_json();
    assert_eq!(
        tried.outcome,
        AiTestOutcome::ModelNotAllowed,
        "free-tier 403 maps to model_not_allowed"
    );
    assert!(
        fake.last()
            .opencode_session
            .as_deref()
            .is_some_and(|s| s.starts_with("ses_")),
        "OpenCode probe must send x-opencode-session"
    );

    client
        .put(
            &format!("/org/{org_id}/ai"),
            &json!({
                "enabled": true,
                "provider": "opencode",
                "opencodePlan": "pay_as_you_go",
                "model": "free-model-1",
            }),
        )
        .await
        .check_ok();
    let blocked = assist(client, card, None).await;
    blocked.check_status(StatusCode::FORBIDDEN);
    assert_eq!(
        blocked.error_reason(),
        "ai_model_not_allowed",
        "free-tier 403 maps to ai_model_not_allowed"
    );
}

#[tokio::test]
async fn instance_org_uses_opencode_plans_session_header_and_free_tier_403() {
    let fake = FakeOpenAi::start().await;
    let (ts, org_id) = start_opencode_server(&fake).await;
    let op = operator(&ts, &ts.client).await;

    // Operator GET reports instance org needs no approval; PUT returns 409 and audits.
    let op_view: OperatorOpencodeApproval = op
        .get(&format!("/operator/orgs/{org_id}/opencode-approval"))
        .await
        .ok_json();
    assert!(op_view.is_instance_org && op_view.allowed && op_view.approval.is_none());
    op.put(
        &format!("/operator/orgs/{org_id}/opencode-approval"),
        &json!({
            "reference": "Not needed",
            "approvedOn": "2026-12-01",
            "reason": "testing instance org refusal",
        }),
    )
    .await
    .check_status(StatusCode::CONFLICT);

    let initial: OrgAiSettingsView = op.get(&format!("/org/{org_id}/ai")).await.ok_json();
    assert!(initial.opencode_allowed);

    // Go plan -> /inference/go/openai/v1/chat/completions + consistent x-opencode-session.
    let saved: OrgAiSettingsView = op
        .put(
            &format!("/org/{org_id}/ai"),
            &json!({
                "enabled": true,
                "provider": "opencode",
                "opencodePlan": "go",
                "model": "glm-5",
                "apiKey": OPENCODE_SERVICE_KEY,
            }),
        )
        .await
        .ok_json();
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
    assert_eq!(
        fake.last().opencode_session.as_deref(),
        Some("ses_conv_abc123")
    );

    assist(&op, &card, None).await.check_ok();
    let s1 = fake.last().opencode_session.expect("session header");
    assist(&op, &card, None).await.check_ok();
    let s2 = fake.last().opencode_session.expect("session header");
    assert!(s1.starts_with("ses_") && s2.starts_with("ses_") && s1 != s2);

    // Pay-as-you-go -> /inference/openai/v1/chat/completions.
    op.put(
        &format!("/org/{org_id}/ai"),
        &json!({
            "enabled": true,
            "provider": "opencode",
            "opencodePlan": "pay_as_you_go",
            "model": "claude-sonnet-4-5",
        }),
    )
    .await
    .check_ok();
    assist(&op, &card, Some("payg_1")).await.check_ok();
    assert_eq!(fake.last().path, "/inference/openai/v1/chat/completions");

    assert_free_tier_403(&op, &org_id, &card, &fake).await;
    ts.stop().await.expect("stop");
    fake.stop();
}

async fn assert_unapproved_refused(cust: &Client, cust_org_id: &str, fake: &FakeOpenAi) {
    let before: OrgAiSettingsView = cust.get(&format!("/org/{cust_org_id}/ai")).await.ok_json();
    assert!(!before.opencode_allowed, "unapproved org disallowed");
    let refused_save = cust
        .put(
            &format!("/org/{cust_org_id}/ai"),
            &json!({
                "enabled": true,
                "provider": "opencode",
                "opencodePlan": "pay_as_you_go",
                "model": "gpt-5",
                "apiKey": OPENCODE_SERVICE_KEY,
            }),
        )
        .await;
    refused_save.check_status(StatusCode::FORBIDDEN);
    assert_eq!(
        refused_save.error_reason(),
        "ai_provider_not_allowed",
        "unapproved save must return ai_provider_not_allowed"
    );
    let after_refused: OrgAiSettingsView =
        cust.get(&format!("/org/{cust_org_id}/ai")).await.ok_json();
    assert!(
        !after_refused.enabled && !after_refused.has_org_api_key,
        "refused save must store nothing"
    );

    let refused_test = cust
        .post(
            &format!("/org/{cust_org_id}/ai/test"),
            &json!({
                "provider": "opencode",
                "opencodePlan": "pay_as_you_go",
                "model": "gpt-5",
                "apiKey": OPENCODE_SERVICE_KEY,
            }),
        )
        .await;
    refused_test.check_status(StatusCode::FORBIDDEN);
    assert_eq!(
        refused_test.error_reason(),
        "ai_provider_not_allowed",
        "unapproved test must return ai_provider_not_allowed"
    );
    assert_eq!(fake.count(), 0, "unapproved test sends no request");
}

async fn assert_withdrawal_audited(ts: &TestServer, op: &Client, cust: &Client, cust_org_id: &str) {
    let withdrawn: OperatorOpencodeApproval = op
        .delete_json(
            &format!("/operator/orgs/{cust_org_id}/opencode-approval"),
            &json!({"reason": "Customer requested termination"}),
        )
        .await
        .ok_json();
    assert!(
        !withdrawn.allowed && withdrawn.approval.is_none(),
        "withdrawal removes approval"
    );

    let ai_after: OrgAiSettingsView = cust.get(&format!("/org/{cust_org_id}/ai")).await.ok_json();
    assert!(
        !ai_after.enabled && ai_after.provider == AiProvider::Anthropic,
        "withdrawal turns OpenCode off"
    );
    assert!(
        ai_after.opencode_plan.is_none() && !ai_after.has_org_api_key,
        "withdrawal removes key and plan"
    );
    let raw_row = ts
        .app
        .store()
        .for_org(cust_org_id)
        .expect("org store")
        .org_ai_settings()
        .await
        .expect("stored");
    assert_eq!(raw_row.sealed_api_key, None, "sealed key cleared in DB");

    let audit_page: Value = op.get("/operator/registers/audit").await.ok_json();
    let actions: Vec<&str> = audit_page["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|e| e["action"].as_str())
        .collect();
    assert!(actions.contains(&"set_opencode_approval"), "{actions:?}");
    assert!(
        actions.contains(&"withdraw_opencode_approval"),
        "{actions:?}"
    );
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

    assert_unapproved_refused(&cust, &cust_org_id, &fake).await;

    // Operator endpoints require step-up and return 404 for system and personal orgs.
    ts.client
        .get(&format!("/operator/orgs/{cust_org_id}/opencode-approval"))
        .await
        .check_status(StatusCode::FORBIDDEN);
    let op = operator(&ts, &ts.client).await;
    op.get(&format!("/operator/orgs/{SYSTEM_ORG_ID}/opencode-approval"))
        .await
        .check_status(StatusCode::NOT_FOUND);
    let workspaces: Vec<UserWorkspace> = cust.get("/users/me/workspaces").await.ok_json();
    let personal_org = workspaces
        .into_iter()
        .find(|w| w.kind == fvoci_model::OrgKind::Personal)
        .expect("personal org")
        .org_id;
    op.get(&format!("/operator/orgs/{personal_org}/opencode-approval"))
        .await
        .check_status(StatusCode::NOT_FOUND);

    // Grant active approval -> customer saves OpenCode and asks successfully.
    let granted: OperatorOpencodeApproval = op
        .put(
            &format!("/operator/orgs/{cust_org_id}/opencode-approval"),
            &json!({
                "reference": "OpenCode Letter #2026-7",
                "approvedOn": "2026-01-01",
                "expiresOn": "2099-12-31",
                "reason": "Verified signed approval from OpenCode",
            }),
        )
        .await
        .ok_json();
    assert!(granted.allowed && !granted.is_instance_org);
    cust.put(
        &format!("/org/{cust_org_id}/ai"),
        &json!({
            "enabled": true,
            "provider": "opencode",
            "opencodePlan": "pay_as_you_go",
            "model": "gpt-5",
            "apiKey": OPENCODE_SERVICE_KEY,
        }),
    )
    .await
    .check_ok();
    assist(&cust, &card, Some("cust_conv")).await.check_ok();
    assert_eq!(fake.count(), 1);

    // Expiring approval stops requests immediately with zero outbound calls.
    let expired: OperatorOpencodeApproval = op
        .put(
            &format!("/operator/orgs/{cust_org_id}/opencode-approval"),
            &json!({
                "reference": "OpenCode Letter #2026-7",
                "approvedOn": "2020-01-01",
                "expiresOn": "2020-12-31",
                "reason": "Backdated to expired date",
            }),
        )
        .await
        .ok_json();
    assert!(!expired.allowed);
    let stopped = assist(&cust, &card, Some("cust_conv")).await;
    stopped.check_status(StatusCode::FORBIDDEN);
    assert_eq!(stopped.error_reason(), "ai_provider_not_allowed");
    assert_eq!(fake.count(), 1);

    // Withdrawal deletes approval, turns OpenCode off, removes sealed key, and logs audit.
    assert_withdrawal_audited(&ts, &op, &cust, &cust_org_id).await;

    ts.stop().await.expect("stop");
    fake.stop();
}

#[tokio::test]
async fn guests_public_link_readers_and_outsiders_never_trigger_opencode() {
    let fake = FakeOpenAi::start().await;
    let (ts, org_id) = start_opencode_server(&fake).await;
    let admin = &ts.client;

    admin
        .put(
            &format!("/org/{org_id}/ai"),
            &json!({
                "enabled": true,
                "provider": "opencode",
                "opencodePlan": "pay_as_you_go",
                "model": "gpt-5",
                "apiKey": OPENCODE_SERVICE_KEY,
            }),
        )
        .await
        .check_ok();
    let card = a_card(admin, ROOT_WS).await;

    // 1. Workspace guest gets 404 on /ai and /ai/assist and causes 0 OpenCode requests.
    let guest = ts.add_user("oc-guest").await;
    let guest_id = guest.me().await.id;
    admin
        .put(
            &format!("{ROOT_WS}/members/{guest_id}"),
            &json!({"role": "guest"}),
        )
        .await
        .check_ok();
    guest
        .get(&format!("{ROOT_WS}/ai"))
        .await
        .check_status(StatusCode::NOT_FOUND);
    assist(&guest, &card, None)
        .await
        .check_status(StatusCode::NOT_FOUND);

    // 2. Public link reader (anonymous) cannot call AI endpoints.
    let share: Value = admin
        .post(
            &format!("{ROOT_WS}/containers/{}/public-link", card.container),
            &json!({"enabled": true}),
        )
        .await
        .ok_json();
    assert!(share["enabled"].as_bool().unwrap_or(false));
    ts.anonymous()
        .post(
            &format!("{ROOT_WS}/ai/assist"),
            &json!({
                "containerId": card.container,
                "blockId": card.block,
                "action": "summarize",
            }),
        )
        .await
        .check_status(StatusCode::UNAUTHORIZED);

    // 3. Foreign user from another organization cannot call this org's AI.
    let (outsider, _, _) = create_second_org(&ts, "outsider1", "Outside Org").await;
    assist(&outsider, &card, None)
        .await
        .check_status(StatusCode::NOT_FOUND);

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
    page["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter(|entry| entry["action"] == action && entry["outcome"] == "refused")
        .count()
}

#[tokio::test]
async fn malformed_operator_writes_are_audited_as_refused() {
    let fake = FakeOpenAi::start().await;
    let (ts, _) = start_opencode_server(&fake).await;
    let (_cust, cust_org_id, _) = create_second_org(&ts, "malformed", "Malformed Co").await;
    let op = operator(&ts, &ts.client).await;
    let path = format!("/operator/orgs/{cust_org_id}/opencode-approval");

    let before: Value = op.get("/operator/registers/audit").await.ok_json();
    op.put(
        &path,
        &json!({"reference": 7, "approvedOn": "2026-01-01", "reason": "typed wrong"}),
    )
    .await
    .check_status(StatusCode::BAD_REQUEST);
    op.delete_json(&path, &json!({"reason": ["not", "text"]}))
        .await
        .check_status(StatusCode::BAD_REQUEST);
    let after: Value = op.get("/operator/registers/audit").await.ok_json();
    for action in ["set_opencode_approval", "withdraw_opencode_approval"] {
        assert_eq!(
            refused(&after, action),
            refused(&before, action) + 1,
            "{action}: {after}"
        );
    }
    let state: OperatorOpencodeApproval = op.get(&path).await.ok_json();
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
    let path = format!("/operator/orgs/{cust_org_id}/opencode-approval");
    op.put(
        &path,
        &json!({
            "reference": "OpenCode Letter #2026-9",
            "approvedOn": "2026-01-01",
            "reason": "Verified signed approval from OpenCode",
        }),
    )
    .await
    .check_ok();
    cust.put(
        &format!("/org/{cust_org_id}/ai"),
        &json!({
            "enabled": true,
            "provider": "opencode",
            "opencodePlan": "go",
            "model": "gpt-5",
            "apiKey": OPENCODE_SERVICE_KEY,
        }),
    )
    .await
    .check_ok();
    let board: Value = cust
        .post(
            &format!("{cust_ws}/boards"),
            &json!({
                "title": "Queue",
                "visibility": "private",
                "cardProperties": [{"id": "prop-summary", "name": "Summary", "type": "text"}],
            }),
        )
        .await
        .created_json();
    let board_id = board["id"].as_str().expect("a board id").to_owned();
    let mut card_ids = Vec::new();
    for n in 0..5 {
        let card: Value = cust
            .post(
                &format!("{cust_ws}/boards/{board_id}/cards"),
                &json!({"title": format!("Card {n}"), "bodyMarkdown": "Something to sum up."}),
            )
            .await
            .created_json();
        card_ids.push(card["id"].as_str().expect("a card id").to_owned());
    }

    // Four cards are asked at once and held; the fifth waits for a place.
    fake.hold();
    let autofill = format!("{cust_ws}/boards/{board_id}/ai-autofill");
    let asking = json!({"cardIds": card_ids, "propertyId": "prop-summary", "preset": "summary"});
    let asked = cust.post(&autofill, &asking);
    let withdrawn = async {
        let since = std::time::Instant::now();
        while fake.count() < 4 {
            assert!(
                since.elapsed() < std::time::Duration::from_secs(30),
                "{}",
                fake.count()
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        op.delete_json(&path, &json!({"reason": "The letter was revoked"}))
            .await
            .check_ok();
        fake.release();
    };
    let (answered, ()) = tokio::join!(asked, withdrawn);
    let result: BoardAiAutofillResult = answered.ok_json();
    let statuses: Vec<_> = result
        .items
        .iter()
        .map(|item| (item.status, item.reason.as_deref()))
        .collect();
    assert_eq!(
        statuses,
        [
            (BoardAiAutofillStatus::Updated, None),
            (BoardAiAutofillStatus::Updated, None),
            (BoardAiAutofillStatus::Updated, None),
            (BoardAiAutofillStatus::Updated, None),
            (
                BoardAiAutofillStatus::Failed,
                Some("ai_provider_not_allowed")
            ),
        ]
    );
    assert_eq!(fake.count(), 4, "the fifth card asked nothing");

    ts.stop().await.expect("stop");
    fake.stop();
}
