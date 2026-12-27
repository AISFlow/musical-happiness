//! Signing up with the name of an organization, and the links that let others into it.

use fvoci_model::{
    AuditAction, Container, ContainerMember, ContainerRole, ContainerVisibility,
    INVITATION_LIFETIME_MILLIS, Invitation, UserWorkspace, WorkspaceRole,
};
use fvoci_store::Store;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, ORG_NAME, PASSWORD, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WS,
    TestServer, UNKNOWN_ID, container_path,
};
use crate::own_space::workspaces_and_own;

/// The account `username` asks for when they register or accept a link.
fn account(username: &str) -> Value {
    json!({
        "username": username,
        "email": format!("{username}@sample.com"),
        "password": PASSWORD,
    })
}

/// Registers `username`, who starts the organization `organization_name`.
async fn register(th: &TestServer, username: &str, organization_name: &str) -> ApiResponse {
    let mut registration = account(username);
    registration["organizationName"] = json!(organization_name);
    th.anonymous().post("/register", &registration).await
}

/// Accepts the link of `token` as the client's user.
async fn accept(client: &Client, token: &str) -> ApiResponse {
    let body = json!({"token": token});
    client.post("/invitations/accept", &body).await
}

/// Accepts the link of `token` without a session, with the account `username` to make.
async fn accept_as(th: &TestServer, token: &str, username: &str) -> ApiResponse {
    let body = json!({"token": token, "account": account(username)});
    th.anonymous().post("/invitations/accept", &body).await
}

/// Lets a newcomer in by the link of `token`, and signs them in.
async fn let_in(th: &TestServer, token: &str, username: &str) -> Client {
    accept_as(th, token, username).await.check_ok();
    th.login(username, PASSWORD).await
}

/// Looks at the link of `token`.
async fn preview(client: &Client, token: &str) -> ApiResponse {
    let body = json!({"token": token});
    client.post("/invitations/preview", &body).await
}

/// What an answer says, without what names the one request.
fn said(response: &ApiResponse) -> (StatusCode, Value) {
    let mut body: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
    if let Some(object) = body.as_object_mut() {
        object.remove("instance");
        object.remove("requestId");
    }
    (response.status, body)
}

/// What looking at a link that does not exist is answered with.
async fn no_link(th: &TestServer) -> (StatusCode, Value) {
    let no_link = said(&preview(&th.anonymous(), "no-such-link").await);
    assert_eq!(no_link.0, StatusCode::NOT_FOUND, "{no_link:?}");
    no_link
}

/// Asks for a link into the root workspace.
async fn ask_for_a_link(client: &Client, body: &Value) -> ApiResponse {
    client.post(&format!("{ROOT_WS}/invitations"), body).await
}

/// Makes a link for members into the root workspace, over the route.
async fn member_link(client: &Client) -> Invitation {
    let made = ask_for_a_link(client, &json!({"role": "member"})).await;
    made.created_json()
}

/// The token of a link that was just made.
fn token_of(link: &Invitation) -> &str {
    link.token.as_deref().expect("the token of a new link")
}

/// How often the link was used, as text.
async fn uses(th: &TestServer, link: &Invitation) -> String {
    of_the_link(th, link, "uses").await
}

/// One column of a link, as text.
async fn of_the_link(th: &TestServer, link: &Invitation, column: &str) -> String {
    let query = format!(
        "SELECT CAST({column} AS TEXT) FROM invitations WHERE CAST(id AS TEXT) = '{}'",
        link.id
    );
    let mut read = th.app.store().texts_unchecked(&query).await;
    let read = read.as_mut().expect("the link is read");
    assert_eq!(read.len(), 1, "one such link");
    read.remove(0)
}

async fn rows(store: &Store, table: &str) -> i64 {
    let rows = store.count_rows(table).await;
    rows.expect("the rows are counted")
}

/// How many links the server has stored.
async fn links(th: &TestServer) -> i64 {
    rows(&th.app.store().system(), "invitations").await
}

async fn registered(th: &TestServer) -> i64 {
    let users = th.app.registered_user_count().await;
    users.expect("the users are counted")
}

/// A server that holds one organization takes registrations until it has its first user, and
/// says so to the page that offers to register.
#[tokio::test]
async fn a_server_takes_registrations_until_it_has_its_organization() {
    let th = Setup::native().start().await;
    let options = th.anonymous().get("/login-options").await.value();
    assert_eq!(options["registrationOpen"], json!(true), "{options}");
    let first = register(&th, "first", "  The Firm ").await;
    first.check_created();

    let options = th.anonymous().get("/login-options").await.value();
    assert_eq!(options["registrationOpen"], json!(false), "{options}");
    assert_eq!(options["organization"]["name"], json!("The Firm"));
    let refused = register(&th, "second", "Another Firm").await;
    refused.check_status(StatusCode::FORBIDDEN);
    assert_eq!(refused.error_reason(), "invitation_required");
    let kind = "/problems/invitation-required";
    assert_eq!(refused.problem_type(), kind, "a kind of its own");
    // Nobody registers after the first user, whatever they send: no word about the
    // request, and no password hashed.
    for body in [json!({}), json!({"username": "first", "password": "x"})] {
        let refused = th.anonymous().post("/register", &body).await;
        refused.check_status(StatusCode::FORBIDDEN);
        assert_eq!(refused.error_reason(), "invitation_required", "{body}");
        assert_eq!(refused.refused_places(), Vec::<String>::new(), "{body}");
    }
    assert_eq!(registered(&th).await, 1, "nobody else got in");
    // Nothing of the refused ones is there: no second organization, and the first
    // keeps its name, which is its first workspace's too, without the white space.
    let first = th.login("first", PASSWORD).await;
    let (workspaces, _own) = workspaces_and_own(&first).await;
    assert_eq!(workspaces.len(), 1, "{workspaces:?}");
    assert_eq!(workspaces[0].name, "The Firm");
    assert_eq!(workspaces[0].role, WorkspaceRole::Admin);
    th.teardown().await;
}

/// Two who signed up on a server where everybody starts an organization
/// (`org_creation` is `open`): the server, and each of them with the workspace they
/// started. Alice also has a board there that is open to its members.
struct TwoOrganizations {
    th: TestServer,
    alpha: UserWorkspace,
    board: Container,
    bob: Client,
    beta: UserWorkspace,
    alice: Client,
}

async fn two_organizations() -> TwoOrganizations {
    let th = Setup::native()
        .on_an_empty_database()
        .configure(|config| "open".clone_into(&mut config.org_creation))
        .start()
        .await;
    for (username, name) in [("alice", "Alpha"), ("bob", "Beta")] {
        let options = th.anonymous().get("/login-options").await.value();
        assert_eq!(options["registrationOpen"], json!(true), "{options}");
        let made: Value = register(&th, username, name).await.created_json();
        let first = json!(username == "alice");
        assert_eq!(made["isAdmin"], first, "only the first administers");
    }
    let alice = th.login("alice", PASSWORD).await;
    let bob = th.login("bob", PASSWORD).await;
    let of = async |client: &Client| -> UserWorkspace {
        let (mut workspaces, _own) = workspaces_and_own(client).await;
        assert_eq!(workspaces.len(), 1, "the one they started: {workspaces:?}");
        workspaces.remove(0)
    };
    let (alpha, beta) = (of(&alice).await, of(&bob).await);
    let open = json!({"workspaceId": alpha.id, "visibility": "open", "title": "Open"});
    let made = alice.post(&format!("/w/{}/boards", alpha.id), &open).await;
    let board: Container = made.created_json();
    assert_eq!(board.visibility, ContainerVisibility::Open, "{board:?}");
    TwoOrganizations {
        th,
        alpha,
        board,
        bob,
        beta,
        alice,
    }
}

/// On a server where everybody starts an organization, two who sign up have one each,
/// and neither reaches anything of the other's.
#[tokio::test]
async fn where_everybody_starts_an_organization_each_has_one_of_their_own() {
    let two = two_organizations().await;
    let (th, alpha, beta) = (&two.th, &two.alpha, &two.beta);
    assert_eq!((alpha.name.as_str(), beta.name.as_str()), ("Alpha", "Beta"));
    assert_ne!(alpha.org_id, beta.org_id, "two organizations");
    assert_eq!(beta.role, WorkspaceRole::Admin);

    // Each works in their own, and the other's is not there for them.
    for path in [
        format!("/w/{}", alpha.id),
        format!("/w/{}/boards", alpha.id),
        format!("/w/{}/users", alpha.id),
        container_path(&two.board),
    ] {
        two.bob.get(&path).await.check_not_found();
    }
    let boards = two.bob.get(&format!("/w/{}/boards", beta.id)).await;
    let boards: Vec<Container> = boards.ok_json();
    assert_eq!(boards, Vec::new(), "nothing of Alpha in Beta");

    // Behind the wall, each organization has its own rows and none of the other's.
    for (org_id, boards) in [(&alpha.org_id, 1), (&beta.org_id, 0)] {
        let store = th.app.store().for_org(org_id).expect("an identifier");
        for (table, expected) in [
            ("organizations", 1),
            ("workspaces", 1),
            ("organization_members", 1),
            ("workspace_members", 1),
            ("containers", boards),
        ] {
            assert_eq!(rows(&store, table).await, expected, "{table} of {org_id}");
        }
    }

    // An account is the server's, not an organization's: a name is taken across them.
    let mut taken = account("ALICE");
    taken["email"] = json!("other@sample.com");
    taken["organizationName"] = json!("Gamma");
    let taken = th.anonymous().post("/register", &taken).await;
    taken.check_status(StatusCode::CONFLICT);
    assert_eq!(taken.error_reason(), "username_taken");
    // The two organizations, the system's own, and the space of each of the two
    // accounts: the one that was refused has none.
    let organizations = rows(&th.app.store().system(), "organizations").await;
    assert_eq!(
        organizations, 5,
        "a refused registration leaves none behind"
    );
    two.th.teardown().await;
}

/// Somebody of another organization who accepts a link for members becomes a member of
/// the link's workspace and of its organization, and stays what they are in their own.
#[tokio::test]
async fn who_accepts_a_link_of_another_organization_is_a_member_of_both() {
    let two = two_organizations().await;
    let (alpha, beta, bob) = (&two.alpha, &two.beta, &two.bob);
    let board = container_path(&two.board);
    bob.get(&board).await.check_not_found();

    let invitations = format!("/w/{}/invitations", alpha.id);
    let link = two
        .alice
        .post(&invitations, &json!({"role": "member"}))
        .await;
    let link: Invitation = link.created_json();
    let accepted: Value = accept(bob, token_of(&link)).await.ok_json();
    assert_eq!(accepted, json!({"workspaceId": alpha.id}));
    let (mut workspaces, _own) = workspaces_and_own(bob).await;
    workspaces.sort_by(|a, b| a.name.cmp(&b.name));
    let seen = workspaces
        .iter()
        .map(|one| (&*one.name, &one.org_id, one.role));
    assert_eq!(
        seen.collect::<Vec<_>>(),
        [
            ("Alpha", &alpha.org_id, WorkspaceRole::Member),
            ("Beta", &beta.org_id, WorkspaceRole::Admin),
        ]
    );
    bob.get(&board).await.check_ok();
    let alphas = two.th.app.store().for_org(&alpha.org_id);
    let alphas = alphas.expect("an identifier");
    let members = rows(&alphas, "organization_members").await;
    assert_eq!(members, 2, "a member of the organization too");
    two.th.teardown().await;
}

/// A workspace's administrator makes a link for members; nobody else does. The link's
/// token is told once and stored as its digest; whoever accepts the link, with a new
/// account or with the one they have, is a member of the workspace.
#[tokio::test]
async fn a_workspace_administrator_invites_members_by_a_link() {
    let th = Setup::native().start().await.init_basic().await;
    let admin = th.client.me().await;

    // Only an administrator of the workspace, and only for members.
    let for_members = json!({"role": "member"});
    ask_for_a_link(&th.client2, &for_members).await.check_error(
        StatusCode::FORBIDDEN,
        "only the administrators of the workspace invite its members",
    );
    let anonymous = ask_for_a_link(&th.anonymous(), &for_members).await;
    anonymous.check_unauthorized();
    let before = links(&th).await;
    for (body, place) in [
        (json!({"role": "admin"}), "/role"),
        (
            json!({"role": "member", "containerId": admin.id}),
            "/containerId",
        ),
        (
            json!({"role": "member", "containerRole": "editor"}),
            "/containerRole",
        ),
    ] {
        let refused = ask_for_a_link(&th.client, &body).await;
        refused.check_bad_request();
        assert_eq!(refused.refused_at(), place, "{body}");
    }
    assert_eq!(links(&th).await, before, "a refused request makes no link");

    let link = member_link(&th.client).await;
    assert_eq!(links(&th).await, before + 1);
    let token = token_of(&link);
    let secret = fvoci_server::auth::secret::SECRET_LENGTH;
    assert_eq!(token.len(), secret, "256 random bits: {link:?}");
    assert_eq!(link.workspace_id, ROOT_WORKSPACE_ID);
    assert_eq!(link.role, WorkspaceRole::Member);
    assert_eq!(link.created_by, admin.id);
    let lifetime = link.expires_at - link.created_at;
    assert_eq!(lifetime, INVITATION_LIFETIME_MILLIS);
    assert_eq!((link.max_uses, link.uses), (None, 0), "as often as used");
    assert_eq!((&link.container_id, link.container_role), (&None, None));

    // The store has the digest of the token, and the token nowhere.
    let stored = of_the_link(&th, &link, "token_hash").await;
    assert_eq!(stored.len(), 64, "a SHA-256 digest in hexadecimal");
    assert!(!stored.contains(token) && stored != token);

    // Somebody without an account accepts with one to make. It signs nobody in.
    let here = json!({"workspaceId": ROOT_WORKSPACE_ID});
    let accepted = accept_as(&th, token, "newcomer").await;
    assert_eq!(accepted.ok_json::<Value>(), here);
    assert_eq!(accepted.set_cookies(), Vec::<&str>::new());
    let newcomer = th.login("newcomer", PASSWORD).await;
    assert!(!newcomer.me().await.is_admin);
    let (workspaces, _own) = workspaces_and_own(&newcomer).await;
    assert_eq!(workspaces.len(), 1, "the link's: {workspaces:?}");
    assert_eq!(workspaces[0].id, ROOT_WORKSPACE_ID);
    assert_eq!(workspaces[0].role, WorkspaceRole::Member);
    assert_eq!(workspaces[0].name, ORG_NAME);
    assert_eq!(uses(&th, &link).await, "1");

    // Who is a member already is let in again, and uses nothing of the link; a role
    // above a member's stays what it is.
    for client in [&newcomer, &th.client] {
        assert_eq!(accept(client, token).await.ok_json::<Value>(), here);
    }
    assert_eq!(uses(&th, &link).await, "1");
    assert_eq!(
        role_in_the_root(&th.client).await,
        Some(WorkspaceRole::Admin)
    );

    // The link lets in as many as use it.
    accept_as(&th, token, "another").await.check_ok();
    assert_eq!(uses(&th, &link).await, "2");
    th.teardown().await;
}

/// A request that accepts says who accepts in one way: a session, or an account to
/// make. Neither, and both, are refused for what they are, whatever the token.
#[tokio::test]
async fn a_request_that_accepts_has_a_session_or_an_account_to_make() {
    let th = Setup::native().start().await.init_basic().await;
    for token in [th.member_link().await, "no-link".to_owned()] {
        let both = json!({"token": token, "account": account("a-third")});
        let both = th.client2.post("/invitations/accept", &both).await;
        both.check_bad_request();
        assert_eq!(both.refused_at(), "/account");
        accept(&th.anonymous(), &token).await.check_unauthorized();
    }
    th.teardown().await;
}

/// Whoever holds a link sees where it leads and who made it, signed in or not, and
/// nothing else: a name each. Looking uses nothing of the link.
#[tokio::test]
async fn a_link_shows_whoever_holds_it_where_it_leads_and_who_made_it() {
    let th = Setup::native().start().await.init_basic().await;
    let admin = th.client.me().await.username;
    let link = member_link(&th.client).await;
    let token = token_of(&link);
    let expected = json!({"workspaceName": ORG_NAME, "inviterName": admin, "ssoRequired": false});
    for client in [&th.anonymous(), &th.client2] {
        assert_eq!(preview(client, token).await.ok_json::<Value>(), expected);
    }
    let name = json!({"customName": "Ada Lovelace"});
    th.client.patch("/users/me", &name).await.check_ok();
    let shown: Value = preview(&th.anonymous(), token).await.ok_json();
    assert_eq!(shown["inviterName"], json!("Ada Lovelace"), "{shown}");
    assert_eq!(uses(&th, &link).await, "0");
    th.teardown().await;
}

/// A token that lets nobody in is answered in one way, whatever is wrong with it and
/// whoever asks: no such link, one that ended, and one whose maker may no longer
/// invite. Nothing is stored for it.
#[tokio::test]
async fn a_link_that_lets_nobody_in_answers_as_no_link_at_all() {
    let th = Setup::native().start().await.init_basic().await;
    let third = th.add_user("third").await;
    let users = registered(&th).await;
    let store = async |statement: String| {
        let stored = th.app.store().execute_unchecked(&statement).await;
        stored.expect("the store takes the statement");
    };

    let ended = member_link(&th.client).await;
    store(format!(
        "UPDATE invitations SET expires_at = created_at WHERE CAST(id AS TEXT) = '{}'",
        ended.id
    ))
    .await;
    // The maker of this one stops administering the workspace after making it.
    store(format!(
        "UPDATE workspace_members SET role = 'admin' WHERE CAST(user_id AS TEXT) = '{}'",
        third.me().await.id
    ))
    .await;
    let orphaned = member_link(&third).await;
    th.me_as_no_admin(&third).await;

    let expected = no_link(&th).await;
    let unknown = fvoci_server::auth::secret::new_secret();
    for (case, token) in [
        ("no such link", unknown.as_str()),
        ("no token", ""),
        ("an ended link", token_of(&ended)),
        ("a link of a former administrator", token_of(&orphaned)),
    ] {
        for answer in [
            accept(&th.client2, token).await,
            accept_as(&th, token, "nobody").await,
            preview(&th.anonymous(), token).await,
        ] {
            answer.check_not_found();
            assert_eq!(answer.error_reason(), "invitation_unavailable", "{case}");
            let kind = "/problems/invitation-unavailable";
            assert_eq!(answer.problem_type(), kind, "{case}");
            assert_eq!(said(&answer), expected, "{case}: one answer for all");
        }
    }
    assert_eq!(registered(&th).await, users, "no account was made");
    for link in [&ended, &orphaned] {
        assert_eq!(uses(&th, link).await, "0");
    }
    th.teardown().await;
}

/// Makes a board (`boards`) or a wiki (`wikis`) for the invited only in the workspace at
/// `ws`, as `client`, who is its admin.
async fn private_in(client: &Client, ws: &str, kinds: &str, title: &str) -> Container {
    let body = json!({"visibility": "private", "title": title});
    let made = client.post(&format!("{ws}/{kinds}"), &body).await;
    made.created_json()
}

/// Makes a board for the invited only in the root workspace, as `client`.
async fn private_board(client: &Client, title: &str) -> Container {
    private_in(client, ROOT_WS, "boards", title).await
}

/// Asks for a link that invites a guest to the board, in `role` if one is named.
async fn ask_for_a_guest_link(client: &Client, board_id: &str, role: Option<&str>) -> ApiResponse {
    let mut body = json!({"role": "guest", "containerId": board_id});
    if let Some(role) = role {
        body["containerRole"] = json!(role);
    }
    ask_for_a_link(client, &body).await
}

/// Makes a link that invites a guest to the board, as an editor.
async fn guest_link(client: &Client, board_id: &str) -> Invitation {
    let made = ask_for_a_guest_link(client, board_id, None).await;
    made.created_json()
}

async fn role_in_the_root(client: &Client) -> Option<WorkspaceRole> {
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    let root = workspaces.iter().find(|one| one.id == ROOT_WORKSPACE_ID);
    root.map(|workspace| workspace.role)
}

/// The members of the board, as `client` reads them.
async fn members_of(client: &Client, board: &Container) -> Vec<ContainerMember> {
    let members = format!("{}/members", container_path(board));
    client.get(&members).await.ok_json()
}

/// The titles of the boards of the root workspace that `client` is shown.
async fn board_titles(client: &Client) -> Vec<String> {
    let listed = client.get(&format!("{ROOT_WS}/boards")).await;
    let listed: Vec<Container> = listed.ok_json();
    listed.into_iter().map(|one| one.title).collect()
}

/// The links of the root workspace as `client` is answered them, by identifier.
async fn listed(client: &Client) -> Vec<String> {
    let answer = client.get(&format!("{ROOT_WS}/invitations")).await;
    let links: Vec<Invitation> = answer.ok_json();
    let text = answer.text();
    assert!(!text.contains("\"token\""), "listed with a token: {text}");
    links.into_iter().map(|link| link.id).collect()
}

/// Who adds the members of a board invites a guest to it, and nobody else does: the
/// refusals say what the user may know of the board, and no more.
#[tokio::test]
async fn who_adds_the_members_of_a_board_asks_a_guest_to_it() {
    let th = Setup::native().start().await.init_basic().await;
    let third = th.add_user("third").await;
    let board = private_board(&th.client2, "Plans").await;
    let hidden = private_board(&th.client, "Not theirs").await;
    let elsewhere = private_in(&th.client2, TEST_WS, "boards", "Elsewhere").await;
    let template = json!({"visibility": "private", "title": "A template", "isTemplate": true});
    let template = th
        .client2
        .post(&format!("{ROOT_WS}/boards"), &template)
        .await;
    let template: Container = template.created_json();
    let before = links(&th).await;

    // What the request says.
    for (body, place) in [
        (json!({"role": "guest"}), "/containerId"),
        (
            json!({"role": "guest", "containerId": board.id, "containerRole": "admin"}),
            "/containerRole",
        ),
        (
            json!({"role": "guest", "containerId": template.id}),
            "/containerId",
        ),
    ] {
        let refused = ask_for_a_link(&th.client2, &body).await;
        refused.check_bad_request();
        assert_eq!(refused.refused_at(), place, "{body}");
    }

    // A board the user does not see, and one of another workspace, is not there.
    let absent = said(&ask_for_a_guest_link(&th.client2, UNKNOWN_ID, None).await);
    assert_eq!(absent.0, StatusCode::NOT_FOUND);
    for (case, client, board_id) in [
        ("a board for the invited, to who is not", &third, &board.id),
        ("another's board for the invited", &th.client2, &hidden.id),
        ("a board of another workspace", &th.client2, &elsewhere.id),
    ] {
        let refused = said(&ask_for_a_guest_link(client, board_id, None).await);
        assert_eq!(refused, absent, "{case}");
    }
    // Who is on the board and does not add its members is refused.
    let third_id = third.me().await.id;
    let editor = ContainerMember::new(&board.id, &third_id, ContainerRole::Editor);
    let added = th.client2.add_member_in(ROOT_WORKSPACE_ID, &editor).await;
    added.check_ok();
    let refused = ask_for_a_guest_link(&third, &board.id, None).await;
    refused.check_error(
        StatusCode::FORBIDDEN,
        "only who adds the members of the board invites guests to it",
    );
    assert_eq!(links(&th).await, before, "a refused request makes no link");

    // An admin of the board, who is no administrator of the workspace; and an
    // administrator of the workspace, who is not on the board.
    let link = guest_link(&th.client2, &board.id).await;
    assert_eq!(link.role, WorkspaceRole::Guest);
    assert_eq!(link.container_id.as_deref(), Some(board.id.as_str()));
    assert_eq!(
        link.container_role,
        Some(ContainerRole::Editor),
        "unless said"
    );
    assert_eq!((link.max_uses, link.uses), (Some(1), 0), "for one person");
    let lifetime = link.expires_at - link.created_at;
    assert_eq!(lifetime, INVITATION_LIFETIME_MILLIS);
    assert_eq!(token_of(&link).len(), 43);
    let link = ask_for_a_guest_link(&th.client, &board.id, Some("viewer")).await;
    let link: Invitation = link.created_json();
    assert_eq!(link.container_role, Some(ContainerRole::Viewer));
    th.teardown().await;
}

/// Whoever accepts a link for a guest is on its board and a guest of the workspace: the
/// board and nothing else of it, and no member of its organization. The link lets one
/// in, and then answers as no link at all.
#[tokio::test]
async fn a_guest_comes_in_by_a_link_onto_one_board() {
    let th = Setup::native().start().await.init_basic().await;
    let board = private_board(&th.client2, "Plans").await;
    let other = private_board(&th.client2, "Not for guests").await;
    let link = guest_link(&th.client2, &board.id).await;
    let token = token_of(&link);
    let inviter = th.client2.me().await;

    let shown: Value = preview(&th.anonymous(), token).await.ok_json();
    assert_eq!(
        shown,
        json!({"workspaceName": ORG_NAME, "inviterName": inviter.username,
            "containerTitle": "Plans", "containerKind": "board", "ssoRequired": false})
    );
    let members_of_the_organization = async || {
        let members = "SELECT 'member' FROM organization_members AS m \
             JOIN organizations AS o ON o.id = m.org_id WHERE o.owner_id IS NULL";
        let members = th.app.store().system().texts_unchecked(members).await;
        members.expect("the members are counted").len()
    };
    let before = members_of_the_organization().await;

    let accepted: Value = accept_as(&th, token, "visitor").await.ok_json();
    assert_eq!(
        accepted,
        json!({"workspaceId": ROOT_WORKSPACE_ID, "containerId": board.id, "containerKind": "board"})
    );
    let visitor = th.login("visitor", PASSWORD).await;
    assert_eq!(role_in_the_root(&visitor).await, Some(WorkspaceRole::Guest));
    let after = members_of_the_organization().await;
    assert_eq!(after, before, "a guest is no member of the organization");
    visitor.get(&container_path(&board)).await.check_ok();
    let mut members = members_of(&visitor, &board).await;
    members.retain(|member| member.user_id != inviter.id);
    assert_eq!(members.len(), 1, "the guest: {members:?}");
    assert_eq!(members[0].role, ContainerRole::Editor, "{members:?}");
    visitor.get(&container_path(&other)).await.check_not_found();
    assert_eq!(board_titles(&visitor).await, ["Plans"], "no other");

    // Used up, for whoever looks at it or accepts it.
    let expected = no_link(&th).await;
    for answer in [
        preview(&th.anonymous(), token).await,
        accept_as(&th, token, "second").await,
        accept(&th.client, token).await,
        accept(&visitor, token).await,
    ] {
        assert_eq!(said(&answer), expected, "used up");
    }
    assert_eq!(uses(&th, &link).await, "1", "one use");
    th.teardown().await;
}

/// The links of a workspace are listed and revoked by its administrators, and by
/// anybody else their own; revoked, a link answers as no link at all.
#[tokio::test]
async fn links_are_listed_and_revoked_by_who_made_them_and_by_the_administrators() {
    let th = Setup::native().start().await.init_basic().await;
    let board = private_board(&th.client2, "Plans").await;
    let invitations = format!("{ROOT_WS}/invitations");
    let already = listed(&th.client).await;

    let for_members = member_link(&th.client).await;
    let theirs = guest_link(&th.client2, &board.id).await;
    let another = guest_link(&th.client2, &board.id).await;
    let newest = [&another, &theirs, &for_members].map(|link| link.id.clone());
    let expected = [&newest[..], &already].concat();
    assert_eq!(listed(&th.client).await, expected, "all, the newest first");
    assert_eq!(listed(&th.client2).await, newest[..2], "their own");
    th.anonymous().get(&invitations).await.check_unauthorized();

    // A link that is not theirs to revoke answers as one that is not there.
    let revoke =
        async |client: &Client, id: &str| client.delete(&format!("{invitations}/{id}")).await;
    let absent = said(&revoke(&th.client2, UNKNOWN_ID).await);
    assert_eq!(absent.0, StatusCode::NOT_FOUND);
    for id in [for_members.id.as_str(), "no identifier"] {
        assert_eq!(said(&revoke(&th.client2, id).await), absent, "{id}");
    }
    assert_eq!(listed(&th.client).await, expected, "nothing was revoked");

    // Their own, and any by an administrator.
    revoke(&th.client2, &theirs.id).await.check_no_content();
    assert_eq!(said(&revoke(&th.client2, &theirs.id).await), absent, "once");
    revoke(&th.client, &another.id).await.check_no_content();
    revoke(&th.client, &for_members.id).await.check_no_content();
    assert_eq!(listed(&th.client).await, already);
    assert_eq!(listed(&th.client2).await, Vec::<String>::new());

    // Revoked, each lets nobody in and shows nothing.
    for link in [&for_members, &theirs, &another] {
        assert!(lets_nobody_in(&th, token_of(link)).await);
    }
    th.teardown().await;
}

/// Whether the link of `token` answers as no link at all, to who looks at it and to who
/// accepts it: status and body.
async fn lets_nobody_in(th: &TestServer, token: &str) -> bool {
    let no_link = no_link(th).await;
    let looked = preview(&th.anonymous(), token).await;
    if looked.status == StatusCode::OK {
        return false;
    }
    assert_eq!(said(&looked), no_link, "looked at");
    // Accepting agrees, and makes no account.
    let accepted = accept_as(th, token, "nobody").await;
    assert_eq!(said(&accepted), no_link, "accepted");
    true
}

/// A link for a guest lets nobody in from the moment who made it could not make it: the
/// maker stops adding the board's members, or the board goes. It answers as no link at
/// all then.
#[tokio::test]
async fn a_link_for_a_guest_lets_in_while_its_maker_may_still_invite() {
    let th = Setup::native().start().await.init_basic().await;
    let third = th.add_user("third").await;
    let board = private_board(&th.client2, "Plans").await;
    let link = guest_link(&th.client2, &board.id).await;
    let token = token_of(&link);
    let users = registered(&th).await;

    // The maker hands the board to somebody else and stays as an editor.
    let third_id = third.me().await.id;
    let admin = ContainerMember::new(&board.id, &third_id, ContainerRole::Admin);
    let added = th.client2.add_member_in(ROOT_WORKSPACE_ID, &admin).await;
    added.check_ok();
    let maker_id = th.client2.me().await.id;
    let make_the_maker = async |role: ContainerRole| {
        let member = format!("{}/members/{maker_id}", container_path(&board));
        let as_member = ContainerMember::new(&board.id, &maker_id, role);
        third.put(&member, &as_member).await.check_ok();
    };
    make_the_maker(ContainerRole::Editor).await;
    assert!(lets_nobody_in(&th, token).await, "no admin of the board");
    // Listed all the same, to be revoked.
    assert_eq!(listed(&th.client2).await.len(), 1);
    make_the_maker(ContainerRole::Admin).await;
    // An admin of the board again.
    preview(&th.anonymous(), token).await.check_ok();

    // The board goes to the trash, and its links with it, for good.
    let deleted = th.client2.delete(&container_path(&board)).await;
    deleted.check_no_content();
    assert!(lets_nobody_in(&th, token).await, "no board");
    assert_eq!(listed(&th.client2).await, Vec::<String>::new());
    assert_eq!(registered(&th).await, users, "no account was made");
    th.teardown().await;
}

/// A workspace's administrators say whether guests are invited to its boards. Turned
/// off, no link for a guest is made and those there are revoked, for good; members are
/// invited as before, and who is a guest stays one.
#[tokio::test]
async fn a_workspace_stops_inviting_guests_and_its_links_for_them_go() {
    let th = Setup::native().start().await.init_basic().await;
    let board = private_board(&th.client2, "Plans").await;
    let used = guest_link(&th.client2, &board.id).await;
    let visitor = let_in(&th, token_of(&used), "visitor").await;
    let for_a_guest = guest_link(&th.client2, &board.id).await;
    let token = token_of(&for_a_guest);
    let mut links_for_members = listed(&th.client).await;
    links_for_members.retain(|id| id != &for_a_guest.id);
    let for_members = member_link(&th.client).await;
    links_for_members.insert(0, for_members.id.clone());
    assert!(!lets_nobody_in(&th, token).await);

    let path = format!("{ROOT_WS}/guest-invitations");
    let switch = async |client: &Client, body: Value| client.put(&path, &body).await;
    let refused = switch(&th.client2, json!({"enabled": false})).await;
    refused.check_error(
        StatusCode::FORBIDDEN,
        "only the administrators of the workspace say whether guests are invited",
    );
    let refused = switch(&visitor, json!({"enabled": false})).await;
    refused.check_not_found();
    switch(&th.client, json!({})).await.check_bad_request();
    assert!(!lets_nobody_in(&th, token).await, "nothing was switched");

    let off: Value = switch(&th.client, json!({"enabled": false}))
        .await
        .ok_json();
    assert_eq!(off["guestInvitations"], json!(false));
    assert_eq!(off["id"], json!(ROOT_WORKSPACE_ID));
    assert!(lets_nobody_in(&th, token).await, "switched off");
    for client in [&th.client, &th.client2] {
        let refused = ask_for_a_guest_link(client, &board.id, None).await;
        refused.check_error(
            StatusCode::FORBIDDEN,
            "guests are not invited to the boards of this workspace",
        );
    }
    // The links for members are as they were, the one for a guest is gone.
    assert_eq!(listed(&th.client).await, links_for_members);
    assert!(!lets_nobody_in(&th, token_of(&for_members)).await);
    // Who is a guest already stays one, on their board.
    visitor.get(&container_path(&board)).await.check_ok();

    let on: Value = switch(&th.client, json!({"enabled": true})).await.ok_json();
    assert_eq!(on["guestInvitations"], json!(true));
    assert!(lets_nobody_in(&th, token).await, "revoked for good");
    let anew = guest_link(&th.client2, &board.id).await;
    assert!(!lets_nobody_in(&th, token_of(&anew)).await);
    th.teardown().await;
}

/// A link raises what somebody is in the workspace and never lowers it: a member who
/// accepts a guest's link is on the board and a member still, a guest who accepts a
/// members' link is a member with the boards they were on, and who has all a link
/// gives uses nothing of it.
#[tokio::test]
async fn a_link_never_lowers_what_somebody_is_in_the_workspace() {
    let th = Setup::native().start().await.init_basic().await;
    let board = private_board(&th.client, "Plans").await;
    let check_roles = async |client: &Client, workspace: WorkspaceRole, on_it: ContainerRole| {
        assert_eq!(role_in_the_root(client).await, Some(workspace));
        let user_id = client.me().await.id;
        let members = members_of(&th.client, &board).await;
        let member = members.iter().find(|member| member.user_id == user_id);
        assert_eq!(member.map(|member| member.role), Some(on_it), "{members:?}");
    };

    // The admin of the board, an administrator of the workspace, accepts a link to it as
    // a viewer: nothing changes, and the link is still there for somebody else.
    let as_viewer = ask_for_a_guest_link(&th.client, &board.id, Some("viewer")).await;
    let as_viewer: Invitation = as_viewer.created_json();
    accept(&th.client, token_of(&as_viewer)).await.check_ok();
    check_roles(&th.client, WorkspaceRole::Admin, ContainerRole::Admin).await;
    assert_eq!(uses(&th, &as_viewer).await, "0");

    // A member of the workspace accepts it: on the board, a member still.
    let accepted: Value = accept(&th.client2, token_of(&as_viewer)).await.ok_json();
    assert_eq!(
        accepted,
        json!({"workspaceId": ROOT_WORKSPACE_ID, "containerId": board.id, "containerKind": "board"})
    );
    check_roles(&th.client2, WorkspaceRole::Member, ContainerRole::Viewer).await;

    // A guest of the board accepts a link for members: a member, with the board.
    let as_editor = guest_link(&th.client, &board.id).await;
    let visitor = let_in(&th, token_of(&as_editor), "visitor").await;
    check_roles(&visitor, WorkspaceRole::Guest, ContainerRole::Editor).await;
    let for_members = member_link(&th.client).await;
    accept(&visitor, token_of(&for_members)).await.check_ok();
    check_roles(&visitor, WorkspaceRole::Member, ContainerRole::Editor).await;
    assert_eq!(uses(&th, &for_members).await, "1");
    // And a guest's link after that does not make them a guest again.
    let again = guest_link(&th.client, &board.id).await;
    accept(&visitor, token_of(&again)).await.check_ok();
    check_roles(&visitor, WorkspaceRole::Member, ContainerRole::Editor).await;
    assert_eq!(uses(&th, &again).await, "0", "nothing to give");
    th.teardown().await;
}

/// A workspace's administrator who manages a board and does not read it puts nobody on
/// it off the record: whoever accepts their link for a guest is recorded as added to
/// the board by them, as whom they add themselves is. A link of somebody who is on the
/// board is not recorded, and neither is an acceptance that gives no role on it.
#[tokio::test]
async fn a_guest_let_in_by_a_manager_who_does_not_read_the_board_is_on_the_record() {
    let th = Setup::native().start().await.init_basic().await;
    let (manager_id, member_id) = (th.client.me().await.id, th.client2.me().await.id);
    let board = private_board(&th.client2, "Not the administrator's").await;
    let cards = format!("{ROOT_WS}/boards/{}/cards", board.id);
    th.client.get(&cards).await.check_not_found();
    let records = async || {
        let log = th.app.store().get_audit_log(ROOT_WORKSPACE_ID).await;
        let log = log.expect("the audit log is read").into_iter();
        log.map(|entry| {
            let actor = entry.actor.person_id().unwrap_or_default().to_owned();
            (actor, entry.action, entry.target_id, entry.subject_id)
        })
        .collect::<Vec<_>>()
    };

    // By a link of who is on the board: nothing to record.
    let by_a_member = guest_link(&th.client2, &board.id).await;
    let_in(&th, token_of(&by_a_member), "asked-by-a-member").await;
    assert_eq!(records().await, [], "a member's guest is not recorded");

    // By a link of the administrator, who is not: recorded when it is accepted, not
    // when it is made.
    let by_the_manager = guest_link(&th.client, &board.id).await;
    assert_eq!(by_the_manager.created_by, manager_id);
    assert_eq!(records().await, [], "a link alone puts nobody on the board");
    let guest = let_in(&th, token_of(&by_the_manager), "asked-by-the-manager").await;
    let guest_id = guest.me().await.id;
    let added = AuditAction::AddedToContainer;
    let record = (
        manager_id.clone(),
        added,
        board.id.clone(),
        guest_id.clone(),
    );
    assert_eq!(records().await, [record]);
    // The guest is on the board; the administrator still does not read it.
    let members = th.app.store().get_members_for_container(&board.id).await;
    let members = members.expect("the members of the board");
    for (user_id, is_on_it) in [(guest_id, true), (manager_id, false), (member_id, true)] {
        let found = members.iter().any(|member| member.user_id == user_id);
        assert_eq!(found, is_on_it, "{members:?}");
    }

    // Who has the role already is given none: another link of the administrator's,
    // accepted by the same guest, adds no record.
    let again = guest_link(&th.client, &board.id).await;
    accept(&guest, token_of(&again)).await.check_ok();
    assert_eq!(records().await.len(), 1, "nothing given, nothing recorded");
    th.teardown().await;
}

/// A guest is invited onto a wiki as onto a board: the link names the wiki, its maker
/// is who adds the wiki's members, the guest is at most an editor of it, and comes in
/// to that wiki and nothing else of the workspace, an open wiki among it. A wiki of
/// another workspace is no wiki to invite to.
#[tokio::test]
async fn a_guest_comes_in_by_a_link_onto_one_wiki() {
    let th = Setup::native().start().await.init_basic().await;
    let wiki = private_in(&th.client2, ROOT_WS, "wikis", "Handbook")
        .await
        .id;
    let open = json!({"visibility": "open", "title": "Open to the workspace"});
    let open = th.client2.post(&format!("{ROOT_WS}/wikis"), &open).await;
    let open: Container = open.created_json();
    let elsewhere = private_in(&th.client2, TEST_WS, "wikis", "").await.id;
    let refused = ask_for_a_guest_link(&th.client2, &wiki, Some("admin")).await;
    refused.check_bad_request();
    assert_eq!(refused.refused_at(), "/containerRole");
    let of_elsewhere = ask_for_a_guest_link(&th.client2, &elsewhere, None).await;
    let of_nothing = ask_for_a_guest_link(&th.client2, UNKNOWN_ID, None).await;
    of_elsewhere.check_not_found();
    assert_eq!(of_elsewhere.problem(), of_nothing.problem());
    // Who reads the wiki and does not add its members makes no link to it.
    let reader = th.add_user("wiki.reader").await;
    let reader_id = reader.me().await.id;
    let viewer = ContainerMember::new(&wiki, &reader_id, ContainerRole::Viewer);
    let added = th.client2.add_member_in(ROOT_WORKSPACE_ID, &viewer).await;
    added.check_ok();
    let refused = ask_for_a_guest_link(&reader, &wiki, None).await;
    refused.check_forbidden();

    let link = guest_link(&th.client2, &wiki).await;
    let shown: Value = preview(&th.anonymous(), token_of(&link)).await.ok_json();
    assert_eq!(shown["containerTitle"], json!("Handbook"));
    assert_eq!(shown["containerKind"], json!("wiki"));
    let accepted = accept_as(&th, token_of(&link), "wiki.guest").await;
    assert_eq!(
        accepted.ok_json::<Value>(),
        json!({"workspaceId": ROOT_WORKSPACE_ID, "containerId": wiki, "containerKind": "wiki"})
    );
    let guest = th.login("wiki.guest", PASSWORD).await;
    assert_eq!(role_in_the_root(&guest).await, Some(WorkspaceRole::Guest));
    let wikis: Vec<Container> = guest.get(&format!("{ROOT_WS}/wikis")).await.ok_json();
    let wikis: Vec<String> = wikis.into_iter().map(|one| one.id).collect();
    assert_eq!(wikis, std::slice::from_ref(&wiki), "the invited wiki alone");
    let pages = |wiki: &str| format!("{ROOT_WS}/wikis/{wiki}/pages");
    let page = json!({"title": "by the guest"});
    guest.post(&pages(&wiki), &page).await.check_created();
    for not_theirs in [&open.id, &elsewhere] {
        guest.get(&pages(not_theirs)).await.check_not_found();
    }
    assert_eq!(board_titles(&guest).await, Vec::<String>::new());
    th.teardown().await;
}
