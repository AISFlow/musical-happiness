//! An organization's deletion and passkey policy asked about one the asker does not
//! administer: by an administrator of another organization, by a guest of its workspace,
//! about one that waits to be deleted and requires passkeys. Each is answered as about
//! an organization that is not there, and nothing of it changes.

use fvoci_model::{UserWorkspace, WorkspaceRole};
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::answer;
use super::common::{ApiResponse, Client, PASSWORD, Setup, TestServer, UNKNOWN_ID};

/// The session of `client` stepped up with the account's password, under its new cookie.
async fn stepped_up(ts: &TestServer, client: &Client) -> Client {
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

/// What `client` is answered by every operation of an organization's deletion and
/// passkey policy about `org_id`.
async fn asked_about(client: &Client, org_id: &str) -> Vec<(StatusCode, Value)> {
    let responses: [ApiResponse; 6] = [
        client.get(&format!("/org/{org_id}/deletion")).await,
        client
            .post(
                &format!("/org/{org_id}/deletion"),
                &json!({"organizationName": "Beta Corp"}),
            )
            .await,
        client.get(&format!("/org/{org_id}/passkey-policy")).await,
        client
            .put(
                &format!("/org/{org_id}/passkey-policy"),
                &json!({"required": false}),
            )
            .await,
        client
            .delete(&format!("/users/me/organization-deletions/{org_id}"))
            .await,
        client
            .post(
                &format!("/operator/organizations/{org_id}/purge"),
                &json!({"reason": "boundary"}),
            )
            .await,
    ];
    responses.iter().map(answer).collect()
}

/// Another organization's administrator, and a guest of its workspace who is no member
/// of it, are answered about it as about no organization: while it is in use, and while
/// it waits to be deleted and requires passkeys, when taking the asking back is not told
/// apart by the step-up it would ask. The organization stays as it was.
#[tokio::test]
async fn an_organizations_deletion_is_nobody_elses_to_ask() {
    let ts = Setup::native()
        .configure(super::open)
        .start()
        .await
        .init_basic()
        .await;
    let beta: UserWorkspace = ts
        .client2
        .post("/org", &json!({"name": "Beta Corp"}))
        .await
        .created_json();
    let guest = ts.add_user("deletion-guest").await;
    let guest_id = guest.me().await.id;
    ts.app
        .scoped(fvoci_store::Tenant::org(&beta.org_id).expect("an organization"))
        .store()
        .add_workspace_member(&beta.id, &guest_id, WorkspaceRole::Member)
        .await
        .expect("a guest of the workspace");

    let other_admin = stepped_up(&ts, &ts.client).await;
    let guest = stepped_up(&ts, &guest).await;
    for client in [&other_admin, &guest] {
        let unknown = asked_about(client, UNKNOWN_ID).await;
        assert_eq!(&unknown[0].0, &StatusCode::NOT_FOUND);
        assert_eq!(asked_about(client, &beta.org_id).await, unknown, "in use");
    }

    let owner = stepped_up(&ts, &ts.client2).await;
    owner
        .post(
            &format!("/org/{}/deletion", beta.org_id),
            &json!({"organizationName": "Beta Corp"}),
        )
        .await
        .check_ok();
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET require_passkey = true WHERE id = '{}'",
            beta.org_id
        ))
        .await
        .expect("the policy is on");
    for client in [&other_admin, &guest] {
        let cancel = format!("/users/me/organization-deletions/{}", beta.org_id);
        let unknown = format!("/users/me/organization-deletions/{UNKNOWN_ID}");
        assert_eq!(
            answer(&client.delete(&cancel).await),
            answer(&client.delete(&unknown).await),
            "waiting"
        );
        let listed: Vec<Value> = client
            .get("/users/me/organization-deletions")
            .await
            .ok_json();
        assert!(listed.is_empty(), "{listed:?}");
    }
    let waiting: Vec<Value> = owner
        .get("/users/me/organization-deletions")
        .await
        .ok_json();
    assert_eq!(waiting.len(), 1, "it still waits");
    ts.teardown().await;
}
