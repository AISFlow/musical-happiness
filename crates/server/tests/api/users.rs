//! Integration tests for user registration, login, lookup, password changes, profiles,
//! and workspace metadata.

use fvoci_model::{Session, User, new_id};
use fvoci_server::auth::now_millis;
use fvoci_server::auth::password::{hash_password, hash_password_with};
use fvoci_server::auth::secret::{SECRET_LENGTH, new_secret, token_digest};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{ApiResponse, Client, ROOT_WS};
use crate::common::{ORG_NAME, PASSWORD, ROOT_WORKSPACE_ID, Setup, TestServer, UNKNOWN_ID};

const ME: &str = "/users/me";
const OWN_PASSWORD: &str = "/users/me/password";
const SETTINGS: &str = "/users/me/settings";
const CLIENT_STATE: &str = "/users/me/client-state";

/// How a password hash made with the current parameters begins.
const CURRENT_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$";

const FAKE_USERNAME: &str = "fakeUsername";
const FAKE_EMAIL: &str = "mock@test.com";

/// A server whose first user, `FAKE_USERNAME`, was registered and is not signed in.
async fn registered(password: &str) -> TestServer {
    let th = Setup::native().start().await;
    let request = json!({"username": FAKE_USERNAME, "email": FAKE_EMAIL, "password": password,
        "organizationName": ORG_NAME});
    let response = th.client.post("/register", &request).await;
    response.check_created();
    th
}

/// An account to make: the user's name, and the address `<username>@sample.com`.
fn account(username: &str, password: &str) -> Value {
    json!({"username": username, "email": format!("{username}@sample.com"), "password": password})
}

/// `value`, an object, with the members of `changes` in place of its own.
fn with(mut value: Value, changes: &Value) -> Value {
    let members = changes.as_object().expect("an object").clone();
    value.as_object_mut().expect("an object").extend(members);
    value
}

/// Accepts the link of `token` with an account to make, as nobody.
async fn accept(th: &TestServer, token: &str, account: &Value) -> ApiResponse {
    let acceptance = json!({"token": token, "account": account});
    let nobody = th.anonymous();
    nobody.post("/invitations/accept", &acceptance).await
}

/// Checks that the request was refused (400) at `place`.
#[track_caller]
fn check_refused_at(response: &ApiResponse, place: &str, what: &str) {
    response.check_bad_request();
    assert_eq!(response.refused_at(), place, "{what}: {}", response.text());
}

/// Changes the client's own password.
async fn change_password(client: &Client, old: &str, new: &str) -> ApiResponse {
    let change = json!({"oldPassword": old, "newPassword": new});
    client.post(OWN_PASSWORD, &change).await
}

/// A user signs in by email address alone, in any letter case and with white space around
/// it; a handle signs in to nothing, in the address's place or in a member of its own.
/// Failures are uniform. The body is a JSON object of the address and the password: a
/// `type` member changes nothing, and a list or what is no JSON is refused.
#[tokio::test]
async fn a_login_is_one_object_of_its_address_and_password() {
    let password = "test-password";
    let th = registered(password).await;
    let login = async |body: Value| th.client.post("/login", &body).await;
    for (title, body) in [
        ("missing login information", json!({})),
        ("empty address", json!({"email": "", "password": password})),
        (
            "unknown address",
            json!({"email": "bad@example.test", "password": password}),
        ),
        (
            "not an address",
            json!({"email": "badEmail", "password": password}),
        ),
        (
            "invalid password",
            json!({"email": FAKE_EMAIL, "password": "badPassword"}),
        ),
        (
            "the handle for the address",
            json!({"email": FAKE_USERNAME, "password": password}),
        ),
        (
            "the handle alone",
            json!({"username": FAKE_USERNAME, "password": password}),
        ),
    ] {
        let response = login(body).await;
        assert_eq!(response.status, StatusCode::UNAUTHORIZED, "{title}");
        // The answer does not say why.
        assert_eq!(response.error_message(), "incorrect login", "{title}");
        assert_eq!(response.error_reason(), "invalid_credentials", "{title}");
    }

    let spaced = format!("  {}  ", FAKE_EMAIL.to_uppercase());
    for email in [FAKE_EMAIL, spaced.as_str()] {
        let response = login(json!({"email": email, "password": password})).await;
        // A login has no body, so no token in one: a script of the page never sees it.
        response.check_no_content();
        let token = response.session_cookie().expect("the session cookie");
        assert_eq!(token.len(), SECRET_LENGTH, "a secret: its length");
        assert!(!fvoci_model::is_id(&token), "and no identifier");
    }
    // Whatever `type` says, the right credentials sign in and the wrong ones do not.
    for login_type in [
        json!("normal"),
        json!("saml"),
        json!(""),
        json!(7),
        json!(null),
    ] {
        let typed = json!({"type": login_type, "email": FAKE_EMAIL, "password": password});
        let response = login(typed.clone()).await;
        response.check_no_content();
        let cookie = response.session_cookie();
        assert!(cookie.is_some(), "type {login_type} opens a session");
        let wrong = with(typed, &json!({"password": "badPassword"}));
        login(wrong).await.check_unauthorized();
    }
    // The members in a list, in the order the server happens to declare them, are no login.
    let list = json!([FAKE_EMAIL, password]).to_string();
    for body in [list.as_str(), "{not json"] {
        let response = th.client.send_raw_body(Method::POST, "/login", body).await;
        response.check_bad_request();
        assert_eq!(response.problem_type(), "/problems/bad-request", "{body}");
    }
    th.teardown().await;
}

/// A registration is checked before a user is created: what is missing, malformed, too
/// short or too long is refused.
#[tokio::test]
async fn register_user_cases() {
    let th = Setup::native().start().await;
    let fine = json!({"username": "newUsername", "email": "new@example.com",
        "password": "test-password", "organizationName": "Ours"});
    for (change, message) in [
        (
            json!({"username": "new@user"}),
            "username must not contain '@'",
        ),
        (json!({"email": ""}), "email is required"),
        (json!({"email": "not-an-address"}), "invalid email format"),
        (json!({"password": ""}), "password is required"),
        (json!({"password": "test"}), "password must be at least"),
        (
            json!({"organizationName": "  "}),
            "organization name is required",
        ),
        (
            json!({"organizationName": "x".repeat(65)}),
            "an organization name has at most 64 characters",
        ),
    ] {
        let response = th
            .client
            .post("/register", &with(fine.clone(), &change))
            .await;
        response.check_bad_request();
        let told = response.error_message();
        assert!(told.contains(message), "{change}: {told:?}");
    }
    for (body, message) in [
        (
            json!({"username": "", "email": "", "password": ""}),
            "3 members of the request were refused",
        ),
        (
            account("newUsername", "test-password"),
            "organization name is required",
        ),
    ] {
        let response = th.client.post("/register", &body).await;
        response.check_error(StatusCode::BAD_REQUEST, message);
    }
    for (username, reason) in [
        ("alice@example.com", "invalid_characters"),
        ("bob\0null", "invalid_characters"),
        (&"x".repeat(65), "too_long"),
    ] {
        let body = with(fine.clone(), &json!({"username": username}));
        let response = th.client.post("/register", &body).await;
        check_refused_at(&response, "/username", username);
        assert_eq!(response.value()["errors"][0]["reason"], reason);
    }
    let users = th.app.registered_user_count().await.expect("user count");
    assert_eq!(users, 0, "no refused request created a user");
    th.teardown().await;
}

/// The first registration makes the administrator of the instance, with its name and
/// address trimmed, and answers the user that was made: the members a profile has and no
/// others, so neither the address nor anything of the password. It signs nobody in. Who
/// comes after needs an invitation, and a name and an address that are not taken.
#[tokio::test]
async fn a_registration_answers_the_user_that_was_made() {
    let th = Setup::native().start().await;
    let response = th.client.get(ME).await;
    response.check_error(StatusCode::UNAUTHORIZED, "no session token");
    // A login where there is no user yet is told what any wrong one is.
    let unknown = json!({"email": "nobody@example.com", "password": PASSWORD});
    let response = th.client.post("/login", &unknown).await;
    response.check_error(StatusCode::UNAUTHORIZED, "incorrect login");
    assert_eq!(response.error_reason(), "invalid_credentials");

    let request = json!({"username": " newUsername ", "email": " new@example.com ",
        "password": PASSWORD, "organizationName": ORG_NAME});
    let response = th.anonymous().post("/register", &request).await;
    response.check_created();
    let made = response.value();
    assert_eq!(response.set_cookies(), Vec::<&str>::new(), "no session");
    let store = th.app.store();
    let stored = store.get_user_by_username("newUsername").await;
    let stored = stored.expect("the name is stored trimmed");
    assert_eq!(stored.email, "new@example.com", "stored trimmed");
    let hash = stored.password_hash;
    assert!(hash.starts_with(CURRENT_HASH), "an Argon2id hash: {hash}");
    assert!(!hash.contains(PASSWORD), "and not the password itself");

    let client = th.login("newUsername", PASSWORD).await;
    let response = client.get(ME).await;
    let me: User = response.ok_json();
    assert!(
        fvoci_model::is_id(&me.id),
        "the server's identifier: {made}"
    );
    assert!(me.created_at > 0, "a creation time: {made}");
    let profile = json!({
        "id": me.id, "username": "newUsername", "displayName": "", "firstName": "",
        "lastName": "", "latinFirstName": "", "latinLastName": "", "customName": "",
        "nameShown": "name", "title": null, "credentials": [], "createdAt": me.created_at,
        "updatedAt": me.updated_at,
        // The first user of an instance administers it.
        "isAdmin": true,
    });
    assert_eq!(made, profile, "no password, no address, nothing else");
    // Told to the user themselves only: whether there is a password, never what, and their
    // own address; nothing waits to replace it, so `pendingEmail` is left out.
    let own = with(
        profile,
        &json!({"hasPassword": true, "email": "new@example.com"}),
    );
    assert_eq!(response.value(), own, "what the user reads of themselves");
    // Unknown query parameters such as `channelID` are ignored on `/users/me`.
    let with_channel = client.get("/users/me?channelID=any-channel").await;
    assert_eq!(with_channel.value(), own, "the same answer");

    // A second time: the server has its organization, and an invitation is needed.
    let again = th.client.post("/register", &request).await;
    let message = "this server has its organization; an invitation lets you in";
    again.check_error(StatusCode::FORBIDDEN, message);
    assert_eq!(again.error_reason(), "invitation_required");
    // With an invitation, the name or the address is found to be taken.
    let link = th.member_link().await;
    for (username, email, reason, place) in [
        (
            "newUsername",
            "another@test.com",
            "username_taken",
            "/account/username",
        ),
        (
            "another",
            "new@example.com",
            "email_taken",
            "/account/email",
        ),
    ] {
        let account = json!({"username": username, "email": email, "password": "Pa$$word-2"});
        let taken = accept(&th, &link, &account).await;
        taken.check_status(StatusCode::CONFLICT);
        assert_eq!(taken.error_reason(), reason);
        assert_eq!(taken.refused_at(), place);
    }
    th.teardown().await;
}

/// The users-list routes, the lookup of one user, and the profile fields other users see.
#[tokio::test]
async fn users_list_and_profiles() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await;
    let user2 = th.client2.me().await;
    let list = format!("{ROOT_WS}/users");
    let names_of = async |ids: &[&str]| -> Vec<String> {
        let listed: Vec<User> = th.client.post(&list, &ids).await.ok_json();
        let mut names: Vec<String> = listed.into_iter().map(|user| user.username).collect();
        names.sort_unstable();
        names
    };
    let nobody: [&str; 0] = [];
    assert_eq!(names_of(&[&user1.id, &user2.id]).await, ["user1", "user2"]);
    assert_eq!(names_of(&[&user2.id]).await, ["user2"], "one was asked for");
    // An identifier of nobody finds nothing; the list is not refused.
    assert_eq!(names_of(&["nonexistent"]).await, nobody);
    // At most 200 identifiers at once: more is a bad request, as an empty list is.
    assert_eq!(names_of(&[UNKNOWN_ID; 200]).await, nobody);
    let many = "at most 200 user IDs are asked for at once";
    for (ids, message) in [(0, "User IDs are empty"), (201, many)] {
        let response = th.client.post(&list, &vec![UNKNOWN_ID; ids]).await;
        response.check_error(StatusCode::BAD_REQUEST, message);
    }

    let all: Vec<User> = th.client.get(&list).await.ok_json();
    assert_eq!(all.len(), 2, "the workspace has both users");
    let search = format!("{list}?search=user2");
    let found: Vec<User> = th.client.get(&search).await.ok_json();
    assert_eq!(found.len(), 1, "the search narrows the list");
    assert_eq!(found[0].id, user2.id, "to the user that matches");

    // One user, oneself too; nobody is not found.
    let own: User = th
        .client
        .get(&format!("{list}/{}", user1.id))
        .await
        .ok_json();
    assert_eq!((own.id, own.username), (user1.id.clone(), user1.username));
    let response = th.client.get(&format!("{list}/nonexistid")).await;
    response.check_error(StatusCode::NOT_FOUND, "user not found");
    assert_eq!(th.app.user(&user1.id).await.expect("found").id, user1.id);
    for id in ["", "badID"] {
        assert!(th.app.user(id).await.is_err(), "no user: {id:?}");
    }
    // The members of a user on the wire, as another user sees them.
    let profile = th.client.get(&format!("{list}/{}", user2.id)).await;
    assert_eq!(
        profile.value(),
        json!({
            "id": user2.id, "username": "user2", "displayName": "", "firstName": "",
            "lastName": "", "latinFirstName": "", "latinLastName": "", "customName": "",
            "nameShown": "name", "title": null, "credentials": [],
            "createdAt": user2.created_at, "updatedAt": user2.updated_at, "isAdmin": false,
        }),
        "the profile of another user"
    );
    th.teardown().await;
}

/// The application changes a password for a session whose user is there and who knows the
/// old one, and resets the password of a user it finds.
#[tokio::test]
async fn app_password_cases() {
    let th = Setup::native().start().await.init_basic().await;
    let session = th
        .app
        .authenticator()
        .get_session(&th.client.token, fvoci_server::app::Reuse::Never)
        .await
        .expect("the first client has a session")
        .session;
    // A session of nobody, and one of a user who is not there.
    for user_id in ["", "badID", UNKNOWN_ID] {
        let user_id = user_id.to_owned();
        let of_nobody = Session {
            user_id,
            ..session.clone()
        };
        let changed = th.app.change_password(&of_nobody, "", "", None).await;
        assert!(changed.is_err(), "no user, no change: {of_nobody:?}");
    }
    let change = async |old: &str| {
        th.app
            .change_password(&session, old, "new-password", None)
            .await
    };
    assert!(change("wrongPassword").await.is_err(), "invalid password");
    change(PASSWORD).await.expect("the right old password");

    for username in ["", "badUsername"] {
        let reset = th.app.reset_user_password(username, "").await;
        assert!(reset.is_err(), "nobody to reset: {username:?}");
    }
    let reset = th.app.reset_user_password("user1", "test-password").await;
    reset.expect("a user by their name");
    th.login("user1", "test-password").await;
    th.teardown().await;
}

/// New passwords on registration, invitation acceptance, password change, and password
/// reset enforce PIPA rules (including account-identity exclusion), while existing accounts
/// with pre-PIPA hashes can still sign in and confirm their password.
#[tokio::test]
async fn pipa_rules_apply_only_to_new_passwords_and_never_lock_out_existing_logins() {
    let th = Setup::native().start().await.init_basic().await;

    // 1. Registration (and invitation acceptance) rejects identity-matching or weak passwords.
    let link = th.member_link().await;
    for bad in [
        "Pa$$word",
        "aaaa1!bc",
        "newcomer_1!",
        "newcomer_1!@sample.com",
    ] {
        let invited = accept(&th, &link, &account("newcomer_1!", bad)).await;
        check_refused_at(&invited, "/account/password", bad);
    }
    // 2. Password change rejects new passwords matching the signed-in user's identity or 4-repeats.
    for bad in ["user1@sample.com", "aaaa1!bc", "Pa$$word"] {
        let changed = change_password(&th.client, PASSWORD, bad).await;
        check_refused_at(&changed, "/newPassword", bad);
    }
    // 3. Password reset rejects identity-matching password without consuming the single-use link.
    let reset_url = th.app.password_reset_link("user1").await;
    let reset_url = reset_url.expect("reset link");
    let token = reset_url.split_once('#').expect("fragment").1;
    let nobody = th.anonymous();
    let reset = async |password: &str| {
        let request = json!({"token": token, "password": password});
        nobody.post("/password-reset/complete", &request).await
    };
    let own_address = "user1@sample.com";
    check_refused_at(&reset(own_address).await, "/password", own_address);
    // The reset link is still valid for a PIPA-compliant password.
    reset("Reset-pass-1!").await.check_no_content();
    let fresh = th.login("user1", "Reset-pass-1!").await;

    // 4. Legacy pre-PIPA hash stored on an existing account still signs in and confirms.
    let store = th.app.store();
    let user2 = store.get_user_by_username("user2").await.expect("user2");
    let legacy = hash_password("legacy").expect("hash legacy short password");
    let old = &user2.password_hash;
    let stored = store.replace_password_hash(&user2.id, old, &legacy).await;
    stored.expect("store legacy hash");
    let client = th.login("user2", "legacy").await;
    let confirm = json!({"password": "legacy"});
    let confirmed = client.post("/users/me/password/confirm", &confirm).await;
    confirmed.check_no_content();
    fresh.get(ME).await.check_ok();
    th.teardown().await;
}

/// Password changes always operate on the signed-in session's own account; paths naming
/// an arbitrary user ID do not exist, preventing one user from changing another's password.
#[tokio::test]
async fn a_password_is_changed_for_the_session_and_for_no_user_named_in_the_path() {
    let th = Setup::native().start().await.init_basic().await;
    let request = json!({"oldPassword": PASSWORD, "newPassword": "another-password"});
    for client in [&th.client, &th.client2] {
        let user_id = client.me().await.id;
        for last in ["changepassword", "password"] {
            let path = format!("/users/{user_id}/{last}");
            let response = th.client.post(&path, &request).await;
            response.check_error(StatusCode::NOT_FOUND, "route not found");
        }
    }
    // A wrong old password on one's own account is rejected with 400.
    let wrong = change_password(&th.client, "not-the-password", "another-password").await;
    wrong.check_bad_request();
    // No password changed.
    th.login("user1", PASSWORD).await;
    th.login("user2", PASSWORD).await;
    th.teardown().await;
}

/// Logging out ends the session.
#[tokio::test]
async fn logout_ends_the_session() {
    let th = Setup::native().start().await.init_basic().await;
    th.client.post_empty("/logout").await.check_no_content();
    th.client.get(ME).await.check_unauthorized();
    // The other user's session is untouched.
    th.client2.get(ME).await.check_ok();
    th.teardown().await;
}

/// The state a client keeps with the account is read and patched through the session:
/// the answer to both is an object, the value of every entry by its name. No path names
/// the user whose state it is.
#[tokio::test]
async fn client_state_is_read_and_patched_by_its_owner() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await.id;
    let user2 = th.client2.me().await.id;
    let state_of = async |client: &Client| client.get(CLIENT_STATE).await.value();
    assert_eq!(state_of(&th.client).await, json!({}), "a new user has none");

    let first = json!({"theme": "dark", "welcomePageViewed": "1"});
    let patch = json!({"updatedFields": first});
    let after = th.client.patch(CLIENT_STATE, &patch).await;
    after.check_ok();
    assert_eq!(after.value(), first, "the answer is all of the state");
    assert_eq!(state_of(&th.client).await, first, "as stored");
    let patch = json!({"deletedFields": ["theme"]});
    let after = th.client.patch(CLIENT_STATE, &patch).await.value();
    assert_eq!(after, json!({"welcomePageViewed": "1"}), "one is left");

    // Each user has their own, and nobody reads it without a session.
    assert_eq!(state_of(&th.client2).await, json!({}), "of another user");
    let nobody = th.anonymous();
    nobody.get(CLIENT_STATE).await.check_unauthorized();
    let response = nobody.patch(CLIENT_STATE, &patch).await;
    response.check_unauthorized();
    // The state is patched: the other methods are not allowed on its path.
    let response = th.client.put(CLIENT_STATE, &patch).await;
    response.check_error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");

    // The paths that name a user are no routes: not for the user's own identifier, not
    // for another user's, not for the identifier of nobody.
    let patch = json!({"updatedFields": {"theme": "light"}});
    let (not_found, no_route) = (StatusCode::NOT_FOUND, "route not found");
    for user in [user1.as_str(), user2.as_str(), "nobody"] {
        for last in ["config", "client-state"] {
            let route = format!("/users/{user}/{last}");
            let response = th.client.put(&route, &patch).await;
            response.check_error(not_found, no_route);
            let response = th.client.patch(&route, &patch).await;
            response.check_error(not_found, no_route);
        }
    }
    let response = th.client.get("/users/me/config").await;
    response.check_error(not_found, no_route);
    for client in [&th.client, &th.client2] {
        let theme = state_of(client).await.get("theme").cloned();
        assert_eq!(theme, None, "none of these stored anything");
    }
    th.teardown().await;
}

// -- settings and the bag of client state ----------------------------------------------

/// `GET /users/me/settings` answers every setting; what was never set has its default.
/// `PATCH` changes the settings it names, answers all of them, and `null` puts a setting
/// back. Settings are the account's: another session of the user reads the same.
#[tokio::test]
async fn settings_are_read_changed_and_reset() {
    let th = Setup::native().start().await.init_basic().await;
    let settings_of = async |client: &Client| client.get(SETTINGS).await.value();
    let change = async |change: &Value| {
        let response = th.client.patch(SETTINGS, change).await;
        response.check_ok();
        response.value()
    };
    let defaults = json!({
        "timeZone": "auto", "weekStart": "auto", "hourCycle": "auto",
        "theme": "auto", "cardOpen": "center", "density": "auto", "haptics": true,
        "language": "auto",
        "notifyMentions": true, "notifyAssignments": true, "notifyComments": true,
        "notifyDue": true, "notifyAutomations": true,
    });
    assert_eq!(settings_of(&th.client).await, defaults, "defaults");

    let all_set = json!({
        "timeZone": "Asia/Seoul", "weekStart": "monday", "hourCycle": "h23",
        "theme": "dark", "cardOpen": "side", "density": "compact", "haptics": false,
        "language": "ko",
        "notifyMentions": false, "notifyAssignments": false, "notifyComments": false,
        "notifyDue": false, "notifyAutomations": false,
    });
    assert_eq!(
        change(&all_set).await,
        all_set,
        "the answer is every setting"
    );
    assert_eq!(settings_of(&th.client).await, all_set, "as stored");
    let elsewhere = th.login("user1", PASSWORD).await;
    assert_eq!(settings_of(&elsewhere).await, all_set, "in another session");
    assert_eq!(settings_of(&th.client2).await, defaults, "another user's");

    // What the change does not name stays; `null` puts a setting back to its default.
    let back = json!({"theme": null, "haptics": null, "notifyComments": null, "notifyDue": null});
    let changes = json!({"cardOpen": "full", "language": "en-US"});
    let partly = change(&with(back, &changes)).await;
    let back = json!({"theme": "auto", "haptics": true, "notifyComments": true, "notifyDue": true});
    let expected = with(with(all_set, &back), &changes);
    assert_eq!(
        partly, expected,
        "four put back, two changed, the rest stay"
    );
    assert_eq!(change(&json!({})).await, partly, "a change of nothing");
    let reset = change(&json!({"language": null})).await;
    assert_eq!(reset["language"], "auto", "the browser's language again");

    let nobody = th.anonymous();
    nobody.get(SETTINGS).await.check_unauthorized();
    let response = nobody.patch(SETTINGS, &json!({"theme": "dark"})).await;
    response.check_unauthorized();
    th.teardown().await;
}

/// The settings are a closed set, and so are their values. What is no setting, and what
/// is no value of one, is refused with the member that is wrong, and changes nothing:
/// not even the valid members of the same request.
#[tokio::test]
async fn settings_refuse_what_is_no_setting_or_no_value_of_one() {
    let th = Setup::native().start().await.init_basic().await;
    let client = &th.client;
    let before = json!({"density": "comfortable"});
    let before = client.patch(SETTINGS, &before).await.value();
    for (body, field) in [
        (json!({"timeZone": "Mars/Olympus_Mons"}), "timeZone"),
        (json!({"timeZone": "asia/seoul"}), "timeZone"),
        (json!({"timeZone": ""}), "timeZone"),
        (json!({"weekStart": "tuesday"}), "weekStart"),
        (json!({"hourCycle": "h24"}), "hourCycle"),
        (json!({"theme": "sepia"}), "theme"),
        (json!({"theme": "Dark"}), "theme"),
        (json!({"cardOpen": "auto"}), "cardOpen"),
        (json!({"density": "cozy"}), "density"),
        (json!({"haptics": "true"}), "haptics"),
        (json!({"haptics": 1}), "haptics"),
        (json!({"notifyComments": "off"}), "notifyComments"),
        (json!({"notifyMentions": 0}), "notifyMentions"),
        (json!({"notifyAutomations": "off"}), "notifyAutomations"),
        (json!({"language": "Korean language"}), "language"),
        (json!({"language": ""}), "language"),
        (json!({"language": "ko_KR"}), "language"),
        (json!({"language": "Auto"}), "language"),
        (json!({"language": "en-US-US"}), "language"),
        (json!({"language": 82}), "language"),
        (json!({"theme": 3}), "theme"),
        (json!({"locale": "ko"}), "locale"),
        (json!({"timezone": "auto"}), "timezone"),
        (json!({"density": "compact", "theme": "sepia"}), "theme"),
    ] {
        let response = client.patch(SETTINGS, &body).await;
        check_refused_at(&response, &format!("/{field}"), &body.to_string());
    }
    let response = client.patch(SETTINGS, &json!({"cardOpen": "auto"})).await;
    let message = "cardOpen must be one of \"center\", \"side\", \"full\"";
    response.check_error(StatusCode::BAD_REQUEST, message);
    let response = client.patch(SETTINGS, &json!({"locale": "ko"})).await;
    let unknown = json!([{"pointer": "/locale", "reason": "unknown"}]);
    assert_eq!(response.value()["errors"], unknown);
    for body in ["[]", "null", "5", "{"] {
        let response = client.send_raw_body(Method::PATCH, SETTINGS, body).await;
        response.check_bad_request();
    }
    assert_eq!(client.get(SETTINGS).await.value(), before, "unchanged");
    // Names the time zone database keeps for compatibility are names, kept as given.
    let old_name = json!({"timeZone": "Asia/Calcutta"});
    let kept = client.patch(SETTINGS, &old_name).await.value();
    assert_eq!(kept["timeZone"], "Asia/Calcutta");
    th.teardown().await;
}

/// The bag of client state takes names and values the server does not know, within
/// bounds: the characters and length of a name, the size of a value, and how many
/// entries there are. A setting and an entry of the bag do not touch each other.
#[tokio::test]
async fn client_state_is_bounded_and_apart_from_the_settings() {
    let th = Setup::native().start().await.init_basic().await;
    let set = async |updated: Value| {
        let patch = json!({"updatedFields": updated});
        th.client.patch(CLIENT_STATE, &patch).await
    };
    let bag = json!({"theme": "of-the-client", "tour.step-1_x": "1"});
    set(bag.clone()).await.check_ok();
    let settings = th.client.get(SETTINGS).await.value();
    assert_eq!(
        settings["theme"], "auto",
        "an entry of the bag is no setting"
    );
    let dark = json!({"theme": "dark"});
    th.client.patch(SETTINGS, &dark).await.check_ok();
    let after = th.client.get(CLIENT_STATE).await.value();
    assert_eq!(after, bag, "the bag is untouched by the setting");

    for name in ["", "with space", "키", "a/b", &"n".repeat(65)] {
        let response = set(json!({name: "v"})).await;
        // The entry itself, its name written as a JSON Pointer writes it.
        let place = format!("/updatedFields/{}", name.replace('/', "~1"));
        check_refused_at(&response, &place, name);
    }
    let largest = json!({"n".repeat(64): "v".repeat(4096)});
    set(largest).await.check_ok();
    let response = set(json!({"big": "v".repeat(4097)})).await;
    let message = "the value of an entry is at most 4096 bytes";
    response.check_error(StatusCode::BAD_REQUEST, message);

    // The bag holds a hundred entries; three are there.
    let many: serde_json::Map<String, Value> = (0..97)
        .map(|index| (format!("entry-{index}"), json!("v")))
        .collect();
    set(many.into()).await.check_ok();
    let response = set(json!({"entry-97": "v"})).await;
    let message = "a user keeps at most 100 entries of client state";
    response.check_error(StatusCode::BAD_REQUEST, message);
    assert_eq!(response.value()["limit"], 100, "the limit is told");
    let kept = th.client.get(CLIENT_STATE).await.value();
    let kept = kept.as_object().map(serde_json::Map::len);
    assert_eq!(kept, Some(100), "the refused entry was not stored");
    th.teardown().await;
}

/// The workspace routes. The root workspace, the oldest of the organization, is made with
/// it once, and reading does not change it.
#[tokio::test]
async fn workspaces() {
    let th = Setup::native().start().await;
    let first = th.root_workspace().await;
    let global = "the root workspace has the global identifier";
    assert_eq!(first.id, ROOT_WORKSPACE_ID, "{global}");
    assert_eq!(first.modified_by, "", "nobody modified it");
    assert_eq!(first, th.root_workspace().await, "read a second time");

    let th = th.init_basic().await;
    let workspaces = th.client.get("/users/me/workspaces").await.value();
    let count = workspaces.as_array().map(Vec::len);
    let whose = "the two workspaces of the test server, and the user's own";
    assert_eq!(count, Some(3), "{whose}: {workspaces}");
    let oldest = &workspaces[0]["id"];
    assert_eq!(oldest, ROOT_WORKSPACE_ID, "the oldest first: {workspaces}");

    // A workspace is looked up strictly by its identifier; unknown or invalid IDs return 404.
    for no_workspace in [UNKNOWN_ID, "some-other-workspace", "0"] {
        let response = th.client.get(&format!("/w/{no_workspace}")).await;
        response.check_error(StatusCode::NOT_FOUND, "workspace not found");
    }
    let workspace = th.client.get(ROOT_WS).await.value();
    assert_eq!(workspace["id"], ROOT_WORKSPACE_ID, "{workspace}");
    let members = workspace.as_object().expect("an object").keys();
    let mut members: Vec<&str> = members.map(String::as_str).collect();
    members.sort_unstable();
    let expected = [
        "guestInvitations",
        "id",
        "modifiedBy",
        "settings",
        "title",
        "updatedAt",
    ];
    assert_eq!(members, expected, "no token of anything: {workspace}");
    // The route that renewed the signup token is gone with the token.
    let path = format!("{ROOT_WS}/signup-token");
    let response = th.client.post_empty(&path).await;
    response.check_status(StatusCode::NOT_FOUND);
    th.anonymous().get(ROOT_WS).await.check_unauthorized();
    th.teardown().await;
}

// -- password hashes and session tokens -----------------------------------------------

/// The session token is handed out once, to whoever signed in. What the server keeps is
/// its digest: nothing in the store is something a session could be opened with.
#[tokio::test]
async fn the_store_keeps_the_digest_of_a_session_token_and_not_the_token() {
    let th = Setup::native().start().await.init_basic().await;
    let token = &th.client.token;
    let digest = token_digest(token);
    let (store, now) = (th.app.store(), now_millis());
    let session = store.get_session(&digest, now, 0).await;
    let session = session.expect("stored under the digest of its token");
    assert_eq!(session.user_id, th.client.me().await.id, "the user's");
    let by_token = store.get_session(token, now, 0).await;
    assert!(by_token.is_err(), "nothing under the token: {by_token:?}");
    // And the digest is no token: presenting it does not sign anyone in.
    let thief = th.client_with_token(&digest);
    thief.get(ME).await.check_unauthorized();
    th.teardown().await;
}

// -- how long a session lasts ---------------------------------------------------------

const MINUTE: i64 = 60 * 1000;
const DAY: i64 = 24 * 60 * MINUTE;

/// The stored session of the harness's first client, whatever its age.
async fn stored_session(th: &TestServer) -> Session {
    let digest = token_digest(&th.client.token);
    let session = th.app.store().get_session(&digest, 0, i64::MIN).await;
    session.expect("the session is stored")
}

/// Moves the last use of the session of the harness's first client to `at`.
async fn use_last_at(th: &TestServer, at: i64) {
    let session = stored_session(th).await;
    let moved = th.app.store().set_session_last_used(&session.id, at).await;
    moved.expect("the last use is moved back");
}

/// A session that nobody used for the idle limit has ended, and one that was used a
/// little more recently has not. The limit is `session_idle_days`.
#[tokio::test]
async fn a_session_ends_when_it_was_not_used_for_the_idle_limit() {
    let setup = Setup::native().configure(|config| config.session_idle_days = 3);
    let th = setup.start().await.init_basic().await;
    let now = now_millis();
    use_last_at(&th, now - 3 * DAY + MINUTE).await;
    th.client.get(ME).await.check_ok();
    use_last_at(&th, now - 3 * DAY - MINUTE).await;
    th.client.get(ME).await.check_unauthorized();
    // The other client's session is its own.
    th.client2.get(ME).await.check_ok();
    th.teardown().await;
}

/// A session ends `session_max_days` after it began, however recently it was used.
#[tokio::test]
async fn a_session_ends_at_its_absolute_limit_however_much_it_is_used() {
    let setup = Setup::native().configure(|config| config.session_max_days = 7);
    let th = setup.start().await.init_basic().await;
    let session = stored_session(&th).await;
    let began = session.created_at;
    assert_eq!(session.expires_at, began + 7 * DAY, "seven days after");
    assert_eq!(session.last_used_at, began, "counts as used when it began");

    // A session that began long enough ago, used a moment ago.
    let now = now_millis();
    let old_token = new_secret();
    let old = Session {
        id: new_id(),
        user_id: session.user_id,
        created_at: now - 7 * DAY - MINUTE,
        expires_at: now - MINUTE,
        ..Session::default()
    };
    let store = th.app.store();
    let user = store.get_user_by_id(&old.user_id).await.expect("the user");
    let stored = store
        .create_session(&old, &token_digest(&old_token), &user.password_hash)
        .await
        .expect("the old session is stored");
    assert!(stored, "opened under the user's password");
    let touched = store.touch_session(&old.id, now).await;
    touched.expect("the old session was just used");
    let late = th.client_with_token(&old_token);
    late.get(ME).await.check_unauthorized();
    th.client.get(ME).await.check_ok();
    th.teardown().await;
}

/// When a session was last used is written down at most every ten minutes: requests in
/// between do not write to the database.
#[tokio::test]
async fn the_use_of_a_session_is_recorded_at_most_every_ten_minutes() {
    let th = Setup::native().start().await.init_basic().await;
    let began = stored_session(&th).await.last_used_at;
    let now = now_millis();
    for (minutes_ago, last_used) in [(0, began), (9, now - 9 * MINUTE)] {
        use_last_at(&th, last_used).await;
        th.client.get(ME).await.check_ok();
        let recorded = stored_session(&th).await.last_used_at;
        assert_eq!(recorded, last_used, "not {minutes_ago} minutes after");
    }
    use_last_at(&th, now - 11 * MINUTE).await;
    th.client.get(ME).await.check_ok();
    let recorded = stored_session(&th).await.last_used_at;
    assert!(recorded >= now, "eleven minutes after: {recorded}, {now}");
    th.teardown().await;
}

/// A password that is right, but stored with other hashing parameters than the current
/// ones, is hashed anew at login: the parameters can be raised without asking anyone to
/// set their password again.
#[tokio::test]
async fn a_login_renews_a_hash_made_with_other_parameters() {
    let th = Setup::native().start().await.init_basic().await;
    let store = th.app.store();
    let user_id = th.client.me().await.id;
    let hash_of_user = async || {
        let user = store.get_user_by_id(&user_id).await;
        user.expect("the user is stored").password_hash
    };

    // A hash as an earlier version with cheaper parameters would have stored it.
    let cheap = argon2::Params::new(8, 1, 1, None).expect("valid parameters");
    let old = hash_password_with(PASSWORD, cheap).expect("a hash");
    assert!(old.starts_with("$argon2id$v=19$m=8,t=1,p=1$"), "{old}");
    let current = hash_of_user().await;
    let planted = store.replace_password_hash(&user_id, &current, &old).await;
    assert!(planted.expect("the old hash is planted"), "planted");

    // A wrong password changes nothing.
    let mut nobody = th.anonymous();
    let wrong = nobody.login("user1@sample.com", "not the password").await;
    wrong.check_unauthorized();
    assert_eq!(hash_of_user().await, old, "a failed login renews nothing");
    // The right one signs in and leaves a current hash behind.
    th.login("user1", PASSWORD).await;
    let renewed = hash_of_user().await;
    assert!(renewed.starts_with(CURRENT_HASH), "renewed: {renewed}");
    // The session that was open stays: the password did not change.
    th.client.get(ME).await.check_ok();
    // And the password still is the password.
    th.login("user1", PASSWORD).await;
    assert_eq!(
        hash_of_user().await,
        renewed,
        "a current hash is left alone"
    );
    th.teardown().await;
}

/// A user who changes their password signs every other device out: whoever else knew
/// the old password does not stay signed in. The session the change came through stays.
#[tokio::test]
async fn changing_the_password_ends_the_other_sessions_of_the_user() {
    let th = Setup::native().start().await.init_basic().await;
    let here = &th.client;
    let phone = th.login("user1", PASSWORD).await;
    let tablet = th.login("user1", PASSWORD).await;
    let new = "another password";
    // A refused change ends nothing.
    let refused = change_password(here, "not the password", new).await;
    refused.check_bad_request();
    for client in [here, &phone, &tablet] {
        client.get(ME).await.check_ok();
    }
    let changed = change_password(here, PASSWORD, new).await;
    changed.check_no_content();

    // The session the change came through goes on, under a new token.
    let new_token = changed.session_cookie().expect("a new cookie");
    assert_ne!(new_token, here.token, "a new token");
    th.client_with_token(&new_token).get(ME).await.check_ok();
    for (client, whose) in [(here, "old token"), (&phone, "phone"), (&tablet, "tablet")] {
        let response = client.get(ME).await;
        let status = response.status;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "the {whose}'s session");
        response.check_unauthorized();
    }
    // The other user is not signed out by it.
    th.client2.get(ME).await.check_ok();
    // The old password opens nothing any more; the new one does.
    let mut nobody = th.anonymous();
    let old = nobody.login("user1@sample.com", PASSWORD).await;
    old.check_unauthorized();
    th.login("user1", new).await;
    th.teardown().await;
}

/// A password is hashed whole, whatever its length up to the limit, and a password
/// longer than the limit is refused where it is set and wrong where it is tried.
#[tokio::test]
async fn passwords_are_bounded_by_characters_below_and_by_bytes_above() {
    let th = Setup::native().start().await.init_basic().await;
    let link = th.member_link().await;
    // Longer than the 72 bytes the previous hash looked at; every byte counts.
    let prefix = "p1-".repeat(66);
    let long = format!("{prefix}pa");
    let longest = format!("{}가a1!?", "가나다".repeat(113));
    assert_eq!((long.len(), longest.len()), (200, 1024));
    for (username, password) in [("long", &long), ("longest", &longest)] {
        let made = accept(&th, &link, &account(username, password)).await;
        made.check_ok();
        th.login(username, password).await;
    }
    let mut nobody = th.anonymous();
    let other_end = format!("{prefix}pb");
    let wrong = nobody.login("long@sample.com", &other_end).await;
    wrong.check_unauthorized();

    // The limits, where a password is set.
    let too_long = "x".repeat(1025);
    for (username, password, message) in [
        (
            "toolong",
            too_long.as_str(),
            "password must be at most 1024 bytes",
        ),
        (
            "short",
            "가나다라",
            "password must be at least 8 characters",
        ),
    ] {
        let response = accept(&th, &link, &account(username, password)).await;
        response.check_error(StatusCode::BAD_REQUEST, message);
    }
    // A password longer than the limit was never set: trying it is a wrong password
    // like any other, with the same answer.
    let response = nobody.login("long@sample.com", &"x".repeat(10_000)).await;
    response.check_error(StatusCode::UNAUTHORIZED, "incorrect login");
    assert_eq!(response.error_reason(), "invalid_credentials");
    th.teardown().await;
}

/// A user may set a display name at registration or via `patchMe`, clear it with an empty
/// name or `null`, and be found by search via display name as well as login name. At most 64
/// UTF-16 code units and no control characters.
#[tokio::test]
async fn a_user_has_a_display_name_of_their_choosing() {
    let th = Setup::native().start().await.init_basic().await;
    let link = th.member_link().await;
    let named = |username: &str, name: Value| {
        with(account(username, PASSWORD), &json!({"displayName": name}))
    };
    let jim = named("jim", json!("Jim Halpert"));
    accept(&th, &link, &jim).await.check_ok();
    let jim = th.login("jim", PASSWORD).await;
    assert_eq!(jim.me().await.display_name, "Jim Halpert");
    let rename =
        async |client: &Client, name: Value| client.patch(ME, &json!({"customName": name})).await;

    let me = th.client.me().await;
    assert_eq!(me.display_name, "", "none unless chosen");
    let michael = "Michael Scott 🎉";
    let changed: User = rename(&th.client, json!(michael)).await.ok_json();
    assert_eq!(changed.display_name, michael);
    assert_eq!(th.client.me().await.display_name, michael);

    // Found by either name, whatever the case.
    for (client, query, name) in [
        (&jim, "scott", michael),
        (&th.client, "HALPERT", "Jim Halpert"),
    ] {
        let path = format!("{ROOT_WS}/users?search={query}");
        let found: Vec<User> = client.get(&path).await.ok_json();
        let found: Vec<&str> = found
            .iter()
            .map(|user| user.display_name.as_str())
            .collect();
        assert_eq!(found, [name], "others see it");
    }

    // The limits: 64 UTF-16 code units, no control characters, no other member.
    let longest = format!("{}🎉", "가".repeat(62));
    rename(&th.client, json!(longest)).await.check_ok();
    for name in [
        json!(format!("{}🎉", "가".repeat(63))),
        json!("two\nlines"),
        json!("a\u{0}b"),
        json!("\u{200B}"),
        json!("\u{202E}evil"),
        json!("line\u{2028}break"),
        json!(1),
    ] {
        let response = rename(&th.client, name.clone()).await;
        check_refused_at(&response, "/customName", &name.to_string());
    }
    assert_eq!(th.client.me().await.display_name, longest, "unchanged");
    let pam = named("pam", json!("x".repeat(65)));
    let response = accept(&th, &link, &pam).await;
    check_refused_at(&response, "/account/displayName", "too long");
    // Left out where the account is made: none. `null` is no name, and refused.
    let dwight = account("dwight", PASSWORD);
    accept(&th, &link, &dwight).await.check_ok();
    let dwight = th.login("dwight", PASSWORD).await;
    assert_eq!(dwight.me().await.display_name, "");
    let angela = named("angela", Value::Null);
    accept(&th, &link, &angela).await.check_bad_request();

    // White space around a name goes; empty, blank or null: none.
    for (name, kept) in [
        (json!("  Jim  "), "Jim"),
        (json!(""), ""),
        (json!("   "), ""),
        (Value::Null, ""),
    ] {
        rename(&jim, json!("Jim Halpert")).await.check_ok();
        let user: User = rename(&jim, name).await.ok_json();
        assert_eq!(user.display_name, kept);
    }
    th.teardown().await;
}

/// Usernames containing `@`, ASCII/Unicode control characters, or more than 64 characters
/// are refused on invitation acceptance too, so a username can never shadow another user's
/// email login.
#[tokio::test]
async fn username_rejects_at_sign_control_characters_and_overlong_names() {
    let th = Setup::native().start().await.init_basic().await;
    let link = th.member_link().await;
    let named = |username: &str| json!({"username": username, "email": "other@example.com", "password": PASSWORD});
    for (username, reason) in [
        ("user1@sample.com", "invalid_characters"),
        ("bob@corp.org", "invalid_characters"),
        ("bob\0null", "invalid_characters"),
        ("bob\nline", "invalid_characters"),
        ("\nalice\u{0085}", "invalid_characters"),
        ("\u{200B}spoof", "invalid_characters"),
        (&"x".repeat(65), "too_long"),
    ] {
        let response = accept(&th, &link, &named(username)).await;
        check_refused_at(&response, "/account/username", username);
        let error = &response.value()["errors"][0];
        assert_eq!(error["reason"], reason, "{username:?}: {error}");
    }
    // Boundary 64-character username without `@` or control chars succeeds.
    let longest = named(&"u".repeat(64));
    accept(&th, &link, &longest).await.check_ok();
    // The first user's email login stays theirs: no handle looks like an address.
    let signed_in = th.login("user1@sample.com", PASSWORD).await;
    assert_eq!(signed_in.me().await.username, "user1");
    th.teardown().await;
}
