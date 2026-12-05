//! The plans across the wall between organizations: an administrator reads what their
//! organization used and nothing of another's, which answers as one that is not there;
//! an account's own space has no page of what it used.

use fvoci_model::{OrgKind, OrgRole, UserWorkspace, Workspace, WorkspaceRole, new_id};
use serde_json::{Value, json};

use super::answer;
use super::common::{Setup, UNKNOWN_ID};

fn on(config: &mut fvoci_server::config::Configuration) {
    "on".clone_into(&mut config.entitlements);
}

/// The organization of the kind `kind` among the workspaces of `client`'s user.
async fn org_of_kind(client: &super::common::Client, kind: OrgKind) -> String {
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    workspaces
        .into_iter()
        .find(|each| each.kind == kind)
        .expect("a workspace of the kind")
        .org_id
}

#[tokio::test]
async fn an_admin_reads_the_usage_of_their_organization_and_of_no_other() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let first = org_of_kind(&ts.client, OrgKind::Shared).await;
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

    let theirs: Value = ts
        .client2
        .get(&format!("/org/{other}/usage"))
        .await
        .ok_json();
    assert_eq!(
        (
            &theirs["usage"]["members"],
            &theirs["usage"]["storageBytes"]
        ),
        (&json!(1), &json!(0)),
        "only the other organization's: {theirs}"
    );
    let absent = answer(&ts.client.get(&format!("/org/{UNKNOWN_ID}/usage")).await);
    let own = org_of_kind(&ts.client2, OrgKind::Personal).await;
    for (client, org_id) in [
        (&ts.client, &other),
        (&ts.client2, &first),
        (&ts.client2, &own),
    ] {
        let refused = answer(&client.get(&format!("/org/{org_id}/usage")).await);
        assert_eq!(refused, absent, "{org_id}");
    }

    ts.teardown().await;
}
