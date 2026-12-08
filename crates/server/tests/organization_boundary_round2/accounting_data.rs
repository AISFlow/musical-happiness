//! The accounting data module across the wall between organizations: on for one
//! organization, it is no route for a member of another asking of its workspace, nor for
//! its own members asking of the other's workspace, where it is off; an operator's
//! switch of one organization changes nothing of the other. It is no route in an own
//! space, nor to one without a session: `own_space`'s sweeps of 401 leave it out.

use fvoci_model::accounting_data::OperatorSecretModules;
use fvoci_model::{OrgKind, OrgRole, UserWorkspace, Workspace, WorkspaceRole, new_id};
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

/// The operator's switch of `org_id`'s accounting data module to `wanted`.
async fn switch(op: &Client, org_id: &str, wanted: Switch) -> OperatorSecretModules {
    let enabled = matches!(wanted, Switch::On);
    op.put(
        &format!("/operator/orgs/{org_id}/secret-modules"),
        &json!({ "secretAccountingEnabled": enabled, "reason": "boundary test" }),
    )
    .await
    .ok_json()
}

/// Which way the operator switches a module.
#[derive(Debug, Clone, Copy)]
enum Switch {
    On,
    Off,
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

    // The step-up renews user1's cookie: `op` is user1's one session from here on.
    let op = operator(&ts).await;
    assert!(
        switch(&op, &first.org_id, Switch::On)
            .await
            .secret_accounting_enabled
    );
    let status = send(&op, &first.id, ("GET", "status")).await;
    assert_eq!(status, (StatusCode::OK, json!({ "configured": false })));
    // user2 works in both organizations (everybody is in the first's root workspace):
    // the other's workspace, off, is no route to them, and the first's switch shows on
    // the first's workspaces alone.
    check_hidden(&ts.client2, &workspace.id, "the other organization, off").await;
    let theirs: Vec<UserWorkspace> = ts.client2.get("/users/me/workspaces").await.ok_json();
    assert!(
        theirs
            .iter()
            .all(|each| each.secret_accounting_enabled == (each.org_id == first.org_id)),
        "the switch shows on the first organization's workspaces alone: {theirs:?}"
    );

    assert!(
        switch(&op, &other, Switch::On)
            .await
            .secret_accounting_enabled
    );
    assert!(
        !switch(&op, &first.org_id, Switch::Off)
            .await
            .secret_accounting_enabled
    );
    check_hidden(&op, &workspace.id, "no member of the other organization").await;
    check_hidden(&op, &first.id, "the first organization, off again").await;
    let ours = send(&ts.client2, &workspace.id, ("GET", "status")).await;
    assert_eq!(ours.0, StatusCode::OK, "the other organization has it now");
    ts.teardown().await;
}

/// Nobody reaches the module in an account's own space, where it is never on, though
/// the organization they work in has it: not the owner, not another, not one without
/// a session; nor reaches it without a session where it is on.
#[tokio::test]
async fn the_module_is_no_route_in_an_own_space_nor_without_a_session() {
    let ts = Setup::native().start().await.init_basic().await;
    let theirs: Vec<UserWorkspace> = ts.client2.get("/users/me/workspaces").await.ok_json();
    let own = theirs
        .iter()
        .find(|each| each.kind == OrgKind::Personal)
        .expect("user2's own space");
    let shared = theirs
        .iter()
        .find(|each| each.kind == OrgKind::Shared)
        .expect("the root workspace user2 works in");
    let op = operator(&ts).await;
    assert!(
        switch(&op, &shared.org_id, Switch::On)
            .await
            .secret_accounting_enabled
    );
    let status = send(&ts.client2, &shared.id, ("GET", "status")).await;
    assert_eq!(status.0, StatusCode::OK, "on where user2 works");
    let anonymous = ts.anonymous();
    for (client, case) in [
        (&ts.client2, "the owner, in their own space"),
        (&op, "another, in user2's own space"),
        (&anonymous, "no session, in user2's own space"),
    ] {
        check_hidden(client, &own.id, case).await;
    }
    check_hidden(&anonymous, &shared.id, "no session, where it is on").await;
    ts.teardown().await;
}
