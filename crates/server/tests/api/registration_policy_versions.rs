//! A registration says which version of each policy its person was shown, and is held to
//! it: where another is in force by the time it arrives, no account is made of it.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ApiResponse, PASSWORD, Setup, TestServer};
use crate::email_verification::{SIGNUP_PASSWORD, complete_elsewhere, link_token, verifying};
use crate::fake_smtp::FakeSmtp;

/// The versions a person was shown, of the terms and of the privacy policy.
type Shown<'a> = (Option<&'a str>, Option<&'a str>);

/// Puts these versions in force, as an operator does.
async fn publish(ts: &TestServer, terms: &str, privacy: &str) {
    ts.app
        .store()
        .update_instance_policies(terms, privacy, 1_800_000_000_000, None)
        .await
        .expect("the versions are stored");
}

/// The account `username` asks for, agreeing to the policies as they were `shown`.
fn agreeing(username: &str, shown: Shown<'_>) -> Value {
    let mut account = json!({
        "username": username,
        "email": format!("{username}@sample.com"),
        "password": PASSWORD,
        "acceptedTerms": true,
        "acceptedPrivacy": true,
        "confirmedAge": true,
    });
    for (member, version) in [
        ("acceptedTermsVersion", shown.0),
        ("acceptedPrivacyVersion", shown.1),
    ] {
        if let Some(version) = version {
            account[member] = json!(version);
        }
    }
    account
}

/// What `answer` refuses of the request, each with its reason.
#[track_caller]
fn refused(answer: &ApiResponse) -> Vec<(String, String)> {
    answer.check_bad_request();
    let problem = answer.check_problem();
    problem["errors"]
        .as_array()
        .expect("errors")
        .iter()
        .map(|entry| {
            let text = |member: &str| entry[member].as_str().expect("text").to_owned();
            (text("pointer"), text("reason"))
        })
        .collect()
}

fn invalid(pointer: &str) -> (String, String) {
    (pointer.to_owned(), "invalid".to_owned())
}

/// The versions the account `username` is recorded as agreeing to.
async fn recorded(ts: &TestServer, username: &str) -> (Value, Value) {
    let me: Value = ts
        .login(&format!("{username}@sample.com"), PASSWORD)
        .await
        .get("/users/me")
        .await
        .ok_json();
    (me["termsVersion"].clone(), me["privacyVersion"].clone())
}

#[tokio::test]
async fn a_registration_agrees_to_the_versions_its_person_was_shown_or_to_none() {
    let ts = Setup::native()
        .configure(|config| {
            fvoci_server::config::ORG_CREATION_OPEN.clone_into(&mut config.org_creation);
        })
        .start()
        .await
        .init_basic()
        .await;
    let register = async |account: &Value| ts.anonymous().post("/register", account).await;

    publish(&ts, "terms-1", "privacy-1").await;
    let first = agreeing("ada", (Some("terms-1"), Some("privacy-1")));
    register(&first).await.check_created();
    assert_eq!(
        recorded(&ts, "ada").await,
        (json!("terms-1"), json!("privacy-1"))
    );

    // The terms change while the form is open: the person agreed to others.
    publish(&ts, "terms-2", "privacy-1").await;
    let open = agreeing("bom", (Some("terms-1"), Some("privacy-1")));
    let answer = register(&open).await;
    assert_eq!(refused(&answer), [invalid("/acceptedTerms")]);
    // Nothing was made: the name and the address are free for the form sent again.
    let again = agreeing("bom", (Some("terms-2"), Some("privacy-1")));
    register(&again).await.check_created();
    assert_eq!(
        recorded(&ts, "bom").await,
        (json!("terms-2"), json!("privacy-1"))
    );

    publish(&ts, "terms-2", "privacy-2").await;
    for (shown, stale) in [
        (
            (Some("terms-1"), Some("privacy-1")),
            vec![invalid("/acceptedTerms"), invalid("/acceptedPrivacy")],
        ),
        ((None, Some("privacy-1")), vec![invalid("/acceptedPrivacy")]),
        // Shown before the operator gave them a version.
        (
            (Some(""), Some("")),
            vec![invalid("/acceptedTerms"), invalid("/acceptedPrivacy")],
        ),
    ] {
        let answer = register(&agreeing("cho", shown)).await;
        assert_eq!(refused(&answer), stale, "{shown:?}");
    }
    // Who does not agree at all is told that, whatever they were shown.
    let mut without = agreeing("cho", (Some("terms-1"), Some("privacy-2")));
    without["acceptedTerms"] = json!(false);
    let required = ("/acceptedTerms".to_owned(), "required".to_owned());
    assert_eq!(refused(&register(&without).await), [required]);

    // A client that does not say what it showed agrees to what is in force, as before.
    register(&agreeing("cho", (None, None)))
        .await
        .check_created();
    assert_eq!(
        recorded(&ts, "cho").await,
        (json!("terms-2"), json!("privacy-2"))
    );

    // Versions an operator took away: there is none another could be compared to.
    publish(&ts, "", "").await;
    let late = agreeing("dan", (Some("terms-2"), Some("privacy-2")));
    register(&late).await.check_created();
    // What the web app sends of policies that have pages alone.
    let unversioned = agreeing("eve", (Some(""), Some("")));
    register(&unversioned).await.check_created();
    assert_eq!(recorded(&ts, "eve").await, (json!(""), json!("")));
    ts.teardown().await;
}

/// A refusal names the members under `account`, and spends no use of the link.
#[tokio::test]
async fn an_account_made_by_an_invitation_is_held_to_the_versions_it_was_shown() {
    let ts = Setup::native().start().await.init_basic().await;
    let token = ts.member_link().await;
    publish(&ts, "terms-2", "privacy-2").await;
    let accept = async |shown: Shown<'_>| {
        let request = json!({"token": &token, "account": agreeing("eun", shown)});
        ts.anonymous().post("/invitations/accept", &request).await
    };

    let answer = accept((Some("terms-1"), Some("privacy-2"))).await;
    assert_eq!(refused(&answer), [invalid("/account/acceptedTerms")]);
    let long = "v".repeat(65);
    let answer = accept((Some("terms-2"), Some(&long))).await;
    let too_long = "/account/acceptedPrivacyVersion".to_owned();
    assert_eq!(refused(&answer), [(too_long, "too_long".to_owned())]);

    accept((Some("terms-2"), Some("privacy-2")))
        .await
        .check_ok();
    assert_eq!(
        recorded(&ts, "eun").await,
        (json!("terms-2"), json!("privacy-2"))
    );
    ts.teardown().await;
}

/// A registration that waits for its address keeps the versions it agreed to: those
/// published before its link is opened are for the person to agree to once signed in.
#[tokio::test]
async fn a_registration_that_waits_is_recorded_with_the_versions_it_agreed_to() {
    let smtp = FakeSmtp::start_on(0).await;
    let ts = verifying(&smtp).await;
    publish(&ts, "terms-2", "privacy-2").await;
    let registering = |shown: Shown<'_>| {
        let mut request = agreeing("fin", shown);
        request["password"] = json!(SIGNUP_PASSWORD);
        request["organizationName"] = json!("Fin works");
        request
    };

    let stale = registering((Some("terms-2"), Some("privacy-1")));
    let answer = ts.anonymous().post("/register", &stale).await;
    assert_eq!(refused(&answer), [invalid("/acceptedPrivacy")]);
    let shown = registering((Some("terms-2"), Some("privacy-2")));
    ts.anonymous()
        .post("/register", &shown)
        .await
        .check_status(StatusCode::ACCEPTED);

    publish(&ts, "terms-3", "privacy-3").await;
    let mails = smtp.received(1).await;
    assert_eq!(
        mails.len(),
        1,
        "the refused registration was mailed no link"
    );
    let confirmed = complete_elsewhere(&ts, &link_token(&mails[0]), SIGNUP_PASSWORD).await;
    confirmed.check_ok();
    let session = confirmed.session_cookie().expect("a session");
    let me: Value = ts
        .client_with_token(&session)
        .get("/users/me")
        .await
        .ok_json();
    assert_eq!(
        (&me["termsVersion"], &me["privacyVersion"]),
        (&json!("terms-2"), &json!("privacy-2")),
        "{me}"
    );
    ts.teardown().await;
    smtp.stop().await;
}
