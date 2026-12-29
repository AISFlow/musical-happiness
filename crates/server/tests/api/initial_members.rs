//! API integration tests for atomic initial `members` on `createBoard` and `createWiki` (`5d`):
//! - Happy path: private board (with `firstView` and with `scaffold`) and private wiki
//!   created with initial direct user grants and workspace team grants in one transaction.
//! - Atomic rollback: invalid UUID, unknown user, cross-workspace user, cross-organization
//!   user, cross-workspace/cross-org team, workspace guest assigned `admin`
//!   (`guest_role_limit`), duplicate user/team, and creator with non-admin role leave zero
//!   containers, views, `container_members`, or `container_teams` rows in the database.

use fvoci_model::{Container, ContainerMember, ContainerRole, INITIAL_MEMBERS_MAX, new_id};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::board_snapshot::make_guest;
use crate::boards::another_workspace;
use crate::common::{ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer};
use crate::steps::Steps;

/// The first members a board and a wiki refuse, a case to a line: its label, the status,
/// the member that is refused, and the members asked for, in the names of
/// [`seed_rollback_ids`].
const ROLLBACKS: &str = r#"
unknown uuid; 400; /members/users/1/userId; {"users": [{valid}, {"userId": "{fresh}", "role": "editor"}]}
cross-workspace user; 400; /members/users/1/userId; {"users": [{valid}, {"userId": "{other-user}", "role": "editor"}]}
cross-org user; 400; /members/users/1/userId; {"users": [{valid}, {"userId": "{foreign-user}", "role": "editor"}]}
cross-workspace team; 400; /members/teams/0/teamId; {"users": [{valid}], "teams": [{"teamId": "{other-team}", "role": "editor"}]}
cross-org team; 400; /members/teams/0/teamId; {"users": [{valid}], "teams": [{"teamId": "{foreign-team}", "role": "editor"}]}
guest as admin; 403; /members/users/1/role; {"users": [{valid}, {"userId": "{guest}", "role": "admin"}]}
duplicate user; 400; /members/users/1/userId; {"users": [{valid}, {"userId": "{valid-user}", "role": "editor"}]}
malformed user uuid; 400; /members/users/0/userId; {"users": [{"userId": "not-a-uuid", "role": "viewer"}]}
duplicate team; 400; /members/teams/1/teamId; {"teams": [{"teamId": "{other-team}", "role": "viewer"}, {"teamId": "{other-team}", "role": "editor"}]}
creator non-admin; 400; /members/users/0/role; {"users": [{"userId": "{admin}", "role": "viewer"}]}
over cap users (201); 400; /members/users; {"users": {many-users}}
over cap teams (201); 400; /members/teams; {"teams": {many-teams}}"#;

#[derive(Debug, PartialEq, Eq)]
struct DbCounts {
    containers: i64,
    blocks: i64,
    container_members: i64,
    container_teams: i64,
}

async fn count_rows(th: &TestServer) -> DbCounts {
    let scalar = async |table: &str| -> i64 {
        let query = format!("SELECT COUNT(*)::text FROM {table}");
        let counted = th.app.store().system().texts_unchecked(&query).await;
        let counted = counted.expect("count query").into_iter().next();
        counted.expect("count row").parse().expect("integer count")
    };
    DbCounts {
        containers: scalar("containers").await,
        blocks: scalar("blocks").await,
        container_members: scalar("container_members").await,
        container_teams: scalar("container_teams").await,
    }
}

#[tokio::test]
async fn create_board_and_wiki_with_initial_users_and_teams_atomically() {
    let th = Setup::native().start().await.init_basic().await;
    let admin = &th.client;
    let admin_id = admin.me().await.id;
    let editor_id = th.client2.me().await.id;
    let viewer = th.add_user("init-viewer").await;
    let viewer_id = viewer.me().await.id;
    let team_user = th.add_user("init-team-user").await;
    let team_user_id = team_user.me().await.id;
    let boosted = th.add_user("init-boosted").await;
    let boosted_id = boosted.me().await.id;
    let outsider = th.add_user("init-outsider").await;
    let mut steps = Steps::of(&th);
    steps.person("viewer", &viewer).person("team", &team_user);
    steps.person("outsider", &outsider);
    steps.name("admin", &admin_id);
    steps.name("editor", &editor_id);
    steps.name("viewer", &viewer_id);
    steps.name("team-user", &team_user_id);
    steps.name("boosted", &boosted_id);

    let team = r#"
POST {root}/teams {"name": "Reviewers"} => 200 | team=/id
PUT {root}/teams/{team}/members/{team-user} {} => 204
PUT {root}/teams/{team}/members/{boosted} {} => 204"#;
    steps.run(team).await;

    let root = ROOT_WORKSPACE_ID;
    let mut admin_ws = WorkspaceSocket::subscribe(&th, admin, root, &admin_id).await;
    let mut team_user_ws = WorkspaceSocket::subscribe(&th, &team_user, root, &team_user_id).await;

    // 1. Private board with firstView + initial users (including creator as admin and a
    //    direct viewer who also inherits commenter from the granted team) + team.
    let board = r#"POST {root}/boards {"visibility": "private", "title": "Secret Roadmap",
    "firstView": {"title": "Kanban", "viewType": "board"}, "members": {"users": [
    {"userId": "{admin}", "role": "admin"}, {"userId": "{editor}", "role": "editor"},
    {"userId": "{viewer}", "role": "viewer"}, {"userId": "{boosted}", "role": "viewer"}],
    "teams": [{"teamId": "{team}", "role": "commenter"}]}} => 201 | board=/id"#;
    let board: Container = steps.run(board).await.json();

    // 5d `announce_created` WS broadcast for `boosted` must carry `inheritedRole` and
    // `effectiveRole` matching `getMembers`.
    let (changed, who) = ("containerMemberChanged", "/member/userId");
    let boosted_ev = admin_ws.expect(changed, who, &boosted_id).await;
    assert_eq!(boosted_ev["member"]["role"], json!("viewer"));
    assert_eq!(boosted_ev["member"]["inheritedRole"], json!("commenter"));
    assert_eq!(boosted_ev["member"]["effectiveRole"], json!("commenter"));

    // Team-only members receive the new board via `announce_created` (`containerChanged`
    // and bounded direct `containerMemberChanged`) with zero per-team-user
    // `containerMemberRemoved` fan-out.
    let made = ("containerChanged", "/container/id");
    team_user_ws.expect(made.0, made.1, &board.id).await;
    team_user_ws.expect(changed, who, &admin_id).await;
    let removed = json!("containerMemberRemoved");
    for (label, rest) in [
        ("admin", admin_ws.drain().await),
        ("team_user", team_user_ws.drain().await),
    ] {
        let none = rest.iter().all(|ev| ev["type"] != removed);
        assert!(none, "{label} is told of no removal: {rest:?}");
    }

    assert_initial_board_members_and_access(&mut steps).await;
    assert_scaffolded_board_and_wiki_initial_members(&mut steps).await;

    th.teardown().await;
}

/// The board `{board}` has its first view and its first members, each let do what
/// their role lets them.
async fn assert_initial_board_members_and_access(steps: &mut Steps) {
    use ContainerRole::{Admin, Commenter, Editor, Viewer};
    // The first view is created in the same transaction.
    let members = r#"
GET {root}/boards/{board}/views => 200 | len 1 | /0/title is "Kanban"
GET {root}/containers/{board}/members => 200"#;
    let members: Vec<ContainerMember> = steps.run(members).await.json();
    let role_of = |who: &str| {
        let mut members = members.iter();
        let member = members.find(|m| m.user_id == steps.named(who));
        member.map(ContainerMember::effective_role)
    };
    assert_eq!(role_of("admin"), Some(Admin), "admin role");
    assert_eq!(role_of("editor"), Some(Editor), "editor role");
    assert_eq!(role_of("viewer"), Some(Viewer), "viewer role");
    assert_eq!(role_of("team-user"), Some(Commenter), "team user's role");

    let access = r#"
member: POST {root}/boards/{board}/cards {"title": "Editor Card"} => 201
viewer: GET {root}/containers/{board} => 200
viewer: POST {root}/boards/{board}/cards {"title": "Viewer Denied"} => 403
team: GET {root}/containers/{board}/my-permissions => 200 | /canComment is true
    | /canEdit is false
outsider: GET {root}/containers/{board} => 404"#;
    steps.run(access).await;
}

async fn assert_scaffolded_board_and_wiki_initial_members(steps: &mut Steps) {
    let scaffolded = r#"POST {root}/boards {"visibility": "private", "title": "Scaffolded Secret",
    "scaffold": true, "members": {"users": [{"userId": "{editor}", "role": "editor"}]}}
    => 201 | scaffolded=/id"#;
    let scaffolded: Container = steps.run(scaffolded).await.json();
    let properties = scaffolded.card_properties.len();
    assert_ne!(properties, 0, "scaffolded board has default properties");

    let wiki = r#"
member: GET {root}/containers/{scaffolded} => 200
POST {root}/wikis {"visibility": "private", "title": "Private Knowledge", "members": {
    "users": [{"userId": "{editor}", "role": "editor"}],
    "teams": [{"teamId": "{team}", "role": "viewer"}]}} => 201 | wiki=/id"#;
    steps.run(wiki).await.json::<Container>();
    let access = r#"
member: POST {root}/wikis/{wiki}/pages {"title": "Design Doc"} => 201
team: GET {root}/containers/{wiki} => 200
outsider: GET {root}/containers/{wiki} => 404"#;
    steps.run(access).await;
}

/// Names whom and what [`ROLLBACKS`] asks for: the first user as `{admin}`, the second
/// as `{valid-user}` and, as a viewer, `{valid}`; a guest of the workspace, a user and a
/// team of another workspace, a user and a team of another organization, a user nobody
/// knows, and one more user and team than a container starts with.
async fn seed_rollback_ids(th: &TestServer, steps: &mut Steps) {
    let admin_id = th.client.me().await.id;
    let valid_user_id = th.client2.me().await.id;
    let guest_id = th.add_user("init-guest").await.me().await.id;
    make_guest(th, &guest_id).await;

    let other_ws_user_id = th.add_user("other-ws-user").await.me().await.id;
    let other_ws_id = another_workspace(th, &admin_id).await;
    let store = th.app.store();
    let promoted = format!(
        "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{other_ws_id}' \
         AND user_id = '{admin_id}'"
    );
    let promoted = store.execute_unchecked(&promoted).await;
    promoted.expect("promote admin in other workspace");
    let member = fvoci_model::WorkspaceRole::Member;
    let joined = store.add_workspace_member(&other_ws_id, &other_ws_user_id, member);
    joined.await.expect("join other workspace");
    let removed = format!(
        "DELETE FROM workspace_members WHERE workspace_id = '{ROOT_WORKSPACE_ID}' \
         AND user_id = '{other_ws_user_id}'"
    );
    let removed = store.execute_unchecked(&removed).await;
    removed.expect("remove from root workspace");
    let other_ws_team = store.create_team(&other_ws_id, "Other Workspace Team", &admin_id);
    let other_ws_team = other_ws_team.await.expect("create team in other workspace");

    let ws = fvoci_model::Workspace {
        id: new_id(),
        ..fvoci_model::Workspace::default()
    };
    let other_org_id = store.system().create_organization("Foreign Org", &ws).await;
    let other_org_id = other_org_id.expect("foreign org");
    let foreign_store = store.system().for_org(&other_org_id);
    let foreign_store = foreign_store.expect("foreign scoped store");
    let mut foreign_user = fvoci_model::User {
        id: new_id(),
        username: "foreign_user".to_owned(),
        email: "foreign_user@sample.com".to_owned(),
        ..fvoci_model::User::default()
    };
    let created = foreign_store.create_user(&mut foreign_user).await;
    created.expect("foreign user");
    let promoted = format!(
        "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{}' AND user_id = '{}'",
        ws.id, foreign_user.id
    );
    let promoted = foreign_store.execute_unchecked(&promoted).await;
    promoted.expect("foreign ws admin");
    let foreign_team_id = foreign_store.create_team(&ws.id, "Foreign Team", &foreign_user.id);
    let foreign_team_id = foreign_team_id.await.expect("foreign team");

    let valid = json!({"userId": valid_user_id, "role": "viewer"});
    let many = |member: &str| -> Vec<Value> {
        let one = |_| json!({member: new_id(), "role": "viewer"});
        (0..=INITIAL_MEMBERS_MAX).map(one).collect()
    };
    steps.name("many-users", json!(many("userId")).to_string());
    steps.name("many-teams", json!(many("teamId")).to_string());
    steps.name("valid", valid.to_string());
    steps.name("fresh", new_id());
    steps.name("admin", admin_id);
    steps.name("valid-user", valid_user_id);
    steps.name("guest", guest_id);
    steps.name("other-user", other_ws_user_id);
    steps.name("other-team", other_ws_team);
    steps.name("foreign-user", foreign_user.id);
    steps.name("foreign-team", foreign_team_id);
}

async fn assert_board_and_wiki_rollback(
    th: &TestServer,
    label: &str,
    members: &Value,
    expected_status: StatusCode,
    expected_pointer: &str,
    before: &DbCounts,
) {
    let board = json!({
        "visibility": "private", "title": format!("Aborted Board {label}"),
        "firstView": {"title": "Aborted View", "viewType": "board"}, "members": members,
    });
    let wiki = json!({
        "visibility": "private", "title": format!("Aborted Wiki {label}"), "members": members,
    });
    for (kind, payload) in [("board", board), ("wiki", wiki)] {
        let path = format!("{ROOT_WS}/{kind}s");
        let resp = th.client.post(&path, &payload).await;
        let told = resp.text();
        assert_eq!(resp.status, expected_status, "{kind} ({label}): {told}");
        let body: Value = resp.value();
        let first = &body["errors"][0]["pointer"];
        let pointer = body["pointer"].as_str().or_else(|| first.as_str());
        assert_eq!(pointer, Some(expected_pointer), "{kind} ({label}): {body}");
        if expected_status == StatusCode::FORBIDDEN {
            let limit = json!("guest_role_limit");
            assert_eq!(body["reason"], limit, "{kind} ({label})");
        }
        let after = count_rows(th).await;
        assert_eq!(&after, before, "{kind} ({label}) rolled back");
    }
}

#[tokio::test]
async fn create_board_and_wiki_roll_back_atomically_on_invalid_or_cross_org_members() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    seed_rollback_ids(&th, &mut steps).await;
    let before = count_rows(&th).await;

    for case in ROLLBACKS.lines().filter(|case| !case.is_empty()) {
        let mut parts = case.splitn(4, "; ");
        let mut part = || parts.next().expect("a case has four parts");
        let (label, status, ptr) = (part(), part(), part());
        let status = status.parse().expect("a status");
        let members = steps.json(part());
        assert_board_and_wiki_rollback(&th, label, &members, status, ptr, &before).await;
    }

    let null = r#"POST {root}/{kind}
    {"visibility": "private", "title": "Null Members", "members": null} => 400"#;
    for kind in ["boards", "wikis"] {
        steps.name("kind", kind);
        steps.run(null).await;
        assert_eq!(count_rows(&th).await, before);
    }

    th.teardown().await;
}

fn system_category_id(categories: &Value) -> String {
    let categories = categories.as_array().expect("categories array");
    let system = categories.iter().find(|c| c["type"] == json!("system"));
    let id = system.expect("system category")["id"].as_str();
    id.expect("default category id").to_owned()
}

fn categories_have_container(body: &Value, board_id: &str) -> bool {
    let categories = body.as_array().expect("categories array").iter();
    let filed = |c: &Value| c["containerMetadata"].as_array().cloned();
    let mut filed = categories.filter_map(filed).flatten();
    filed.any(|m| m["containerId"] == json!(board_id))
}

async fn added_notification_recipients(
    app: &fvoci_server::app::App,
    board_id: &str,
) -> Vec<String> {
    let queued = format!(
        "SELECT recipient_id::text FROM notification_outbox \
         WHERE container_id = '{board_id}' AND kind = 'added_to_container'"
    );
    let queued = app.store().system().texts_unchecked(&queued).await;
    queued.expect("outbox query")
}

#[tokio::test]
async fn deferred_initial_member_filing_notifies_preserves_custom_and_skips_removed() {
    let th = Setup::native().start().await.init_basic().await;
    let invitee_id = th.client2.me().await.id;
    let removed = th.add_user("removed-initial").await;
    let removed_id = removed.me().await.id;
    let ws_id = crate::common::ROOT_WORKSPACE_ID;
    let mut steps = Steps::of(&th);
    steps.person("removed", &removed);
    steps.name("invitee", &invitee_id);
    steps.name("removed-id", &removed_id);
    steps.name("root-id", ws_id);

    let created = r#"POST {root}/boards {"visibility": "private", "title": "Deferred Filing Board",
    "members": {"users": [{"userId": "{invitee}", "role": "editor"},
    {"userId": "{removed-id}", "role": "viewer"}]}} => 201 | board=/id"#;
    steps.run(created).await;
    let board_id = steps.named("board").to_owned();

    let wait = std::time::Duration::from_secs(5);
    let finished = th.app.finish_background(wait).await;
    assert!(finished, "deferred initial member filing completes");
    let entry: Value = steps.run("member: GET {root}/entry => 200").await.json();
    let cats = &entry["categories"];
    let filed = categories_have_container(cats, &board_id);
    assert!(filed, "invitee filed after background task: {cats}");
    let outbox = added_notification_recipients(&th.app, &board_id).await;
    let queued = outbox.contains(&invitee_id) && outbox.contains(&removed_id);
    assert!(queued, "both initial invitees queued: {outbox:?}");

    // Invitee moves board to a custom category; late guarded filing preserves custom placement.
    let custom = r#"
member: POST {root}/categories {"name": "My Folder", "workspaceId": "{root-id}", "userId": "{invitee}"}
    => 201 | custom=/id
member: PUT {root}/categories/{custom}/containers/{board} {} => 204"#;
    steps.run(custom).await;
    let store = th.app.store();
    let default = system_category_id(cats);
    let overwritten =
        store.file_container_in_default_category_if_member(&invitee_id, ws_id, &board_id, &default);
    let overwritten = overwritten.await.expect("guarded filing");
    assert!(!overwritten, "custom placement preserved on late filing");

    // Removing `removed` clears their filing and a late guarded filing inserts zero rows.
    let removed_entry = "
DELETE {root}/containers/{board}/members/{removed-id} => 204
removed: GET {root}/entry => 200";
    let removed_entry: Value = steps.run(removed_entry).await.json();
    let default = system_category_id(&removed_entry["categories"]);
    let stale =
        store.file_container_in_default_category_if_member(&removed_id, ws_id, &board_id, &default);
    let stale = stale.await.expect("guarded filing after removal");
    assert!(!stale, "removed member must not receive stale filing");
    th.teardown().await;
}
