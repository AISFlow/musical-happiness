//! Handles (`username`): an account that chooses none is given the first one made of
//! its address that nobody has, whether it is let in at once or waits for its address
//! to be confirmed; and it changes its handle (`patchMe`) to one nobody else has.

use fvoci_model::User;
use fvoci_store::SignupLookup;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ApiResponse, PASSWORD, Setup, TestServer};
use crate::email_verification::{SIGNUP_PASSWORD, complete_elsewhere, link_token, verifying};
use crate::fake_smtp::FakeSmtp;

/// Accepts the member link `token` with a new account at `email` that chose no handle.
async fn accepted(th: &TestServer, token: &str, email: &str, password: &str) -> ApiResponse {
    th.anonymous()
        .post(
            "/invitations/accept",
            &json!({"token": token, "account": {"email": email, "password": password}}),
        )
        .await
}

/// The handle of the account at `email`, as its session is told.
async fn handle_at(th: &TestServer, email: &str) -> String {
    th.login(email, PASSWORD).await.me().await.username
}

#[tokio::test]
async fn an_account_that_chooses_no_handle_is_given_the_first_free_one_of_its_address() {
    let th = Setup::native().start().await;
    let first = json!({"email": "Young@a.test", "password": PASSWORD, "organizationName": "Ours"});
    let made: User = th
        .anonymous()
        .post("/register", &first)
        .await
        .created_json();
    assert_eq!(made.username, "young");
    let link = th.member_link().await;
    for email in ["young@b.test", "young+tag@c.test"] {
        accepted(&th, &link, email, PASSWORD).await.check_ok();
    }
    assert_eq!(handle_at(&th, "young@b.test").await, "young-2");
    assert_eq!(handle_at(&th, " YOUNG+tag@c.test ").await, "young-3");

    // A handle that is chosen is the person's as chosen, and the next made one goes
    // past it; one chosen that somebody has, in any letter case, is refused.
    let chosen = json!({"username": "Young-4", "email": "four@d.test", "password": PASSWORD});
    th.anonymous()
        .post(
            "/invitations/accept",
            &json!({"token": link, "account": chosen}),
        )
        .await
        .check_ok();
    assert_eq!(handle_at(&th, "four@d.test").await, "Young-4");
    accepted(&th, &link, "young@e.test", PASSWORD)
        .await
        .check_ok();
    assert_eq!(handle_at(&th, "young@e.test").await, "young-5");
    let taken = json!({"username": "YOUNG", "email": "other@f.test", "password": PASSWORD});
    let refused = th
        .anonymous()
        .post(
            "/invitations/accept",
            &json!({"token": link, "account": taken}),
        )
        .await;
    refused.check_status(StatusCode::CONFLICT);
    assert_eq!(
        refused.error_reason(),
        "username_taken",
        "{}",
        refused.text()
    );

    // An address that is somebody's stays theirs, whatever the handle.
    let refused = accepted(&th, &link, "YOUNG@a.test", PASSWORD).await;
    refused.check_status(StatusCode::CONFLICT);
    assert_eq!(refused.error_reason(), "email_taken", "{}", refused.text());
    th.teardown().await;
}

/// Registrations that wait for their address hold the handles they are given, against
/// accounts and each other, and keep them once confirmed; an address that is taken is
/// still `email_taken`, whatever handle was made.
#[tokio::test]
async fn registrations_that_wait_for_their_address_are_given_handles_of_their_own() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = verifying(&smtp).await;
    let first = json!({
        "email": "kim@a.test", "password": SIGNUP_PASSWORD, "organizationName": "Kim works",
    });
    th.anonymous()
        .post("/register", &first)
        .await
        .check_status(StatusCode::ACCEPTED);
    let token = link_token(&smtp.received(1).await[0]);
    complete_elsewhere(&th, &token, SIGNUP_PASSWORD)
        .await
        .check_status(StatusCode::OK);
    assert_eq!(handle_held(&th, "kim").await, "kim@a.test");

    let link = th.member_link().await;
    for email in ["Kim@b.test", "kim+tag@c.test"] {
        accepted(&th, &link, email, SIGNUP_PASSWORD)
            .await
            .check_status(StatusCode::ACCEPTED);
    }
    let now = fvoci_server::auth::now_millis();
    let mut held = Vec::new();
    for email in ["Kim@b.test", "kim+tag@c.test"] {
        let waiting = th
            .app
            .store()
            .live_signup(SignupLookup::Email(email), now)
            .await
            .expect("read")
            .expect("it waits");
        held.push(waiting.username);
    }
    assert_eq!(held, ["kim-2", "kim-3"]);
    for taken in ["KIM@a.test", "kim@B.test"] {
        let refused = accepted(&th, &link, taken, SIGNUP_PASSWORD).await;
        refused.check_status(StatusCode::CONFLICT);
        assert_eq!(refused.error_reason(), "email_taken", "{taken}");
    }

    let messages = smtp.received(3).await;
    let to_b = messages
        .iter()
        .find(|message| message.recipient.eq_ignore_ascii_case("Kim@b.test"))
        .expect("the link of the second");
    complete_elsewhere(&th, &link_token(to_b), SIGNUP_PASSWORD)
        .await
        .check_status(StatusCode::OK);
    assert_eq!(handle_held(&th, "kim-2").await, "Kim@b.test");
    th.teardown().await;
    smtp.stop().await;
}

/// The address of the account that has `handle`.
async fn handle_held(th: &TestServer, handle: &str) -> String {
    th.app
        .store()
        .get_user_by_username(handle)
        .await
        .expect("an account has the handle")
        .email
}

#[tokio::test]
async fn an_account_changes_its_handle_to_one_nobody_else_has() {
    let th = Setup::native().start().await.init_basic().await;
    let change = |body: Value| {
        let client = &th.client;
        async move { client.patch("/users/me", &body).await }
    };

    let changed: User = change(json!({"username": "  Ada  "})).await.ok_json();
    assert_eq!(changed.username, "Ada");
    assert_eq!(th.client.me().await.username, "Ada");
    // The address is what signs in, whatever the handle.
    th.login("user1@sample.com", PASSWORD).await;
    let renamed: User = change(json!({"username": "ada.l", "firstName": "Ada"}))
        .await
        .ok_json();
    assert_eq!(
        (renamed.username.as_str(), renamed.name.first_name.as_str()),
        ("ada.l", "Ada")
    );

    // Another account's in any letter case, an address, or what is no handle: refused,
    // naming the member, and nothing changes.
    for (body, status, reason) in [
        (
            json!({"username": "USER2"}),
            StatusCode::CONFLICT,
            "username_taken",
        ),
        (
            json!({"username": "a@b.test"}),
            StatusCode::BAD_REQUEST,
            "invalid_characters",
        ),
        (
            json!({"username": " "}),
            StatusCode::BAD_REQUEST,
            "required",
        ),
        (
            json!({"username": "x".repeat(65)}),
            StatusCode::BAD_REQUEST,
            "too_long",
        ),
        (json!({"username": 7}), StatusCode::BAD_REQUEST, "invalid"),
        (
            json!({"username": null}),
            StatusCode::BAD_REQUEST,
            "invalid",
        ),
    ] {
        let refused = change(body.clone()).await;
        refused.check_status(status);
        assert_eq!(
            refused.refused_at(),
            "/username",
            "{body}: {}",
            refused.text()
        );
        let said = if status == StatusCode::CONFLICT {
            refused.error_reason()
        } else {
            refused.value()["errors"][0]["reason"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        assert_eq!(said, reason, "{body}: {}", refused.text());
    }
    // A handle refused with a name refuses the name too.
    let refused = change(json!({"username": "USER2", "firstName": "Grace"})).await;
    refused.check_status(StatusCode::CONFLICT);
    let me = th.client.me().await;
    assert_eq!(
        (me.username.as_str(), me.name.first_name.as_str()),
        ("ada.l", "Ada")
    );
    th.teardown().await;
}
