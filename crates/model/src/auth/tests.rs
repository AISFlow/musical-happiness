//! What a request to make an account says of the policies its person was shown.

use serde_json::json;

use super::{NewAccount, RefusalReason, RegisterRequest};
use crate::compliance::POLICY_VERSION_MAX_CHARS;

/// An account of a request that says these versions, `null` for one it does not know.
fn account(terms: Option<&str>, privacy: Option<&str>) -> NewAccount {
    serde_json::from_value(json!({
        "email": "young@sample.com",
        "password": "a long password 1",
        "acceptedTermsVersion": terms,
        "acceptedPrivacyVersion": privacy,
    }))
    .expect("an account")
}

#[test]
fn the_versions_shown_reach_the_account_through_either_request() {
    let sent = json!({
        "email": "young@sample.com",
        "password": "a long password 1",
        "acceptedTermsVersion": " 2027-01 ",
        "acceptedPrivacyVersion": "",
    });
    let invited: NewAccount = serde_json::from_value(sent.clone()).expect("an account");
    let invited = invited.check().expect("a good account");
    let registering: RegisterRequest = serde_json::from_value(sent).expect("a registration");
    let registration = registering.check().expect("a good registration");
    for account in [&invited, registration.account()] {
        assert_eq!(account.accepted_terms_version(), Some("2027-01"));
        assert_eq!(account.accepted_privacy_version(), Some(""), "without one");
    }
}

/// A client from before the members were there sends none, and is sent none back.
#[test]
fn a_request_that_says_no_version_is_read_and_written_as_before() {
    let request = RegisterRequest::default();
    let written = serde_json::to_value(&request).expect("JSON");
    assert_eq!(written.get("acceptedTermsVersion"), None, "{written}");
    assert_eq!(written.get("acceptedPrivacyVersion"), None, "{written}");
    let read: RegisterRequest = serde_json::from_value(written).expect("a registration");
    assert_eq!(read, request);
    let checked = account(None, None).check().expect("a good account");
    assert_eq!(checked.accepted_terms_version(), None);
    assert_eq!(checked.accepted_privacy_version(), None);
}

#[test]
fn a_version_no_policy_can_have_is_refused_at_its_member() {
    let longest = "가".repeat(POLICY_VERSION_MAX_CHARS);
    assert!(account(Some(&longest), Some(&longest)).check().is_ok());
    let long = format!("{longest}나");
    let refused = account(Some(&long), Some("v\u{0}1"))
        .check()
        .expect_err("neither is a version");
    let said: Vec<(&str, RefusalReason)> = refused
        .iter()
        .map(|refusal| (refusal.pointer.as_str(), refusal.reason))
        .collect();
    assert_eq!(
        said,
        [
            ("/acceptedTermsVersion", RefusalReason::TooLong),
            ("/acceptedPrivacyVersion", RefusalReason::InvalidCharacters),
        ]
    );
}
