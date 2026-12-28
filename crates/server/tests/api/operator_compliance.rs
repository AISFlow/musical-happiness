//! End-to-end integration tests for Korean PIPA compliance endpoints:
//! - `/api/v1/operator/*` dual-auth (`is_admin` + `confirmPassword`), mandatory `reason`,
//!   automatic `operator_audit_log`, monthly inspection sign-off, and 0% customer/personal-space/diary leakage
//! - Processing suspension (`403 processing_suspended`) across REST, API tokens, MCP, and `WebSocket` connections
//!   while preserving data subject rights (`getMe`, `getMyPersonalData`, `reconsent`, `deletion`, `logout`)
//! - Instance policy versions, consent capture on signup/invite/re-consent, and PII-free destruction ledger.

use fvoci_model::{ContainerVisibility, InstanceRole, IssuedApiToken, UserWorkspace};
use fvoci_store::{Erasing, ErasureInitiator, SignupLookup};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{Client, PASSWORD, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::email_verification::{
    SIGNUP_PASSWORD, complete_elsewhere, link_token, registration, verifying,
};
use crate::fake_oidc::{FakeProvider, Person};
use crate::fake_smtp::FakeSmtp;
use crate::notifications::{OWNER, board_with_owner, card_with, give, mentioning};
use crate::oidc::{Browser, org_of, server_for, set_provider};
use crate::steps::Steps;

/// The people of the server, of whom the first is its operator and gave their password
/// once more: `me` and `member` are their identifiers, and `S` and `M` the paths of the
/// operator's routes about them.
async fn with_an_operator(ts: &TestServer) -> Steps {
    let mut steps = Steps::of(ts);
    steps.identify("member").await;
    steps.name("me", ts.client.me().await.id);
    steps.name("S", steps.filled("/operator/users/{me}"));
    steps.name("M", steps.filled("/operator/users/{member}"));
    steps.confirm_password(ts, "").await;
    steps
}

async fn a_server() -> TestServer {
    Setup::native().start().await.init_basic().await
}

/// Every `/api/v1/operator/*` endpoint requires BOTH `users.is_admin == true` AND recent
/// `POST /users/me/password/confirm` step-up; missing/blank `reason` is refused with 400 and logged.
#[tokio::test]
async fn operator_endpoints_require_admin_step_up_and_non_empty_reason() {
    let ts = a_server().await;
    let mut steps = Steps::of(&ts);
    steps.confirm_password(&ts, "member").await;
    let asked = r#"
member: GET /operator/overview => 403 | because admin_required
GET /operator/overview => 403 | because password_confirmation_required
POST /operator/users/search {"query": "user2", "reason": "check"} => 403
  | because password_confirmation_required"#;
    steps.run(asked).await;
    steps.confirm_password(&ts, "").await;
    let asked = r#"
GET /operator/overview => 200 | has {"activeUserCount": 2, "sharedOrganizationCount": 1}
POST /operator/users/search {"query": "user2", "reason": "   "} => 400
GET /operator/registers/audit => 200 | /entries some {"action": "users_search", "outcome": "refused"}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Operator user search, operator personal-data package, and self-service personal-data
/// export NEVER expose personal spaces, diary titles/entries, or customer board content.
/// An inspection signs off the search and the package with its note.
#[tokio::test]
async fn operator_and_self_packages_never_leak_personal_space_or_customer_content() {
    let ts = a_server().await;
    let mut steps = with_an_operator(&ts).await;
    let own = crate::own_space::own_workspace(&ts.client2).await;
    steps.name("own", own.id);
    steps.name("own-org", own.org_id);
    let asked = r#"
POST {ws}/boards {"visibility": "open"} => 201 | b=/id
POST {ws}/boards/{b}/cards {"title": "CUSTOMER_CARD_SECRET_777"} => 201
member: POST /w/{own}/diaries {"title": "SECRET_DIARY_TITLE_999"} => 201 | d=/id
member: POST /w/{own}/diaries/{d}/entries {"date": "2026-12-01", "place": "SECRET_DIARY_ENTRY_999"} => 201"#;
    steps.run(asked).await;
    let private = "\n  | without {own} | without {own-org} | without SECRET_DIARY_TITLE_999
  | without SECRET_DIARY_ENTRY_999 | without CUSTOMER_CARD_SECRET_777";
    for step in [
        r#"POST /operator/users/search {"query": "user2", "reason": "PIPA Art 35 lookup"} => 200"#,
        r#"POST {M}/personal-data-package {"reason": "PIPA Art 35 data subject access request"} => 200
  | /account/id is "{member}" | /organizations len 1"#,
        "member: GET /users/me/personal-data => 200",
    ] {
        steps.run(&format!("{step}{private}")).await;
    }
    // Unknown field ("reason") on inspect request must be rejected with 400 (deny_unknown_fields).
    let asked = r#"
GET /operator/registers/audit?uninspectedOnly=true => 200 | newest=/entries/0/id
POST /operator/registers/audit/inspect {"upToId": "{newest}", "note": "Monthly inspection sign-off"} => 200"#;
    let inspected: Value = steps.run(asked).await.value();
    let count = inspected["inspectedCount"].as_u64().unwrap_or(0);
    assert!(
        count >= 2,
        "at least search + package inspected: {inspected}"
    );
    let asked = r#"
GET /operator/registers/audit => 200
  | /entries some {"action": "inspect_audit_log", "reason": "Monthly inspection sign-off"}
POST /operator/registers/audit/inspect {"upToId": "{newest}", "reason": "wrong field name"} => 400"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Suspending processing under PIPA Article 37 ends active sessions and blocks workspace/container
/// REST, personal API tokens, MCP, and `WebSocket` connections with `403 processing_suspended`, while still
/// allowing data-subject rights (`getMe`, `getMyPersonalData`, `reconsent`, `deletion`, `logout`).
#[tokio::test]
async fn processing_suspension_blocks_work_and_preserves_subject_rights() {
    let ts = a_server().await;
    let new = json!({"name": "mcp-agent", "scope": "write", "workspaceIds": [TEST_WORKSPACE_ID]});
    let issued = ts.client2.post("/users/me/api-tokens", &new).await;
    let issued: IssuedApiToken = issued.created_json();
    let mut steps = with_an_operator(&ts).await;
    steps.person("agent", &ts.client_with_token(&issued.token));
    let asked = r#"
POST {ws}/boards {"visibility": "open"} => 201 | b=/id
agent: GET {ws}/boards => 200
POST {M}/suspension {"suspended": true, "reason": "PIPA Art 37 suspension request"} => 200
  | /processingSuspendedAt number
member: GET /users/me => 401"#;
    steps.run(asked).await;
    steps.person("member", &ts.login("user2", PASSWORD).await);
    let asked = r#"
member: GET /users/me => 200 | /processingSuspendedAt number
GET {ws}/users/{member} => 200 | lacks processingSuspendedAt
member: GET /users/me/personal-data => 200
member: GET /users/me/deletion => 200
member: POST /users/me/consent {"confirmedAge": true} => 200
member: GET /users/me/workspaces => 403 | because processing_suspended
member: GET {ws}/containers/{b} => 403 | because processing_suspended
agent: GET {ws}/boards => 403 | because processing_suspended
agent: POST /mcp {"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}} => 403
  | because processing_suspended"#;
    steps.run(asked).await;
    let handshake = steps.client("member").try_connect_websocket(&[]).await;
    let refused = handshake.expect_err("no websocket while suspended");
    assert_eq!(refused, StatusCode::FORBIDDEN);
    let asked = r#"
member: POST /logout {} => 204
POST {M}/suspension {"suspended": false, "reason": "PIPA Art 37 suspension lifted"} => 200
  | lacks processingSuspendedAt"#;
    steps.run(asked).await;
    steps.person("member", &ts.login("user2", PASSWORD).await);
    let asked = r"
member: GET /users/me/workspaces => 200
agent: GET {ws}/boards => 200";
    steps.run(asked).await;
    ts.teardown().await;
}

/// The operator publishes the policies of June 2026.
const PUBLISH: &str = r#"PUT /operator/policies {"termsVersion": "2026-06", "privacyVersion": "2026-06",
  "reason": "Publish Korean PIPA 2026 policy revision"} => 200 | has {june} | /policyUpdatedAt number"#;

/// What a policy of June 2026 is named by, and the consent to all of it.
fn name_the_policies(steps: &mut Steps) {
    steps.name(
        "june",
        r#"{"termsVersion": "2026-06", "privacyVersion": "2026-06"}"#,
    );
    let consent = r#""acceptedTerms": true, "acceptedPrivacy": true, "confirmedAge": true"#;
    steps.name("consent", consent);
}

/// Updating instance policy versions exposes them in `GET /client-config`, requires
/// consent on new invitations, and records consent history on both invite-accept and re-consent.
#[tokio::test]
async fn policy_versions_enforce_consent_and_record_history() {
    let ts = a_server().await;
    let mut steps = with_an_operator(&ts).await;
    name_the_policies(&mut steps);
    steps.run(PUBLISH).await;
    steps.name_redacted("link", ts.member_link().await);
    let asked = r#"
nobody: POST /invitations/accept {"token": "{link}", "account": {"username": "consent_user",
  "email": "consent@sample.com", "password": "{password}"}} => 400
nobody: POST /invitations/accept {"token": "{link}", "account": {"username": "consent_user",
  "email": "consent@sample.com", "password": "{password}", {consent}}} => 200"#;
    steps.run(asked).await;
    steps.person("newcomer", &ts.login("consent_user", PASSWORD).await);
    // Re-consent with the exact same active versions must not append a duplicate row.
    let asked = r#"
nobody: GET /client-config => 200 | has {june}
newcomer: GET /users/me => 200 | has {june} | /termsAcceptedAt number | /privacyAcceptedAt number
  | /ageConfirmedAt number
newcomer: GET /users/me/personal-data => 200 | /consents/0/source is "invite_accept"
member: POST /users/me/consent {{consent}} => 200 | has {june}
member: GET /users/me/personal-data => 200 | /consents/0/source is "reconsent" | consents=/consents
member: POST /users/me/consent {{consent}} => 200
member: GET /users/me/personal-data => 200 | /consents is {consents}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// The consent given while accepting the link a mailed guest link made for an address is
/// recorded as given on the invitation's page, as it is for a link for anyone: where the
/// consent was collected is one thing, and where the address came from (an invitation,
/// here; the person's own word, for a link for anyone) another.
#[tokio::test]
async fn a_consent_given_through_a_mailed_link_is_recorded_at_the_invitation() {
    let smtp = FakeSmtp::start_on(0).await;
    let setup = Setup::native().smtp(smtp.settings());
    let ts = setup.start().await.init_basic().await;
    let mut steps = with_an_operator(&ts).await;
    name_the_policies(&mut steps);
    steps.run(PUBLISH).await;
    let asked = r#"
POST {root}/boards {"visibility": "open"} => 201 | b=/id
POST {root}/invitations {"role": "guest", "containerId": "{b}", "containerRole": "viewer"} => 201
  | link=/token
POST {root}/invitations/mail {"token": "{link}", "recipients": ["mailed@sample.com"]} => 204"#;
    steps.run(asked).await;
    let mailed = crate::invitation_mail::invite_tokens(&smtp.received(1).await[0]).remove(0);
    steps.name_redacted("mailed", mailed);
    let asked = r#"
nobody: POST /invitations/accept {"token": "{mailed}", "account": {"username": "mailed_user",
  "email": "mailed@sample.com", "password": "{password}", {consent}}} => 200"#;
    steps.run(asked).await;
    steps.person("mailed", &ts.login("mailed_user", PASSWORD).await);
    let asked = r#"
mailed: GET /users/me/personal-data => 200 | /consents/0/source is "invite_accept"
  | /collectionNotice/sources/0/kind is "invitation""#;
    steps.run(asked).await;
    ts.teardown().await;
    smtp.stop().await;
}

/// Operator verify-email, immediate erasure, privilege register (audited), and PII-free
/// destruction register (never copies free-form operator reason containing PII).
#[tokio::test]
async fn operator_verify_email_and_erasure_write_statutory_registers() {
    let ts = a_server().await;
    let mut steps = with_an_operator(&ts).await;
    let reason = "PIPA Art 36 erasure for victim.secret@example.org per ticket #42";
    steps.name("with-pii", reason);
    let asked = r#"
POST {M}/verify-email {"reason": "Support manual email confirmation"} => 204
POST {M}/erase {"reason": "{with-pii}"} => 204
GET /operator/registers/destructions => 200 | without user2 | without victim.secret@example.org
  | without ticket #42"#;
    let destroyed: Value = steps.run(asked).await.value();
    let entries = destroyed["entries"].as_array().expect("entries");
    let mut erased = entries.iter().filter(|entry| {
        entry["kind"] == "account_erased_operator"
            && entry["actorChannel"] == "web_admin"
            && entry["reason"] == "operator_erasure"
    });
    let hashed = |entry: &Value| entry["subjectRef"].to_string().starts_with("\"sha256:");
    assert!(
        erased.any(hashed),
        "its fixed canonical reason: {destroyed}"
    );
    // Operator audit log keeps the free-form justification AND records list_privilege_register.
    let asked = r#"
GET /operator/registers/privileges => 200 | /entries some {"actorChannel": "bootstrap", "granted": true}
GET /operator/registers/audit => 200 | /entries some {"action": "erase_account", "reason": "{with-pii}"}
  | /entries some {"action": "list_privilege_register", "outcome": "succeeded"}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Local Unix administration socket commands write `unix_socket` entries into
/// `operator_audit_log` (and `admin_privilege_log` for `make_admin`), and web operator
/// `release-sso` logs to `operator_audit_log`.
#[cfg(unix)]
#[tokio::test]
async fn unix_socket_and_release_sso_write_statutory_audit_registers() {
    let socket = crate::admin::socket::socket_path();
    let setup = Setup::native().admin_socket(&socket);
    let ts = setup.start().await.init_basic().await;
    let path = "/api/v1/admin/users/user2/admin";
    let made = crate::admin::socket::socket_request(&socket, "POST", path, "").await;
    made.check_no_content();
    let mut steps = with_an_operator(&ts).await;
    let workspaces: Vec<UserWorkspace> = steps.ask("GET /users/me/workspaces").await.ok_json();
    let mut shared = workspaces
        .iter()
        .filter(|w| w.kind == fvoci_model::OrgKind::Shared);
    steps.name("org", &*shared.next().expect("the organization").org_id);
    let asked = r#"
POST /operator/orgs/{org}/release-sso {"reason": "Emergency IdP outage recovery"} => 204
GET /operator/registers/audit => 200
  | /entries some {"actorChannel": "unix_socket", "action": "make_admin", "outcome": "succeeded"}
  | /entries some {"actorChannel": "web_admin", "action": "release_sso", "targetOrgId": "{org}",
  "outcome": "succeeded"}
GET /operator/registers/privileges => 200
  | /entries some {"actorChannel": "unix_socket", "targetUserId": "{member}", "granted": true}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Suspending the sole active unsuspended instance administrator is refused with
/// `409 Conflict` (`reason = "last_admin"`) and audited as `refused`; once a second active
/// unsuspended administrator exists, suspending one succeeds while suspending the last
/// remaining unsuspended administrator is still refused.
#[tokio::test]
async fn sole_instance_admin_suspension_refused_until_second_active_admin_exists() {
    let ts = a_server().await;
    let mut steps = with_an_operator(&ts).await;
    let asked = r#"
POST {S}/suspension {"suspended": true, "reason": "Attempt sole admin lockout"} => 409 | because last_admin
GET /operator/registers/audit => 200
  | /entries some {"action": "suspend_processing", "outcome": "refused", "subjectUserId": "{me}"}"#;
    steps.run(asked).await;
    let (administrator, why, from) = (InstanceRole::Administrator, "add backup admin", "127.0.0.1");
    let (member, me) = (steps.named("member"), steps.named("me"));
    let store = ts.app.store();
    let made = store
        .set_user_admin_with_audit(member, administrator, me, why, from)
        .await;
    made.expect("promote user2");
    let asked = r#"
POST {M}/suspension {"suspended": true, "reason": "Suspend backup admin"} => 200
POST {S}/suspension {"suspended": true, "reason": "Still sole active admin"} => 409 | because last_admin
POST {M}/suspension {"suspended": false, "reason": "Resume backup admin"} => 200"#;
    steps.run(asked).await;
    steps.person("member", &ts.login("user2", PASSWORD).await);
    steps.confirm_password(&ts, "member").await;
    let asked = r#"
member: POST {S}/suspension {"suspended": true, "reason": "Suspend admin1 while admin2 active"} => 200"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Processing suspension (PIPA Article 37) blocks authenticated `POST /auth/oidc/start`
/// account linking with `403 processing_suspended` and suppresses background notification
/// delivery/auto-watch while suspended.
#[tokio::test]
async fn suspended_user_blocked_on_oidc_start_and_notifications() {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let board = board_with_owner(&ts, ContainerVisibility::Open).await;
    let mut steps = with_an_operator(&ts).await;
    let user2_id = steps.named("member").to_owned();
    give(&ts, &board.id, &user2_id, "editor").await;
    steps
        .run(
            r#"POST {M}/suspension {"suspended": true, "reason": "PIPA Art 37 suspension"} => 200"#,
        )
        .await;

    // Suspended user logs in to get a fresh session cookie and attempts OIDC link start.
    let account = json!({"email": "user2@sample.com", "password": PASSWORD});
    let login = ts.anonymous().post("/login", &account).await;
    login.check_no_content();
    let cookie = login.session_cookie().expect("session cookie");
    let start = format!("/auth/oidc/start?org={org_id}");
    let start = ts.anonymous().request(Method::POST, &start);
    let start = start.header("Cookie", format!("fvoci_session={cookie}"));
    let started = Client::send(start.json(&json!({"linkPassword": PASSWORD}))).await;
    steps.check("the start", &started, "403 | because processing_suspended");

    // While user2 is suspended, user1 mentions and assigns user2 on a card, and
    // notifications tend: none of it is told when the suspension is lifted.
    let operator = steps.client("");
    let card = card_with(operator, &board.id, &mentioning(&[&user2_id])).await;
    steps.name("card", card.id);
    steps.name("owner", OWNER);
    let assign = r#"PATCH {ws}/cards/{card} {"updatedProperties": {"{owner}": "{member}"}} => 200"#;
    steps.run(assign).await;
    fvoci_server::app::tend_notifications(&ts.app).await;
    steps
        .run(r#"POST {M}/suspension {"suspended": false, "reason": "Lift suspension"} => 200"#)
        .await;
    steps.person("member", &ts.login("user2", PASSWORD).await);
    steps.run("member: GET /notifications => 200 | is []").await;
    ts.teardown().await;
    fake.stop();
}

/// Registers `username` with `more`, confirms the address by the mailed link, and lets
/// them ask as `who`; answers the workspace they are in.
async fn registered(
    steps: &mut Steps,
    th: &TestServer,
    smtp: &FakeSmtp,
    who: &str,
    more: &Value,
) -> String {
    let mut request = registration(who, "en");
    for (name, value) in more.as_object().expect("members") {
        request[name] = value.clone();
    }
    let asked = th.anonymous().post("/register", &request).await;
    asked.check_status(StatusCode::ACCEPTED);
    let link = link_token(&smtp.received(1).await[0]);
    let confirmed = complete_elsewhere(th, &link, SIGNUP_PASSWORD).await;
    confirmed.check_ok();
    steps.goes_on(th, who, &confirmed);
    confirmed.value()["workspaceId"]
        .as_str()
        .expect("a workspace")
        .to_owned()
}

/// Pending email-verification signup persists `age_confirmed` explicitly so signing up with
/// `acceptedTerms: true, confirmedAge: false` (when age confirmation is optional) preserves
/// `ageConfirmedAt == None` and `user_consent_log.age_confirmed == false` after confirmation.
#[tokio::test]
async fn email_verification_signup_preserves_false_age_confirmed() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = verifying(&smtp).await;
    let mut steps = Steps::of(&th);
    let consent = json!({"acceptedTerms": true, "acceptedPrivacy": true, "confirmedAge": false});
    registered(&mut steps, &th, &smtp, "age_opt_user", &consent).await;
    let asked = r"
age_opt_user: GET /users/me => 200 | /termsAcceptedAt number | /privacyAcceptedAt number
  | lacks ageConfirmedAt
age_opt_user: GET /users/me/personal-data => 200 | /consents/0/ageConfirmed is false";
    steps.run(asked).await;
    th.teardown().await;
    smtp.stop().await;
}

/// If the server crashes after `begin_account_erasure_with_initiator` for an operator
/// erasure, housekeeping recovery (`App::erase_due_accounts`) preserves the persisted
/// operator kind, channel, actor, and canonical reason in `privacy_destruction_log`.
#[tokio::test]
async fn operator_erasure_crash_recovery_preserves_initiator_in_destruction_register() {
    let ts = a_server().await;
    let mut steps = with_an_operator(&ts).await;
    let (now, store) = (fvoci_server::auth::now_millis(), ts.app.store().system());
    let initiator = ErasureInitiator::operator_web(steps.named("me"));
    let (erased, at_once) = (steps.named("member"), Erasing::AtOnce);
    let begun = store
        .begin_account_erasure_with_initiator(erased, now, at_once, &initiator)
        .await;
    begun.expect("begin erasure persisted initiator");
    // Simulate process restart + housekeeping recovery without in-memory operator context.
    ts.app.erase_due_accounts().await;
    let asked = r#"
GET /operator/registers/destructions => 200 | /entries some {"kind": "account_erased_operator",
  "actorChannel": "web_admin", "actorUserId": "{me}", "reason": "operator_erasure"}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Accepts the invitation of the steps as `bob_pending`, whose signup waits for its
/// address to be confirmed, and names the signup.
async fn a_pending_signup(steps: &mut Steps, th: &TestServer, name: &str) {
    let account = json!({"username": "bob_pending", "email": format!("{name}@example.test"),
        "password": SIGNUP_PASSWORD});
    let accepted = json!({"token": steps.named("invite"), "account": account});
    let accepted = th.anonymous().post("/invitations/accept", &accepted).await;
    accepted.check_status(StatusCode::ACCEPTED);
    steps.name(name, waiting(th).await);
}

/// The signup of `bob_pending` that waits.
async fn waiting(th: &TestServer) -> String {
    let (who, now) = (
        SignupLookup::Username("bob_pending"),
        fvoci_server::auth::now_millis(),
    );
    let signup = th.app.store().live_signup(who, now).await;
    signup.expect("looked up").expect("a signup that waits").id
}

/// `POST /operator/users/{id}/verify-email` binds pending signup confirmation directly to
/// exact `signup_id` (preventing username-reuse hijack when a signup is replaced under a
/// different ID) and records the newly created account's `user_id` in `operator_audit_log`.
#[tokio::test]
async fn operator_verify_email_binds_pending_signup_by_exact_id() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = verifying(&smtp).await;
    let mut steps = Steps::of(&th);
    let workspace = registered(&mut steps, &th, &smtp, "ada", &json!({})).await;
    steps.name("workspace", workspace);
    steps
        .run(r#"ada: POST /w/{workspace}/invitations {"role": "member"} => 201 | invite=/token"#)
        .await;
    let password = json!({"password": SIGNUP_PASSWORD});
    let confirmed = steps
        .client("ada")
        .post("/users/me/password/confirm", &password)
        .await;
    confirmed.check_no_content();
    steps.goes_on(&th, "ada", &confirmed);

    // The first signup expires, and a new registrant takes the username under another ID.
    a_pending_signup(&mut steps, &th, "bob1").await;
    smtp.received(2).await;
    let (long_ago, first) = (fvoci_store::testing::time_sql(1), steps.named("bob1"));
    let expire = format!("UPDATE signups SET expires_at = {long_ago} WHERE id = '{first}'");
    let expired = th.app.store().system().execute_unchecked(&expire).await;
    assert_eq!(expired.expect("expired"), 1);
    a_pending_signup(&mut steps, &th, "bob2").await;
    smtp.received(3).await;
    assert_ne!(steps.named("bob1"), steps.named("bob2"), "a new signup");

    // Confirming the stale one is 404, makes nobody and leaves the new one waiting.
    let stale = r#"ada: POST /operator/users/{bob1}/verify-email {"reason": "Confirm stale signup ID"} => 404"#;
    steps.run(stale).await;
    assert_eq!(waiting(&th).await, steps.named("bob2"));
    let nobody = th.app.store().get_user_by_username("bob_pending").await;
    assert!(nobody.is_err_and(|error| error.is_not_found()));

    // Confirming the exact one makes the account, whose identifier the audit log has.
    let exact = r#"ada: POST /operator/users/{bob2}/verify-email {"reason": "Confirm exact signup"} => 204"#;
    steps.run(exact).await;
    let made = th.app.store().get_user_by_username("bob_pending").await;
    let made = made.expect("bob_pending is there");
    assert_eq!(made.email, "bob2@example.test");
    steps.name("made", made.id);
    let asked = r#"
ada: GET /operator/registers/audit => 200
  | /entries some {"action": "verify_email", "outcome": "succeeded", "subjectUserId": "{made}"}"#;
    steps.run(asked).await;
    th.teardown().await;
    smtp.stop().await;
}

/// When `admin2` is processing-suspended (`processing_suspended_at IS NOT NULL`), `admin1`
/// is the sole active instance administrator: self-demotion (`PUT /users/{admin1}/admin`),
/// self-deletion (`POST /users/me/deletion`), and self-erasure
/// (`POST /operator/users/{admin1}/erase`) must all fail with `409 last_admin`, whereas
/// demoting or erasing the suspended `admin2` succeeds.
#[tokio::test]
async fn suspended_second_admin_blocks_active_admin_demotion_deletion_and_erasure() {
    let ts = a_server().await;
    let mut steps = with_an_operator(&ts).await;
    let asked = r#"
PUT /users/{member}/admin {"isAdmin": true} => 200
POST {M}/suspension {"suspended": true, "reason": "PIPA Art 37 suspension"} => 200
PUT /users/{me}/admin {"isAdmin": false} => 409 | because last_admin
POST /users/me/deletion {"username": "user1", "password": "{password}"} => 409 | because last_admin
POST {S}/erase {"reason": "Attempt self erasure"} => 409 | because last_admin
PUT /users/{member}/admin {"isAdmin": false} => 200
PUT /users/{member}/admin {"isAdmin": true} => 200
POST {M}/erase {"reason": "Erase suspended second admin"} => 204"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// A processing-suspended OIDC user can still sign in through an organization's provider
/// to access data-subject rights (`GET /users/me/personal-data`, `POST /users/me/deletion`),
/// without being auto-joined back into that organization.
#[tokio::test]
async fn suspended_oidc_user_can_sign_in_for_data_rights_without_auto_join() {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    // A new OIDC-only user signs in into the organization (auto_join = true), is taken out
    // of it, so that they have no membership there, and is suspended.
    fake.sign_in_as(Person::new("oidc-suspended-sub", "oidc_susp@example.com"));
    let browser = Browser::new(&ts, &fake);
    let by_provider = async || {
        let signed_in = browser.sign_in(&org_id).await;
        ts.client_with_token(signed_in.token())
    };
    let user = by_provider().await.me().await;
    let mut steps = with_an_operator(&ts).await;
    steps.name("org", &*org_id);
    steps.name("user", &*user.id);
    steps.name("username", user.username);
    let asked = r#"
DELETE /org/{org}/members/{user} => 204
POST /operator/users/{user}/suspension {"suspended": true, "reason": "PIPA Art 37 suspension"} => 200"#;
    steps.run(asked).await;
    steps.person("by provider", &by_provider().await);
    steps
        .run("by provider: GET /users/me/personal-data => 200")
        .await;
    let role = ts.app.store().org_role_of_user(&user.id, &org_id).await;
    assert_eq!(role.expect("read"), None, "a suspended user joins nothing");
    let asked = r#"
by provider: POST /users/me/deletion {"username": "{username}", "password": ""} => 200"#;
    steps.run(asked).await;
    ts.teardown().await;
}
