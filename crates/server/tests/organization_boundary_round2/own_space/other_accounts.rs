//! What another account, and another session of the same account, reach of a space: a role
//! on its board, a provider's session, and a confirmed password.

use fvoci_model::{ContainerRole, OrgKind, UserWorkspace, new_id};
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::super::answer;
use super::super::common::{Client, PASSWORD, ROOT_WORKSPACE_ID, TestServer, USER2_USERNAME};
use super::super::routes::{Asker, fill_with_nothing, refusing_routes, workspace_routes};
use super::{
    OWNER, SECRET, Space, Violations, a_board_read_by, a_member, a_server_with_a_space,
    check_reached_by, told_of_a_change,
};

/// A role on a board of a space opens nothing to an account that is not its owner. No
/// door of the server gives one: the owner who asks for a colleague on a board of
/// their space is refused, and no row is stored. A row that is there all the same,
/// past every door and with the highest role, on an open board and on a private one,
/// opens no route, no search, no list, no archive, no audit log and no change told:
/// who is no member of the space's workspace is not let into it.
#[tokio::test]
async fn a_role_on_a_board_of_a_space_opens_nothing_to_another_account() {
    let (ts, space) = a_server_with_a_space().await;
    let colleague = &ts.client2;
    let colleague_id = colleague.me().await.id;
    let boards = [&space.board.id, &space.managed.id];
    let rows = async || {
        let query = format!(
            "SELECT CAST(container_id AS TEXT) FROM container_members \
             WHERE user_id = '{colleague_id}' AND container_id IN ('{}', '{}')",
            boards[0], boards[1]
        );
        let store = ts.app.store().system();
        store.texts_unchecked(&query).await.expect("read").len()
    };
    for board in boards {
        let role = json!({"userId": colleague_id, "role": "admin"});
        let path = space.at(&format!("/containers/{board}/members"));
        // The owner puts nobody else on a board of their space.
        space.owner.post(&path, &role).await.check_bad_request();
    }
    assert_eq!(rows().await, 0, "and no door stored a row");
    for board in boards {
        let member = a_member(board, &colleague_id, ContainerRole::Admin);
        let planted = space.app.store().save_member(&member).await;
        planted.expect("a row past every door");
    }
    assert_eq!(rows().await, 2, "the rows are there");

    a_board_read_by(&ts, &[colleague]).await;
    let who = ("an account with a role on its boards", Asker::Outsider);
    let (mut violations, root) = (Violations::default(), ROOT_WORKSPACE_ID);
    violations.routes(who, colleague, &space, root).await;
    violations.told(colleague, &space).await;
    check_reached_by(&space, &space.owner).await;
    ts.teardown().await;
    violations.none("a role on a board of a space opens something of it");
}

/// A session of the account `user_id`, which signs in as `username` and has a
/// password, that was made through a provider: the account signs in once more, and the
/// session that comes of it is written down as a provider's, as the sign-in through
/// one stores it.
async fn a_provider_session_of(ts: &TestServer, user_id: &str, username: &str) -> Client {
    let store = ts.app.store().system();
    let texts = async |query: String| store.texts_unchecked(&query).await.expect("read");
    let of_root = "SELECT CAST(org_id AS TEXT) FROM workspaces WHERE id =";
    let org_id = &texts(format!("{of_root} '{ROOT_WORKSPACE_ID}'")).await[0];
    let of_user = "SELECT CAST(id AS TEXT) FROM sessions WHERE user_id =";
    let before = texts(format!("{of_user} '{user_id}'")).await.join("', '");
    let mut client = ts.anonymous();
    let signed_in = client.login(&ts.email_of(username).await, PASSWORD).await;
    assert!(signed_in.status.is_success(), "{}", signed_in.text());
    let provider = new_id();
    let statement = format!(
        "UPDATE sessions SET login_provider_id = '{provider}', login_org_id = '{org_id}', \
         login_issuer = 'https://provider.example', login_revision = 1, \
         login_subject = '{user_id}' \
         WHERE user_id = '{user_id}' AND CAST(id AS TEXT) NOT IN ('{before}')"
    );
    let changed = store.execute_unchecked(&statement).await;
    assert_eq!(changed.expect("written"), 1, "the new session alone");
    client
}

/// The same session once it gave the account's password, under its new cookie.
async fn having_confirmed_the_password(ts: &TestServer, session: &Client) -> Client {
    let password = json!({"password": PASSWORD});
    let confirmed = session.post("/users/me/password/confirm", &password).await;
    confirmed.check_no_content();
    ts.client_with_token(&confirmed.session_cookie().expect("its new cookie"))
}

/// What deleting the account comes to counts of what the space holds.
async fn counted_for_deletion(session: &Client) -> Value {
    let deletion: Value = session.get("/users/me/deletion").await.ok_json();
    deletion["organizations"][0]["boards"].clone()
}

/// The positive control of the closed space: a session that gave the account's
/// password reaches all that was closed to it for want of that. No workspace of its
/// list is closed so, the routes of the space answer it and none of them refuses the
/// session, what deleting the account comes to counts the space, and its connection is
/// told of a change there.
async fn check_a_confirmed_session_reaches_it(space: &Space, session: &Client) {
    let listed: Vec<UserWorkspace> = session.get("/users/me/workspaces").await.ok_json();
    let open = listed.iter().all(|workspace| !workspace.password_required);
    assert!(open, "nothing is closed to it: {listed:?}");
    check_reached_by(space, session).await;
    let counted = counted_for_deletion(session).await;
    assert_ne!(counted, Value::Null, "the space's boards are counted");
    let mut socket = session.connect_websocket().await;
    let told = told_of_a_change(space, &mut socket).await;
    assert!(!told.is_empty(), "its connection is told of the space");
    // Last, as some of these change the space: no session route under it asks for the
    // password any more, whatever else it answers a request of nothing. The one route a
    // device token alone opens answers every session the same 401.
    let routes = workspace_routes().filter(|(.., op)| *op != "searchLibrarySyncCards");
    for (method, suffix, operation) in routes {
        let method = method.parse().expect("an HTTP method");
        let path = space.at(&fill_with_nothing(suffix));
        let answered = Client::send(session.request(method, &path).json(&json!({}))).await;
        let refused = answered.status == StatusCode::UNAUTHORIZED;
        assert!(!refused, "{operation}: {:?}", answer(&answered));
    }
}

/// Once the account of a space has a password, a provider session opens nothing of the
/// space: every route asks for the password, cross-workspace lists and account deletion
/// omit it, and the websocket tells no change; once confirmed with the password it opens.
#[tokio::test]
async fn a_provider_session_opens_nothing_of_a_space_whose_account_has_a_password() {
    let (ts, space) = a_server_with_a_space().await;
    let token = space.share(&space.board).await;
    let by_provider = a_provider_session_of(&ts, &space.owner_id, OWNER).await;
    a_board_read_by(&ts, &[&by_provider]).await;
    let root = ROOT_WORKSPACE_ID;
    let mut violations = Violations::default();

    // The session is seen as a provider's: the space alone is listed as closed to it.
    let listed: Vec<UserWorkspace> = by_provider.get("/users/me/workspaces").await.ok_json();
    let closed = listed.iter().filter(|w| w.password_required);
    let closed: Vec<&String> = closed.map(|workspace| &workspace.id).collect();
    assert_eq!(closed, [&space.workspace.id], "{listed:?}");
    by_provider.get(&format!("/w/{root}")).await.check_ok();

    for (method, suffix, operation) in refusing_routes() {
        let path = space.at(&fill_with_nothing(suffix));
        let request = by_provider.request(method.parse().expect("an HTTP method"), &path);
        let refused = Client::send(request.json(&json!({}))).await;
        let says_why = *method != "HEAD" && *operation != "searchLibrarySyncCards";
        if refused.status != StatusCode::UNAUTHORIZED
            || (says_why && refused.error_reason() != "password_sign_in_required")
            || space.named_in(&refused.text())
        {
            violations
                .0
                .push(format!("{operation}: {:?}", answer(&refused)));
        }
    }
    for rest in [
        format!("/containers/{}/files/{}", space.board.id, space.file),
        "/archive/export".to_owned(),
        format!("/search?q={SECRET}"),
        format!("/boards/search?q={SECRET}"),
        "/audit".to_owned(),
    ] {
        let refused = by_provider.get(&space.at(&rest)).await;
        if refused.status != StatusCode::UNAUTHORIZED || space.named_in(&refused.text()) {
            violations
                .0
                .push(format!("GET {rest}: {:?}", answer(&refused)));
        }
    }
    violations.resources(&by_provider, &space, root).await;
    violations.what_is_found(&by_provider, &space, root).await;
    let found = by_provider.get("/users/me/deletion").await;
    found.check_ok();
    let (wiki, course) = (&space.page.container_id, &space.course.id);
    let boards = [&space.board.id, &space.managed.id, wiki, course];
    if boards.iter().any(|board| found.text().contains(*board)) {
        violations
            .0
            .push(format!("GET /users/me/deletion: {}", found.text()));
    }
    let counted = counted_for_deletion(&by_provider).await;
    assert_eq!(counted, Value::Null, "the space's boards are not counted");
    violations.told(&by_provider, &space).await;

    // What stays open: the link anybody reads, and the space to the password.
    let link = format!("/shared/{}?readToken={token}", space.board.id);
    ts.anonymous().get(&link).await.check_ok();
    check_reached_by(&space, &space.owner).await;

    // The session that was refused all of that gives the password, and reaches it.
    let confirmed = having_confirmed_the_password(&ts, &by_provider).await;
    confirmed.get(&format!("/w/{root}")).await.check_ok();
    check_a_confirmed_session_reaches_it(&space, &confirmed).await;
    ts.teardown().await;
    violations.none("a provider's session reaches something of a space that takes the password");
}

/// What a session confirmed is its own account's password, and opens that account's
/// own space: to the space of another account it is the session of somebody who is
/// not its owner, as it was. A colleague's session made through a provider that gave
/// the colleague's password reaches the colleague's space, and of the owner's no
/// route, no search, no list, no archive, no audit log and no change told.
#[tokio::test]
async fn a_confirmed_password_opens_nothing_of_the_space_of_another_account() {
    let (ts, space) = a_server_with_a_space().await;
    let colleague_id = ts.client2.me().await.id;
    let by_provider = a_provider_session_of(&ts, &colleague_id, USER2_USERNAME).await;
    let confirmed = having_confirmed_the_password(&ts, &by_provider).await;
    let listed: Vec<UserWorkspace> = confirmed.get("/users/me/workspaces").await.ok_json();
    let own = listed.last().expect("the list is never empty");
    assert_eq!(own.kind, OrgKind::Personal, "{listed:?}");
    assert!(!own.password_required, "its own space is open: {own:?}");
    confirmed.get(&format!("/w/{}", own.id)).await.check_ok();

    a_board_read_by(&ts, &[&confirmed]).await;
    let who = ("a colleague who confirmed their password", Asker::Outsider);
    let (mut violations, root) = (Violations::default(), ROOT_WORKSPACE_ID);
    violations.routes(who, &confirmed, &space, root).await;
    violations.told(&confirmed, &space).await;
    check_reached_by(&space, &space.owner).await;
    ts.teardown().await;
    violations.none("a confirmed password opens something of another account's space");
}
