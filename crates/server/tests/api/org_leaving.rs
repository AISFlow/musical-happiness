//! Leaving an organization at the account's own asking (`leaveOrganization`): what the
//! member who leaves and the others are told, what stands in the way, and how somebody
//! who left comes back through the organization's provider.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_model::{Container, OrgKind, OrgRole, UserOrganization, UserWorkspace};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::common::{ApiResponse, Client, ROOT_WORKSPACE_ID, Setup, TestServer, WebSocket};
use crate::fake_oidc::{FakeProvider, Person};
use crate::oidc::{Browser, Outcome, org_of, server_for, set_provider};
use crate::sso::{through_provider, tie};
use crate::steps::Steps;

/// How long a connection is waited on for what it is to be told.
const WAIT: Duration = Duration::from_secs(5);

/// The subject the member has at the fake provider.
const MEMBER_SUBJECT: &str = "subject-of-user2";

/// What `client` is answered asking to leave the organization `org_id`.
async fn leave(client: &Client, org_id: &str) -> ApiResponse {
    let leave = format!("/org/{org_id}/leave");
    client.post(&leave, &json!({})).await
}

/// The steps of a server whose organization is `{org}`, with the root workspace's
/// identifier as `{root-id}`.
fn steps_of(ts: &TestServer, org_id: &str) -> Steps {
    let mut steps = Steps::of(ts);
    steps.name("org", org_id);
    steps.name("root-id", ROOT_WORKSPACE_ID);
    steps
}

/// A connection of `client`'s that follows the root workspace.
async fn following_the_root(ts: &TestServer, client: &Client) -> WebSocket {
    let mut socket = client.connect_websocket().await;
    let subscribe = json!({"type": "subscribeWorkspace", "workspaceId": ROOT_WORKSPACE_ID});
    let subscribe = Message::Text(subscribe.to_string().into());
    let sent = socket.send(subscribe).await;
    sent.expect("the subscription is sent");
    crate::common::carried_out(ts.app.ws(), &mut socket).await;
    socket
}

/// The first message with the action that the connection is told.
async fn told(socket: &mut WebSocket, action: &str) -> Value {
    tokio::time::timeout(WAIT, async {
        while let Some(frame) = socket.next().await {
            if let Message::Text(text) = frame.expect("a websocket frame") {
                let message: Value = serde_json::from_str(&text).expect("JSON");
                if message["type"] == action {
                    return message;
                }
            }
        }
        panic!("the connection ended before {action}");
    })
    .await
    .unwrap_or_else(|_| panic!("{action} is told"))
}

/// The organizations that people work in together that `client`'s account is listed
/// workspaces of, by identifier.
async fn shared_organizations_of(client: &Client) -> Vec<String> {
    let listed: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    let shared = listed.into_iter();
    let shared = shared.filter(|workspace| workspace.kind == OrgKind::Shared);
    shared.map(|workspace| workspace.org_id).collect()
}

/// Who is in which workspace and organization as what, past the routes.
async fn every_place(ts: &TestServer) -> Vec<String> {
    let places = "SELECT 'org ' || org_id || ' ' || user_id || ' ' || role \
                  FROM organization_members UNION ALL \
                  SELECT 'workspace ' || workspace_id || ' ' || user_id || ' ' || role \
                  FROM workspace_members ORDER BY 1";
    let places = ts.app.store().system().texts_unchecked(places).await;
    places.expect("read")
}

/// Checks that `passed` tells of the board `board_id` with `admin_id` on it.
#[track_caller]
fn check_handed(passed: &Value, board_id: &str, admin_id: &str) {
    let member = &passed["member"];
    let handed = (&member["containerId"], &member["userId"]);
    assert_eq!(handed, (&json!(board_id), &json!(admin_id)), "{passed}");
}

/// The member leaves: the connection of theirs that follows the organization's
/// workspace is told it follows it no more and stays open, a board they alone
/// administered is announced to who follows the workspace with its new admin, and the
/// workspace, the organization and the leaving are not there for them from then on. Their
/// session stays.
#[tokio::test]
async fn a_member_who_leaves_is_told_and_finds_the_organization_no_more() {
    let ts = Setup::native().start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let (admin_id, member_id) = (ts.client.me().await.id, ts.client2.me().await.id);
    let mut steps = steps_of(&ts, &org_id);
    let board = r#"member: POST {root}/boards
    {"workspaceId": "{root-id}", "visibility": "private", "title": "The member's"} => 201"#;
    let board: Container = steps.run(board).await.json();
    let mut other_tab = following_the_root(&ts, &ts.client2).await;
    let mut admins = following_the_root(&ts, &ts.client).await;

    steps.run("member: POST /org/{org}/leave {} => 204").await;

    let ended = told(&mut other_tab, "workspaceUnsubscribed").await;
    assert_eq!(ended["workspaceId"], ROOT_WORKSPACE_ID, "{ended}");
    let passed = told(&mut admins, "containerMemberChanged").await;
    check_handed(&passed, &board.id, &admin_id);
    crate::common::carried_out(ts.app.ws(), &mut other_tab).await;
    steps.run("member: GET {root} => 404").await;
    let shared = shared_organizations_of(&ts.client2).await;
    assert_eq!(shared, Vec::<String>::new());
    assert_eq!(ts.client2.me().await.id, member_id, "the session stays");
    steps.run("member: POST /org/{org}/leave {} => 404").await;
    ts.teardown().await;
}

/// Leaving an organization takes the stars of its workspaces and no others: those of
/// the account's own space, an organization of its own, stay: the delete's own
/// condition keeps them, besides the row policy.
#[tokio::test]
async fn who_leaves_keeps_the_stars_of_their_own_space() {
    let ts = Setup::native().start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let member = &ts.client2;
    let member_id = member.me().await.id;
    let own = crate::own_space::own_workspace(member).await;
    let mut steps = steps_of(&ts, &org_id);
    steps.name("own", &own.id);
    let board = r#"member: POST /w/{place}/boards
    {"workspaceId": "{place}", "visibility": "private", "title": "Starred"} => 201 | board=/id"#;
    let mut starred = Vec::new();
    for workspace_id in [ROOT_WORKSPACE_ID, own.id.as_str()] {
        steps.name("place", workspace_id);
        let board: Container = steps.run(board).await.json();
        let star = "member: PUT /w/{place}/favorites/{board} null => 204";
        steps.run(star).await;
        starred.push(board.id);
    }

    let listed = "
member: POST /org/{org}/leave {} => 204
member: GET /w/{own}/favorites => 200";
    let listed: Vec<fvoci_model::Favorite> = steps.run(listed).await.json();
    let listed: Vec<&str> = listed.iter().map(|star| star.target_id.as_str()).collect();
    assert_eq!(listed, [starred[1].as_str()], "the own space's star stays");
    let rows = format!(
        "SELECT CAST(target_id AS TEXT) FROM favorites \
         WHERE CAST(user_id AS TEXT) = '{member_id}'"
    );
    let rows = ts.app.store().system().texts_unchecked(&rows).await;
    let (rows, kept) = (rows.expect("read"), [starred[1].clone()]);
    assert_eq!(rows, kept, "none of the organization's is left");
    ts.teardown().await;
}

/// What stands in the way of leaving is refused with its reason, and nothing changes:
/// the server's only administrator stays in its first organization, the only
/// administrator of one with somebody else in it stays, and so does its only person.
#[tokio::test]
async fn what_stands_in_the_way_of_leaving_is_refused_and_changes_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let member_id = ts.client2.me().await.id;
    let mut steps = steps_of(&ts, &org_id);
    steps.name("member-id", &member_id);
    let refused = async |label: &str, reason: &str| {
        let before = every_place(&ts).await;
        let answer = leave(&ts.client, &org_id).await;
        assert_eq!(every_place(&ts).await, before, "{label}: nothing changes");
        assert_eq!(answer.status.as_u16(), 409, "{label}: {}", answer.text());
        let problem = answer.value();
        assert_eq!(problem["reason"], reason, "{label}: {problem}");
        let kind = format!("/problems/{}", reason.replace('_', "-"));
        assert_eq!(problem["type"], kind, "{label}: {problem}");
    };
    let promoted = format!("UPDATE users SET is_admin = true WHERE id = '{member_id}'");

    refused("the server's only administrator", "last_instance_admin").await;
    // Somebody else runs the server.
    let done = ts.app.store().execute_unchecked(&promoted).await;
    done.expect("another administrator of the server");
    refused("the organization's only administrator", "sole_org_admin").await;
    let left = r#"
member: POST /org/{org}/leave {} => 204
# Who left the server's own organization runs the server no more.
member: PUT /users/{member-id}/admin {"isAdmin": true} => 403 | because admin_required"#;
    steps.run(left).await;
    // Somebody else runs it from outside the organization.
    let done = ts.app.store().execute_unchecked(&promoted).await;
    done.expect("an administrator of the server outside the organization");
    refused("the organization's only person", "alone_in_organization").await;
    ts.teardown().await;
}

/// Who leaves is put out of the rooms of the organization's cards as it leaves, not at
/// the next periodic asking; who stays goes on writing.
#[tokio::test]
async fn who_leaves_is_put_out_of_the_rooms_at_once() {
    let seldom = crate::rooms_changes::seldom();
    let ts = seldom.start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let body = crate::rooms::paragraphs(&["first"]);
    let (table, mut one, mut two) = crate::rooms::two_in_a_room(&ts, &body).await;
    let collab = ts.app.collab();
    assert_eq!(collab.room_members(&ts.app, &table.card_id).await, 2);
    leave(&ts.client2, &org_id).await.check_no_content();
    // Out of the room as soon as the leaving has answered; who stays is left.
    assert_eq!(collab.room_members(&ts.app, &table.card_id).await, 1);
    let left = two.text("docLeft").await;
    let gone = json!({"type": "docLeft", "doc": two.doc, "reason": "not_found"});
    assert_eq!(left, gone);
    one.write_acked("after the member left").await;
    ts.teardown().await;
}

/// Somebody who left an organization whose provider lets newcomers in (`autoJoin`)
/// comes back as a member by signing in through it, with no invitation; where it lets
/// nobody new in, they are refused as a newcomer is. This pins what is so now.
#[tokio::test]
async fn who_left_comes_back_through_the_provider_as_a_newcomer_would() {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let member_id = ts.client2.me().await.id;
    tie(&ts, &ts.client2, &fake, MEMBER_SUBJECT).await;
    leave(&ts.client2, &org_id).await.check_no_content();
    let closed =
        json!({"issuer": fake.issuer, "clientId": crate::fake_oidc::CLIENT_ID, "autoJoin": false});
    let oidc = format!("/org/{org_id}/oidc");
    ts.client.put(&oidc, &closed).await.check_ok();
    let email = format!("{MEMBER_SUBJECT}@example.com");
    fake.sign_in_as(Person::new(MEMBER_SUBJECT, &email));
    let refused = Browser::new(&ts, &fake).sign_in(&org_id).await;

    set_provider(&ts, &org_id, &fake).await;
    let back = through_provider(&ts, &fake, &org_id, MEMBER_SUBJECT).await;

    assert_eq!(refused, Outcome::Refused("oidc-join-closed".to_owned()));
    assert_eq!(back.me().await.id, member_id, "the same account");
    let shared = shared_organizations_of(&back).await;
    assert_eq!(shared, [org_id], "a member again");
    ts.teardown().await;
    fake.stop();
}

/// An SSO-only account without a password is refused when leaving (409
/// `password_required`, nothing changed) until it sets a password; meanwhile an
/// organization administrator can still remove a passwordless SSO-only account.
#[tokio::test]
async fn passwordless_sso_account_cannot_leave_until_password_is_set_but_admin_can_remove_it() {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let mut steps = steps_of(&ts, &org_id);

    let sso_one = through_provider(&ts, &fake, &org_id, "sso-no-pass-1").await;
    steps.name("one-id", sso_one.me().await.id);
    steps.person("one", &sso_one);
    let passwordless = "one: GET /users/me => 200 | /hasPassword is false";
    steps.run(passwordless).await;

    let before = every_place(&ts).await;
    let refused = r#"one: POST /org/{org}/leave {}
    => 409 | because password_required | /type is "/problems/password-required""#;
    steps.run(refused).await;
    assert_eq!(every_place(&ts).await, before, "nothing changed");

    // Admin can still remove the passwordless SSO-only member.
    let removed = "
DELETE /org/{org}/members/{one-id} => 204
one: GET /users/me/organizations => 200";
    let orgs: Vec<UserOrganization> = steps.run(removed).await.json();
    assert!(orgs.is_empty(), "removed from organization: {orgs:?}");

    // Another passwordless SSO-only member sets a password and then can leave.
    let sso_two = through_provider(&ts, &fake, &org_id, "sso-no-pass-2").await;
    let refused = leave(&sso_two, &org_id).await;
    assert_eq!(refused.status.as_u16(), 409, "{}", refused.text());
    assert_eq!(refused.error_reason(), "password_required");

    let set = sso_two
        .put(
            "/users/me/password",
            &json!({ "password": "A-strong-password-1!" }),
        )
        .await;
    set.check_no_content();
    let cookie = set.session_cookie().expect("new session cookie");
    let sso_two = ts.client_with_token(&cookie);
    leave(&sso_two, &org_id).await.check_no_content();
    let orgs: Vec<UserOrganization> = sso_two.get("/users/me/organizations").await.ok_json();
    assert!(orgs.is_empty(), "left after setting password: {orgs:?}");

    ts.teardown().await;
    fake.stop();
}

/// Removing a member via `DELETE /org/{orgId}/members/{userId}` refuses self-removal
/// (409 `cannot_remove_self`) and unknown members (404), evicts the member from all
/// workspaces and collab rooms within 1 second (even under a 1-hour periodic recheck),
/// sends `workspaceUnsubscribed`, hands over sole-admin boards under the admin's name,
/// revokes admin joinings, and records `org_member_removed` in the org audit log.
#[tokio::test]
async fn org_admin_removes_member_with_realtime_eviction_and_audit() {
    let seldom = crate::rooms_changes::seldom();
    let ts = seldom.start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let (admin_id, member_id) = (ts.client.me().await.id, ts.client2.me().await.id);
    let mut steps = steps_of(&ts, &org_id);
    steps.name("admin", &admin_id);
    steps.name("member-id", &member_id);

    let refused = r#"
# Self-removal is 409 cannot_remove_self; unknown user is 404.
DELETE /org/{org}/members/{admin} => 409 | because cannot_remove_self
    | /type is "/problems/cannot-remove-self"
DELETE /org/{org}/members/{unknown} => 404
# Give member a private board (sole admin), org admin role + a joined workspace.
member: POST {root}/boards
    {"workspaceId": "{root-id}", "visibility": "private", "title": "Removed member board"}
    => 201"#;
    let private_board: Container = steps.run(refused).await.json();
    let joined = r#"
PUT /org/{org}/members/{member-id}/role {"role": "admin"} => 204
POST /org/{org}/workspaces {"name": "Ops"} => 201 | second=/id
member: POST /org/{org}/workspaces/{second}/join => 200"#;
    steps.run(joined).await;

    // Put both in a collab room (under 1-hour periodic recheck) and follow WS.
    let body = crate::rooms::paragraphs(&["shared"]);
    let (table, mut one, mut two) = crate::rooms::two_in_a_room(&ts, &body).await;
    let mut member_ws = following_the_root(&ts, &ts.client2).await;
    let mut admin_ws = following_the_root(&ts, &ts.client).await;

    let removal = "DELETE /org/{org}/members/{member-id} => 204";
    steps.run(removal).await;

    // Collab room evicts within 1 second (1-hour recheck would not have fired).
    let collab = ts.app.collab();
    assert_eq!(collab.room_members(&ts.app, &table.card_id).await, 1);
    let doc_left = tokio::time::timeout(Duration::from_secs(1), two.text("docLeft")).await;
    let doc_left = doc_left.expect("docLeft arrived within 1 second");
    let gone = json!({"type": "docLeft", "doc": two.doc, "reason": "not_found"});
    assert_eq!(doc_left, gone);
    one.write_acked("admin keeps writing").await;

    // WS receives workspaceUnsubscribed and board handover containerMemberChanged.
    let unsub = told(&mut member_ws, "workspaceUnsubscribed").await;
    assert_eq!(unsub["workspaceId"], ROOT_WORKSPACE_ID, "{unsub}");
    let passed = told(&mut admin_ws, "containerMemberChanged").await;
    check_handed(&passed, &private_board.id, &admin_id);

    // Removed member can no longer reach workspace, sees no orgs, and repeat removal is 404.
    let removed = "
member: GET {root} => 404
member: GET /users/me/organizations => 200 | len 0
DELETE /org/{org}/members/{member-id} => 404";
    steps.run(removed).await;

    assert_removal_audit_logs(&mut steps).await;
    ts.teardown().await;
}

/// Verifies `org_member_removed` in the org audit log and `org_admin_revoked` in the
/// joined workspace's audit log after `{admin}` removed `{member-id}`.
async fn assert_removal_audit_logs(steps: &mut Steps) {
    let (admin_id, member_id) = (steps.named("admin"), steps.named("member-id"));
    let (admin_id, member_id) = (admin_id.to_owned(), member_id.to_owned());
    let org_audit: Vec<Value> = steps.run("GET /org/{org}/audit => 200").await.json();
    let mut removed = org_audit.iter();
    let entry = removed.find(|r| r["action"] == "org_member_removed");
    let entry = entry.expect("org_member_removed in org audit log");
    assert_eq!(entry["actor"]["id"], admin_id, "org audit actor");
    assert_eq!(entry["subject"]["id"], member_id, "org audit subject");
    assert_eq!(entry["targetId"], steps.named("org"), "org audit target");

    let audit = "
POST /org/{org}/workspaces/{second}/join => 200
GET /w/{second}/audit => 200";
    let ws_audit: Vec<Value> = steps.run(audit).await.json();
    let mut revoked = ws_audit.iter();
    let revoked = revoked.find(|r| r["action"] == "org_admin_revoked");
    let revoked = revoked.expect("org_admin_revoked in joined workspace audit");
    assert_eq!(revoked["actor"]["id"], admin_id, "revoked actor");
    assert_eq!(revoked["subject"]["id"], member_id, "revoked subject");
}

/// `GET /users/me/organizations` lists shared organizations with their real name and
/// role, including an organization where the user has been removed from every workspace,
/// and excludes personal spaces and guest-only organizations.
#[tokio::test]
async fn get_my_organizations_returns_shared_orgs_including_zero_workspace_orgs() {
    let ts = Setup::native().start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let mut steps = steps_of(&ts, &org_id);
    steps.name("member-id", ts.client2.me().await.id);
    let listed = |role| {
        let (id, name) = (org_id.clone(), "Acme Corp".to_owned());
        vec![UserOrganization { id, name, role }]
    };
    let named = r#"
PATCH /org/{org} {"name": "Acme Corp"} => 200
GET /users/me/organizations => 200"#;
    let admin_orgs: Vec<UserOrganization> = steps.run(named).await.json();
    assert_eq!(admin_orgs, listed(OrgRole::Admin));

    // Remove user2 from every shared workspace of the org.
    let member_workspaces = "member: GET /users/me/workspaces => 200";
    let member_workspaces: Vec<UserWorkspace> = steps.run(member_workspaces).await.json();
    let shared = member_workspaces.into_iter();
    for ws in shared.filter(|ws| ws.kind == OrgKind::Shared) {
        steps.name("place", &ws.id);
        if ws.id != ROOT_WORKSPACE_ID {
            let joined = "POST /org/{org}/workspaces/{place}/join => 200";
            steps.run(joined).await;
        }
        let removed = "DELETE /w/{place}/members/{member-id} => 204";
        steps.run(removed).await;
    }
    let shared = shared_organizations_of(&ts.client2).await;
    assert!(shared.is_empty(), "user2 has zero shared workspaces left");
    let member_orgs = "member: GET /users/me/organizations => 200";
    let member_orgs: Vec<UserOrganization> = steps.run(member_orgs).await.json();
    // A zero-workspace org is still listed so the user can leave it.
    assert_eq!(member_orgs, listed(OrgRole::Member), "still listed");

    // A workspace guest who is no organization member gets an empty list.
    let guest = ts.add_user("org-list-guest").await;
    let guest_id = guest.me().await.id;
    for stmt in [
        format!("DELETE FROM organization_members WHERE user_id = '{guest_id}'"),
        format!("UPDATE workspace_members SET role = 'guest' WHERE user_id = '{guest_id}'"),
    ] {
        let done = ts.app.store().execute_unchecked(&stmt).await;
        done.expect("guest setup");
    }
    // A guest-only org is excluded.
    steps.person("guest", &guest);
    let guest_orgs = "guest: GET /users/me/organizations => 200 | len 0";
    steps.run(guest_orgs).await;

    ts.teardown().await;
}
