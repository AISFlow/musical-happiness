//! The routes an organization's administrators manage it by, under `/org/{orgId}`, and
//! what their doing so is to the members of its workspaces: a workspace they did not
//! join is not there for them, joining it is recorded where its members read it,
//! stopping being an administrator takes it back, a workspace in the trash is not there
//! for anybody, and the public links of the organization close and open again.

use fvoci_model::{Container, ContainerVisibility, PublicLinkChange, UserWorkspace, WorkspaceRole};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer, UNKNOWN_ID,
};
use crate::files::{upload_in, uploaded_id};
use crate::loose_objects::{exists, remove_doomed};
use crate::steps::Steps;
use ContainerVisibility::Open;
use fvoci_store::testing::time_sql;

/// Every route of the organization that is `{asked}`, with a body where it takes one,
/// as `asker` is answered by it: 404, as for an organization that is not there.
const ROUTES: &str = r#"
asker: GET {asked} => 404
asker: PATCH {asked} {"publicLinks": false} => 404
asker: GET {asked}/members => 404
asker: DELETE {asked}/members/{user} => 404
asker: PUT {asked}/members/{user}/role {"role": "admin"} => 404
asker: GET {asked}/workspaces => 404
asker: POST {asked}/workspaces {"name": "Mine"} => 404
asker: PATCH {asked}/workspaces/{made} {"name": "Renamed"} => 404
asker: DELETE {asked}/workspaces/{made} => 404
asker: POST {asked}/workspaces/{made}/restore => 404
asker: POST {asked}/workspaces/{made}/join => 404
asker: POST {asked}/workspaces/{made}/leave => 404
asker: GET {asked}/audit => 404"#;

/// The organization of the test server: the first user administers it.
pub(crate) async fn org_of(ts: &TestServer) -> String {
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let first = workspaces.first().expect("user1 is in a workspace");
    first.org_id.clone()
}

/// Makes a workspace through the route as the first user; returns its identifier.
pub(crate) async fn make_workspace(ts: &TestServer, org_id: &str, name: &str) -> String {
    let (path, named) = (format!("/org/{org_id}/workspaces"), json!({ "name": name }));
    let made: Value = ts.client.post(&path, &named).await.created_json();
    made["id"].as_str().expect("an identifier").to_owned()
}

/// Lets the user into the workspace with the role, past the routes.
pub(crate) async fn let_in(
    ts: &TestServer,
    workspace_id: &str,
    user_id: &str,
    role: WorkspaceRole,
) {
    let store = ts.app.store();
    let let_in = store.add_workspace_member(workspace_id, user_id, role);
    let_in.await.expect("the user is let into the workspace");
}

/// The server's steps, in which `{org}` is where its organization is, and the organization.
async fn steps_of(ts: &TestServer) -> (Steps, String) {
    let (mut steps, org_id) = (Steps::of(ts), org_of(ts).await);
    steps.name("org", format!("/org/{org_id}"));
    steps.name("rootid", ROOT_WORKSPACE_ID);
    (steps, org_id)
}

/// The workspaces the client's user is in, by identifier with their role.
async fn my_workspaces(client: &Client) -> Vec<(String, WorkspaceRole)> {
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    let each = workspaces.into_iter();
    each.map(|workspace| (workspace.id, workspace.role))
        .collect()
}

/// The audit log of the workspace as the client reads it: `(action, actor, subject)`.
async fn audit_of(client: &Client, workspace_id: &str) -> Vec<(String, String, String)> {
    let records = client.get(&format!("/w/{workspace_id}/audit")).await;
    let records: Vec<Value> = records.ok_json();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let of = |record: &Value| {
        let (actor, subject) = (&record["actor"]["id"], &record["subject"]["id"]);
        (text(&record["action"]), text(actor), text(subject))
    };
    records.iter().map(of).collect()
}

/// What a request with a read token is answered, without what identifies the request:
/// a link that is closed answers as one that never was.
fn unlinked(response: &ApiResponse) -> (StatusCode, Value) {
    let mut problem = response.value();
    if let Some(problem) = problem.as_object_mut() {
        problem.remove("instance");
        problem.remove("requestId");
    }
    (response.status, problem)
}

/// Checks that every route of the organization answers the client 404, as for an
/// organization that is not there.
async fn check_refused_everywhere(steps: &mut Steps, client: &Client, org_id: &str) {
    steps.person("asker", client);
    steps.name("asked", format!("/org/{org_id}"));
    steps.run(ROUTES).await;
}

/// A user who is a guest of the workspaces and no member of the organization.
async fn outside_guest(ts: &TestServer) -> Client {
    let guest = ts.add_user("guest").await;
    let guest_id = guest.me().await.id;
    for statement in [
        format!("DELETE FROM organization_members WHERE user_id = '{guest_id}'"),
        format!("UPDATE workspace_members SET role = 'guest' WHERE user_id = '{guest_id}'"),
    ] {
        let done = ts.app.store().execute_unchecked(&statement).await;
        done.expect("the user is a guest from outside");
    }
    guest
}

/// An administrator of the organization makes a workspace and renames it, a name in
/// use is refused, and the organization's audit log records it. A member, a guest from
/// outside the organization and a stranger are told the organization is not there.
#[tokio::test]
async fn an_org_admin_makes_and_renames_a_workspace_and_nobody_else_reaches_the_routes() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mut steps, org_id) = steps_of(&ts).await;
    steps.name("made", make_workspace(&ts, &org_id, "  Design  ").await);
    let asked = r#"
# Nobody is in it, its maker neither.
PATCH {org}/workspaces/{made} {"name": "Product"} => 200
    | /name is "Product" | /memberCount is 0 | /role is null
POST {org}/workspaces {"name": "Product"} => 409 | because workspace_name_taken
POST {org}/workspaces {"name": "  "} => 400
GET {org}/workspaces => 200 | len 4 | /3/name is "Product" | /3/isDefault is false
    | some {"id": "{rootid}", "isDefault": true}
GET {org}/audit => 200 | /*/action is ["workspace_renamed", "workspace_created"]
    | /0/targetName is "Product""#;
    steps.run(asked).await;

    steps.name("user", ts.client2.me().await.id);
    let guest = outside_guest(&ts).await;
    check_refused_everywhere(&mut steps, &ts.client2, &org_id).await;
    check_refused_everywhere(&mut steps, &guest, &org_id).await;
    check_refused_everywhere(&mut steps, &ts.client, UNKNOWN_ID).await;
    // What the others asked changed nothing.
    let asked = "
nobody: GET {org}/workspaces => 401
GET {org}/workspaces => 200 | len 4";
    steps.run(asked).await;
    ts.teardown().await;
}

/// The administrator of another organization reaches none of this one's routes.
#[tokio::test]
async fn the_administrator_of_another_organization_reaches_none_of_its_routes() {
    let setup = Setup::native();
    let setup = setup.configure(|config| "open".clone_into(&mut config.org_creation));
    let ts = setup.start().await.init_basic().await;
    let (mut steps, ours) = steps_of(&ts).await;
    steps.name("made", make_workspace(&ts, &ours, "Ours").await);
    let theirs_workspace = fvoci_model::Workspace {
        id: fvoci_model::new_id(),
        ..fvoci_model::Workspace::default()
    };
    let store = ts.app.store();
    let theirs = store.create_organization("theirs", &theirs_workspace).await;
    let theirs = theirs.expect("a second organization");
    let their_admin = ts.client2.me().await.id;
    for table in ["workspace_members", "organization_members"] {
        let left = format!("DELETE FROM {table} WHERE user_id = '{their_admin}'");
        let left = store.execute_unchecked(&left).await;
        left.expect("the second user leaves our organization");
    }
    let of_theirs = store.for_org(&theirs).expect("an identifier");
    let admin = fvoci_model::OrgRole::Admin;
    let added = of_theirs.add_organization_member(&their_admin, admin).await;
    added.expect("the second user administers theirs");

    steps.name("theirs", format!("/org/{theirs}"));
    steps.name("user", their_admin);
    steps.run("member: GET {theirs}/workspaces => 200").await;
    check_refused_everywhere(&mut steps, &ts.client2, &ours).await;
    let across = "member: POST {theirs}/workspaces/{made}/join => 404";
    steps.run(across).await;
    ts.teardown().await;
}

/// A workspace the administrator of the organization did not join is not there for
/// them; joined, it is, and its members read that it was joined. Who stops
/// administering the organization is taken out of it again, which is recorded too, and
/// a workspace they were a member of before keeps them with the role they had.
#[tokio::test]
async fn joining_a_workspace_is_recorded_for_its_members_and_taken_back_with_the_role() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mut steps, org_id) = steps_of(&ts).await;
    let admin = ts.client.me().await.id;
    let member = ts.client2.me().await.id;
    let workspace = make_workspace(&ts, &org_id, "Research").await;
    let_in(&ts, &workspace, &member, WorkspaceRole::Member).await;
    steps.name("admin", &admin);
    steps.name("member", &member);
    steps.name("research", &workspace);

    let asked = r#"
GET /w/{research} => 404
GET /w/{research}/boards => 404
POST {org}/workspaces/{research}/join => 200
    | /role is "admin" | /joinedAsOrgAdmin is true
GET /w/{research} => 200"#;
    steps.run(asked).await;
    let joined = ("org_admin_joined".to_owned(), admin.clone(), String::new());
    let read_by_member = audit_of(&ts.client2, &workspace).await;
    assert_eq!(read_by_member, std::slice::from_ref(&joined));
    // In a workspace they were a member of, the joining keeps what they were.
    let demoted = format!(
        "UPDATE workspace_members SET role = 'member' WHERE user_id = '{admin}' \
         AND workspace_id = '{TEST_WORKSPACE_ID}'"
    );
    let demoted = ts.app.store().execute_unchecked(&demoted).await;
    demoted.expect("the admin is a member of the test workspace");
    let join = "POST {org}/workspaces/{workspace}/join => 200";
    steps.run(join).await;
    let there = |role| (TEST_WORKSPACE_ID.to_owned(), role);
    let as_admin_there = my_workspaces(&ts.client).await;
    let is_admin = as_admin_there.contains(&there(WorkspaceRole::Admin));
    assert!(is_admin, "{as_admin_there:?}");

    // The second user is made an administrator of the organization and makes the
    // first one a member.
    let asked = r#"
PUT {org}/members/{member}/role {"role": "admin"} => 204
member: PUT {org}/members/{admin}/role {"role": "member"} => 204
GET /w/{research} => 404"#;
    steps.run(asked).await;
    let read_after = audit_of(&ts.client2, &workspace).await;
    let revoked = ("org_admin_revoked".to_owned(), member, admin);
    assert_eq!(read_after, [revoked, joined], "the newest first");
    let as_member_there = my_workspaces(&ts.client).await;
    let is_member = as_member_there.contains(&there(WorkspaceRole::Member));
    assert!(is_member, "the role they had before: {as_member_there:?}");
    let in_research = as_member_there.iter().any(|(id, _)| *id == workspace);
    assert!(!in_research, "{as_member_there:?}");
    steps.run("GET {org}/workspaces => 404").await;
    ts.teardown().await;
}

/// The organization's last administrator neither steps down nor is made a member.
#[tokio::test]
async fn the_last_administrator_of_the_organization_stays_one() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mut steps, _) = steps_of(&ts).await;
    steps.name("admin", ts.client.me().await.id);
    let asked = r#"
PUT {org}/members/{admin}/role {"role": "member"} => 409 | because last_org_admin
PUT {org}/members/{unknown}/role {"role": "admin"} => 404
GET {org} => 200"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// A board of a new workspace with a file, made by the first user, who joined it.
async fn board_with_a_file(ts: &TestServer, workspace_id: &str) -> (Container, String) {
    let board = Container {
        workspace_id: workspace_id.to_owned(),
        visibility: Open,
        title: "Plans".to_owned(),
        ..Container::default()
    };
    let board: Container = ts.client.create_board(&board).await.created_json();
    let (name, plan) = ("plan.txt", b"the plan\n");
    let response = upload_in(&ts.client, workspace_id, &board.id, name, plan).await;
    response.check_created();
    (board, uploaded_id(&response))
}

/// A workspace in the trash is not there for its members: not listed, its routes and
/// its boards 404, its public links too. Brought back, it is as it was. The default
/// workspace is not put in the trash, and a name in the trash may be taken.
#[tokio::test]
async fn a_workspace_in_the_trash_is_not_there_and_comes_back_as_it_was() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let (mut steps, org_id) = steps_of(&ts).await;
    let member = ts.client2.me().await.id;
    let workspace = make_workspace(&ts, &org_id, "Ops").await;
    steps.name("ops", &workspace);
    steps.run("POST {org}/workspaces/{ops}/join => 200").await;
    let_in(&ts, &workspace, &member, WorkspaceRole::Member).await;
    let (board, file_id) = board_with_a_file(&ts, &workspace).await;
    let token = ts.share(&board.id).await;
    let shared = format!("/shared/{}?readToken={token}", board.id);
    steps.name_redacted("shared", shared);
    steps.name("wrong", format!("/shared/{}?readToken=wrong", board.id));
    steps.name("at", format!("/w/{workspace}/containers/{}", board.id));
    steps.name("file", file_id);

    let asked = "
nobody: GET {shared} => 200
DELETE {org}/workspaces/{ops} => 204
member: GET /w/{ops} => 404
member: GET /w/{ops}/boards => 404
member: GET /w/{ops}/audit => 404
member: GET {at} => 404
GET {at}/files/{file} => 404";
    steps.run(asked).await;
    let link_closed = steps.ask("nobody: GET {shared}").await;
    let no_link = steps.ask("nobody: GET {wrong}").await;
    // Its link answers as a link that never was.
    assert_eq!(unlinked(&link_closed), unlinked(&no_link), "as no link");
    let listed = my_workspaces(&ts.client2).await;
    assert!(!listed.iter().any(|(id, _)| *id == workspace), "{listed:?}");
    let asked = "
DELETE {org}/workspaces/{ops} => 404
DELETE {org}/workspaces/{rootid} => 409 | because default_workspace
GET {org}/workspaces => 200";
    let in_the_trash: Vec<Value> = steps.run(asked).await.json();
    let mut trashed = in_the_trash.iter();
    let trashed = trashed.find(|listed| listed["id"] == json!(workspace));
    let trashed = trashed.expect("listed in the trash");
    let deleted_at = trashed["deletedAt"].as_i64().unwrap_or_default();
    assert!(deleted_at > 0, "{trashed}");
    // Its members are there.
    let asked = "
POST {org}/workspaces/{ops}/restore => 200 | /memberCount is 2 | lacks deletedAt
member: GET /w/{ops} => 200
member: GET {at} => 200
GET {at}/files/{file} => 200
nobody: GET {shared} => 200";
    steps.run(asked).await;
    let listed_again = my_workspaces(&ts.client2).await;
    assert!(listed_again.contains(&(workspace.clone(), WorkspaceRole::Member)));
    ts.teardown().await;
}

/// A workspace that has been in the trash longer than the trash keeps what is deleted
/// is removed for good by the housekeeping, and the object of its board's file goes the
/// way of the files of a board removed for good.
#[tokio::test]
async fn the_housekeeping_removes_a_workspace_in_the_trash_for_good_with_its_files() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mut steps, org_id) = steps_of(&ts).await;
    let workspace = make_workspace(&ts, &org_id, "Old").await;
    steps.name("old", &workspace);
    steps.name("place", format!("/org/{org_id}/workspaces/{workspace}"));
    steps.run("POST {place}/join => 200").await;
    let (board, file_id) = board_with_a_file(&ts, &workspace).await;
    let store = ts.app.store();
    let record = store.get_file_record(&board.id, &file_id).await;
    let path = record.expect("the file is recorded").path;
    steps.run("DELETE {place} => 204").await;
    fvoci_server::keep_house(&ts.app).await;
    let kept = exists(&ts, &path).await;
    assert!(kept, "a workspace just put in the trash keeps its files");
    let asked = "
POST {place}/restore => 200
DELETE {place} => 204";
    steps.run(asked).await;
    // Long ago: past any time the trash keeps what is deleted.
    let aged = format!(
        "UPDATE workspaces SET deleted_at = {} WHERE id = '{workspace}'",
        time_sql(1)
    );
    let aged = store.execute_unchecked(&aged).await;
    assert_eq!(aged.expect("the deletion is made an old one"), 1);
    fvoci_server::keep_house(&ts.app).await;
    remove_doomed(&ts, i64::MAX).await;
    let listed = r#"GET {org}/workspaces => 200 | no {"id": "{old}"}"#;
    steps.run(listed).await;
    let record = store.get_file_record(&board.id, &file_id).await;
    assert!(record.is_err(), "the file's record went: {record:?}");
    assert!(!exists(&ts, &path).await, "the file's object went");
    steps.run("POST {place}/restore => 404").await;
    ts.teardown().await;
}

/// Turned off, the public links of the organization open nothing and no board is
/// shared anew; stopping a board's sharing is not refused. Turned on again, the links
/// made before open again. The organization's audit log records both.
#[tokio::test]
async fn the_public_links_of_the_organization_close_and_open_again() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let (mut steps, _) = steps_of(&ts).await;
    let shared_board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let other_board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let stopped_board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let token = ts.share(&shared_board.id).await;
    ts.share(&stopped_board.id).await;
    let link = format!("/shared/{}?readToken={token}", shared_board.id);
    steps.name_redacted("link", link);
    let wrong = format!("/shared/{}?readToken=wrong", shared_board.id);
    steps.name("wrong", wrong);
    steps.name("other", &other_board.id);
    steps.name("stopped", &stopped_board.id);

    let asked = r#"
nobody: GET {link} => 200
PATCH {org} {"publicLinks": false} => 200 | /publicLinks is false"#;
    steps.run(asked).await;
    let closed = steps.ask("nobody: GET {link}").await;
    let no_link = steps.ask("nobody: GET {wrong}").await;
    // A closed link answers as a link that never was.
    assert_eq!(unlinked(&closed), unlinked(&no_link), "as no link");
    let share = r#"POST {ws}/containers/{other}/public-link {"enabled": true} => 403
    | because public_links_off"#;
    steps.run(share).await;
    let on = PublicLinkChange::On;
    let past_the_route = ts.app.set_public_link(&other_board.id, on, "").await;
    assert!(past_the_route.is_err(), "{past_the_route:?}");
    let asked = r#"
POST {ws}/containers/{stopped}/public-link {"enabled": false} => 200
PATCH {org} {"publicLinks": true} => 200 | /publicLinks is true
nobody: GET {link} => 200
GET {org}/audit => 200 | /*/action is ["public_links_enabled", "public_links_disabled"]"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// `PATCH /org/{orgId}` and `PATCH /org/{orgId}/workspaces/{workspaceId}` enforce the
/// same character rules as registration, rejecting control, invisible, and Unicode
/// bidi-override characters with 400 Bad Request.
#[tokio::test]
async fn org_and_workspace_rename_reject_control_invisible_and_bidi_characters() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mut steps, org_id) = steps_of(&ts).await;
    steps.name("made", make_workspace(&ts, &org_id, "Clean Name").await);

    for bad in [
        "Evil\u{202E}Name",
        "Zero\u{200B}Width",
        "Isolate\u{2066}Text",
        "Control\u{0007}Bell",
        "Line\nBreak",
    ] {
        steps.name("bad", json!({ "name": bad }).to_string());
        let asked = "
PATCH {org} {bad} => 400 | at /name
PATCH {org}/workspaces/{made} {bad} => 400 | at /name";
        steps.run(asked).await;
    }
    let blank = r#"PATCH {org}/workspaces/{made} {"name": "   "} => 400 | at /name"#;
    steps.run(blank).await;

    ts.teardown().await;
}
