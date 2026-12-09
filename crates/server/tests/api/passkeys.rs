//! An account's passkeys, with a software authenticator: made after a step-up, signing
//! in without a name, stepping a session up; and what is refused alike: another origin
//! or relying party, an unverified person, a challenge used twice or of another
//! ceremony or session, a counter that goes back, an unknown passkey, the last way in.

use std::time::Duration;

use fvoci_model::IssuedApiToken;
use fvoci_server::auth::webauthn::soft::SoftAuthenticator;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ApiResponse, Client, PASSWORD, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::fake_oidc::{CLIENT_ID, CLIENT_SECRET, FakeProvider, Person};
use crate::fake_smtp::FakeSmtp;
use crate::first_password::{
    FIRST_PASSWORD, board_in_the_space, card_in_the_space, check_asks_for_the_password, told_on,
};
use crate::oidc::{Browser, org_of, set_provider, with_key_and_private_addresses};
use crate::own_space::workspaces_and_own;
use crate::rooms::Peer;

/// The relying party of a test server, whose `server_url` is the default.
pub(crate) const RP: &str = "localhost";
/// The origin a browser of a test server writes.
pub(crate) const ORIGIN: &str = "http://localhost:8000";

/// A text member of an answer.
fn text(value: &Value) -> &str {
    value.as_str().expect("a text")
}

/// The session of `client` stepped up with the account's password, under its new cookie.
pub(crate) async fn with_password_step_up(ts: &TestServer, client: &Client) -> Client {
    let confirmed = client
        .post("/users/me/password/confirm", &json!({"password": PASSWORD}))
        .await;
    confirmed.check_no_content();
    ts.client_with_token(
        &confirmed
            .session_cookie()
            .expect("the session's new cookie"),
    )
}

/// Makes a passkey named `label` on `authenticator` for the account of `client`, whose
/// session stepped up, and answers it as `registerPasskey` does.
pub(crate) async fn make_passkey(
    client: &Client,
    authenticator: &mut SoftAuthenticator,
    label: &str,
) -> Value {
    let options: Value = client
        .post_empty("/users/me/passkeys/options")
        .await
        .ok_json();
    let registration =
        authenticator.register(text(&options["challenge"]), text(&options["user"]["id"]));
    client
        .post(
            "/users/me/passkeys",
            &json!({"label": label, "credential": registration}),
        )
        .await
        .created_json()
}

/// Signs in with `authenticator` from nobody's session: the answer of `loginWithPasskey`.
pub(crate) async fn sign_in(ts: &TestServer, authenticator: &mut SoftAuthenticator) -> ApiResponse {
    let options: Value = ts
        .anonymous()
        .post_empty("/login/passkey/options")
        .await
        .ok_json();
    let assertion = authenticator.assert(text(&options["challenge"]));
    ts.anonymous().post("/login/passkey", &assertion).await
}

/// Steps the session of `client` up with `authenticator`: the answer of
/// `stepUpWithPasskey`.
pub(crate) async fn step_up(client: &Client, authenticator: &mut SoftAuthenticator) -> ApiResponse {
    let options: Value = client
        .post_empty("/users/me/step-up/passkey/options")
        .await
        .ok_json();
    let assertion = authenticator.assert(text(&options["challenge"]));
    client.post("/users/me/step-up/passkey", &assertion).await
}

/// Checks the one refusal of an answer that does not hold.
#[track_caller]
fn check_refused(response: &ApiResponse) {
    response.check_bad_request();
    assert_eq!(
        response.error_reason(),
        "passkey_refused",
        "{}",
        response.text()
    );
}

/// An account steps up with its password, makes a passkey, names it and sees it; then
/// signs in with it naming nothing, into a session stepped up as it is made, which the
/// passkey's use shows. The login options say passkeys are there, and a second
/// ceremony leaves out the passkey kept.
#[tokio::test]
async fn a_passkey_made_after_a_step_up_signs_in_naming_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let login: Value = ts.anonymous().get("/login-options").await.ok_json();
    assert_eq!(login["passkeys"], json!(true), "{login}");

    let not_stepped = ts.client.post_empty("/users/me/passkeys/options").await;
    not_stepped.check_forbidden();
    assert_eq!(not_stepped.error_reason(), "step_up_required");

    let user1 = with_password_step_up(&ts, &ts.client).await;
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let made = make_passkey(&user1, &mut authenticator, "  Laptop  ").await;
    assert_eq!(made["label"], json!("Laptop"));
    assert!(made.get("lastUsedAt").is_none(), "{made}");
    let refused_second = user1.post_empty("/users/me/passkeys/options").await;
    refused_second.check_forbidden();
    assert_eq!(refused_second.error_reason(), "passkey_step_up_required");

    let options: Value = ts
        .anonymous()
        .post_empty("/login/passkey/options")
        .await
        .ok_json();
    assert_eq!(
        options["allowCredentials"],
        json!([]),
        "the options name no account"
    );
    let signed_in = sign_in(&ts, &mut authenticator).await;
    signed_in.check_no_content();
    let session = ts.client_with_token(&signed_in.session_cookie().expect("a session cookie"));
    assert_eq!(session.me().await.id, user1.me().await.id);
    let again: Value = session
        .post_empty("/users/me/passkeys/options")
        .await
        .ok_json();
    assert_eq!(
        again["excludeCredentials"][0]["id"],
        json!(authenticator.id())
    );
    assert_eq!(again["rp"]["id"], json!(RP));
    assert_eq!(
        again["authenticatorSelection"]["userVerification"],
        json!("required")
    );
    let stepped: Value = session.get("/users/me/step-up").await.ok_json();
    assert_eq!(stepped["method"], json!("passkey"), "{stepped}");
    assert_eq!(
        (stepped["password"].clone(), stepped["passkey"].clone()),
        (json!(true), json!(true))
    );

    let listed: Vec<Value> = session.get("/users/me/passkeys").await.ok_json();
    assert_eq!(listed.len(), 1);
    assert!(
        listed[0]["lastUsedAt"].is_i64(),
        "the use is shown: {listed:?}"
    );
    let path = format!("/users/me/passkeys/{}", text(&listed[0]["id"]));
    session
        .patch(&path, &json!({"label": "Work laptop"}))
        .await
        .check_no_content();
    session
        .patch(&path, &json!({"label": "  "}))
        .await
        .check_bad_request();
    let renamed: Vec<Value> = session.get("/users/me/passkeys").await.ok_json();
    assert_eq!(renamed[0]["label"], json!("Work laptop"));
    let others: Vec<Value> = ts.client2.get("/users/me/passkeys").await.ok_json();
    assert!(others.is_empty(), "another account sees none");
    ts.client2
        .patch(&path, &json!({"label": "Mine"}))
        .await
        .check_not_found();
    ts.teardown().await;
}

/// Every answer that does not hold is refused alike, whatever is wrong with it: an
/// answer used twice (also at once), an unknown passkey, a passkey answering for another
/// account, a signature over something else, another origin or relying party, a person
/// the authenticator did not verify, and a counter that went back.
#[tokio::test]
async fn an_answer_that_does_not_hold_is_refused_alike() {
    let ts = Setup::native().start().await.init_basic().await;
    let user1 = with_password_step_up(&ts, &ts.client).await;
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&user1, &mut authenticator, "Phone").await;

    let options: Value = ts
        .anonymous()
        .post_empty("/login/passkey/options")
        .await
        .ok_json();
    let assertion = authenticator.assert(text(&options["challenge"]));
    let (one, another) = (ts.anonymous(), ts.anonymous());
    let (first, second) = tokio::join!(
        one.post("/login/passkey", &assertion),
        another.post("/login/passkey", &assertion),
    );
    let statuses = [first.status, second.status];
    assert!(
        statuses.contains(&StatusCode::NO_CONTENT) && statuses.contains(&StatusCode::BAD_REQUEST),
        "one of the same answer sent at once signs in: {statuses:?}"
    );
    check_refused(&ts.anonymous().post("/login/passkey", &assertion).await);

    let mut stranger = SoftAuthenticator::new(RP, ORIGIN);
    stranger.user_handle = authenticator.user_handle.clone();
    let unknown = sign_in(&ts, &mut stranger).await;
    let mut someone_else = SoftAuthenticator::new(RP, ORIGIN);
    let user2 = with_password_step_up(&ts, &ts.client2).await;
    make_passkey(&user2, &mut someone_else, "Key").await;
    someone_else
        .user_handle
        .clone_from(&authenticator.user_handle);
    let other_handle = sign_in(&ts, &mut someone_else).await;
    let options: Value = ts
        .anonymous()
        .post_empty("/login/passkey/options")
        .await
        .ok_json();
    let mut forged = authenticator.assert(text(&options["challenge"]));
    forged.response.signature = authenticator.assert("b3RoZXI").response.signature;
    let bad_signature = ts.anonymous().post("/login/passkey", &forged).await;
    for refused in [&unknown, &other_handle, &bad_signature] {
        check_refused(refused);
        assert_eq!(refused.problem(), unknown.problem(), "refused alike");
    }

    let mut elsewhere = SoftAuthenticator::new(RP, "https://evil.example");
    elsewhere
        .credential_id
        .clone_from(&authenticator.credential_id);
    check_refused(&sign_in(&ts, &mut elsewhere).await);
    let mut other_party = SoftAuthenticator::new("example.com", ORIGIN);
    other_party
        .credential_id
        .clone_from(&authenticator.credential_id);
    check_refused(&sign_in(&ts, &mut other_party).await);
    authenticator.verifies_user = false;
    check_refused(&sign_in(&ts, &mut authenticator).await);
    authenticator.verifies_user = true;

    sign_in(&ts, &mut authenticator).await.check_no_content();
    authenticator.sign_count = 0;
    check_refused(&sign_in(&ts, &mut authenticator).await);
    ts.teardown().await;
}

/// A challenge answers the ceremony and the session it was given for and no other: a
/// sign-in's is no step-up's, a step-up's is no sign-in's, and one of a session does
/// not step another of the same account up.
#[tokio::test]
async fn a_challenge_is_of_its_ceremony_and_its_session() {
    let ts = Setup::native().start().await.init_basic().await;
    let user1 = with_password_step_up(&ts, &ts.client).await;
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&user1, &mut authenticator, "Phone").await;
    let other = ts.login("user1", PASSWORD).await;

    let login: Value = ts
        .anonymous()
        .post_empty("/login/passkey/options")
        .await
        .ok_json();
    let at_step_up = authenticator.assert(text(&login["challenge"]));
    check_refused(&other.post("/users/me/step-up/passkey", &at_step_up).await);

    let step: Value = other
        .post_empty("/users/me/step-up/passkey/options")
        .await
        .ok_json();
    assert_eq!(step["allowCredentials"][0]["id"], json!(authenticator.id()));
    let at_login = authenticator.assert(text(&step["challenge"]));
    check_refused(&ts.anonymous().post("/login/passkey", &at_login).await);

    let step: Value = other
        .post_empty("/users/me/step-up/passkey/options")
        .await
        .ok_json();
    let of_another_session = authenticator.assert(text(&step["challenge"]));
    check_refused(
        &user1
            .post("/users/me/step-up/passkey", &of_another_session)
            .await,
    );
    ts.teardown().await;
}

/// A session made with the password steps up with a passkey, and then opens what asks a
/// recent step-up: the operator's console. An account without a passkey has nothing to
/// step up with that way.
#[tokio::test]
async fn a_session_steps_up_with_a_passkey() {
    let ts = Setup::native().start().await.init_basic().await;
    let user1 = with_password_step_up(&ts, &ts.client).await;
    let mut authenticator = SoftAuthenticator::ed25519(RP, ORIGIN);
    make_passkey(&user1, &mut authenticator, "Key").await;

    let fresh = ts.login("user1", PASSWORD).await;
    let state: Value = fresh.get("/users/me/step-up").await.ok_json();
    assert!(state.get("steppedUpAt").is_none(), "{state}");
    assert_eq!(state["windowMillis"], json!(15 * 60 * 1000));
    let refused = fresh.get("/operator/overview").await;
    refused.check_forbidden();

    let stepped = step_up(&fresh, &mut authenticator).await;
    stepped.check_no_content();
    // The token the session had steps nothing up: it goes on under a new one.
    fresh
        .get("/users/me/step-up")
        .await
        .check_status(StatusCode::UNAUTHORIZED);
    let fresh = ts.client_with_token(&stepped.session_cookie().expect("its new cookie"));
    let state: Value = fresh.get("/users/me/step-up").await.ok_json();
    assert_eq!(state["method"], json!("passkey"), "{state}");
    fresh.get("/operator/overview").await.check_ok();

    ts.client2
        .post_empty("/users/me/step-up/passkey/options")
        .await
        .check_not_found();
    ts.teardown().await;
}

/// Removing a passkey asks a step-up, ends the sessions signed in with it, and leaves
/// the account a way in: the last passkey of an account without a password or a
/// provider's identity stays. Another account's passkey is not there to remove.
#[tokio::test]
async fn a_passkey_goes_with_its_sessions_and_never_the_last_way_in() {
    let ts = Setup::native().start().await.init_basic().await;
    let user2 = with_password_step_up(&ts, &ts.client2).await;
    let mut first = SoftAuthenticator::new(RP, ORIGIN);
    let mut second = SoftAuthenticator::new(RP, ORIGIN);
    let one = make_passkey(&user2, &mut first, "One").await;
    let stepped = step_up(&user2, &mut first).await;
    stepped.check_no_content();
    let user2 = ts.client_with_token(&stepped.session_cookie().expect("stepped cookie"));
    let two = make_passkey(&user2, &mut second, "Two").await;
    let path_of = |passkey: &Value| format!("/users/me/passkeys/{}", text(&passkey["id"]));

    let not_stepped = ts.login("user2", PASSWORD).await;
    let refused = not_stepped.delete(&path_of(&one)).await;
    refused.check_forbidden();
    assert_eq!(refused.error_reason(), "step_up_required");
    ts.client.delete(&path_of(&one)).await.check_forbidden();
    with_password_step_up(&ts, &ts.client)
        .await
        .delete(&path_of(&one))
        .await
        .check_not_found();

    let signed_in = sign_in(&ts, &mut first).await;
    let with_one = ts.client_with_token(&signed_in.session_cookie().expect("a cookie"));
    with_one.get("/users/me").await.check_ok();
    let user2 = with_password_step_up(&ts, &user2).await;
    user2.delete(&path_of(&one)).await.check_no_content();
    with_one.get("/users/me").await.check_unauthorized();

    let user_id = user2.me().await.id;
    ts.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE users SET password_hash = '' WHERE id = '{user_id}'"
        ))
        .await
        .expect("the account has no password");
    let last = user2.delete(&path_of(&two)).await;
    last.check_status(StatusCode::CONFLICT);
    assert_eq!(last.error_reason(), "last_sign_in", "{}", last.text());
    sign_in(&ts, &mut second).await.check_no_content();
    ts.teardown().await;
}

/// A personal API token opens none of it: the passkeys, the step-up and the
/// organization's deletion are a session's.
#[tokio::test]
async fn a_personal_api_token_opens_no_passkey_or_step_up() {
    let ts = Setup::native().start().await.init_basic().await;
    let issued: IssuedApiToken = ts
        .client
        .post(
            "/users/me/api-tokens",
            &json!({"name": "agent", "scope": "write", "workspaceIds": [TEST_WORKSPACE_ID]}),
        )
        .await
        .created_json();
    let agent = ts.client_with_token(&issued.token);
    for response in [
        agent.get("/users/me/passkeys").await,
        agent.post_empty("/users/me/passkeys/options").await,
        agent.get("/users/me/step-up").await,
        agent.post_empty("/users/me/step-up/passkey/options").await,
        agent.get("/users/me/organization-deletions").await,
    ] {
        response.check_forbidden();
        assert_eq!(
            response.error_reason(),
            "token_forbidden_endpoint",
            "{}",
            response.path
        );
    }
    ts.teardown().await;
}

/// A server at an address browsers make no passkeys for (an IP address over plain
/// HTTP) says so, and gives out no challenge.
#[tokio::test]
async fn passkeys_are_not_there_where_browsers_make_none() {
    let ts = Setup::native()
        .configure(|config| "http://127.0.0.1:8000".clone_into(&mut config.server_url))
        .start()
        .await
        .init_basic()
        .await;
    let login: Value = ts.anonymous().get("/login-options").await.ok_json();
    assert_eq!(login["passkeys"], json!(false), "{login}");
    let refused = ts.anonymous().post_empty("/login/passkey/options").await;
    refused.check_status(StatusCode::CONFLICT);
    assert_eq!(refused.error_reason(), "passkeys_unavailable");
    ts.teardown().await;
}

/// Probe B: a passwordless OIDC account cannot delete its last passkey when the only
/// remaining OIDC identity's provider is disabled or deleted (`409 last_sign_in`), and
/// can delete it once an enabled provider of that issuer can sign it in again.
#[tokio::test]
async fn the_last_passkey_stays_when_the_only_oidc_provider_is_off_or_gone() {
    let fake = FakeProvider::start().await;
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(with_key_and_private_addresses)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;

    // A brand-new passwordless OIDC account registers one passkey on its fresh sign-in.
    fake.sign_in_as(Person::new("subject-nopass", "nopass@example.test"));
    let browser = Browser::new(&ts, &fake);
    let oidc_client = ts.client_with_token(browser.sign_in(&org_id).await.token());
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let made = make_passkey(&oidc_client, &mut authenticator, "Only Key").await;
    let path = format!("/users/me/passkeys/{}", text(&made["id"]));
    let stepped = step_up(&oidc_client, &mut authenticator).await;
    stepped.check_no_content();
    let stepped_client = ts.client_with_token(&stepped.session_cookie().expect("cookie"));

    // Admin disables the OIDC provider: removing the last passkey must be refused.
    ts.client
        .put(
            &format!("/org/{org_id}/oidc"),
            &json!({
                "issuer": fake.issuer,
                "clientId": CLIENT_ID,
                "clientSecret": CLIENT_SECRET,
                "autoJoin": true,
                "enabled": false,
            }),
        )
        .await
        .check_ok();
    let disabled = stepped_client.delete(&path).await;
    disabled.check_status(StatusCode::CONFLICT);
    assert_eq!(
        disabled.error_reason(),
        "last_sign_in",
        "{}",
        disabled.text()
    );

    // Admin deletes the OIDC provider (ending OIDC-origin sessions); signing back in with
    // the passkey and attempting to remove it is still refused with 409 last_sign_in.
    ts.client
        .delete(&format!("/org/{org_id}/oidc"))
        .await
        .check_no_content();
    let passkey_login = sign_in(&ts, &mut authenticator).await;
    passkey_login.check_no_content();
    let passkey_client =
        ts.client_with_token(&passkey_login.session_cookie().expect("passkey cookie"));
    let deleted = passkey_client.delete(&path).await;
    deleted.check_status(StatusCode::CONFLICT);
    assert_eq!(deleted.error_reason(), "last_sign_in", "{}", deleted.text());

    // Re-enabling a provider of the same issuer restores another way in.
    set_provider(&ts, &org_id, &fake).await;
    passkey_client.delete(&path).await.check_no_content();

    ts.teardown().await;
    fake.stop();
}

/// Probe C(a): an account that already has a passkey cannot register another via a
/// password step-up (`403 passkey_step_up_required`), and every newly registered passkey
/// queues and delivers a `passkey_added` security notice email.
#[tokio::test]
async fn adding_a_second_passkey_requires_passkey_step_up_and_mails_a_notice() {
    let smtp = FakeSmtp::start_on(0).await;
    let ts = Setup::native()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    let user1 = with_password_step_up(&ts, &ts.client).await;
    let mut first = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&user1, &mut first, "Primary Key").await;
    assert!(
        ts.app.finish_background(Duration::from_secs(10)).await,
        "passkey notice mail drained"
    );
    let messages = smtp.messages().await;
    assert_eq!(messages.len(), 1, "one security notice sent: {messages:?}");
    assert_eq!(messages[0].recipient, "user1@sample.com");
    assert!(
        messages[0].decoded.contains("Primary Key"),
        "notice names the passkey label: {}",
        messages[0].decoded
    );

    // Password step-up alone is refused for registering a second passkey.
    let pw_only = with_password_step_up(&ts, &ts.login("user1", PASSWORD).await).await;
    let refused = pw_only.post_empty("/users/me/passkeys/options").await;
    refused.check_forbidden();
    assert_eq!(
        refused.error_reason(),
        "passkey_step_up_required",
        "{}",
        refused.text()
    );

    // Stepping up with the existing passkey allows registering a second passkey.
    let stepped = step_up(&pw_only, &mut first).await;
    stepped.check_no_content();
    let keyed = ts.client_with_token(&stepped.session_cookie().expect("cookie"));
    let mut second = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&keyed, &mut second, "Backup Key").await;
    assert!(
        ts.app.finish_background(Duration::from_secs(10)).await,
        "second passkey notice mail drained"
    );
    let messages = smtp.messages().await;
    assert_eq!(messages.len(), 2, "second notice sent: {messages:?}");
    assert!(
        messages[1].decoded.contains("Backup Key"),
        "second notice names Backup Key: {}",
        messages[1].decoded
    );

    ts.teardown().await;
    smtp.stop().await;
}

/// Regression for R2 P1-1: stepping up an OIDC session with a passkey on a password-set
/// account rotates the live WebSocket token without marking the password confirmed, so
/// the personal space and its collab rooms stay behind the password wall over WS and HTTP.
#[tokio::test]
async fn passkey_step_up_on_oidc_session_does_not_open_personal_space_over_websocket() {
    let fake = FakeProvider::start().await;
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(with_key_and_private_addresses)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;

    let person = Person::new("subject-ws-wall", "wswall@example.test");
    fake.sign_in_as(person.clone());
    let browser = Browser::new(&ts, &fake);
    let initial = ts.client_with_token(browser.sign_in(&org_id).await.token());
    let set = initial
        .put("/users/me/password", &json!({"password": FIRST_PASSWORD}))
        .await;
    set.check_no_content();
    let set_client = ts.client_with_token(&set.session_cookie().expect("new cookie"));
    let confirmed = set_client
        .post(
            "/users/me/password/confirm",
            &json!({"password": FIRST_PASSWORD}),
        )
        .await;
    confirmed.check_no_content();
    let confirmed_client = ts.client_with_token(&confirmed.session_cookie().expect("cookie"));
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&confirmed_client, &mut authenticator, "OIDC Key").await;

    // Fresh OIDC session: password_confirmed_at IS NULL, personal space is locked.
    fake.sign_in_as(person);
    let oidc_client = ts.client_with_token(browser.sign_in(&org_id).await.token());
    let user_id = oidc_client.me().await.id;
    let (_, own) = workspaces_and_own(&oidc_client).await;
    assert!(
        own.password_required,
        "personal space starts locked: {own:?}"
    );
    let board = board_in_the_space(&ts, &own, &user_id).await;
    let card = card_in_the_space(&ts, &own, &board, &user_id).await;
    let at = (&own, board.as_str());

    let mut following = oidc_client.connect_websocket().await;
    assert!(
        !told_on(&ts, &mut following, &oidc_client, at).await,
        "locked before step-up"
    );
    let mut within = Peer::connect(&oidc_client, 411).await;
    let before_join: Value = within.join(&own.id, &card).await;
    assert_eq!(before_join["type"], json!("docRefused"), "{before_join}");

    // Step up with the passkey: rotates cookie, must NOT flip confirmed_since on live WS.
    let stepped = step_up(&oidc_client, &mut authenticator).await;
    stepped.check_no_content();
    let stepped_client = ts.client_with_token(&stepped.session_cookie().expect("rotated"));
    check_asks_for_the_password(&stepped_client, &format!("/w/{}", own.id)).await;
    assert!(
        !told_on(&ts, &mut following, &stepped_client, at).await,
        "live WS must not follow personal space after passkey step-up"
    );
    let after_join: Value = within.join(&own.id, &card).await;
    assert_eq!(after_join["type"], json!("docRefused"), "{after_join}");
    assert_eq!(after_join["reason"], json!("not_found"), "{after_join}");

    ts.teardown().await;
    fake.stop();
}

/// Regression for R2 P2-1: `has_active_oidc_identity` must require that an enabled OIDC
/// provider actually admits the user (`auto_join` OR org/workspace membership), blocking
/// last-passkey deletion when only a closed-join provider shares the issuer or after
/// membership removal.
#[tokio::test]
async fn the_last_passkey_stays_when_oidc_provider_does_not_admit_the_user() {
    let fake = FakeProvider::start().await;
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(|config| {
            with_key_and_private_addresses(config);
            "open".clone_into(&mut config.org_creation);
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_a = org_of(&ts).await;
    set_provider(&ts, &org_a, &fake).await;

    // Org B uses the same IdP issuer with enabled=true, autoJoin=false; user is not in B.
    let org_b_ws: fvoci_model::UserWorkspace = ts
        .client
        .post("/org", &json!({"name": "Closed Org B"}))
        .await
        .created_json();
    let org_b = org_b_ws.org_id;
    ts.client
        .put(
            &format!("/org/{org_b}/oidc"),
            &json!({
                "issuer": fake.issuer,
                "clientId": CLIENT_ID,
                "clientSecret": CLIENT_SECRET,
                "autoJoin": false,
                "enabled": true,
            }),
        )
        .await
        .check_ok();

    fake.sign_in_as(Person::new("subject-closed", "closed@example.test"));
    let browser = Browser::new(&ts, &fake);
    let oidc_client = ts.client_with_token(browser.sign_in(&org_a).await.token());
    let user_id = oidc_client.me().await.id;
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let made = make_passkey(&oidc_client, &mut authenticator, "Sole Key").await;
    let path = format!("/users/me/passkeys/{}", text(&made["id"]));

    // Disable Org A's provider: Org B shares the issuer but autoJoin=false & non-member.
    ts.client
        .put(
            &format!("/org/{org_a}/oidc"),
            &json!({
                "issuer": fake.issuer,
                "clientId": CLIENT_ID,
                "clientSecret": CLIENT_SECRET,
                "autoJoin": false,
                "enabled": false,
            }),
        )
        .await
        .check_ok();
    let passkey_login = sign_in(&ts, &mut authenticator).await;
    passkey_login.check_no_content();
    let pk_client = ts.client_with_token(&passkey_login.session_cookie().expect("cookie"));
    let blocked_by_b = pk_client.delete(&path).await;
    blocked_by_b.check_status(StatusCode::CONFLICT);
    assert_eq!(blocked_by_b.error_reason(), "last_sign_in");

    // Re-enable Org A with autoJoin=false, then remove the user from Org A: still refused!
    ts.client
        .put(
            &format!("/org/{org_a}/oidc"),
            &json!({
                "issuer": fake.issuer,
                "clientId": CLIENT_ID,
                "clientSecret": CLIENT_SECRET,
                "autoJoin": false,
                "enabled": true,
            }),
        )
        .await
        .check_ok();
    ts.client
        .delete(&format!("/org/{org_a}/members/{user_id}"))
        .await
        .check_no_content();
    let blocked_removed = pk_client.delete(&path).await;
    blocked_removed.check_status(StatusCode::CONFLICT);
    assert_eq!(blocked_removed.error_reason(), "last_sign_in");

    // Turning autoJoin back on in Org A restores OIDC admission, so deletion succeeds.
    ts.client
        .put(
            &format!("/org/{org_a}/oidc"),
            &json!({
                "issuer": fake.issuer,
                "clientId": CLIENT_ID,
                "clientSecret": CLIENT_SECRET,
                "autoJoin": true,
                "enabled": true,
            }),
        )
        .await
        .check_ok();
    pk_client.delete(&path).await.check_no_content();

    ts.teardown().await;
    fake.stop();
}

/// Regression for R2 P2-3: two concurrent first-passkey registrations under a single
/// password step-up serialize under the account lock so at most one succeeds and the
/// second is refused with `403 passkey_step_up_required`.
#[tokio::test]
async fn concurrent_first_passkey_registration_under_password_step_up_admits_only_one() {
    let ts = Setup::native().start().await.init_basic().await;
    let stepped = with_password_step_up(&ts, &ts.client).await;

    let opt1: Value = stepped
        .post_empty("/users/me/passkeys/options")
        .await
        .ok_json();
    let opt2: Value = stepped
        .post_empty("/users/me/passkeys/options")
        .await
        .ok_json();
    let mut auth1 = SoftAuthenticator::new(RP, ORIGIN);
    let mut auth2 = SoftAuthenticator::new(RP, ORIGIN);
    let reg1 = auth1.register(text(&opt1["challenge"]), text(&opt1["user"]["id"]));
    let reg2 = auth2.register(text(&opt2["challenge"]), text(&opt2["user"]["id"]));

    let body1 = json!({"label": "Race One", "credential": reg1});
    let body2 = json!({"label": "Race Two", "credential": reg2});
    let (r1, r2) = tokio::join!(
        stepped.post("/users/me/passkeys", &body1),
        stepped.post("/users/me/passkeys", &body2),
    );
    let mut statuses = [r1.status, r2.status];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::CREATED, StatusCode::FORBIDDEN],
        "r1={} ({}), r2={} ({})",
        r1.status,
        r1.text(),
        r2.status,
        r2.text()
    );
    let refused = if r1.status == StatusCode::FORBIDDEN {
        &r1
    } else {
        &r2
    };
    assert_eq!(refused.error_reason(), "passkey_step_up_required");
    let listed: Vec<Value> = stepped.get("/users/me/passkeys").await.ok_json();
    assert_eq!(listed.len(), 1, "only one passkey stored: {listed:?}");

    ts.teardown().await;
}
