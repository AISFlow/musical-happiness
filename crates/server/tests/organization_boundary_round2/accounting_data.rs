//! The accounting data module across the wall between organizations: on for one
//! organization, it is no route for a member of another asking of its workspace, nor for
//! its own members asking of the other's workspace, where it is off; an operator's
//! switch of one organization changes nothing of the other.

use fvoci_model::{
    OperatorSecretModules, OrgKind, OrgRole, UserWorkspace, Workspace, WorkspaceRole, new_id,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::answer;
use super::common::{Client, PASSWORD, Setup, TestServer, UNKNOWN_ID};

/// The module's routes, each with a body it takes.
const ROUTES: [(&str, &str); 5] = [
    ("GET", "status"),
    ("GET", "dictionary"),
    ("POST", "preview"),
    ("POST", "export-to-drive"),
    ("POST", "lineage"),
];

async fn send(
    client: &Client,
    workspace: &str,
    (method, route): (&str, &str),
) -> (StatusCode, Value) {
    let body = json!({ "table": "t", "obsId": "o-1" });
    let path = format!("/w/{workspace}/accounting-data/{route}");
    let response = Client::send(
        client
            .request(method.parse().expect("an HTTP method"), &path)
            .json(&body),
    )
    .await;
    answer(&response)
}

/// Every route of the module answers `client` of `workspace` as of a workspace that is
/// not there, and as a path of no route.
async fn check_hidden(client: &Client, workspace: &str, case: &str) {
    let no_route = answer(
        &client
            .get(&format!("/w/{UNKNOWN_ID}/accounting-data/no-such-route"))
            .await,
    );
    for route in ROUTES {
        let absent = send(client, UNKNOWN_ID, route).await;
        let hidden = send(client, workspace, route).await;
        assert_eq!(hidden.0, StatusCode::NOT_FOUND, "{case}: {route:?}");
        assert_eq!(hidden, absent, "{case}: {route:?}");
        assert_eq!(hidden, no_route, "{case}: {route:?}");
    }
}

async fn operator(ts: &TestServer) -> Client {
    let confirmed = ts
        .client
        .post(
            "/users/me/password/confirm",
            &json!({ "password": PASSWORD }),
        )
        .await;
    confirmed.check_no_content();
    ts.client_with_token(&confirmed.session_cookie().expect("a rotated session"))
}

async fn switch(op: &Client, org_id: &str, enabled: bool) -> OperatorSecretModules {
    op.put(
        &format!("/operator/orgs/{org_id}/secret-modules"),
        &json!({ "secretAccountingEnabled": enabled, "reason": "boundary test" }),
    )
    .await
    .ok_json()
}

#[tokio::test]
async fn the_module_of_one_organization_is_no_route_for_another() {
    let ts = Setup::native().start().await.init_basic().await;
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let first = workspaces
        .iter()
        .find(|each| each.kind == OrgKind::Shared)
        .expect("user1's organization")
        .clone();
    let user2 = ts.client2.me().await.id;
    let workspace = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let other = ts
        .app
        .store()
        .create_organization("Other", &workspace)
        .await
        .expect("another organization");
    let store = ts.app.store().for_org(&other).expect("an org ID");
    store
        .add_organization_member(&user2, OrgRole::Admin)
        .await
        .expect("user2 administers the other organization");
    store
        .add_workspace_member(&workspace.id, &user2, WorkspaceRole::Admin)
        .await
        .expect("and works in its workspace");

    let op = operator(&ts).await;
    assert!(
        switch(&op, &first.org_id, true)
            .await
            .secret_accounting_enabled
    );
    let status = send(&ts.client, &first.id, ("GET", "status")).await;
    assert_eq!(status, (StatusCode::OK, json!({ "configured": false })));
    check_hidden(&ts.client2, &first.id, "a member of another organization").await;
    check_hidden(&ts.client2, &workspace.id, "the other organization, off").await;
    let theirs: Vec<UserWorkspace> = ts.client2.get("/users/me/workspaces").await.ok_json();
    assert!(
        theirs.iter().all(|each| !each.secret_accounting_enabled),
        "the other organization's members see nothing of the first's: {theirs:?}"
    );

    assert!(switch(&op, &other, true).await.secret_accounting_enabled);
    assert!(
        !switch(&op, &first.org_id, false)
            .await
            .secret_accounting_enabled
    );
    check_hidden(
        &ts.client,
        &workspace.id,
        "no member of the other organization",
    )
    .await;
    check_hidden(&ts.client, &first.id, "the first organization, off again").await;
    let ours = send(&ts.client2, &workspace.id, ("GET", "status")).await;
    assert_eq!(ours.0, StatusCode::OK, "the other organization has it now");
    ts.teardown().await;
}
