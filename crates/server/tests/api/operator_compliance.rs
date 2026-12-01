//! End-to-end integration tests for Korean PIPA compliance endpoints:
//! - `/api/v1/operator/*` dual-auth (`is_admin` + `confirmPassword`), mandatory `reason`,
//!   automatic `operator_audit_log`, monthly inspection sign-off, and 0% customer/personal-space/diary leakage
//! - Processing suspension (`403 processing_suspended`) across REST, API tokens, MCP, and `WebSocket` connections
//!   while preserving data subject rights (`getMe`, `getMyPersonalData`, `reconsent`, `deletion`, `logout`)
//! - Instance policy versions, consent capture on signup/invite/re-consent, and PII-free destruction ledger.

use fvoci_model::{ContainerVisibility, IssuedApiToken, UserWorkspace};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, PASSWORD, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};

/// Confirms the session's password (`POST /users/me/password/confirm`) and returns a
/// client carrying the rotated session token.
async fn confirm_password(ts: &TestServer, client: &Client) -> Client {
    let confirmed = client
        .post("/users/me/password/confirm", &json!({"password": PASSWORD}))
        .await;
    confirmed.check_no_content();
    let cookie = confirmed
        .session_cookie()
        .expect("password confirmation rotates the session cookie");
    ts.client_with_token(&cookie)
}

/// Every `/api/v1/operator/*` endpoint requires BOTH `users.is_admin == true` AND recent
/// `POST /users/me/password/confirm` step-up; missing/blank `reason` is refused with 400 and logged.
#[tokio::test]
async fn operator_endpoints_require_admin_step_up_and_non_empty_reason() {
    let ts = Setup::native().start().await.init_basic().await;

    let user2_confirmed = confirm_password(&ts, &ts.client2).await;
    let non_admin = user2_confirmed.get("/operator/overview").await;
    non_admin.check_forbidden();
    assert_eq!(non_admin.error_reason(), "admin_required");

    let no_step_up = ts.client.get("/operator/overview").await;
    no_step_up.check_forbidden();
    assert_eq!(no_step_up.error_reason(), "password_confirmation_required");

    let search_no_step_up = ts
        .client
        .post(
            "/operator/users/search",
            &json!({"query": "user2", "reason": "check"}),
        )
        .await;
    search_no_step_up.check_forbidden();
    assert_eq!(
        search_no_step_up.error_reason(),
        "password_confirmation_required"
    );

    let operator = confirm_password(&ts, &ts.client).await;
    let overview: Value = operator.get("/operator/overview").await.ok_json();
    assert_eq!(overview["activeUserCount"], json!(2));
    assert_eq!(overview["sharedOrganizationCount"], json!(1));

    let bad_search = operator
        .post(
            "/operator/users/search",
            &json!({"query": "user2", "reason": "   "}),
        )
        .await;
    bad_search.check_bad_request();

    let audit: Value = operator.get("/operator/registers/audit").await.ok_json();
    let entries = audit["entries"].as_array().expect("audit entries array");
    assert!(
        entries
            .iter()
            .any(|e| e["action"] == "users_search" && e["outcome"] == "refused"),
        "refused blank-reason attempt must be logged: {audit}"
    );
    ts.teardown().await;
}

/// Seeds shared board content and a private diary entry in `user2`'s personal space,
/// returning `(personal_org_id, personal_ws_id)`.
async fn seed_board_and_personal_diary(ts: &TestServer) -> (String, String) {
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    ts.client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "CUSTOMER_CARD_SECRET_777"}),
        )
        .await
        .check_created();

    let workspaces: Vec<UserWorkspace> = ts.client2.get("/users/me/workspaces").await.ok_json();
    let personal_ws = workspaces
        .iter()
        .find(|w| w.kind == fvoci_model::OrgKind::Personal)
        .expect("user2 has a personal space");
    let diary: Value = ts
        .client2
        .post(
            &format!("/w/{}/diaries", personal_ws.id),
            &json!({"title": "SECRET_DIARY_TITLE_999"}),
        )
        .await
        .created_json();
    let diary_id = diary["id"].as_str().expect("diary id");
    ts.client2
        .post(
            &format!("/w/{}/diaries/{diary_id}/entries", personal_ws.id),
            &json!({"date": "2026-12-01", "place": "SECRET_DIARY_ENTRY_999"}),
        )
        .await
        .check_created();
    (personal_ws.org_id.clone(), personal_ws.id.clone())
}

fn assert_no_private_leak(label: &str, text: &str, personal_org: &str, personal_ws: &str) {
    for secret in [
        personal_org,
        personal_ws,
        "SECRET_DIARY_TITLE_999",
        "SECRET_DIARY_ENTRY_999",
        "CUSTOMER_CARD_SECRET_777",
    ] {
        assert!(!text.contains(secret), "{label} leaked {secret}: {text}");
    }
}

/// Operator user search, operator personal-data package, and self-service personal-data
/// export NEVER expose personal spaces, diary titles/entries, or customer board content.
#[tokio::test]
async fn operator_and_self_packages_never_leak_personal_space_or_customer_content() {
    let ts = Setup::native().start().await.init_basic().await;
    let user2_id = ts.client2.me().await.id;
    let (personal_org, personal_ws) = seed_board_and_personal_diary(&ts).await;
    let operator = confirm_password(&ts, &ts.client).await;

    let search: Value = operator
        .post(
            "/operator/users/search",
            &json!({"query": "user2", "reason": "PIPA Art 35 lookup"}),
        )
        .await
        .ok_json();
    assert_no_private_leak(
        "operator search",
        &search.to_string(),
        &personal_org,
        &personal_ws,
    );

    let op_pkg: Value = operator
        .post(
            &format!("/operator/users/{user2_id}/personal-data-package"),
            &json!({"reason": "PIPA Art 35 data subject access request"}),
        )
        .await
        .ok_json();
    assert_no_private_leak(
        "operator package",
        &op_pkg.to_string(),
        &personal_org,
        &personal_ws,
    );
    assert_eq!(op_pkg["account"]["id"], json!(user2_id));
    assert_eq!(op_pkg["organizations"].as_array().map(Vec::len), Some(1));

    let self_pkg: Value = ts.client2.get("/users/me/personal-data").await.ok_json();
    assert_no_private_leak(
        "self package",
        &self_pkg.to_string(),
        &personal_org,
        &personal_ws,
    );

    let uninspected: Value = operator
        .get("/operator/registers/audit?uninspectedOnly=true")
        .await
        .ok_json();
    let newest_id = uninspected["entries"][0]["id"]
        .as_str()
        .expect("newest uninspected audit entry id")
        .to_owned();
    let inspected: Value = operator
        .post(
            "/operator/registers/audit/inspect",
            &json!({"upToId": newest_id, "reason": "Monthly inspection sign-off"}),
        )
        .await
        .ok_json();
    assert!(
        inspected["inspectedCount"].as_u64().unwrap_or(0) >= 2,
        "at least search + package inspected: {inspected}"
    );
    ts.teardown().await;
}

async fn assert_suspended_subject_boundaries(
    fresh: &Client,
    token_client: &Client,
    board_id: &str,
) {
    fresh.get("/users/me/personal-data").await.check_ok();
    fresh.get("/users/me/deletion").await.check_ok();
    fresh
        .post("/users/me/consent", &json!({"confirmedAge": true}))
        .await
        .check_ok();

    for blocked in [
        fresh.get("/users/me/workspaces").await,
        fresh.get(&format!("{TEST_WS}/containers/{board_id}")).await,
        token_client.get(&format!("{TEST_WS}/boards")).await,
        token_client
            .post(
                "/mcp",
                &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}),
            )
            .await,
    ] {
        blocked.check_forbidden();
        assert_eq!(
            blocked.error_reason(),
            "processing_suspended",
            "suspended user must receive processing_suspended"
        );
    }

    let ws_handshake = fresh.try_connect_websocket(&[]).await;
    assert_eq!(
        ws_handshake.expect_err("WS blocked while suspended"),
        StatusCode::FORBIDDEN,
        "suspended user WS handshake must be 403"
    );
    fresh.post("/logout", &json!({})).await.check_no_content();
}

/// Suspending processing under PIPA Article 37 ends active sessions and blocks workspace/container
/// REST, personal API tokens, MCP, and `WebSocket` connections with `403 processing_suspended`, while still
/// allowing data-subject rights (`getMe`, `getMyPersonalData`, `reconsent`, `deletion`, `logout`).
#[tokio::test]
async fn processing_suspension_blocks_work_and_preserves_subject_rights() {
    let ts = Setup::native().start().await.init_basic().await;
    let user2_id = ts.client2.me().await.id;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    let issued: IssuedApiToken = ts
        .client2
        .post(
            "/users/me/api-tokens",
            &json!({
                "name": "mcp-agent",
                "scope": "write",
                "workspaceIds": [TEST_WORKSPACE_ID]
            }),
        )
        .await
        .created_json();
    let token_client = ts.client_with_token(&issued.token);
    token_client
        .get(&format!("{TEST_WS}/boards"))
        .await
        .check_ok();

    let operator = confirm_password(&ts, &ts.client).await;
    let suspended: Value = operator
        .post(
            &format!("/operator/users/{user2_id}/suspension"),
            &json!({"suspended": true, "reason": "PIPA Art 37 suspension request"}),
        )
        .await
        .ok_json();
    assert!(suspended["processingSuspendedAt"].is_i64(), "{suspended}");
    ts.client2.get("/users/me").await.check_unauthorized();

    let fresh = ts.login("user2", PASSWORD).await;
    let me: Value = fresh.get("/users/me").await.ok_json();
    assert!(me["processingSuspendedAt"].is_i64(), "{me}");
    let other_view: Value = operator
        .get(&format!("{TEST_WS}/users/{user2_id}"))
        .await
        .ok_json();
    assert!(
        other_view.get("processingSuspendedAt").is_none(),
        "{other_view}"
    );

    assert_suspended_subject_boundaries(&fresh, &token_client, &board.id).await;

    let resumed: Value = operator
        .post(
            &format!("/operator/users/{user2_id}/suspension"),
            &json!({"suspended": false, "reason": "PIPA Art 37 suspension lifted"}),
        )
        .await
        .ok_json();
    assert!(resumed.get("processingSuspendedAt").is_none(), "{resumed}");

    let restored = ts.login("user2", PASSWORD).await;
    restored.get("/users/me/workspaces").await.check_ok();
    token_client
        .get(&format!("{TEST_WS}/boards"))
        .await
        .check_ok();
    ts.teardown().await;
}

/// Updating instance policy versions exposes them in `GET /client-config`, requires
/// consent on new invitations, and records consent history on both invite-accept and re-consent.
#[tokio::test]
async fn policy_versions_enforce_consent_and_record_history() {
    let ts = Setup::native().start().await.init_basic().await;
    let operator = confirm_password(&ts, &ts.client).await;

    let updated: Value = operator
        .put(
            "/operator/policies",
            &json!({
                "termsVersion": "2026-06",
                "privacyVersion": "2026-06",
                "reason": "Publish Korean PIPA 2026 policy revision"
            }),
        )
        .await
        .ok_json();
    assert_eq!(updated["termsVersion"], json!("2026-06"));
    assert_eq!(updated["privacyVersion"], json!("2026-06"));
    assert!(updated["policyUpdatedAt"].is_i64());

    let cfg: Value = ts.anonymous().get("/client-config").await.ok_json();
    assert_eq!(cfg["termsVersion"], json!("2026-06"));
    assert_eq!(cfg["privacyVersion"], json!("2026-06"));

    let invite_token = ts.member_link().await;
    ts.anonymous()
        .post(
            "/invitations/accept",
            &json!({
                "token": invite_token,
                "account": {"username": "consent_user", "email": "consent@sample.com", "password": PASSWORD}
            }),
        )
        .await
        .check_bad_request();

    ts.anonymous()
        .post(
            "/invitations/accept",
            &json!({
                "token": invite_token,
                "account": {
                    "username": "consent_user",
                    "email": "consent@sample.com",
                    "password": PASSWORD,
                    "acceptedTerms": true,
                    "acceptedPrivacy": true,
                    "confirmedAge": true
                }
            }),
        )
        .await
        .check_ok();

    let newcomer = ts.login("consent_user", PASSWORD).await;
    let me: Value = newcomer.get("/users/me").await.ok_json();
    assert_eq!(me["termsVersion"], json!("2026-06"));
    assert_eq!(me["privacyVersion"], json!("2026-06"));
    assert!(
        me["termsAcceptedAt"].is_i64()
            && me["privacyAcceptedAt"].is_i64()
            && me["ageConfirmedAt"].is_i64()
    );
    let pkg: Value = newcomer.get("/users/me/personal-data").await.ok_json();
    assert_eq!(pkg["consents"][0]["source"], json!("invite_accept"));

    let reconsented: Value = ts
        .client2
        .post(
            "/users/me/consent",
            &json!({"acceptedTerms": true, "acceptedPrivacy": true, "confirmedAge": true}),
        )
        .await
        .ok_json();
    assert_eq!(reconsented["termsVersion"], json!("2026-06"));
    assert_eq!(reconsented["privacyVersion"], json!("2026-06"));
    let pkg2: Value = ts.client2.get("/users/me/personal-data").await.ok_json();
    assert_eq!(pkg2["consents"][0]["source"], json!("reconsent"));
    ts.teardown().await;
}

/// Operator verify-email, immediate erasure, privilege register, and PII-free destruction register.
#[tokio::test]
async fn operator_verify_email_and_erasure_write_statutory_registers() {
    let ts = Setup::native().start().await.init_basic().await;
    let user2_id = ts.client2.me().await.id;
    let operator = confirm_password(&ts, &ts.client).await;

    operator
        .post(
            &format!("/operator/users/{user2_id}/verify-email"),
            &json!({"reason": "Support manual email confirmation"}),
        )
        .await
        .check_no_content();
    operator
        .post(
            &format!("/operator/users/{user2_id}/erase"),
            &json!({"reason": "PIPA Art 36 immediate erasure"}),
        )
        .await
        .check_no_content();

    let destructions: Value = operator
        .get("/operator/registers/destructions")
        .await
        .ok_json();
    let dest_text = destructions.to_string();
    assert!(
        !dest_text.contains("user2") && !dest_text.contains("user2@sample.com"),
        "destruction register must contain zero PII: {dest_text}"
    );
    let entries = destructions["entries"].as_array().expect("entries");
    assert!(
        entries.iter().any(|e| {
            e["kind"] == "account_erased_operator"
                && e["actorChannel"] == "web_admin"
                && e["subjectRef"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("sha256:"))
        }),
        "expected operator erasure entry: {destructions}"
    );

    let privileges: Value = operator
        .get("/operator/registers/privileges")
        .await
        .ok_json();
    let priv_entries = privileges["entries"].as_array().expect("privilege entries");
    assert!(
        priv_entries
            .iter()
            .any(|e| e["actorChannel"] == "bootstrap" && e["granted"] == json!(true)),
        "expected bootstrap privilege grant: {privileges}"
    );
    ts.teardown().await;
}

/// Local Unix administration socket commands write `unix_socket` entries into
/// `operator_audit_log` (and `admin_privilege_log` for `make_admin`), and web operator
/// `release-sso` logs to `operator_audit_log`.
#[cfg(unix)]
#[tokio::test]
async fn unix_socket_and_release_sso_write_statutory_audit_registers() {
    let socket = crate::admin::socket::socket_path();
    let ts = Setup::native()
        .admin_socket(&socket)
        .start()
        .await
        .init_basic()
        .await;
    let user2_id = ts.client2.me().await.id;
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let shared_org_id = workspaces
        .iter()
        .find(|w| w.kind == fvoci_model::OrgKind::Shared)
        .expect("shared org")
        .org_id
        .clone();

    let res = crate::admin::socket::socket_request(
        &socket,
        "POST",
        "/api/v1/admin/users/user2/admin",
        "",
    )
    .await;
    res.check_no_content();

    let operator = confirm_password(&ts, &ts.client).await;
    operator
        .post(
            &format!("/operator/orgs/{shared_org_id}/release-sso"),
            &json!({"reason": "Emergency IdP outage recovery"}),
        )
        .await
        .check_no_content();

    let audit: Value = operator.get("/operator/registers/audit").await.ok_json();
    let audit_entries = audit["entries"].as_array().expect("audit entries");
    assert!(
        audit_entries
            .iter()
            .any(|e| e["actorChannel"] == "unix_socket"
                && e["action"] == "make_admin"
                && e["outcome"] == "succeeded"),
        "unix socket make_admin logged: {audit}"
    );
    assert!(
        audit_entries
            .iter()
            .any(|e| e["actorChannel"] == "web_admin"
                && e["action"] == "release_sso"
                && e["targetOrgId"] == json!(shared_org_id)
                && e["outcome"] == "succeeded"),
        "web operator release_sso logged: {audit}"
    );

    let privs: Value = operator
        .get("/operator/registers/privileges")
        .await
        .ok_json();
    let priv_entries = privs["entries"].as_array().expect("privilege entries");
    assert!(
        priv_entries
            .iter()
            .any(|e| e["actorChannel"] == "unix_socket"
                && e["targetUserId"] == json!(user2_id)
                && e["granted"] == json!(true)),
        "unix socket admin privilege grant logged: {privs}"
    );
    ts.teardown().await;
}
