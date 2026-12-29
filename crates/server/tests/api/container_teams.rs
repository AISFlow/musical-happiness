//! Team grants reach the board and its discovery paths, and disappear at the source.

use fvoci_model::{AuditAction, Container, ContainerMember, ContainerRole, ContainerVisibility};
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::boards::{board_with_admin, new_board};
use crate::common::{ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer};
use crate::references::{HIDDEN, check_as_nothing, made, named, resolved};
use crate::steps::Steps;

/// A server and its steps, which know the first user as `{owner}`.
async fn started(setup: Setup) -> (TestServer, Steps) {
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.identify("member").await;
    steps.name("owner", ts.client.me().await.id);
    (ts, steps)
}

fn a_board(visibility: ContainerVisibility) -> Container {
    new_board(ROOT_WORKSPACE_ID, visibility, "Inherited design")
}

fn a_template(visibility: ContainerVisibility) -> Container {
    Container {
        is_template: true,
        ..a_board(visibility)
    }
}

/// Stores the board, whose one administrator is `admin`: `{board}`, at `{path}`.
async fn board_of(ts: &TestServer, steps: &mut Steps, admin: &str, board: Container) {
    let board = board_with_admin(ts, board, steps.named(admin)).await;
    steps.name("path", format!("{ROOT_WS}/containers/{}", board.id));
    steps.name("board", board.id);
}

async fn private_board(ts: &TestServer, steps: &mut Steps, admin: &str) {
    board_of(ts, steps, admin, a_board(ContainerVisibility::Private)).await;
}

/// A private board of the first user, and a team of the second, `{team}`, that is an editor
/// of it by `{assigned}`.
async fn board_of_a_team(ts: &TestServer, steps: &mut Steps) {
    private_board(ts, steps, "owner").await;
    team_of(steps, "member").await;
    let asked = r#"
PUT {assigned} {"role": "editor"} => 204"#;
    steps.run(asked).await;
}

/// A team with `who` in it: `{team}`, on the board by `{assigned}`.
async fn team_of(steps: &mut Steps, who: &str) {
    let team = r#"POST {root}/teams {"name": "Of NAME"} => 200 | team=/id
PUT {root}/teams/{team}/members/{NAME} {} => 204"#;
    steps.run(&team.replace("NAME", who)).await;
    steps.name("assigned", steps.filled("{path}/teams/{team}"));
}

/// What the second user is of the board, as they read it.
async fn its_membership(steps: &Steps) -> ContainerMember {
    let members = steps.ask("member: GET {path}/members").await;
    let members: Vec<ContainerMember> = members.ok_json();
    let mut members = members.into_iter();
    let member = members.find(|member| member.user_id == steps.named("member"));
    member.expect("the team's member is among the board's")
}

#[tokio::test]
async fn team_roles_open_edit_find_and_export_a_board_then_end_when_removed() {
    let (ts, mut steps) = started(Setup::native()).await;
    private_board(&ts, &mut steps, "owner").await;
    team_of(&mut steps, "member").await;
    let asked = r#"
member: GET {path} => 404
PUT {assigned} {"role": "admin"} => 400
PUT {assigned} {"role": "editor"} => 204
member: GET {path} => 200
member: PATCH {path} {"title": "Inherited edit"} => 200
member: PUT {assigned} {"role": "viewer"} => 403"#;
    steps.run(asked).await;
    let membership = its_membership(&steps).await;
    assert!(membership.synthetic, "of the team alone");
    assert_eq!(membership.role, ContainerRole::Editor);
    assert_eq!(membership.effective_role(), ContainerRole::Editor);
    let asked = r#"
member: GET {root}/boards => 200 | some {"id": "{board}"}
member: GET {root}/boards/search?q=Inherited => 200 | some {"id": "{board}"}
member: GET {path}/archive/export => 200
DELETE {root}/teams/{team}/members/{member} => 204
member: GET {path} => 404
member: GET {path}/archive/export => 404"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn the_highest_direct_or_team_role_survives_until_its_source_ends() {
    let (ts, mut steps) = started(Setup::native()).await;
    private_board(&ts, &mut steps, "owner").await;
    let asked = r#"
POST {root}/teams {"name": "Readers"} => 200 | readers=/id
PUT {root}/teams/{readers}/members/{member} {} => 204
POST {root}/teams {"name": "Editors"} => 200 | editors=/id
PUT {root}/teams/{editors}/members/{member} {} => 204
PUT {path}/teams/{readers} {"role": "commenter"} => 204
PUT {path}/teams/{editors} {"role": "editor"} => 204
POST {path}/members {"userId": "{member}", "role": "viewer"} => 200"#;
    steps.run(asked).await;
    let (user, board) = (steps.named("member"), steps.named("board"));
    let grant = ts.app.container_grant(user, board).await;
    assert!(grant.expect("a grant").reads());
    let asked = r#"
member: PATCH {path} {"title": "Can edit"} => 200
DELETE {root}/teams/{editors} => 204
member: PATCH {path} {"title": "Cannot edit"} => 403"#;
    steps.run(asked).await;
    let membership = its_membership(&steps).await;
    let role = membership.role;
    assert_eq!(role, ContainerRole::Viewer, "direct role stays separate");
    assert_eq!(membership.effective_role(), ContainerRole::Commenter);
    let asked = r"
DELETE {path}/teams/{readers} => 204
member: GET {path} => 200
DELETE {path}/members/{member} => 204
member: GET {path} => 404";
    steps.run(asked).await;
    ts.teardown().await;
}

/// Who the workspace's record says was added to the board by `action`, with who did it.
async fn recorded(ts: &TestServer, steps: &Steps, action: AuditAction) -> Vec<(String, String)> {
    let records = ts.app.store().get_audit_log(ROOT_WORKSPACE_ID).await;
    let mut records = records.expect("the record");
    records.retain(|record| record.target_id == steps.named("board") && record.action == action);
    let who = records.into_iter().map(|record| {
        let actor = record.actor.person_id().map(str::to_owned);
        (actor.unwrap_or_default(), record.subject_id)
    });
    who.collect()
}

#[tokio::test]
async fn a_manager_cannot_gain_reading_through_a_team_without_a_record() {
    let (ts, mut steps) = started(Setup::native()).await;
    private_board(&ts, &mut steps, "member").await;
    steps.name("colleague", ts.stranger().await);
    team_of(&mut steps, "colleague").await;
    let asked = r#"
PUT {assigned} {"role": "viewer"} => 204
PUT {assigned} {"role": "viewer"} => 204"#;
    steps.run(asked).await;
    let by_the_manager = (
        steps.named("owner").to_owned(),
        steps.named("colleague").to_owned(),
    );
    assert_eq!(
        recorded(&ts, &steps, AuditAction::AddedToContainer).await,
        [by_the_manager],
        "an idempotent assignment records the new access once"
    );
    team_of(&mut steps, "owner").await;
    steps
        .run(r#"PUT {assigned} {"role": "viewer"} => 204"#)
        .await;
    let own = AuditAction::SelfAddedToContainer;
    assert_eq!(recorded(&ts, &steps, own).await.len(), 1);
    steps
        .run("DELETE {root}/teams/{team}/members/{owner} => 204")
        .await;
    let (manager, board) = (steps.named("owner"), steps.named("board"));
    let grant = ts.app.container_grant(manager, board).await;
    assert!(grant.expect("a grant").manages_only());
    steps
        .run("PUT {root}/teams/{team}/members/{owner} {} => 204")
        .await;
    assert_eq!(recorded(&ts, &steps, own).await.len(), 2);
    ts.teardown().await;
}

#[tokio::test]
async fn losing_the_last_team_role_ends_subscriptions_and_live_board_messages() {
    let (ts, mut steps) = started(Setup::native()).await;
    board_of_a_team(&ts, &mut steps).await;
    let asked = r#"
POST {root}/boards/{board}/cards {"title": "Heard of"} => 201 | card=/id
member: POST {root}/subscriptions {"blockType": "card", "blockId": "{card}", "userId": "{member}"} => 201"#;
    steps.run(asked).await;
    let user = steps.named("member").to_owned();
    let mut socket = WorkspaceSocket::subscribe(&ts, &ts.client2, ROOT_WORKSPACE_ID, &user).await;
    steps.run(r#"PATCH {path} {"title": "Heard"} => 200"#).await;
    let title = "/container/title";
    socket.expect("containerChanged", title, "Heard").await;
    steps
        .run("DELETE {root}/teams/{team}/members/{member} => 204")
        .await;
    let removed = "containerMemberRemoved";
    socket.expect(removed, "/member/userId", &user).await;
    socket.drain().await;
    steps
        .run(r#"PATCH {path} {"title": "Not heard"} => 200"#)
        .await;
    assert!(
        socket.drain().await.is_empty(),
        "a workspace subscription no longer receives this board"
    );
    // The stored card subscriptions are gone too.
    steps
        .run("member: GET {root}/subscriptions/{member} => 200 | is []")
        .await;
    ts.teardown().await;
}

#[tokio::test]
async fn workspace_demotion_or_departure_revokes_team_access_without_restoring_it() {
    for ends in [
        "DELETE {root}/members/{member} => 204",
        r#"PUT {root}/members/{member} {"role": "guest"} => 200"#,
    ] {
        let (ts, mut steps) = started(Setup::native()).await;
        board_of_a_team(&ts, &mut steps).await;
        steps.run(ends).await;
        steps.name_redacted("link", ts.member_link().await);
        let asked = r#"
member: GET {path} => 404
member: GET {path}/teams => 404
member: POST /invitations/accept {"token": "{link}"} => 200
member: GET {path} => 404"#;
        steps.run(asked).await;
        ts.teardown().await;
    }
}

#[tokio::test]
async fn a_private_template_is_listed_while_a_team_role_grants_it() {
    let (ts, mut steps) = started(Setup::native()).await;
    let template = a_template(ContainerVisibility::Private);
    board_of(&ts, &mut steps, "member", template).await;
    team_of(&mut steps, "member").await;
    let asked = r#"
# The ordinary workspace member administers the board and can assign a team, gives the direct
# admin role to the manager, and loses their own.
member: PUT {assigned} {"role": "editor"} => 204
member: POST {path}/members {"userId": "{owner}", "role": "admin"} => 200
DELETE {path}/members/{member} => 204
member: GET {root}/templates => 200 | some {"id": "{board}"}
DELETE {assigned} => 204
member: GET {root}/templates => 200 | no {"id": "{board}"}"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn a_template_turned_private_or_open_says_nothing_of_its_team_readers() {
    let (ts, mut steps) = started(Setup::native()).await;
    let template = a_template(ContainerVisibility::Open);
    board_of(&ts, &mut steps, "owner", template).await;
    team_of(&mut steps, "member").await;
    steps
        .run(r#"PUT {assigned} {"role": "editor"} => 204"#)
        .await;
    let outsider = ts.stranger().await;
    let owner = steps.named("owner").to_owned();
    let mut socket = WorkspaceSocket::subscribe(&ts, &ts.client, ROOT_WORKSPACE_ID, &owner).await;
    let about = |messages: &[Value], action: &str, who: &str| {
        let is = |message: &&Value| {
            message["type"] == json!(action) && message["member"]["userId"] == json!(who)
        };
        messages.iter().filter(is).count()
    };
    for (kind, action) in [
        ("private", "containerMemberRemoved"),
        ("open", "containerMemberChanged"),
    ] {
        steps.name("kind", kind);
        steps
            .run(r#"PATCH {path} {"visibility": "{kind}"} => 200"#)
            .await;
        let (template, user) = (steps.named("board"), steps.named("member"));
        let id = "/container/id";
        socket.expect("containerChanged", id, template).await;
        let messages = socket.drain().await;
        // Who reads it only as a template hears of it; a team editor keeps their role.
        let told = [&outsider, user].map(|who| about(&messages, action, who));
        assert_eq!(told, [1, 0], "when it becomes {kind}: {messages:?}");
    }
    ts.teardown().await;
}

/// A board a person reads through a team is listed to them as their own boards are, and
/// not to a password session once its organization takes only sessions made through
/// its provider: the list answers that the session does not open the organization.
#[tokio::test]
async fn a_board_of_a_team_is_listed_only_to_a_session_its_organization_takes() {
    use crate::fake_oidc::FakeProvider;
    use crate::oidc::{org_of, set_provider, with_key_and_private_addresses};
    use crate::sso::{Passwords, admin_through_provider, check_sso_required, require_sso};

    let fake = FakeProvider::start().await;
    let setup = Setup::local_mode()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(with_key_and_private_addresses);
    let (ts, mut steps) = started(setup).await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    private_board(&ts, &mut steps, "owner").await;
    team_of(&mut steps, "member").await;
    let asked = r#"
PUT {assigned} {"role": "viewer"} => 204
member: GET {root}/boards => 200 | some {"id": "{board}"}"#;
    steps.run(asked).await;
    let admin = admin_through_provider(&ts, &fake, &org_id).await;
    let required = require_sso(&admin, &org_id, &fake, Passwords::Refused).await;
    required.check_ok();
    check_sso_required(&steps.ask("member: GET {root}/boards").await, &org_id);
    ts.teardown().await;
    fake.stop();
}

/// What a reference names is told to whoever holds a role through a team as to one who
/// holds it by name, and no longer once the team is taken off the board.
#[tokio::test]
async fn a_team_role_is_told_what_references_name_until_it_is_taken_off() {
    let (ts, mut steps) = started(Setup::native()).await;
    let own = made(&ts.client2, ROOT_WS, "private", "own").await;
    let private = made(&ts.client, ROOT_WS, "private", HIDDEN).await;
    steps.name("path", format!("{ROOT_WS}/containers/{}", private.board));
    team_of(&mut steps, "member").await;

    let (member, both) = (&ts.client2, private.both());
    check_as_nothing(member, ROOT_WS, &both, &own.card, "no role").await;
    steps
        .run(r#"PUT {assigned} {"role": "viewer"} => 204"#)
        .await;
    assert_eq!(
        named(&resolved(member, ROOT_WS, &both).await),
        [private.card.as_str()],
        "the team is on the board and not on the wiki"
    );
    steps.run("DELETE {assigned} => 204").await;
    check_as_nothing(member, ROOT_WS, &both, &own.card, "taken off").await;
    ts.teardown().await;
}

#[tokio::test]
async fn team_members_record_course_progress_and_appear_in_summary() {
    let (ts, mut steps) = started(Setup::native()).await;
    let asked = r#"
POST {root}/courses {"visibility": "private", "title": "Team Course"} => 201 | course=/id
POST {root}/courses/{course}/units {"title": "U1"} => 201 | unit=/id"#;
    steps.run(asked).await;
    steps.name("path", steps.filled("{root}/containers/{course}"));
    team_of(&mut steps, "member").await;
    let asked = r#"
PUT {assigned} {"role": "viewer"} => 204
member: PUT {root}/courses/{course}/units/{unit}/progress {"completed": true} => 200
GET {root}/courses/{course}/progress/summary => 200 | /totalUnits is 1 | /members len 2
  | /members some {"userId": "{member}", "completedUnits": 1} | /members some {"userId": "{owner}", "completedUnits": 0}
# Holding both a direct role and an inherited team role must not duplicate the member.
POST {path}/members {"userId": "{member}", "role": "viewer"} => 200
GET {root}/courses/{course}/progress/summary => 200 | /members len 2
  | /members some {"userId": "{member}", "completedUnits": 1}
DELETE {path}/members/{member} => 204
DELETE {assigned} => 204
member: GET {root}/courses/{course}/progress => 404
GET {root}/courses/{course}/progress/summary => 200 | /members len 1 | /members/0/userId is "{owner}""#;
    steps.run(asked).await;
    ts.teardown().await;
}
