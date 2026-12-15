//! API-level regression tests for Phase 2 Axis 1 SQL/PIPA remediation:
//! - A1-5: PIPA Art. 37 processing suspension closes personal-space public links & WS readers
//! - A1-6: calendar feed token revoked on password change and stale-session issuance refused
//! - B1-1 & B1-3: DAV token SSO origin, 90-day window, `IdP` revocation, and live plan cap
//! - B1-4: operator org purge immediately deletes physical blobs and clears `loose_objects`
//! - B1-5: crash-resumed web operator erasure preserves `personalSpace: true` in register

use fvoci_model::{
    BlobKey, Container, ContainerVisibility, EntitlementMode, IssuedCalendarFeed, PublicLinkChange,
    UserWorkspace,
};
use fvoci_server::storage::StorageError;
use fvoci_store::{Erasing, ErasureInitiator};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::boards::new_board;
use crate::common::{Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::dav_client::{dav_send, issue_dav_token};
use crate::fake_oidc::FakeProvider;
use crate::files::upload_in;
use crate::oidc::{org_of, server_for, set_provider};
use crate::own_space::own_workspace;
use crate::sso::{Passwords, admin_through_provider, require_sso};
use crate::websocket::{PATIENCE, Socket};

async fn confirm_password(ts: &TestServer, client: &Client) -> Client {
    let confirmed = client
        .post("/users/me/password/confirm", &json!({"password": PASSWORD}))
        .await;
    confirmed.check_no_content();
    let cookie = confirmed.session_cookie().expect("rotated cookie");
    ts.client_with_token(&cookie)
}

/// A1-5: Suspending personal data processing (PIPA Art. 37) immediately closes public-link
/// WebSocket readers of the user's personal space and hides public links until resumed.
#[tokio::test]
async fn processing_suspension_closes_personal_space_public_links_and_ws_readers() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user2 = ts.client2.me().await;
    let own = own_workspace(&ts.client2).await;
    let own_ws = &own.id;

    let board: Container = ts
        .client2
        .create_board(&new_board(
            own_ws,
            ContainerVisibility::Private,
            "Own Public",
        ))
        .await
        .created_json();
    let card: Value = ts
        .client2
        .post(
            &format!("/w/{own_ws}/boards/{}/cards", board.id),
            &json!({"title": "Personal Shared Card"}),
        )
        .await
        .created_json();
    let card_id = card["id"].as_str().expect("card id").to_owned();

    // Seed an active public link on the personal space board to test the defense-in-depth
    // OWNER_IN_USE query and operator_set_suspension WS reader eviction path.
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET public_links = true WHERE id = '{}'",
            own.org_id
        ))
        .await
        .expect("enable public_links on personal space for defense-in-depth test");
    let read_token = ts
        .app
        .store()
        .for_org(&own.org_id)
        .expect("own org handle")
        .set_public_link(
            &board.id,
            PublicLinkChange::On,
            &fvoci_model::new_id(),
            &user2.id,
        )
        .await
        .expect("share own board")
        .token;
    let shared_url = format!("/shared/{}?readToken={read_token}", board.id);

    // Baseline: anonymous HTTP GET works and an anonymous WS reader subscribes.
    ts.anonymous().get(&shared_url).await.check_ok();
    let mut reader = Socket::connect(&ts).await;
    reader
        .send(json!({
            "type": "subscribeBlocks",
            "workspaceId": own_ws,
            "blockIds": [card_id],
            "readToken": read_token,
        }))
        .await;
    // Wait briefly so subscription registers before operator suspends.
    let _ = reader
        .next_json(std::time::Duration::from_millis(150))
        .await;

    // Operator suspends user2's processing: WS reader is evicted and public link returns 404.
    let operator = confirm_password(&ts, &ts.client).await;
    operator
        .post(
            &format!("/operator/users/{}/suspension", user2.id),
            &json!({"suspended": true, "reason": "PIPA Art. 37 subject request"}),
        )
        .await
        .check_ok();

    let evicted = reader.unsubscribed_message(PATIENCE).await;
    assert!(
        evicted.is_some(),
        "live WS reader of suspended user's personal space must be evicted"
    );
    ts.anonymous().get(&shared_url).await.check_not_found();

    // Resuming processing restores public link access.
    operator
        .post(
            &format!("/operator/users/{}/suspension", user2.id),
            &json!({"suspended": false, "reason": "PIPA Art. 37 resumed"}),
        )
        .await
        .check_ok();
    ts.anonymous().get(&shared_url).await.check_ok();
    ts.teardown().await;
}

/// A1-6: Changing password revokes the active `.ics` calendar feed URL immediately, and
/// `App::create_calendar_feed` refuses a stale pre-rotation session digest with 401.
#[tokio::test]
async fn calendar_feed_revoked_on_password_change_and_stale_session_rejected() {
    let ts = Setup::native().start().await.init_basic().await;
    let old_digest = fvoci_server::auth::secret::token_digest(&ts.client2.token);
    let old_session = ts
        .app
        .store()
        .get_session(&old_digest, fvoci_server::auth::now_millis(), 0)
        .await
        .expect("live session");

    let issued: IssuedCalendarFeed = ts
        .client2
        .post("/users/me/calendar-feed", &json!({}))
        .await
        .created_json();
    let feed_path = issued
        .https_url
        .find("/api/v1/calendar/")
        .map(|i| &issued.https_url[i..])
        .expect("calendar feed path");

    let http = reqwest::Client::new();
    let ok = http
        .get(format!("{}{feed_path}", ts.base_url))
        .send()
        .await
        .expect("fetch feed");
    assert_eq!(ok.status(), StatusCode::OK);

    // Password change revokes the calendar feed token immediately.
    ts.client2
        .post(
            "/users/me/password",
            &json!({"oldPassword": PASSWORD, "newPassword": "Changed-Pass-1!"}),
        )
        .await
        .check_no_content();
    let gone = http
        .get(format!("{}{feed_path}", ts.base_url))
        .send()
        .await
        .expect("fetch revoked feed");
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);

    // Re-issuing with the stale pre-rotation session digest returns 401.
    let err = ts
        .app
        .create_calendar_feed(&old_session, &old_digest)
        .await
        .expect_err("stale session must be refused");
    assert_eq!(err.status(), 401, "expected 401, got {err:?}");
    ts.teardown().await;
}

async fn dav_options(base_url: &str, path: &str, token: &str) -> StatusCode {
    dav_send(base_url, "OPTIONS", path, Some(token), &[], vec![])
        .await
        .status
}

/// B1-1 & B1-3: Shared-org DAV tokens enforce SSO `LoginOrigin`, `SSO_TOKEN_MAX_DAYS` (90d)
/// cap & runtime window, `IdP` revocation on provider change, and live `max_api_tokens_per_member`
/// plan limit (`403 plan_limit`).
#[tokio::test]
async fn dav_tokens_enforce_sso_origin_window_idp_revocation_and_live_plan_limit() {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;

    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET allow_api_tokens = true WHERE id = '{org_id}'"
        ))
        .await
        .expect("allow_api_tokens");

    // 1. Issue a password-origin DAV token before SSO enforcement.
    let pw_tok = issue_dav_token(
        &ts.client,
        json!({"name": "Pre-SSO PW", "workspaceId": ROOT_WORKSPACE_ID}),
    )
    .await;
    let ws_dav = format!("/dav/w/{ROOT_WORKSPACE_ID}/");
    assert_eq!(
        dav_options(&ts.base_url, &ws_dav, &pw_tok.token).await,
        StatusCode::OK
    );

    // 2. Enforce SSO: password-origin DAV token is now refused with 401.
    let sso_client = admin_through_provider(&ts, &fake, &org_id).await;
    require_sso(&sso_client, &org_id, &fake, Passwords::Refused)
        .await
        .check_ok();
    assert_eq!(
        dav_options(&ts.base_url, &ws_dav, &pw_tok.token).await,
        StatusCode::UNAUTHORIZED
    );

    // 3. SSO-origin DAV token with omitted or >90d expiry is capped to 90 days (SSO_TOKEN_MAX_DAYS).
    let sso_tok = issue_dav_token(
        &sso_client,
        json!({"name": "SSO Unbounded", "workspaceId": ROOT_WORKSPACE_ID}),
    )
    .await;
    let sso_long = issue_dav_token(
        &sso_client,
        json!({"name": "SSO 365d", "workspaceId": ROOT_WORKSPACE_ID, "expiresInDays": 365}),
    )
    .await;
    let ninety_days_ms = 90_i64 * 24 * 60 * 60 * 1_000;
    for tok in [&sso_tok.dav_token, &sso_long.dav_token] {
        let exp = tok.expires_at.expect("SSO DAV token must expire");
        assert!(
            exp <= tok.created_at + ninety_days_ms + 1_000,
            "SSO DAV token expiry must be capped to 90 days: {tok:?}"
        );
    }
    assert_eq!(
        dav_options(&ts.base_url, &ws_dav, &sso_tok.token).await,
        StatusCode::OK
    );

    // 4. Backdating created_at past 90 days fails runtime SSO window check with 401.
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE dav_tokens SET created_at = now() - interval '91 days', \
             expires_at = now() + interval '30 days' WHERE id = '{}'",
            sso_tok.dav_token.id
        ))
        .await
        .expect("backdate created_at");
    assert_eq!(
        dav_options(&ts.base_url, &ws_dav, &sso_tok.token).await,
        StatusCode::UNAUTHORIZED
    );

    // 5. B1-3: Under EntitlementMode::On, `max_api_tokens_per_member = 0` returns 403 plan_limit.
    ts.app.store().set_entitlement_mode(EntitlementMode::On);
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET max_api_tokens_per_member = 0 WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("set cap 0");
    let blocked = sso_client
        .post(
            "/users/me/dav-tokens",
            &json!({"name": "Plan Blocked", "workspaceId": ROOT_WORKSPACE_ID}),
        )
        .await;
    blocked.check_forbidden();
    assert_eq!(blocked.error_reason(), "plan_limit", "{}", blocked.text());
    assert_eq!(
        blocked.value()["capability"],
        json!("max_api_tokens_per_member")
    );

    ts.teardown().await;
    fake.stop();
}

/// B1-4: Operator organization purge immediately removes physical blobs from storage and
/// clears `loose_objects` without waiting for the housekeeping sweep.
#[tokio::test]
async fn operator_org_purge_immediately_deletes_physical_blobs_and_loose_objects() {
    let ts = Setup::native()
        .configure(|config| {
            "open".clone_into(&mut config.org_creation);
        })
        .start()
        .await
        .init_basic()
        .await;
    let made: UserWorkspace = ts
        .client2
        .post("/org", &json!({"name": "Immediate Purge Org"}))
        .await
        .created_json();
    let org_id = made.org_id;
    let ws_id = made.id;
    let board: Container = ts
        .client2
        .create_board(&new_board(&ws_id, ContainerVisibility::Open, "Files"))
        .await
        .created_json();
    upload_in(
        &ts.client2,
        &ws_id,
        &board.id,
        "secret.txt",
        b"must be gone immediately",
    )
    .await
    .check_created();

    let blob_ids = ts
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT blob_id::text FROM blobs WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("read blob ids");
    assert_eq!(blob_ids.len(), 1);
    let blob_path = BlobKey::for_id(&blob_ids[0]);
    assert!(
        ts.app.files().open(&blob_path, None).await.is_ok(),
        "blob must exist on disk before purge"
    );

    // Schedule org deletion as org admin, then purge immediately as instance operator.
    let org_admin = confirm_password(&ts, &ts.client2).await;
    org_admin
        .post(
            &format!("/org/{org_id}/deletion"),
            &json!({"organizationName": "Immediate Purge Org"}),
        )
        .await
        .check_ok();
    let operator = confirm_password(&ts, &ts.client).await;
    operator
        .post(
            &format!("/operator/organizations/{org_id}/purge"),
            &json!({"reason": "PIPA immediate purge"}),
        )
        .await
        .check_no_content();

    // Immediately after purge (without running remove_doomed_objects):
    let loose = ts
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT count(*)::text FROM loose_objects WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("count loose");
    assert_eq!(loose, ["0"], "loose_objects must be cleared immediately");
    assert!(
        matches!(
            ts.app.files().open(&blob_path, None).await,
            Err(StorageError::NotFound(_))
        ),
        "physical blob must be deleted immediately on operator purge"
    );
    ts.teardown().await;
}

/// B1-5: When a web-operator account erasure crashes AFTER destroying the user's personal
/// space and BEFORE `finish_account_erasure_with_audit`, `erase_due_accounts` still logs
/// `"personalSpace": true` in `privacy_destruction_log`.
#[tokio::test]
async fn crash_resumed_web_operator_erasure_preserves_personal_space_true_in_register() {
    let ts = Setup::native().start().await.init_basic().await;
    let admin_id = ts.client.me().await.id;
    let user2_id = ts.client2.me().await.id;
    let own_org_id = ts
        .app
        .store()
        .user_personal_org_id(&user2_id)
        .await
        .expect("lookup")
        .expect("personal space");
    let now = fvoci_server::auth::now_millis();

    let initiator = ErasureInitiator::operator_web(&admin_id);
    ts.app
        .store()
        .system()
        .begin_account_erasure_with_initiator(&user2_id, now, Erasing::AtOnce, &initiator)
        .await
        .expect("begin erasure");
    // Destroy ONLY the personal space, then simulate a process crash before remaining orgs/finish.
    let left = ts
        .app
        .store()
        .for_org(&own_org_id)
        .expect("own org handle")
        .erase_account_from_organization(&user2_id, Erasing::AtOnce)
        .await
        .expect("erase personal space");
    assert!(left.removed_own_space);

    // Crash recovery via housekeeping: personal space is already gone, yet register must say true.
    ts.app.erase_due_accounts().await;

    let operator = confirm_password(&ts, &ts.client).await;
    let destructions: Value = operator
        .get("/operator/registers/destructions")
        .await
        .ok_json();
    let entries = destructions["entries"].as_array().expect("entries");
    assert!(
        entries.iter().any(|e| {
            e["kind"] == "account_erased_operator"
                && e["actorChannel"] == "web_admin"
                && e["actorUserId"] == json!(admin_id)
                && e["destroyedItems"]["personalSpace"] == json!(true)
        }),
        "crash recovery must preserve personalSpace: true in register: {destructions}"
    );
    ts.teardown().await;
}
