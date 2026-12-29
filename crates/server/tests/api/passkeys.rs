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

/// Where the passkeys of an account are, and where it asks the options to make one.
const PASSKEYS: &str = "/users/me/passkeys";
const OPTIONS: &str = "/users/me/passkeys/options";
/// Where nobody signs in with a passkey, and asks the options to.
const LOGIN: &str = "/login/passkey";
const LOGIN_OPTIONS: &str = "/login/passkey/options";
/// Where a session steps up with a passkey, and asks the options to.
const STEP_UP: &str = "/users/me/step-up/passkey";
const STEP_UP_OPTIONS: &str = "/users/me/step-up/passkey/options";

/// What configures a server before it starts.
type Configure = fn(&mut fvoci_server::config::Configuration);

/// A text member of an answer.
fn text(value: &Value) -> &str {
    value.as_str().expect("a text")
}

/// The session that an answer goes on under: the one of its cookie.
fn session_of(ts: &TestServer, answer: &ApiResponse) -> Client {
    ts.client_with_token(&answer.session_cookie().expect("a session cookie"))
}

/// The options that `client` is answered at `path`.
async fn options_at(client: &Client, path: &str) -> Value {
    client.post_empty(path).await.ok_json()
}

/// The session of `client` stepped up with the account's password, under its new cookie.
pub(crate) async fn with_password_step_up(ts: &TestServer, client: &Client) -> Client {
    let password = json!({"password": PASSWORD});
    let confirmed = client.post("/users/me/password/confirm", &password).await;
    confirmed.check_no_content();
    session_of(ts, &confirmed)
}

/// Makes a passkey named `label` on `authenticator` for the account of `client`, whose
/// session stepped up, and answers it as `registerPasskey` does.
pub(crate) async fn make_passkey(
    client: &Client,
    authenticator: &mut SoftAuthenticator,
    label: &str,
) -> Value {
    let options = options_at(client, OPTIONS).await;
    let (challenge, user) = (text(&options["challenge"]), text(&options["user"]["id"]));
    let registration = authenticator.register(challenge, user);
    let made = json!({"label": label, "credential": registration});
    client.post(PASSKEYS, &made).await.created_json()
}

/// Signs in with `authenticator` from nobody's session: the answer of `loginWithPasskey`.
pub(crate) async fn sign_in(ts: &TestServer, authenticator: &mut SoftAuthenticator) -> ApiResponse {
    let options = options_at(&ts.anonymous(), LOGIN_OPTIONS).await;
    let assertion = authenticator.assert(text(&options["challenge"]));
    ts.anonymous().post(LOGIN, &assertion).await
}

/// Steps the session of `client` up with `authenticator`: the answer of
/// `stepUpWithPasskey`.
pub(crate) async fn step_up(client: &Client, authenticator: &mut SoftAuthenticator) -> ApiResponse {
    let options = options_at(client, STEP_UP_OPTIONS).await;
    let assertion = authenticator.assert(text(&options["challenge"]));
    client.post(STEP_UP, &assertion).await
}

/// Checks a refusal: its status and its reason.
#[track_caller]
fn check_because(response: &ApiResponse, status: StatusCode, reason: &str) {
    response.check_status(status);
    assert_eq!(response.error_reason(), reason, "{}", response.text());
}

/// Checks the one refusal of an answer that does not hold.
#[track_caller]
fn check_refused(response: &ApiResponse) {
    check_because(response, StatusCode::BAD_REQUEST, "passkey_refused");
}

/// A server that trusts the provider, configured by `configure`, and its first
/// organization, which signs in through the provider.
async fn with_provider(fake: &FakeProvider, configure: Configure) -> (TestServer, String) {
    let setup = Setup::native().trusting_oidc_provider(&fake.certificate_der);
    let ts = setup.configure(configure).start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, fake).await;
    (ts, org_id)
}

/// Sets the provider of an organization as the first user, who administers it.
async fn put_provider(
    ts: &TestServer,
    org_id: &str,
    fake: &FakeProvider,
    [auto_join, enabled]: [bool; 2],
) {
    let provider = json!({
        "issuer": fake.issuer,
        "clientId": CLIENT_ID,
        "clientSecret": CLIENT_SECRET,
        "autoJoin": auto_join,
        "enabled": enabled,
    });
    let path = format!("/org/{org_id}/oidc");
    ts.client.put(&path, &provider).await.check_ok();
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

    let not_stepped = ts.client.post_empty(OPTIONS).await;
    check_because(&not_stepped, StatusCode::FORBIDDEN, "step_up_required");

    let user1 = with_password_step_up(&ts, &ts.client).await;
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let made = make_passkey(&user1, &mut authenticator, "  Laptop  ").await;
    assert_eq!(made["label"], json!("Laptop"));
    assert!(made.get("lastUsedAt").is_none(), "{made}");
    let second = user1.post_empty(OPTIONS).await;
    check_because(&second, StatusCode::FORBIDDEN, "passkey_step_up_required");

    let options = options_at(&ts.anonymous(), LOGIN_OPTIONS).await;
    // The options name no account.
    assert_eq!(options["allowCredentials"], json!([]), "no account");
    let signed_in = sign_in(&ts, &mut authenticator).await;
    signed_in.check_no_content();
    let session = session_of(&ts, &signed_in);
    assert_eq!(session.me().await.id, user1.me().await.id);
    let again = options_at(&session, OPTIONS).await;
    let excluded = &again["excludeCredentials"][0]["id"];
    assert_eq!(*excluded, json!(authenticator.id()));
    assert_eq!(again["rp"]["id"], json!(RP));
    let verification = &again["authenticatorSelection"]["userVerification"];
    assert_eq!(*verification, json!("required"));
    let stepped: Value = session.get("/users/me/step-up").await.ok_json();
    assert_eq!(stepped["method"], json!("passkey"), "{stepped}");
    let both = (stepped["password"].clone(), stepped["passkey"].clone());
    assert_eq!(both, (json!(true), json!(true)));

    let listed: Vec<Value> = session.get(PASSKEYS).await.ok_json();
    assert_eq!(listed.len(), 1);
    // The use is shown.
    assert!(listed[0]["lastUsedAt"].is_i64(), "its use: {listed:?}");
    let path = format!("{PASSKEYS}/{}", text(&listed[0]["id"]));
    let named = session.patch(&path, &json!({"label": "Work laptop"})).await;
    named.check_no_content();
    let blank = session.patch(&path, &json!({"label": "  "})).await;
    blank.check_bad_request();
    let renamed: Vec<Value> = session.get(PASSKEYS).await.ok_json();
    assert_eq!(renamed[0]["label"], json!("Work laptop"));
    let others: Vec<Value> = ts.client2.get(PASSKEYS).await.ok_json();
    assert!(others.is_empty(), "another account sees none");
    let theirs = ts.client2.patch(&path, &json!({"label": "Mine"})).await;
    theirs.check_not_found();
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

    let options = options_at(&ts.anonymous(), LOGIN_OPTIONS).await;
    let assertion = authenticator.assert(text(&options["challenge"]));
    let (one, another) = (ts.anonymous(), ts.anonymous());
    let (first, second) =
        tokio::join!(one.post(LOGIN, &assertion), another.post(LOGIN, &assertion));
    let statuses = [first.status, second.status];
    let (signed_in, refused) = (StatusCode::NO_CONTENT, StatusCode::BAD_REQUEST);
    // One of the same answer sent at once signs in.
    let one_each = statuses.contains(&signed_in) && statuses.contains(&refused);
    assert!(one_each, "one signs in: {statuses:?}");
    check_refused(&ts.anonymous().post(LOGIN, &assertion).await);

    let mut stranger = SoftAuthenticator::new(RP, ORIGIN);
    stranger.user_handle = authenticator.user_handle.clone();
    let unknown = sign_in(&ts, &mut stranger).await;
    let mut someone_else = SoftAuthenticator::new(RP, ORIGIN);
    let user2 = with_password_step_up(&ts, &ts.client2).await;
    make_passkey(&user2, &mut someone_else, "Key").await;
    let handle = &authenticator.user_handle;
    someone_else.user_handle.clone_from(handle);
    let other_handle = sign_in(&ts, &mut someone_else).await;
    let options = options_at(&ts.anonymous(), LOGIN_OPTIONS).await;
    let mut forged = authenticator.assert(text(&options["challenge"]));
    forged.response.signature = authenticator.assert("b3RoZXI").response.signature;
    let bad_signature = ts.anonymous().post(LOGIN, &forged).await;
    for refused in [&unknown, &other_handle, &bad_signature] {
        check_refused(refused);
        assert_eq!(refused.problem(), unknown.problem(), "refused alike");
    }

    let credential = &authenticator.credential_id;
    let mut elsewhere = SoftAuthenticator::new(RP, "https://evil.example");
    elsewhere.credential_id.clone_from(credential);
    check_refused(&sign_in(&ts, &mut elsewhere).await);
    let mut other_party = SoftAuthenticator::new("example.com", ORIGIN);
    other_party.credential_id.clone_from(credential);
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

    let login = options_at(&ts.anonymous(), LOGIN_OPTIONS).await;
    let at_step_up = authenticator.assert(text(&login["challenge"]));
    check_refused(&other.post(STEP_UP, &at_step_up).await);

    let step = options_at(&other, STEP_UP_OPTIONS).await;
    let allowed = &step["allowCredentials"][0]["id"];
    assert_eq!(*allowed, json!(authenticator.id()));
    let at_login = authenticator.assert(text(&step["challenge"]));
    check_refused(&ts.anonymous().post(LOGIN, &at_login).await);

    let step = options_at(&other, STEP_UP_OPTIONS).await;
    let of_another_session = authenticator.assert(text(&step["challenge"]));
    check_refused(&user1.post(STEP_UP, &of_another_session).await);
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
    let old = fresh.get("/users/me/step-up").await;
    old.check_status(StatusCode::UNAUTHORIZED);
    let fresh = session_of(&ts, &stepped);
    let state: Value = fresh.get("/users/me/step-up").await.ok_json();
    assert_eq!(state["method"], json!("passkey"), "{state}");
    fresh.get("/operator/overview").await.check_ok();

    let none = ts.client2.post_empty(STEP_UP_OPTIONS).await;
    none.check_not_found();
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
    let user2 = session_of(&ts, &stepped);
    let two = make_passkey(&user2, &mut second, "Two").await;
    let path_of = |passkey: &Value| format!("{PASSKEYS}/{}", text(&passkey["id"]));

    let not_stepped = ts.login("user2", PASSWORD).await;
    let refused = not_stepped.delete(&path_of(&one)).await;
    check_because(&refused, StatusCode::FORBIDDEN, "step_up_required");
    ts.client.delete(&path_of(&one)).await.check_forbidden();
    let user1 = with_password_step_up(&ts, &ts.client).await;
    user1.delete(&path_of(&one)).await.check_not_found();

    let signed_in = sign_in(&ts, &mut first).await;
    let with_one = session_of(&ts, &signed_in);
    with_one.get("/users/me").await.check_ok();
    let user2 = with_password_step_up(&ts, &user2).await;
    user2.delete(&path_of(&one)).await.check_no_content();
    with_one.get("/users/me").await.check_unauthorized();

    let user_id = user2.me().await.id;
    let no_password = format!("UPDATE users SET password_hash = '' WHERE id = '{user_id}'");
    let updated = ts.app.store().execute_unchecked(&no_password).await;
    updated.expect("the account has no password");
    let last = user2.delete(&path_of(&two)).await;
    check_because(&last, StatusCode::CONFLICT, "last_sign_in");
    sign_in(&ts, &mut second).await.check_no_content();
    ts.teardown().await;
}

/// A personal API token opens none of it: the passkeys, the step-up and the
/// organization's deletion are a session's.
#[tokio::test]
async fn a_personal_api_token_opens_no_passkey_or_step_up() {
    let ts = Setup::native().start().await.init_basic().await;
    let asked = json!({"name": "agent", "scope": "write", "workspaceIds": [TEST_WORKSPACE_ID]});
    let issued = ts.client.post("/users/me/api-tokens", &asked).await;
    let issued: IssuedApiToken = issued.created_json();
    let agent = ts.client_with_token(&issued.token);
    for response in [
        agent.get(PASSKEYS).await,
        agent.post_empty(OPTIONS).await,
        agent.get("/users/me/step-up").await,
        agent.post_empty(STEP_UP_OPTIONS).await,
        agent.get("/users/me/organization-deletions").await,
    ] {
        response.check_forbidden();
        let reason = response.error_reason();
        assert_eq!(reason, "token_forbidden_endpoint", "{}", response.path);
    }
    ts.teardown().await;
}

/// A server at an address browsers make no passkeys for (an IP address over plain
/// HTTP) says so, and gives out no challenge.
#[tokio::test]
async fn passkeys_are_not_there_where_browsers_make_none() {
    let at_an_address = "http://127.0.0.1:8000";
    let setup = Setup::native();
    let setup = setup.configure(|config| at_an_address.clone_into(&mut config.server_url));
    let ts = setup.start().await.init_basic().await;
    let login: Value = ts.anonymous().get("/login-options").await.ok_json();
    assert_eq!(login["passkeys"], json!(false), "{login}");
    let refused = ts.anonymous().post_empty(LOGIN_OPTIONS).await;
    check_because(&refused, StatusCode::CONFLICT, "passkeys_unavailable");
    ts.teardown().await;
}

/// Probe B: a passwordless OIDC account cannot delete its last passkey when the only
/// remaining OIDC identity's provider is disabled or deleted (`409 last_sign_in`), and
/// can delete it once an enabled provider of that issuer can sign it in again.
#[tokio::test]
async fn the_last_passkey_stays_when_the_only_oidc_provider_is_off_or_gone() {
    let fake = FakeProvider::start().await;
    let (ts, org_id) = with_provider(&fake, with_key_and_private_addresses).await;

    // A brand-new passwordless OIDC account registers one passkey on its fresh sign-in.
    fake.sign_in_as(Person::new("subject-nopass", "nopass@example.test"));
    let browser = Browser::new(&ts, &fake);
    let oidc_client = ts.client_with_token(browser.sign_in(&org_id).await.token());
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let made = make_passkey(&oidc_client, &mut authenticator, "Only Key").await;
    let path = format!("{PASSKEYS}/{}", text(&made["id"]));
    let stepped = step_up(&oidc_client, &mut authenticator).await;
    stepped.check_no_content();
    let stepped_client = session_of(&ts, &stepped);

    // Admin disables the OIDC provider: removing the last passkey must be refused.
    put_provider(&ts, &org_id, &fake, [true, false]).await;
    let disabled = stepped_client.delete(&path).await;
    check_because(&disabled, StatusCode::CONFLICT, "last_sign_in");

    // Admin deletes the OIDC provider (ending OIDC-origin sessions); signing back in with
    // the passkey and attempting to remove it is still refused with 409 last_sign_in.
    let gone = ts.client.delete(&format!("/org/{org_id}/oidc")).await;
    gone.check_no_content();
    let passkey_login = sign_in(&ts, &mut authenticator).await;
    passkey_login.check_no_content();
    let passkey_client = session_of(&ts, &passkey_login);
    let deleted = passkey_client.delete(&path).await;
    check_because(&deleted, StatusCode::CONFLICT, "last_sign_in");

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
    let setup = Setup::native().smtp(smtp.settings());
    let ts = setup.start().await.init_basic().await;
    let user1 = with_password_step_up(&ts, &ts.client).await;
    let mut first = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&user1, &mut first, "Primary Key").await;
    let drained = ts.app.finish_background(Duration::from_secs(10)).await;
    assert!(drained, "passkey notice mail drained");
    let messages = smtp.messages().await;
    assert_eq!(messages.len(), 1, "one security notice sent: {messages:?}");
    assert_eq!(messages[0].recipient, "user1@sample.com");
    // The notice names the passkey's label.
    let notice = &messages[0].decoded;
    assert!(notice.contains("Primary Key"), "the label: {notice}");

    // Password step-up alone is refused for registering a second passkey.
    let pw_only = with_password_step_up(&ts, &ts.login("user1", PASSWORD).await).await;
    let refused = pw_only.post_empty(OPTIONS).await;
    check_because(&refused, StatusCode::FORBIDDEN, "passkey_step_up_required");

    // Stepping up with the existing passkey allows registering a second passkey.
    let stepped = step_up(&pw_only, &mut first).await;
    stepped.check_no_content();
    let keyed = session_of(&ts, &stepped);
    let mut second = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&keyed, &mut second, "Backup Key").await;
    let drained = ts.app.finish_background(Duration::from_secs(10)).await;
    assert!(drained, "second passkey notice mail drained");
    let messages = smtp.messages().await;
    assert_eq!(messages.len(), 2, "second notice sent: {messages:?}");
    let notice = &messages[1].decoded;
    assert!(notice.contains("Backup Key"), "the second label: {notice}");

    ts.teardown().await;
    smtp.stop().await;
}

/// Regression for R2 P1-1: stepping up an OIDC session with a passkey on a password-set
/// account rotates the live WebSocket token without marking the password confirmed, so
/// the personal space and its collab rooms stay behind the password wall over WS and HTTP.
#[tokio::test]
async fn passkey_step_up_on_oidc_session_does_not_open_personal_space_over_websocket() {
    let fake = FakeProvider::start().await;
    let (ts, org_id) = with_provider(&fake, with_key_and_private_addresses).await;

    let person = Person::new("subject-ws-wall", "wswall@example.test");
    fake.sign_in_as(person.clone());
    let browser = Browser::new(&ts, &fake);
    let initial = ts.client_with_token(browser.sign_in(&org_id).await.token());
    let password = json!({"password": FIRST_PASSWORD});
    let set = initial.put("/users/me/password", &password).await;
    set.check_no_content();
    let set_client = session_of(&ts, &set);
    let confirm = "/users/me/password/confirm";
    let confirmed = set_client.post(confirm, &password).await;
    confirmed.check_no_content();
    let confirmed_client = session_of(&ts, &confirmed);
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&confirmed_client, &mut authenticator, "OIDC Key").await;

    // Fresh OIDC session: password_confirmed_at IS NULL, personal space is locked.
    fake.sign_in_as(person);
    let oidc_client = ts.client_with_token(browser.sign_in(&org_id).await.token());
    let user_id = oidc_client.me().await.id;
    let (_, own) = workspaces_and_own(&oidc_client).await;
    assert!(own.password_required, "it starts locked: {own:?}");
    let board = board_in_the_space(&ts, &own, &user_id).await;
    let card = card_in_the_space(&ts, &own, &board, &user_id).await;
    let at = (&own, board.as_str());

    let mut following = oidc_client.connect_websocket().await;
    let told = told_on(&ts, &mut following, &oidc_client, at).await;
    assert!(!told, "locked before step-up");
    let mut within = Peer::connect(&oidc_client, 411).await;
    let before_join: Value = within.join(&own.id, &card).await;
    assert_eq!(before_join["type"], json!("docRefused"), "{before_join}");

    // Step up with the passkey: rotates cookie, must NOT flip confirmed_since on live WS.
    let stepped = step_up(&oidc_client, &mut authenticator).await;
    stepped.check_no_content();
    let stepped_client = session_of(&ts, &stepped);
    check_asks_for_the_password(&stepped_client, &format!("/w/{}", own.id)).await;
    let told = told_on(&ts, &mut following, &stepped_client, at).await;
    // The live socket must not follow the personal space after the passkey's step-up.
    assert!(!told, "the socket stays outside the personal space");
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
    let open: Configure = |config| {
        with_key_and_private_addresses(config);
        "open".clone_into(&mut config.org_creation);
    };
    let (ts, org_a) = with_provider(&fake, open).await;

    // Org B uses the same IdP issuer with enabled=true, autoJoin=false; user is not in B.
    let closed = json!({"name": "Closed Org B"});
    let org_b = ts.client.post("/org", &closed).await;
    let org_b = org_b.created_json::<fvoci_model::UserWorkspace>().org_id;
    put_provider(&ts, &org_b, &fake, [false, true]).await;

    fake.sign_in_as(Person::new("subject-closed", "closed@example.test"));
    let browser = Browser::new(&ts, &fake);
    let oidc_client = ts.client_with_token(browser.sign_in(&org_a).await.token());
    let user_id = oidc_client.me().await.id;
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let made = make_passkey(&oidc_client, &mut authenticator, "Sole Key").await;
    let path = format!("{PASSKEYS}/{}", text(&made["id"]));

    // Disable Org A's provider: Org B shares the issuer but autoJoin=false & non-member.
    put_provider(&ts, &org_a, &fake, [false, false]).await;
    let passkey_login = sign_in(&ts, &mut authenticator).await;
    passkey_login.check_no_content();
    let pk_client = session_of(&ts, &passkey_login);
    let blocked_by_b = pk_client.delete(&path).await;
    check_because(&blocked_by_b, StatusCode::CONFLICT, "last_sign_in");

    // Re-enable Org A with autoJoin=false, then remove the user from Org A: still refused!
    put_provider(&ts, &org_a, &fake, [false, true]).await;
    let member = format!("/org/{org_a}/members/{user_id}");
    ts.client.delete(&member).await.check_no_content();
    let blocked_removed = pk_client.delete(&path).await;
    check_because(&blocked_removed, StatusCode::CONFLICT, "last_sign_in");

    // Turning autoJoin back on in Org A restores OIDC admission, so deletion succeeds.
    put_provider(&ts, &org_a, &fake, [true, true]).await;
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

    let opt1 = options_at(&stepped, OPTIONS).await;
    let opt2 = options_at(&stepped, OPTIONS).await;
    let mut auth1 = SoftAuthenticator::new(RP, ORIGIN);
    let mut auth2 = SoftAuthenticator::new(RP, ORIGIN);
    let reg1 = auth1.register(text(&opt1["challenge"]), text(&opt1["user"]["id"]));
    let reg2 = auth2.register(text(&opt2["challenge"]), text(&opt2["user"]["id"]));

    let body1 = json!({"label": "Race One", "credential": reg1});
    let body2 = json!({"label": "Race Two", "credential": reg2});
    let (one, two) = (
        stepped.post(PASSKEYS, &body1),
        stepped.post(PASSKEYS, &body2),
    );
    let (r1, r2) = tokio::join!(one, two);
    let mut statuses = [r1.status, r2.status];
    statuses.sort();
    let told = [&r1, &r2].map(|answer| format!("{} ({})", answer.status, answer.text()));
    let one_each = [StatusCode::CREATED, StatusCode::FORBIDDEN];
    assert_eq!(statuses, one_each, "{told:?}");
    let forbidden = |answer: &&ApiResponse| answer.status == StatusCode::FORBIDDEN;
    let refused = [&r1, &r2].into_iter().find(forbidden);
    let refused = refused.expect("one is refused");
    assert_eq!(refused.error_reason(), "passkey_step_up_required");
    let listed: Vec<Value> = stepped.get(PASSKEYS).await.ok_json();
    assert_eq!(listed.len(), 1, "only one passkey stored: {listed:?}");

    ts.teardown().await;
}
