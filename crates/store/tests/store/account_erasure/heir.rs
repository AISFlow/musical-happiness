//! Where the boards of an erased account go: a board whose only admin it was passes to
//! an administrator of its workspace, and the account goes from every workspace, one in
//! the trash too.

use fvoci_model::{AuditAction, AuditRecordActor, ContainerRole, WorkspaceRole};
use fvoci_store::testing::time_sql;
use fvoci_store::{AuditPlace, Erasing};

use super::{EVERY, NOBODY, T0, WAIT, ask_to_go, board_of, count, erase, founder};
use crate::calls::{read, run};
use crate::common::{self, TestStore};
use crate::rows::{member, save_members, users};

/// Where a leaver is in the test's organization, and who is there with them.
struct Places {
    leaver: String,
    /// The administrator of the default workspace who has been one longest on their
    /// own account, and one who has been one for less long.
    heir: String,
    younger: String,
    /// Boards of the default workspace the leaver is the admin of: alone, and with
    /// `younger`.
    passes: String,
    shared: String,
    /// A board of `alone`, a workspace the leaver administers alone.
    orphan: String,
    alone: String,
    /// A workspace in the trash, with a board of the leaver's in the trash too.
    trashed: String,
}

async fn places_of_a_leaver(test: &TestStore, founder: &str) -> Places {
    let [leaver, heir, younger] = users(test, ["leaver", "heir", "younger"]).await;
    // The default workspace: the founder joined it as the organization's
    // administrator, which makes them no heir; two administrators on their own account.
    let (ten, twenty) = (time_sql(10), time_sql(20));
    for (whose, change) in [
        (founder, "via_org_admin = true".to_owned()),
        (&heir, format!("role = 'admin', created_at = {ten}")),
        (&younger, format!("role = 'admin', created_at = {twenty}")),
    ] {
        let set = format!("UPDATE workspace_members SET {change} WHERE user_id = '{whose}'");
        run(test, set).await;
    }
    let (passes, _) = board_of(test, &test.workspace_id, &leaver).await;
    let (shared, _) = board_of(test, &test.workspace_id, &leaver).await;
    save_members(test, &[member(&shared, &younger, ContainerRole::Admin)]).await;
    // A second workspace, of the leaver alone, and a third in the trash.
    let alone = common::workspace(test).await;
    let trashed = common::workspace(test).await;
    for workspace_id in [&alone, &trashed] {
        let let_in = test.add_workspace_member(workspace_id, &leaver, WorkspaceRole::Admin);
        let_in.await.expect("let in");
    }
    let (orphan, _) = board_of(test, &alone, &leaver).await;
    let (in_the_trash, _) = board_of(test, &trashed, &leaver).await;
    let deleted = test.delete_container(&in_the_trash, &leaver).await;
    deleted.expect("to the trash");
    let at = time_sql(T0);
    let trash = format!("UPDATE workspaces SET deleted_at = {at} WHERE id = '{trashed}'");
    run(test, trash).await;
    Places {
        leaver,
        heir,
        younger,
        passes,
        shared,
        orphan,
        alone,
        trashed,
    }
}

/// A board whose only admin is erased passes to the administrator of its workspace who
/// has been one longest on their own account, and that is recorded as the server's; a
/// board of a workspace without one is left for whoever administers it next. The
/// account goes from a workspace in the trash too, and from what its boards in the
/// trash would come back with.
#[tokio::test]
async fn a_board_whose_only_admin_is_erased_passes_to_an_administrator_of_its_workspace() {
    let test = common::setup().await;
    let founder = founder(&test).await;
    let places = places_of_a_leaver(&test, &founder).await;
    let (leaver, heir) = (&places.leaver, &places.heir);
    ask_to_go(&test, leaver).await;
    let erased = erase(&test, leaver, Erasing::AfterTheWait, T0 + WAIT).await;

    let handed = erased.iter().flat_map(|from| &from.handed_over);
    let handed = handed.map(|passed| (&passed.container_id, &passed.heir_id));
    assert_eq!(handed.collect::<Vec<_>>(), [(&places.passes, heir)]);
    let mut left: Vec<&String> = erased.iter().flat_map(|from| &from.left).collect();
    left.sort_unstable();
    let mut workspaces = [&test.workspace_id, &places.alone, &places.trashed];
    workspaces.sort_unstable();
    assert_eq!(left, workspaces, "every one, that in the trash too");
    let admins = async |container_id: &str| {
        let admins = format!(
            "SELECT CAST(user_id AS TEXT) FROM container_members \
             WHERE container_id = '{container_id}' AND role = 'admin' ORDER BY 1"
        );
        read(&test, admins).await
    };
    assert_eq!(admins(&places.passes).await, [&**heir]);
    let kept = admins(&places.shared).await;
    assert_eq!(kept, [&*places.younger], "an admin it had stays its admin");
    assert_eq!(admins(&places.orphan).await, NOBODY, "nobody to pass to");
    let recorded = test.audit_records(AuditPlace::Workspace(&test.workspace_id), EVERY);
    let mut passing = recorded.await.expect("read");
    passing.retain(|record| record.target_id == places.passes);
    let passing = passing.first().expect("the passing is recorded");
    assert_eq!(passing.action, AuditAction::AddedToContainer);
    assert_eq!(passing.actor, AuditRecordActor::Server);
    let subject = passing.subject.as_ref().map(|subject| &subject.id);
    assert_eq!(subject, Some(heir));
    let in_the_trash = format!(
        "SELECT CAST(count(*) AS TEXT) FROM deleted_containers \
         WHERE CAST(members AS TEXT) LIKE '%{leaver}%' OR CAST(places AS TEXT) LIKE '%{leaver}%'"
    );
    let in_the_trash = count(&test, &in_the_trash).await;
    assert_eq!(in_the_trash, 0, "it comes back without the account");
}
