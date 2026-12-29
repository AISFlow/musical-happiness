//! Board trash and default template access do not freeze a team's membership.

use crate::boards::{board_with_admin, new_board};
use crate::common::{ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::steps::Steps;
use fvoci_model::ContainerVisibility::{Open, Private};
use fvoci_model::{
    AuditAction, Block, BlockType, Container, ContainerTeam, Subscription, Team, new_id,
};

/// A private board of the root workspace under `title`, yet to be made.
fn private(title: &str) -> Container {
    new_board(ROOT_WORKSPACE_ID, Private, title)
}

/// The steps of a server about `board`, which is at `{board}`.
fn steps_of(th: &TestServer, board: &Container) -> Steps {
    let mut steps = Steps::of(th);
    let path = format!("/w/{ROOT_WORKSPACE_ID}/containers/{}", board.id);
    steps.name("board", path);
    steps
}

/// A team made under `title`, which `{name}` names.
async fn team(steps: &mut Steps, name: &str, title: &str) -> Team {
    steps.name("title", title);
    let made = r#"POST {root}/teams {"name": "{title}"} => 200"#;
    let team: Team = steps.run(made).await.json();
    steps.name(name, &team.id);
    team
}

/// A team of `{user}` alone that edits the board, which `{name}` names.
async fn assigned_team(steps: &mut Steps, name: &str, title: &str) -> Team {
    let team = team(steps, name, title).await;
    steps.name("team", &team.id);
    let assigned = r#"
PUT {root}/teams/{team}/members/{user} {} => 204
PUT {board}/teams/{team} {"role": "editor"} => 204"#;
    steps.run(assigned).await;
    team
}

#[tokio::test]
async fn board_restore_keeps_surviving_teams_and_uses_their_current_people() {
    let th = Setup::native().start().await.init_basic().await;
    let owner = th.client.me().await.id;
    let board = board_with_admin(&th, private("Restore teams"), &owner).await;
    let mut steps = steps_of(&th, &board);
    steps.name("user", th.client2.me().await.id);
    let surviving = assigned_team(&mut steps, "surviving", "Surviving").await;
    assigned_team(&mut steps, "deleted", "Deleted").await;
    let trashed = "
member: GET {board} => 200
DELETE {board} => 204
member: GET {board} => 404
member: POST {board}/restore {} => 404
DELETE {root}/teams/{surviving}/members/{user} => 204";
    steps.run(trashed).await;
    let newcomer = th.stranger().await;
    steps.name("newcomer", &newcomer);
    let restored = "
PUT {root}/teams/{surviving}/members/{newcomer} {} => 204
DELETE {root}/teams/{deleted} => 204
POST {board}/restore {} => 200
GET {board}/teams => 200";
    let assigned: Vec<ContainerTeam> = steps.run(restored).await.json();
    assert_eq!(assigned.len(), 1, "deleted teams stay deleted");
    assert_eq!(assigned[0].team.id, surviving.id);
    assert_eq!(assigned[0].role.as_str(), "editor");
    steps.run("member: GET {board} => 404").await;
    let grant = th.app.container_grant(&newcomer, &board.id).await;
    let reads = grant.unwrap().reads();
    assert!(reads, "membership is read at restoration, not snapshotted");
    th.teardown().await;
}

#[tokio::test]
async fn team_removal_preserves_template_subscriptions_until_workspace_membership_ends() {
    for departure in [false, true] {
        let th = Setup::native().start().await.init_basic().await;
        let owner = th.client.me().await.id;
        let user = th.client2.me().await.id;
        let mut template = new_board(ROOT_WORKSPACE_ID, Open, "Open template");
        template.is_template = true;
        let board = board_with_admin(&th, template, &owner).await;
        let mut steps = steps_of(&th, &board);
        steps.name("user", &user);
        assigned_team(&mut steps, "editors", "Template editors").await;
        let mut block = Block {
            id: new_id(),
            container_id: board.id.clone(),
            block_type: BlockType::Card,
            ..Block::default()
        };
        let stored = th.app.store().insert_block(&mut block, &owner).await;
        stored.unwrap();
        steps.name("block", &block.id);
        let subscribed = r#"
member: POST {root}/subscriptions {"blockType": "card", "blockId": "{block}", "userId": "{user}"}
    => 201
DELETE {root}/teams/{editors}/members/{user} => 204
member: GET {board} => 200
member: GET {root}/subscriptions/{user} => 200"#;
        let subscriptions: Vec<Subscription> = steps.run(subscribed).await.json();
        let kept = subscriptions.len();
        assert_eq!(kept, 1, "default template viewing still permits it");
        let left = if departure {
            "
DELETE {root}/members/{user} => 204
member: GET {board} => 404
member: GET {root}/subscriptions/{user} => 404"
        } else {
            r#"
PUT {root}/members/{user} {"role": "guest"} => 200
member: GET {board} => 404
member: GET {root}/subscriptions/{user} => 200"#
        };
        steps.run(left).await;
        let store = th.app.store();
        let subscriptions = store.get_subscriptions_in_workspace(&user, ROOT_WORKSPACE_ID);
        let none = subscriptions.await.unwrap().is_empty();
        assert!(none, "the former member has no default template access");
        th.teardown().await;
    }
}

/// The board's records of people put on it: (action, actor, subject).
async fn records_of(th: &TestServer, board_id: &str) -> Vec<(&'static str, String, String)> {
    use AuditAction::{AddedToContainer, SelfAddedToContainer};
    let records = th.app.store().get_audit_log(ROOT_WORKSPACE_ID).await;
    let records = records.expect("the audit log is read").into_iter();
    let records = records.filter(|r| {
        r.target_id == board_id && matches!(r.action, SelfAddedToContainer | AddedToContainer)
    });
    let records = records.map(|r| {
        let actor = r.actor.person_id().unwrap_or_default().to_owned();
        (r.action.as_str(), actor, r.subject_id)
    });
    records.collect()
}

#[tokio::test]
async fn a_manager_who_restores_a_board_through_its_teams_puts_everyone_it_opens_to_on_the_record()
{
    let th = Setup::native().start().await.init_basic().await;
    let manager = th.client.me().await.id;
    let owner = th.client2.me().await.id;
    let colleague = th.stranger().await;
    let board = private("Restored managed");
    let board = board_with_admin(&th, board, &owner).await;
    let mut steps = steps_of(&th, &board);
    steps.name("manager", &manager);
    steps.name("colleague", &colleague);
    // The manager's team sorts first: letting the manager in must not hide the second.
    team(&mut steps, "mine", "Joined in the trash").await;
    team(&mut steps, "theirs", "Colleagues").await;
    let trashed = r#"
member: PUT {board}/teams/{mine} {"role": "viewer"} => 204
member: PUT {board}/teams/{theirs} {"role": "viewer"} => 204
member: DELETE {board} => 204
PUT {root}/teams/{mine}/members/{manager} {} => 204
PUT {root}/teams/{theirs}/members/{colleague} {} => 204"#;
    steps.run(trashed).await;
    let records = records_of(&th, &board.id).await;
    assert_eq!(records, Vec::new(), "a board in the trash opens nothing");
    let restored = "
POST {board}/restore {} => 200
GET {board} => 200";
    steps.run(restored).await;
    let mut records = records_of(&th, &board.id).await;
    records.sort();
    let own = AuditAction::SelfAddedToContainer.as_str();
    let other = AuditAction::AddedToContainer.as_str();
    let mut expected = vec![
        (own, manager.clone(), String::new()),
        (other, manager, colleague),
    ];
    expected.sort();
    assert_eq!(records, expected, "both whom the teams let in are recorded");
    th.teardown().await;
}

#[tokio::test]
async fn an_admin_of_the_board_who_restores_it_records_nobody() {
    let th = Setup::native().start().await.init_basic().await;
    let manager = th.client.me().await.id;
    let board = private("Restored by its admin");
    let board = board_with_admin(&th, board, &manager).await;
    let mut steps = steps_of(&th, &board);
    steps.name("manager", &manager);
    team(&mut steps, "team", "With the admin").await;
    let restored = r#"
PUT {root}/teams/{team}/members/{manager} {} => 204
PUT {board}/teams/{team} {"role": "viewer"} => 204
DELETE {board} => 204
POST {board}/restore {} => 200"#;
    steps.run(restored).await;
    let records = records_of(&th, &board.id).await;
    // Who reads the board as its admin again is let in by nothing new.
    assert_eq!(records, Vec::new(), "its admin again: nothing new");
    th.teardown().await;
}

#[tokio::test]
async fn giving_a_team_the_role_it_has_or_taking_one_it_lacks_changes_nobody() {
    use fvoci_model::MinimumRole::{Editor, Viewer};
    let th = Setup::native().start().await.init_basic().await;
    let manager = th.client.me().await.id;
    let user = th.client2.me().await.id;
    let board = board_with_admin(&th, private("Unchanged"), &manager).await;
    let root = ROOT_WORKSPACE_ID;
    let team = th.app.create_team(root, "Steady", &manager).await;
    let team = team.expect("the team is made");
    let joined = th.app.add_team_member(root, &team.id, &user, &manager);
    joined.await.expect("the person joins the team");
    for (role, changed, why) in [
        (None, 0, "no role to take away"),
        (Some(Editor), 1, "a role given"),
        (Some(Editor), 0, "the role it has"),
        (Some(Viewer), 1, "a role lowered"),
        (None, 1, "the role taken away"),
        (None, 0, "no role left to take away"),
    ] {
        let store = th.app.store();
        let set = store.set_container_team(root, &board.id, &team.id, role, &manager);
        let changes = set.await.expect("the role is set");
        assert_eq!(changes.len(), changed, "{why}: {changes:?}");
    }
    th.teardown().await;
}

#[tokio::test]
async fn adding_a_person_already_in_the_team_changes_nobody() {
    use fvoci_model::MinimumRole::Editor;
    let th = Setup::native().start().await.init_basic().await;
    let manager = th.client.me().await.id;
    let user = th.client2.me().await.id;
    let board = board_with_admin(&th, private("Once"), &manager).await;
    let root = ROOT_WORKSPACE_ID;
    let team = th.app.create_team(root, "Already", &manager).await;
    let team = team.expect("the team is made");
    let role = Some(Editor);
    let app = &th.app;
    let set = app.set_container_team(root, &board.id, &team.id, role, &manager);
    set.await.expect("the team has a role on the board");
    for (changed, why) in [(1, "a person joins"), (0, "the person is in it already")] {
        let store = th.app.store();
        let added = store.add_team_member(root, &team.id, &user, &manager);
        let changes = added.await.expect("the person is in the team");
        assert_eq!(changes.len(), changed, "{why}: {changes:?}");
    }
    th.teardown().await;
}
