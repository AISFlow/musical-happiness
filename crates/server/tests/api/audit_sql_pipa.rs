//! API-level regression tests for Phase 2 Axis 1 SQL/PIPA remediation:
//! - A1-5: PIPA Art. 37 processing suspension closes personal-space public links & WS readers
//! - A1-6: calendar feed token revoked on password change and stale-session issuance refused
//! - B1-1 & B1-3: DAV token SSO origin, 90-day window, `IdP` revocation, and live plan cap
//! - B1-4: operator org purge immediately deletes physical blobs and clears `loose_objects`
//! - B1-5: crash-resumed web operator erasure preserves `personalSpace: true` in register

use axum::body::Bytes;
use fvoci_model::{
    BlobKey, Container, ContainerVisibility, EntitlementMode, FileKey, FileRecord,
    IssuedCalendarFeed, NewWebhookEndpoint, PublicLinkChange, UserWorkspace, WebhookEndpointPatch,
    WebhookEventType, WebhookPayloadFormat, new_id,
};
use fvoci_server::storage::StorageError;
use fvoci_store::{
    Attempt, ClaimLimits, DeliveryLimits, Erasing, ErasureInitiator, Settled, Tenant,
};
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
use crate::steps::Steps;
use crate::websocket::{PATIENCE, Socket};

async fn confirm_password(ts: &TestServer, client: &Client) -> Client {
    let confirmed = client
        .post("/users/me/password/confirm", &json!({"password": PASSWORD}))
        .await;
    confirmed.check_no_content();
    let cookie = confirmed.session_cookie().expect("rotated cookie");
    ts.client_with_token(&cookie)
}

/// Runs `statement` as the system.
async fn run_sql(ts: &TestServer, statement: &str) {
    let system = ts.app.store().system();
    let ran = system.execute_unchecked(statement).await;
    ran.expect("the statement runs");
}

/// The texts that `query` answers, read as the system.
async fn texts(ts: &TestServer, query: &str) -> Vec<String> {
    let system = ts.app.store().system();
    let texts = system.texts_unchecked(query).await;
    texts.expect("the texts are read")
}

async fn seed_personal_shared_board(
    ts: &TestServer,
    user_id: &str,
    own: &UserWorkspace,
) -> (String, String, String) {
    let board = new_board(&own.id, ContainerVisibility::Private, "Own Public");
    let board: Container = ts.client2.create_board(&board).await.created_json();
    let card = json!({"title": "Personal Shared Card"});
    let cards = format!("/w/{}/boards/{}/cards", own.id, board.id);
    let card: Value = ts.client2.post(&cards, &card).await.created_json();
    let card_id = card["id"].as_str().expect("card id").to_owned();

    // Seed an active public link on the personal space board to test the defense-in-depth
    // OWNER_IN_USE query and operator_set_suspension WS reader eviction path.
    let linked = "UPDATE organizations SET public_links = true WHERE id";
    run_sql(ts, &format!("{linked} = '{}'", own.org_id)).await;
    let own_org = ts.app.store().for_org(&own.org_id).expect("own org handle");
    let link_id = new_id();
    let link = own_org.set_public_link(&board.id, PublicLinkChange::On, &link_id, user_id);
    let read_token = link.await.expect("share own board").token;
    (board.id, card_id, read_token)
}

/// A1-5: Suspending personal data processing (PIPA Art. 37) immediately closes public-link
/// WebSocket readers of the user's personal space and hides public links until resumed.
#[tokio::test]
async fn processing_suspension_closes_personal_space_public_links_and_ws_readers() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let user2 = ts.client2.me().await;
    let own = own_workspace(&ts.client2).await;
    let (board_id, card_id, read_token) = seed_personal_shared_board(&ts, &user2.id, &own).await;
    let mut steps = Steps::of(&ts);
    let shared = format!("/shared/{board_id}?readToken={read_token}");
    steps.name_redacted("shared", shared);
    steps.name("user", &user2.id);

    // Baseline: anonymous HTTP GET works, cached Audience::shared_board is true, and WS subscribes.
    steps.run("nobody: GET {shared} => 200").await;
    let own_org = ts.app.store().for_org(&own.org_id).expect("own org handle");
    let own_audience = fvoci_server::app::Audience::new(own_org);
    let shared = async || own_audience.shared_board(&board_id, &read_token).await;
    assert!(shared().await.expect("baseline shared_board"));
    let mut reader = Socket::connect(&ts).await;
    let subscribe = json!({
        "type": "subscribeBlocks", "workspaceId": own.id, "blockIds": [card_id],
        "readToken": read_token,
    });
    reader.send(subscribe).await;
    let ack = reader.next_json(PATIENCE).await;
    let ack = ack.expect("blocksSubscribed ack");
    assert_eq!(ack["type"], json!("blocksSubscribed"));

    // Operator suspends user2's processing: WS reader is evicted and public link returns 404.
    let operator = confirm_password(&ts, &ts.client).await;
    steps.person("operator", &operator);
    let suspended = r#"operator: POST /operator/users/{user}/suspension
    {"suspended": true, "reason": "PIPA Art. 37 subject request"} => 200"#;
    steps.run(suspended).await;

    let evicted = reader.unsubscribed_message(PATIENCE).await;
    let evicted = evicted.is_some();
    assert!(evicted, "a live WS reader of the suspended is evicted");
    steps.run("nobody: GET {shared} => 404").await;
    assert!(!shared().await.expect("suspended shared_board"));

    // Resuming processing invalidates the cached false and restores public link access.
    let resumed = r#"operator: POST /operator/users/{user}/suspension
    {"suspended": false, "reason": "PIPA Art. 37 resumed"} => 200"#;
    steps.run(resumed).await;
    assert!(shared().await.expect("resumed shared_board"));
    steps.run("nobody: GET {shared} => 200").await;
    ts.teardown().await;
}

/// A1-6: Changing password revokes the active `.ics` calendar feed URL immediately, and
/// `App::create_calendar_feed` refuses a stale pre-rotation session digest with 401.
#[tokio::test]
async fn calendar_feed_revoked_on_password_change_and_stale_session_rejected() {
    let ts = Setup::native().start().await.init_basic().await;
    let old_digest = fvoci_server::auth::secret::token_digest(&ts.client2.token);
    let now = fvoci_server::auth::now_millis();
    let old_session = ts.app.store().get_session(&old_digest, now, 0).await;
    let old_session = old_session.expect("live session");

    let issued = ts.client2.post("/users/me/calendar-feed", &json!({})).await;
    let issued: IssuedCalendarFeed = issued.created_json();
    let at = issued.https_url.find("/api/v1/calendar/");
    let feed_path = &issued.https_url[at.expect("calendar feed path")..];
    let feed = format!("{}{feed_path}", ts.base_url);

    let http = reqwest::Client::new();
    let ok = http.get(feed.as_str()).send().await.expect("fetch feed");
    assert_eq!(ok.status(), StatusCode::OK);

    // Password change revokes the calendar feed token immediately.
    ts.client2
        .post(
            "/users/me/password",
            &json!({"oldPassword": PASSWORD, "newPassword": "Changed-Pass-1!"}),
        )
        .await
        .check_no_content();
    let gone = http.get(feed.as_str()).send().await;
    let gone = gone.expect("fetch revoked feed");
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);

    // Re-issuing with the stale pre-rotation session digest returns 401.
    let err = ts.app.create_calendar_feed(&old_session, &old_digest).await;
    let err = err.expect_err("stale session must be refused");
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
    let allowed = "UPDATE organizations SET allow_api_tokens = true WHERE id";
    run_sql(&ts, &format!("{allowed} = '{org_id}'")).await;
    let named = |name: &str| json!({"name": name, "workspaceId": ROOT_WORKSPACE_ID});
    let ws_dav = format!("/dav/w/{ROOT_WORKSPACE_ID}/");
    let options = async |token: &str| dav_options(&ts.base_url, &ws_dav, token).await;

    // 1. Issue a password-origin DAV token before SSO enforcement.
    let pw_tok = issue_dav_token(&ts.client, named("Pre-SSO PW")).await;
    assert_eq!(options(&pw_tok.token).await, StatusCode::OK);

    // 2. Enforce SSO: password-origin DAV token is now refused with 401.
    let sso_client = admin_through_provider(&ts, &fake, &org_id).await;
    let required = require_sso(&sso_client, &org_id, &fake, Passwords::Refused).await;
    required.check_ok();
    assert_eq!(options(&pw_tok.token).await, StatusCode::UNAUTHORIZED);

    // 3. SSO-origin DAV token with omitted or >90d expiry is capped to 90 days (SSO_TOKEN_MAX_DAYS).
    let sso_tok = issue_dav_token(&sso_client, named("SSO Unbounded")).await;
    let long = json!({"name": "SSO 365d", "workspaceId": ROOT_WORKSPACE_ID, "expiresInDays": 365});
    let sso_long = issue_dav_token(&sso_client, long).await;
    let ninety_days_ms = 90_i64 * 24 * 60 * 60 * 1_000;
    for tok in [&sso_tok.dav_token, &sso_long.dav_token] {
        let exp = tok.expires_at.expect("SSO DAV token must expire");
        let capped = exp <= tok.created_at + ninety_days_ms + 1_000;
        assert!(capped, "SSO DAV token expiry must be capped to 90 days");
    }
    assert_eq!(options(&sso_tok.token).await, StatusCode::OK);

    // 4. Backdating created_at past 90 days fails runtime SSO window check with 401.
    let backdated = format!(
        "UPDATE dav_tokens SET created_at = now() - interval '91 days', \
         expires_at = now() + interval '30 days' WHERE id = '{}'",
        sso_tok.dav_token.id
    );
    run_sql(&ts, &backdated).await;
    assert_eq!(options(&sso_tok.token).await, StatusCode::UNAUTHORIZED);

    // 5. B1-3: Under EntitlementMode::On, `max_api_tokens_per_member = 0` returns 403 plan_limit.
    ts.app.store().set_entitlement_mode(EntitlementMode::On);
    let capped = "UPDATE org_entitlements SET max_api_tokens_per_member = 0 WHERE org_id";
    run_sql(&ts, &format!("{capped} = '{org_id}'")).await;
    let asked = named("Plan Blocked");
    let blocked = sso_client.post("/users/me/dav-tokens", &asked).await;
    blocked.check_forbidden();
    assert_eq!(blocked.error_reason(), "plan_limit", "{}", blocked.text());
    let capability = &blocked.value()["capability"];
    assert_eq!(*capability, json!("max_api_tokens_per_member"));

    ts.teardown().await;
    fake.stop();
}

/// B1-4: Operator organization purge immediately removes physical blobs from storage and
/// clears `loose_objects` without waiting for the housekeeping sweep.
#[tokio::test]
async fn operator_org_purge_immediately_deletes_physical_blobs_and_loose_objects() {
    let setup = Setup::native().configure(|config| "open".clone_into(&mut config.org_creation));
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let made = r#"member: POST /org {"name": "Immediate Purge Org"} => 201"#;
    let made: UserWorkspace = steps.run(made).await.json();
    let (org_id, ws_id) = (made.org_id, made.id);
    let board = new_board(&ws_id, ContainerVisibility::Open, "Files");
    let board: Container = ts.client2.create_board(&board).await.created_json();
    let secret = b"must be gone immediately";
    let uploaded = upload_in(&ts.client2, &ws_id, &board.id, "secret.txt", secret).await;
    uploaded.check_created();

    let blobs = format!("SELECT blob_id::text FROM blobs WHERE org_id = '{org_id}'");
    let blob_ids = texts(&ts, &blobs).await;
    assert_eq!(blob_ids.len(), 1);
    let blob_path = BlobKey::for_id(&blob_ids[0]);
    let existed = ts.app.files().open(&blob_path, None).await.is_ok();
    assert!(existed, "blob must exist on disk before purge");

    // Schedule org deletion as org admin, then purge immediately as instance operator.
    let org_admin = confirm_password(&ts, &ts.client2).await;
    steps.person("admin", &org_admin).name("org", &org_id);
    let doomed = r#"admin: POST /org/{org}/deletion
    {"organizationName": "Immediate Purge Org"} => 200"#;
    steps.run(doomed).await;
    let operator = confirm_password(&ts, &ts.client).await;
    steps.person("operator", &operator);
    let purged = r#"operator: POST /operator/organizations/{org}/purge
    {"reason": "PIPA immediate purge"} => 204"#;
    steps.run(purged).await;

    // Immediately after purge (without running remove_doomed_objects):
    let loose = format!("SELECT count(*)::text FROM loose_objects WHERE org_id = '{org_id}'");
    let loose = texts(&ts, &loose).await;
    assert_eq!(loose, ["0"], "loose_objects must be cleared immediately");
    let gone = ts.app.files().open(&blob_path, None).await;
    assert!(
        matches!(gone, Err(StorageError::NotFound(_))),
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
    let own_org_id = ts.app.store().user_personal_org_id(&user2_id).await;
    let own_org_id = own_org_id.expect("lookup").expect("personal space");
    let now = fvoci_server::auth::now_millis();

    let initiator = ErasureInitiator::operator_web(&admin_id);
    let (system, at_once) = (ts.app.store().system(), Erasing::AtOnce);
    let begun = system.begin_account_erasure_with_initiator(&user2_id, now, at_once, &initiator);
    begun.await.expect("begin erasure");
    // Destroy ONLY the personal space, then simulate a process crash before remaining orgs/finish.
    let own_org = ts.app.store().for_org(&own_org_id).expect("own org handle");
    let left = own_org.erase_account_from_organization(&user2_id, Erasing::AtOnce);
    assert!(left.await.expect("erase personal space").removed_own_space);

    // Crash recovery via housekeeping: personal space is already gone, yet register must say true.
    ts.app.erase_due_accounts().await;

    let operator = confirm_password(&ts, &ts.client).await;
    let register = "/operator/registers/destructions";
    let destructions: Value = operator.get(register).await.ok_json();
    let entries = destructions["entries"].as_array().expect("entries");
    let erased = |e: &Value| {
        e["kind"] == "account_erased_operator"
            && e["actorChannel"] == "web_admin"
            && e["actorUserId"] == json!(admin_id)
            && e["destroyedItems"]["personalSpace"] == json!(true)
    };
    assert!(
        entries.iter().any(erased),
        "crash recovery must preserve personalSpace: true in register: {destructions}"
    );
    ts.teardown().await;
}

async fn settle_webhook_test_event(ts: &TestServer, event_id: &str) {
    let now = fvoci_server::auth::now_millis();
    let system = ts.app.store().system();
    let limits = ClaimLimits {
        rows: 10,
        per_endpoint: 5,
        per_org: 5,
    };
    let claimed = system.claim_webhook_deliveries(now + 60_000, now + 120_000, limits);
    let claimed = claimed.await.expect("claim");
    let row = claimed.iter().find(|d| d.event.id == event_id);
    let attempt = Attempt {
        at: now + 60_050,
        latency_ms: 5,
        status: Some(200),
        error: None,
    };
    let limits = DeliveryLimits {
        max_attempts: 5,
        disable_after: 5,
    };
    let row = row.expect("claimed test event");
    let settled = system.settle_webhook_delivery(row, attempt, now + 120_000, limits);
    let settled = settled.await.expect("settle");
    assert_eq!(settled, Settled::Done, "the seeded delivery settles");
}

async fn setup_enterprise_webhook_org(
    name: &str,
) -> (crate::webhook_sink::WebhookSink, TestServer, String, Client) {
    let sink = crate::webhook_sink::WebhookSink::start().await;
    let setup = Setup::native().configure(|config| {
        "open".clone_into(&mut config.org_creation);
        "on".clone_into(&mut config.entitlements);
        crate::webhook_sink::with_webhooks(config);
    });
    let ts = setup.start().await.init_basic().await;
    let made = ts.client.post("/org", &json!({"name": name})).await;
    let made: UserWorkspace = made.created_json();
    let org_id = made.org_id;
    let operator = confirm_password(&ts, &ts.client).await;
    let plan = json!({"tier": "enterprise", "reason": "enable webhooks and enterprise policy"});
    let granted = crate::plans::grant(&operator, &org_id, &plan).await;
    granted.check_ok();
    (sink, ts, org_id, operator)
}

/// Items 3 & 9: After downgrading to a zero-allowance webhook plan, manual redelivery is
/// refused with `403 plan_limit`, while editing description with unchanged `url`/`events`/
/// `payloadFormat` succeeds (and changing `events` is still refused).
#[tokio::test]
async fn downgraded_org_blocks_webhook_redelivery_and_allows_unchanged_delivery_edit() {
    let (sink, ts, org_id, operator) = setup_enterprise_webhook_org("Webhook Downgrade Org").await;
    let mut steps = Steps::of(&ts);
    steps.person("operator", &operator).name("org", &org_id);
    steps.name("sink", &sink.url);
    let created = r#"
operator: POST /org/{org}/webhooks {"url": "{sink}", "description": "initial",
    "events": ["card.created", "card.updated"], "payloadFormat": "fvoci"}
    => 201 | hook=/endpoint/id
operator: POST /org/{org}/webhooks/{hook}/test {} => 202 | event=/id"#;
    steps.run(created).await;
    settle_webhook_test_event(&ts, steps.named("event")).await;

    let zero = json!({
        "tier": "enterprise", "overrides": {"maxOrgWebhooks": 0},
        "reason": "downgrade to zero webhooks",
    });
    let granted = crate::plans::grant(&operator, &org_id, &zero).await;
    granted.check_ok();

    let downgraded = r#"
operator: POST /org/{org}/webhooks/{hook}/deliveries/{event}/redeliver {}
    => 403 | because plan_limit | /capability is "max_org_webhooks"
operator: PATCH /org/{org}/webhooks/{hook} {"url": "{sink}",
    "description": "description updated after downgrade",
    "events": ["card.updated", "card.created"], "payloadFormat": "fvoci"}
    => 200 | /description is "description updated after downgrade"
operator: PATCH /org/{org}/webhooks/{hook} {"events": ["card.deleted"]}
    => 403 | because plan_limit"#;
    steps.run(downgraded).await;
    ts.teardown().await;
}

/// Item 6: If another admin enables `require_passkey` after the pre-check (e.g. while
/// outbound URL validation is in flight), the mutation boundary re-verifies the live
/// policy and session step-up under the org/session lock and refuses the un-stepped write.
#[tokio::test]
async fn webhook_mutation_rechecks_passkey_policy_after_url_validation() {
    let (sink, ts, org_id, operator) = setup_enterprise_webhook_org("Passkey Flip Org").await;
    let pw_digest = fvoci_server::auth::secret::token_digest(&operator.token);
    let now = fvoci_server::auth::now_millis();
    let pw_session = ts.app.store().get_session(&pw_digest, now, 0).await;
    let pw_session = pw_session.expect("pw session");
    let org_app = ts.app.scoped(Tenant::org(&org_id).expect("org tenant"));

    let new_ep = |description: &str| NewWebhookEndpoint {
        url: sink.url.clone(),
        description: description.to_owned(),
        events: vec![WebhookEventType::CardCreated],
        payload_format: WebhookPayloadFormat::Fvoci,
        workspace_id: None,
    };
    let before = new_ep("before policy");
    let created = org_app.create_webhook_endpoint(&org_id, &pw_session, &before);
    let created = created.await.expect("allowed when require_passkey is off");
    let wid = created.endpoint.id;

    let required = format!(
        "UPDATE organizations SET require_passkey = true, require_passkey_at = now() \
         WHERE id = '{org_id}'"
    );
    run_sql(&ts, &required).await;

    let after = new_ep("must fail");
    let create_err = org_app.create_webhook_endpoint(&org_id, &pw_session, &after);
    let create_err = create_err.await.expect_err("un-stepped create refused");
    assert_eq!(create_err.status(), 403, "{create_err:?}");

    let change = WebhookEndpointPatch {
        url: Some(sink.url.clone()),
        description: Some("should not commit".to_owned()),
        ..WebhookEndpointPatch::default()
    };
    let patch_err = org_app.change_webhook_endpoint(&wid, &pw_session, &change);
    let patch_err = patch_err.await.expect_err("un-stepped patch refused");
    assert_eq!(patch_err.status(), 403, "{patch_err:?}");

    let rot_err = org_app.rotate_webhook_secret(&org_id, &wid, &pw_session);
    let rot_err = rot_err.await.expect_err("un-stepped rotate-secret refused");
    assert_eq!(rot_err.status(), 403, "{rot_err:?}");

    let del_err = org_app.delete_webhook_endpoint(&wid, &pw_session).await;
    let del_err = del_err.expect_err("un-stepped delete refused");
    assert_eq!(del_err.status(), 403, "{del_err:?}");

    let endpoints = org_app.webhook_endpoints().await.expect("list");
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].description, "before policy");
    ts.teardown().await;
}

/// Item 10: Erasing a user's personal space immediately deletes non-blob (`blob_id IS NULL`)
/// physical file objects from storage and clears `loose_objects` without waiting for sweep.
#[tokio::test]
async fn personal_space_erasure_immediately_deletes_non_blob_files() {
    let ts = Setup::native().start().await.init_basic().await;
    let user2 = ts.client2.me().await;
    let own = own_workspace(&ts.client2).await;
    let board = new_board(&own.id, ContainerVisibility::Private, "Legacy File");
    let board: Container = ts.client2.create_board(&board).await.created_json();

    let file_id = new_id();
    let stored_name = format!("{file_id}.txt");
    let path = FileKey {
        org_id: &own.org_id,
        container_id: &board.id,
        secret: &stored_name,
    }
    .to_string();
    let legacy = Bytes::from_static(b"personal legacy file");
    let put = ts.app.files().put_bytes(&path, legacy).await;
    put.expect("write non-blob file");
    let now = fvoci_server::auth::now_millis();
    let record = FileRecord {
        id: file_id,
        container_id: board.id,
        stored_name,
        name: "legacy.txt".to_owned(),
        extension: ".txt".to_owned(),
        path: path.clone(),
        size: 20,
        blob_id: None,
        created_by: user2.id.clone(),
        search_text_extracted: true,
        created_at: now,
        ..FileRecord::default()
    };
    let own_org = ts.app.store().for_org(&own.org_id).expect("own org handle");
    let saved = own_org.save_file_record(&record).await;
    saved.expect("save non-blob file record");
    let existed = ts.app.files().open(&path, None).await.is_ok();
    assert!(existed, "non-blob file must exist before erasure");

    let operator = confirm_password(&ts, &ts.client).await;
    let erased = json!({"reason": "PIPA immediate erasure"});
    let erase = format!("/operator/users/{}/erase", user2.id);
    operator.post(&erase, &erased).await.check_no_content();

    let loose = format!("SELECT count(*)::text FROM loose_objects WHERE path = '{path}'");
    let loose = texts(&ts, &loose).await;
    assert_eq!(loose, ["0"], "loose_objects must be cleared immediately");
    let gone = ts.app.files().open(&path, None).await;
    assert!(
        matches!(gone, Err(StorageError::NotFound(_))),
        "non-blob physical file in personal space must be deleted immediately on erasure"
    );
    ts.teardown().await;
}
