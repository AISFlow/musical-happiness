//! One organization's wall beside another's: an account in both, and what a session that
//! opens one of them reaches of the other.

use fvoci_model::{ContainerVisibility, new_id};

use super::{
    ADMIN_SUBJECT, Passwords, boards, check_refused, check_sso_required, listed, require_sso,
    through_provider, tie,
};
use crate::common::{ROOT_WORKSPACE_ID, TestServer, container_path};
use crate::fake_oidc::{CLIENT_ID, CLIENT_SECRET, FakeProvider};
use crate::oidc::{org_of, server_for, set_provider};

/// The two organizations of [`two_organizations`], and `user1` in both.
pub(crate) struct Two {
    pub(crate) ts: TestServer,
    pub(crate) ours: String,
    pub(crate) theirs: String,
    pub(crate) their_workspace: String,
}

/// A server with a second organization, which `user1` administers too, both with the
/// fake provider as theirs.
pub(crate) async fn two_organizations(fake: &FakeProvider) -> Two {
    use fvoci_model::{OrgRole, Workspace, WorkspaceRole};
    use fvoci_server::app::secret_context;
    use fvoci_store::StoredProvider;

    let ts = server_for(fake).await;
    let ours = org_of(&ts).await;
    set_provider(&ts, &ours, fake).await;
    let their_workspace = new_id();
    let theirs = ts
        .app
        .store()
        .create_organization(
            "theirs",
            &Workspace {
                id: their_workspace.clone(),
                ..Workspace::default()
            },
        )
        .await
        .expect("a second organization");
    let their_store = ts.app.store().for_org(&theirs).expect("an identifier");
    let user1 = ts.client.me().await.id;
    their_store
        .add_organization_member(&user1, OrgRole::Admin)
        .await
        .expect("user1 administers theirs");
    their_store
        .add_workspace_member(&their_workspace, &user1, WorkspaceRole::Admin)
        .await
        .expect("user1 is in their workspace");
    their_store
        .put_oidc_provider(&StoredProvider {
            id: String::new(),
            org_id: theirs.clone(),
            issuer: fake.issuer.clone(),
            client_id: CLIENT_ID.to_owned(),
            sealed_client_secret: crate::oidc::secret_key().seal(
                CLIENT_SECRET,
                &secret_context(&theirs, &fake.issuer, CLIENT_ID),
            ),
            auto_join: true,
            enabled: true,
            created_at: 0,
            updated_at: 0,
            sso_required: false,
            revision: 0,
        })
        .await
        .expect("their provider");
    Two {
        ts,
        ours,
        theirs,
        their_workspace,
    }
}

/// A password opens the organization that takes one while another takes none; the
/// session of one organization's provider does not open another that takes none, also
/// where the two providers are one issuer; and who has no place in an organization is
/// told nothing of its taking no password.
#[tokio::test]
async fn one_organizations_wall_is_not_anothers() {
    let fake = FakeProvider::start().await;
    let two = two_organizations(&fake).await;
    let (ts, ours, theirs) = (&two.ts, &two.ours, &two.theirs);
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let (our_boards, by_id) = (boards(), container_path(&board));
    let their_boards = format!("/w/{}/boards", two.their_workspace);
    tie(ts, &ts.client, &fake, ADMIN_SUBJECT).await;
    let through_ours = through_provider(ts, &fake, ours, ADMIN_SUBJECT).await;
    let through_theirs = through_provider(ts, &fake, theirs, ADMIN_SUBJECT).await;
    assert_eq!(through_ours.me().await.id, through_theirs.me().await.id);
    let required = require_sso(&through_ours, ours, &fake, Passwords::Refused).await;
    required.check_ok();

    // Ours takes no password; theirs does. The session of their provider is no session
    // of ours.
    let our_provider = format!("/org/{ours}/oidc");
    for client in [&ts.client, &through_theirs] {
        for path in [&our_boards, &by_id, &our_provider] {
            check_sso_required(&client.get(path).await, ours);
        }
        client.get(&their_boards).await.check_ok();
    }
    let their_provider = format!("/org/{theirs}/oidc");
    ts.client.get(&their_provider).await.check_ok();
    let listed = listed(&ts.client).await;
    for one in &listed {
        assert_eq!(one.sso_required, one.org_id == *ours, "{one:?}");
    }
    assert!(listed.iter().any(|one| one.org_id == *theirs));

    // The session of ours opens ours, and theirs, which takes any.
    for path in [&our_boards, &by_id, &their_boards] {
        through_ours.get(path).await.check_ok();
    }

    // Theirs takes none either, from a session of its own provider.
    let unproven = require_sso(&through_ours, theirs, &fake, Passwords::Refused).await;
    check_refused(&unproven, "sso_unproven");
    let proven = require_sso(&through_theirs, theirs, &fake, Passwords::Refused).await;
    proven.check_ok();
    for client in [&through_ours, &ts.client] {
        check_sso_required(&client.get(&their_boards).await, theirs);
    }
    through_theirs.get(&their_boards).await.check_ok();
    through_ours.get(&our_boards).await.check_ok();
    two.ts.teardown().await;
    fake.stop();
}
