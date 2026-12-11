//! Positive parity for passkeys, the step-up they give, and an organization's deletion:
//! each founder makes a passkey, steps up and signs in with it, and asks to delete an
//! organization made for it, takes that back and asks again. The instance's operator
//! removes it at once, which the other founder may not; theirs goes when its wait ran
//! out, so that both founders are left as they were.

use fvoci_server::auth::webauthn::soft::SoftAuthenticator;
use serde_json::{Value, json};

use super::service::send_operator_case;
use super::{Case, PASSWORD, TestServer};

/// The relying party of the test server, whose `server_url` is the default.
const RP: &str = "localhost";
/// The origin a browser of the test server writes.
const ORIGIN: &str = "http://localhost:8000";

/// The challenge of a ceremony's options.
fn challenge(options: &Value) -> &str {
    options["challenge"].as_str().expect("a challenge")
}

pub(super) async fn exercise(case: &mut Case, server: &TestServer) {
    let confirmed = case
        .run("confirmPassword", &[], json!({"password": PASSWORD}))
        .await;
    case.client.token = confirmed.session_cookie().expect("rotated session cookie");
    case.run("getStepUp", &[], json!({})).await;
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    let options = case
        .run("startPasskeyRegistration", &[], json!({}))
        .await
        .value();
    let user_handle = options["user"]["id"].as_str().expect("a user handle");
    let registration = authenticator.register(challenge(&options), user_handle);
    // Neither is told to the other founder.
    case.identifiers
        .extend([user_handle.to_owned(), authenticator.id()]);
    let made = case
        .run(
            "registerPasskey",
            &[],
            json!({"label": format!("{} key", case.label), "credential": registration}),
        )
        .await
        .value();
    let passkey = case.remember(&made, "id");
    let at_passkey = &[("passkeyId", passkey.as_str())];
    case.present("getMyPasskeys", &[], &passkey).await;
    let renamed = json!({"label": format!("{} laptop", case.label)});
    case.run("renamePasskey", at_passkey, renamed).await;
    let options = case.run("startPasskeyStepUp", &[], json!({})).await.value();
    let assertion = json!(authenticator.assert(challenge(&options)));
    let stepped = case.run("stepUpWithPasskey", &[], assertion).await;
    case.client.token = stepped.session_cookie().expect("rotated session cookie");
    sign_in(case, &mut authenticator).await;
    deletion(case, server).await;
    case.run("removePasskey", at_passkey, json!({})).await;
}

/// Signs in with the passkey from nobody's session: the founder's own goes on after.
async fn sign_in(case: &mut Case, authenticator: &mut SoftAuthenticator) {
    let token = std::mem::take(&mut case.client.token);
    let options = case.run("startPasskeyLogin", &[], json!({})).await.value();
    let assertion = json!(authenticator.assert(challenge(&options)));
    let signed_in = case.run("loginWithPasskey", &[], assertion).await;
    assert!(signed_in.session_cookie().is_some(), "a session is made");
    case.client.token = token;
}

/// The founder starts an organization, sees its policy and what deleting it comes to,
/// asks, takes that back and asks again; then it is removed.
async fn deletion(case: &mut Case, server: &TestServer) {
    let name = format!("{} doomed", case.label);
    let started = case
        .run("createOrganization", &[], json!({"name": name}))
        .await
        .value();
    case.remember(&started, "id");
    let org_id = case.remember(&started, "orgId");
    let at_org = &[("orgId", org_id.as_str())];
    case.run("getOrgPasskeyPolicy", at_org, json!({})).await;
    case.run("putOrgPasskeyPolicy", at_org, json!({"required": false}))
        .await;
    send_operator_case(case, "operatorGetOrgOpencodeApproval", at_org, &json!({})).await;
    send_operator_case(
        case,
        "operatorSetOrgOpencodeApproval",
        at_org,
        &json!({
            "reference": "OC-2026-001",
            "approvedOn": "2026-01-01",
            "reason": "parity approval"
        }),
    )
    .await;
    send_operator_case(
        case,
        "operatorWithdrawOrgOpencodeApproval",
        at_org,
        &json!({"reason": "parity withdraw"}),
    )
    .await;
    case.run("getOrgDeletion", at_org, json!({})).await;
    let asked = json!({"organizationName": name});
    case.run("scheduleOrgDeletion", at_org, asked.clone()).await;
    case.present("getMyOrgDeletions", &[], &org_id).await;
    case.run("cancelOrgDeletion", at_org, json!({})).await;
    case.run("scheduleOrgDeletion", at_org, asked).await;
    let reason = json!({"reason": "parity purge"});
    send_operator_case(case, "operatorPurgeOrganization", at_org, &reason).await;
    if !case.instance_admin {
        server
            .app
            .store()
            .system()
            .execute_unchecked(&format!(
                "UPDATE organizations SET purge_after = now() - interval '1 minute' \
                 WHERE id = '{org_id}'"
            ))
            .await
            .expect("its wait ran out");
        server.app.purge_due_organizations().await;
    }
    let waiting = case
        .client
        .get("/users/me/organization-deletions")
        .await
        .value();
    assert_eq!(waiting, json!([]), "the organization is gone");
}
