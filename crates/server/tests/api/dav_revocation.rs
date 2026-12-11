//! WebDAV device token revocation across every sign-in-ending path:
//! 1. changing password (`POST /users/me/password`),
//! 2. setting first password (`PUT /users/me/password`),
//! 3. setting password by username (operator / CLI),
//! 4. completing a password reset (`POST /password-reset/complete`),
//! 5. reverting an email change (`POST /email-change/revert`),
//! 6. requesting account deletion (`POST /users/me/deletion`),
//! 7. erasing an account (`POST /api/v1/admin/users/{username}/erase`).
//!
//! Each path revokes the account's WebDAV device tokens across every organization
//! in the same transaction, leaving other accounts' tokens intact.

use fvoci_model::dav::{DavToken, IssuedDavToken};
use reqwest::StatusCode;
use serde_json::json;

use crate::admin::socket::{socket_path, socket_request};
use crate::common::{
    Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TestServer, USER1_USERNAME, USER2_USERNAME,
};
use crate::dav_client::{dav_send, issue_dav_token};
use crate::email_revert::moved;
use crate::fake_oidc::{FakeProvider, Person};
use crate::fake_smtp::FakeSmtp;
use crate::first_password::FIRST_PASSWORD;
use crate::oidc::{Browser, org_of, server_for, set_provider};

/// Issues two DAV tokens for `client` in two distinct organizations (personal space +
/// shared workspace org) and verifies both authenticate before the sign-in-ending action.
async fn issue_in_two_orgs(
    ts: &TestServer,
    client: &Client,
    workspace_id: &str,
) -> (IssuedDavToken, IssuedDavToken) {
    let personal = issue_dav_token(client, json!({"name": "Personal Finder"})).await;
    let shared = issue_dav_token(
        client,
        json!({"name": "Shared rclone", "workspaceId": workspace_id}),
    )
    .await;
    assert_ne!(
        personal.dav_token.org_id, shared.dav_token.org_id,
        "the two device tokens must live in distinct organizations"
    );
    assert_dav_status(ts, &personal.token, "/dav/personal/", StatusCode::OK).await;
    let ws_path = format!("/dav/w/{workspace_id}/");
    assert_dav_status(ts, &shared.token, &ws_path, StatusCode::OK).await;
    (personal, shared)
}

async fn assert_dav_status(ts: &TestServer, token: &str, path: &str, expected: StatusCode) {
    let resp = dav_send(&ts.base_url, "OPTIONS", path, Some(token), &[], vec![]).await;
    assert_eq!(resp.status, expected, "OPTIONS {path}");
}

async fn assert_both_revoked(
    ts: &TestServer,
    personal: &IssuedDavToken,
    shared: &IssuedDavToken,
    workspace_id: &str,
) {
    let ws_path = format!("/dav/w/{workspace_id}/");
    assert_dav_status(
        ts,
        &personal.token,
        "/dav/personal/",
        StatusCode::UNAUTHORIZED,
    )
    .await;
    assert_dav_status(ts, &shared.token, &ws_path, StatusCode::UNAUTHORIZED).await;
}

/// 1. Changing the password revokes all DAV tokens of the user across organizations
/// and leaves the token list empty, while leaving other users' tokens intact.
#[tokio::test]
async fn changing_password_revokes_dav_tokens_in_all_orgs() {
    let ts = Setup::native().start().await.init_basic().await;
    let (personal, shared) = issue_in_two_orgs(&ts, &ts.client, ROOT_WORKSPACE_ID).await;
    let bystander = issue_dav_token(&ts.client2, json!({"name": "Bystander"})).await;

    let changed = ts
        .client
        .post(
            "/users/me/password",
            &json!({"oldPassword": PASSWORD, "newPassword": "Changed-Pass-1!"}),
        )
        .await;
    changed.check_no_content();
    let kept = ts.client_with_token(&changed.session_cookie().expect("rotated session cookie"));

    assert_both_revoked(&ts, &personal, &shared, ROOT_WORKSPACE_ID).await;
    let remaining: Vec<DavToken> = kept.get("/users/me/dav-tokens").await.ok_json();
    assert!(
        remaining.is_empty(),
        "expected empty token list: {remaining:?}"
    );
    assert_dav_status(&ts, &bystander.token, "/dav/personal/", StatusCode::OK).await;

    ts.teardown().await;
}

/// 2. Setting the first password revokes all DAV tokens across organizations and
/// empties the token list.
#[tokio::test]
async fn setting_first_password_revokes_dav_tokens_in_all_orgs() {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;

    // Create a brand-new OIDC user (no password yet) in the shared org + own space.
    let mut person = Person::new("oidc-dav-first-pw", "dav-first@example.test");
    person.preferred_username = Some("davfirst".to_owned());
    fake.sign_in_as(person);
    let browser = Browser::new(&ts, &fake);
    let sso_client = ts.client_with_token(browser.sign_in(&org_id).await.token());
    let workspaces: Vec<fvoci_model::UserWorkspace> =
        sso_client.get("/users/me/workspaces").await.ok_json();
    let shared_ws = workspaces
        .iter()
        .find(|w| w.org_id == org_id)
        .expect("member of shared org workspace");

    let (personal, shared) = issue_in_two_orgs(&ts, &sso_client, &shared_ws.id).await;

    let set = sso_client
        .put("/users/me/password", &json!({"password": FIRST_PASSWORD}))
        .await;
    set.check_no_content();
    let kept = ts.client_with_token(&set.session_cookie().expect("rotated session cookie"));

    assert_both_revoked(&ts, &personal, &shared, &shared_ws.id).await;
    let remaining: Vec<DavToken> = kept.get("/users/me/dav-tokens").await.ok_json();
    assert!(
        remaining.is_empty(),
        "expected empty token list: {remaining:?}"
    );

    ts.teardown().await;
    fake.stop();
}

/// 3. Setting a password by username (operator or CLI) revokes all DAV tokens across
/// organizations.
#[tokio::test]
async fn operator_password_reset_revokes_dav_tokens_in_all_orgs() {
    let ts = Setup::native().start().await.init_basic().await;
    let (personal, shared) = issue_in_two_orgs(&ts, &ts.client2, ROOT_WORKSPACE_ID).await;
    let bystander = issue_dav_token(&ts.client, json!({"name": "Bystander"})).await;

    ts.app
        .reset_user_password(USER2_USERNAME, "Operator-Pass-1!")
        .await
        .expect("operator resets password");

    assert_both_revoked(&ts, &personal, &shared, ROOT_WORKSPACE_ID).await;
    assert_dav_status(&ts, &bystander.token, "/dav/personal/", StatusCode::OK).await;

    ts.teardown().await;
}

/// 4. Completing a password reset revokes all DAV tokens across organizations.
#[tokio::test]
async fn completing_password_reset_revokes_dav_tokens_in_all_orgs() {
    let ts = Setup::native().start().await.init_basic().await;
    let (personal, shared) = issue_in_two_orgs(&ts, &ts.client, ROOT_WORKSPACE_ID).await;
    let bystander = issue_dav_token(&ts.client2, json!({"name": "Bystander"})).await;

    let url = ts
        .app
        .password_reset_link(USER1_USERNAME)
        .await
        .expect("reset link issued");
    let token = url.split_once('#').expect("fragment").1;
    ts.anonymous()
        .post(
            "/password-reset/complete",
            &json!({"token": token, "password": "Reset-Pass-1!"}),
        )
        .await
        .check_no_content();

    assert_both_revoked(&ts, &personal, &shared, ROOT_WORKSPACE_ID).await;
    assert_dav_status(&ts, &bystander.token, "/dav/personal/", StatusCode::OK).await;

    ts.teardown().await;
}

/// 5. Reverting an email change revokes all DAV tokens across organizations.
#[tokio::test]
async fn reverting_email_change_revokes_dav_tokens_in_all_orgs() {
    let smtp = FakeSmtp::start_on(0).await;
    let ts = Setup::native()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    let (personal, shared) = issue_in_two_orgs(&ts, &ts.client, ROOT_WORKSPACE_ID).await;
    let bystander = issue_dav_token(&ts.client2, json!({"name": "Bystander"})).await;

    let revert_token = moved(&ts, &smtp, &ts.client, "reverted-dav@example.test").await;
    ts.anonymous()
        .post("/email-change/revert", &json!({"token": revert_token}))
        .await
        .check_ok();

    assert_both_revoked(&ts, &personal, &shared, ROOT_WORKSPACE_ID).await;
    assert_dav_status(&ts, &bystander.token, "/dav/personal/", StatusCode::OK).await;

    ts.teardown().await;
    smtp.stop().await;
}

/// 6. Requesting account deletion sets `revoked_at` on all DAV tokens across
/// organizations, so they return 401 and stay revoked even if deletion is cancelled.
#[tokio::test]
async fn requesting_account_deletion_revokes_dav_tokens_permanently() {
    let ts = Setup::native().start().await.init_basic().await;
    let (personal, shared) = issue_in_two_orgs(&ts, &ts.client2, ROOT_WORKSPACE_ID).await;
    let bystander = issue_dav_token(&ts.client, json!({"name": "Bystander"})).await;

    ts.client2
        .post(
            "/users/me/deletion",
            &json!({"username": USER2_USERNAME, "password": PASSWORD}),
        )
        .await
        .check_ok();

    assert_both_revoked(&ts, &personal, &shared, ROOT_WORKSPACE_ID).await;
    // Verify `revoked_at` itself was recorded (not merely hidden by `users.deleted_at`).
    for id in [&personal.dav_token.id, &shared.dav_token.id] {
        let rows = ts
            .app
            .store()
            .system()
            .texts_unchecked(&format!(
                "SELECT CASE WHEN revoked_at IS NOT NULL THEN 'revoked' ELSE 'live' END \
                 FROM dav_tokens WHERE id = '{id}'"
            ))
            .await
            .expect("read revoked_at");
        assert_eq!(
            rows,
            vec!["revoked".to_owned()],
            "token {id} must have revoked_at set on deletion request"
        );
    }

    // Even after signing back in and cancelling deletion, the revoked tokens stay 401.
    let re_signed = ts.login(USER2_USERNAME, PASSWORD).await;
    re_signed
        .delete("/users/me/deletion")
        .await
        .check_no_content();
    assert_both_revoked(&ts, &personal, &shared, ROOT_WORKSPACE_ID).await;
    let remaining: Vec<DavToken> = re_signed.get("/users/me/dav-tokens").await.ok_json();
    assert!(
        remaining.is_empty(),
        "cancelled deletion must not revive tokens: {remaining:?}"
    );
    assert_dav_status(&ts, &bystander.token, "/dav/personal/", StatusCode::OK).await;

    ts.teardown().await;
}

/// 7. Erasing an account revokes all DAV tokens across organizations in the same
/// transaction that marks the account for erasure (`begin_account_erasure`), and
/// completing operator erasure leaves both tokens 401 on `/dav/`.
#[tokio::test]
async fn erasing_account_revokes_dav_tokens_in_all_orgs() {
    let socket = socket_path();
    let ts = Setup::native()
        .admin_socket(&socket)
        .start()
        .await
        .init_basic()
        .await;
    let (personal, shared) = issue_in_two_orgs(&ts, &ts.client2, ROOT_WORKSPACE_ID).await;
    let bystander = issue_dav_token(&ts.client, json!({"name": "Bystander"})).await;
    let user2_id = ts.client2.me().await.id;

    // Phase 1 (`mark` transaction): sets `revoked_at` on both tokens immediately in the
    // same transaction that ends sessions, even before per-org cleanup deletes rows.
    let started = ts
        .app
        .store()
        .begin_account_erasure(
            &user2_id,
            fvoci_server::auth::now_millis(),
            fvoci_store::Erasing::AtOnce,
        )
        .await
        .expect("begin erasure");
    assert!(
        matches!(started, fvoci_store::ErasureStart::Begun(_)),
        "expected ErasureStart::Begun, got {started:?}"
    );
    for id in [&personal.dav_token.id, &shared.dav_token.id] {
        let rows = ts
            .app
            .store()
            .system()
            .texts_unchecked(&format!(
                "SELECT CASE WHEN revoked_at IS NOT NULL THEN 'revoked' ELSE 'live' END \
                 FROM dav_tokens WHERE id = '{id}'"
            ))
            .await
            .expect("read revoked_at");
        assert_eq!(
            rows,
            vec!["revoked".to_owned()],
            "token {id} must have revoked_at set during erasure mark transaction"
        );
    }
    assert_both_revoked(&ts, &personal, &shared, ROOT_WORKSPACE_ID).await;

    // Finish full operator erasure via the admin socket and confirm 401 persists.
    let resp = socket_request(
        &socket,
        "POST",
        &format!("/api/v1/admin/users/{USER2_USERNAME}/erase"),
        r#"{"reason":"test erasure"}"#,
    )
    .await;
    assert_eq!(resp.status, 204, "operator erase: {}", resp.body);
    assert_both_revoked(&ts, &personal, &shared, ROOT_WORKSPACE_ID).await;
    assert_dav_status(&ts, &bystander.token, "/dav/personal/", StatusCode::OK).await;

    ts.teardown().await;
}

/// Retries of a bulk-revoked WebDAV device token from a shared IP must not exhaust the
/// per-IP unknown-guess budget and block reconnection with a valid replacement token (or
/// another user on the same IP), while unknown credential guesses from that IP are still
/// rate-limited with 429.
#[tokio::test]
async fn revoked_dav_token_retries_do_not_block_valid_replacement_from_same_ip() {
    let ts = Setup::native()
        .configure(|cfg| {
            cfg.login_address_attempts_per_minute = 8;
        })
        .start()
        .await
        .init_basic()
        .await;
    let old_tok = issue_dav_token(&ts.client, json!({"name": "Old Finder"})).await;
    let bystander = issue_dav_token(&ts.client2, json!({"name": "Bystander"})).await;

    let changed = ts
        .client
        .post(
            "/users/me/password",
            &json!({"oldPassword": PASSWORD, "newPassword": "Changed-Pass-2!"}),
        )
        .await;
    changed.check_no_content();
    let kept = ts.client_with_token(&changed.session_cookie().expect("rotated session cookie"));

    // Background client retries the revoked token up to the per-token limit (8).
    for attempt in 0..8 {
        let retry = dav_send(
            &ts.base_url,
            "OPTIONS",
            "/dav/personal/",
            Some(&old_tok.token),
            &[],
            vec![],
        )
        .await;
        assert_eq!(
            retry.status,
            StatusCode::UNAUTHORIZED,
            "revoked retry #{attempt} should return 401"
        );
    }
    // Excessive retries of the same revoked token hit its own per-token throttle (429).
    let throttled_old = dav_send(
        &ts.base_url,
        "OPTIONS",
        "/dav/personal/",
        Some(&old_tok.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(
        throttled_old.status,
        StatusCode::TOO_MANY_REQUESTS,
        "runaway retries of one revoked token are still throttled per-token"
    );

    // Reconnecting immediately with a fresh replacement token from the same IP succeeds.
    let replacement = issue_dav_token(&kept, json!({"name": "New Finder"})).await;
    assert_dav_status(&ts, &replacement.token, "/dav/personal/", StatusCode::OK).await;
    // Another user behind the same IP also stays unaffected.
    assert_dav_status(&ts, &bystander.token, "/dav/personal/", StatusCode::OK).await;

    // Unknown credential guesses from the same IP still exhaust the per-IP budget at 8.
    for attempt in 0..8 {
        let bad = dav_send(
            &ts.base_url,
            "OPTIONS",
            "/dav/personal/",
            Some("fvoci_dav_unknown_guess_attempt"),
            &[],
            vec![],
        )
        .await;
        assert_eq!(
            bad.status,
            StatusCode::UNAUTHORIZED,
            "unknown guess #{attempt} should return 401"
        );
    }
    let blocked = dav_send(
        &ts.base_url,
        "OPTIONS",
        "/dav/personal/",
        Some("fvoci_dav_unknown_guess_attempt"),
        &[],
        vec![],
    )
    .await;
    assert_eq!(
        blocked.status,
        StatusCode::TOO_MANY_REQUESTS,
        "9th unknown guess from the same IP must be blocked with 429"
    );

    ts.teardown().await;
}

/// App-level check that `DavTokenIssuance::SessionEnded` (from a deleted session or
/// rotated session credential) maps to the exact same 401 Unauthorized refusal as a gone
/// session.
#[tokio::test]
async fn create_dav_token_returns_401_when_issuing_session_has_ended() {
    let ts = Setup::native().start().await.init_basic().await;
    let old_digest = fvoci_server::auth::secret::token_digest(&ts.client.token);
    let session = ts
        .app
        .store()
        .get_session(&old_digest, fvoci_server::auth::now_millis(), 0)
        .await
        .expect("live session");

    // Change password, rotating the session's credential digest.
    ts.client
        .post(
            "/users/me/password",
            &json!({"oldPassword": PASSWORD, "newPassword": "Changed-Pass-3!"}),
        )
        .await
        .check_no_content();

    let err = ts
        .app
        .create_dav_token(
            &session,
            &old_digest,
            fvoci_model::dav::NewDavToken {
                name: "Stale Session Token".to_owned(),
                org_id: None,
                workspace_id: None,
                scopes: vec![fvoci_model::dav::DavTokenScope::Dav],
                access: fvoci_model::dav::DavTokenAccess::ReadWrite,
                expires_in_days: None,
            },
        )
        .await
        .expect_err("stale session digest must be refused");
    assert_eq!(err.status(), 401, "expected 401 Unauthorized, got: {err:?}");
    assert_eq!(err.reason(), None, "same plain 401 as a gone session");

    ts.teardown().await;
}
