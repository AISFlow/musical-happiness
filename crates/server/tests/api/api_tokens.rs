//! Personal API tokens over HTTP: made by a session and told once, opening what they
//! were given on the routes that take them, refused everywhere else, and ended with
//! their owner's sessions.

use fvoci_model::{AuditRecord, ContainerVisibility, IssuedApiToken};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, HIDDEN_WORKSPACE_ID, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID,
    TestServer,
};
use crate::fake_oidc::FakeProvider;
use crate::mcp::{called, listed, refused};
use crate::oidc::{org_of, server_for, set_provider};
use crate::sso::{Passwords, admin_through_provider, require_sso};
use crate::steps::Steps;
use crate::uploads::{tus_create_import, tus_head, tus_patch, tus_terminate};
use ContainerVisibility::Open;
use fvoci_store::testing::duration_sql;

/// Makes a token as `client` that reaches `workspaces`, with `scope`.
async fn make_token(client: &Client, scope: &str, workspaces: &[&str]) -> IssuedApiToken {
    let asked = json!({"name": "agent", "scope": scope, "workspaceIds": workspaces});
    let made = client.post("/users/me/api-tokens", &asked).await;
    made.created_json()
}

/// A client that sends `token` as its bearer token.
fn agent(ts: &TestServer, issued: &IssuedApiToken) -> Client {
    ts.client_with_token(&issued.token)
}

/// A token of the first user that reaches the test workspace with `scope`, whose agent
/// asks the steps under `who`.
async fn an_agent(ts: &TestServer, steps: &mut Steps, who: &str, scope: &str) -> Client {
    let agent = agent(
        ts,
        &make_token(&ts.client, scope, &[TEST_WORKSPACE_ID]).await,
    );
    steps.person(who, &agent);
    agent
}

/// What asks for a token that reads the root workspace for a year.
fn for_a_year() -> Value {
    json!({
        "name": "agent", "scope": "read", "workspaceIds": [ROOT_WORKSPACE_ID],
        "expiresInDays": 365,
    })
}

/// A server whose organization has a provider, the organization, and an administrator
/// of it who signed in through the provider.
async fn with_provider() -> (FakeProvider, TestServer, String, Client) {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let admin = admin_through_provider(&ts, &fake, &org_id).await;
    (fake, ts, org_id, admin)
}

/// Checks a refusal: the status and the reason.
#[track_caller]
fn check_refused(response: &ApiResponse, status: StatusCode, reason: &str) {
    let told = format!("{} {}", response.path, response.text());
    assert_eq!(response.status, status, "{told}");
    assert_eq!(response.error_reason(), reason, "{told}");
}

#[tokio::test]
async fn a_token_is_told_once_and_listed_by_its_prefix_alone() {
    let ts = Setup::native().start().await.init_basic().await;
    let issued = make_token(&ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    assert!(issued.token.starts_with("fvoci_pat_"), "{}", issued.token);
    assert!(issued.token.starts_with(&issued.api_token.token_prefix));
    let lasts = issued.api_token.expires_at - issued.api_token.created_at;
    assert_eq!(lasts, 90 * 86_400_000);

    let mut steps = Steps::of(&ts);
    steps.name_redacted("token", &issued.token);
    steps.name("id", &issued.api_token.id);
    // The token is never listed.
    let listed = r#"GET /users/me/api-tokens => 200 | without {token}
    | /0/id is "{id}" | /0/workspaces/0/workspaceId is "{workspace}""#;
    steps.run(listed).await;
    let stored = "SELECT token_hash FROM api_tokens";
    let stored = ts.app.store().texts_unchecked(stored).await;
    let stored = stored.expect("read");
    assert!(stored.iter().all(|hash| !hash.contains(&issued.token)));
    // Another's are not listed.
    let asked = "
member: GET /users/me/api-tokens => 200 | is []
member: DELETE /users/me/api-tokens/{id} => 404";
    steps.run(asked).await;

    ts.teardown().await;
}

#[tokio::test]
async fn a_token_is_given_only_what_its_maker_works_in() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("hidden", HIDDEN_WORKSPACE_ID);
    let asked = r#"
POST /users/me/api-tokens {"name": "agent", "scope": "read"} => 400
    | /errors is [{"pointer": "/workspaceIds", "reason": "required"}]
POST /users/me/api-tokens {"name": " ", "scope": "read", "workspaceIds": ["{workspace}"]} => 400
    | /errors is [{"pointer": "/name", "reason": "required"}]
POST /users/me/api-tokens
    {"name": "a", "scope": "read", "workspaceIds": ["{workspace}"], "expiresInDays": 366} => 400
    | /errors is [{"pointer": "/expiresInDays", "reason": "out_of_range"}]
POST /users/me/api-tokens {"name": "a", "scope": "read", "workspaceIds": ["{hidden}"]} => 404"#;
    steps.run(asked).await;

    ts.teardown().await;
}

#[tokio::test]
async fn a_token_reads_and_writes_the_content_it_was_given_and_nothing_else() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("board", ts.create_board(TEST_WORKSPACE_ID, Open).await.id);
    steps.name(
        "elsewhere",
        ts.create_board(ROOT_WORKSPACE_ID, Open).await.id,
    );
    an_agent(&ts, &mut steps, "writer", "write").await;
    an_agent(&ts, &mut steps, "reader", "read").await;
    let asked = r#"
writer, reader: GET {ws}/boards => 200
writer: POST {ws}/boards/{board}/cards {"title": "by the agent"} => 201 | card=/id
reader: GET {ws}/cards/{card} => 200
reader: POST {ws}/boards/{board}/cards {"title": "by the agent"} => 403
    | because token_scope_insufficient
# A workspace the token was not given is not there for it, though its owner works in it.
GET {root}/boards => 200
writer: GET {root}/boards => 404
writer: POST {root}/boards/{elsewhere}/cards {"title": "by the agent"} => 404"#;
    steps.run(asked).await;

    ts.teardown().await;
}

#[tokio::test]
async fn a_token_is_refused_by_what_is_the_accounts_the_peoples_and_the_administrators() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("board", ts.create_board(TEST_WORKSPACE_ID, Open).await.id);
    let writer = an_agent(&ts, &mut steps, "writer", "write").await;
    steps.name("org", org_of(&ts).await);
    let asked = r#"
writer: GET /users/me => 403 | because token_forbidden_endpoint
writer: GET /users/me/workspaces => 403 | because token_forbidden_endpoint
writer: GET /users/me/api-tokens => 403 | because token_forbidden_endpoint
writer: POST /users/me/api-tokens {"name": "more", "scope": "write"} => 403
    | because token_forbidden_endpoint
writer: GET /org/{org} => 403 | because token_forbidden_endpoint
writer: GET /org/{org}/api-tokens => 403 | because token_forbidden_endpoint
writer: GET {ws}/invitations => 403 | because token_forbidden_endpoint
writer: POST {ws}/invitations {"role": "member"} => 403 | because token_forbidden_endpoint
writer: GET {ws}/containers/{board}/public-link => 403 | because token_forbidden_endpoint
writer: GET {ws}/containers/{board}/members => 403 | because token_forbidden_endpoint
writer: GET /notifications => 403 | because token_forbidden_endpoint
writer: GET /notifications/unread => 403 | because token_forbidden_endpoint
writer: GET /users/me/time/active => 403 | because token_forbidden_endpoint
writer: GET /users/me/time/entries => 403 | because token_forbidden_endpoint
writer: POST /users/me/time/start {} => 403 | because token_forbidden_endpoint
writer: GET {ws}/entry => 403 | because token_forbidden_endpoint
writer: POST {ws}/boards {"title": "made"} => 403 | because token_forbidden_endpoint
writer: DELETE {ws}/containers/{board} => 403 | because token_forbidden_endpoint
writer: POST /logout => 403 | because token_forbidden_endpoint"#;
    steps.run(asked).await;
    // Nor does it follow anything: the websocket is a person's, refused as any route
    // of a person is.
    let socket = writer.try_connect_websocket(&[]).await;
    assert_eq!(socket.err(), Some(StatusCode::FORBIDDEN));
    // In the cookie it is no token: a page cannot send one by itself.
    steps.person("in a cookie", &writer.as_browser());
    let asked = "in a cookie: GET {ws}/boards => 403 | because token_forbidden_endpoint";
    steps.run(asked).await;

    ts.teardown().await;
}

#[tokio::test]
async fn a_token_ends_when_taken_back_or_with_its_owners_password() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let taken_back = make_token(&ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    steps.person("taken back", &agent(&ts, &taken_back));
    steps.name("id", &taken_back.api_token.id);
    an_agent(&ts, &mut steps, "kept", "read").await;
    let asked = r#"
DELETE /users/me/api-tokens/{id} => 204
taken back: GET {ws}/boards => 401
kept: GET {ws}/boards => 200
POST /users/me/password {"oldPassword": "{password}", "newPassword": "another password"} => 204
kept: GET {ws}/boards => 401"#;
    steps.run(asked).await;

    ts.teardown().await;
}

#[tokio::test]
async fn a_token_stops_reaching_a_workspace_its_owner_leaves() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let user2 = ts.client2.me().await;
    let issued = make_token(&ts.client2, "read", &[TEST_WORKSPACE_ID]).await;
    steps.person("reader", &agent(&ts, &issued));
    steps.run("reader: GET {ws}/boards => 200").await;
    let user1 = ts.client.me().await;
    let store = ts.app.store();
    let left = store.remove_workspace_member(TEST_WORKSPACE_ID, &user2.id, &user1.id);
    left.await.expect("user2 leaves the workspace");
    steps.run("reader: GET {ws}/boards => 404").await;

    ts.teardown().await;
}

#[tokio::test]
async fn an_organization_that_takes_no_password_gives_its_workspaces_to_tokens_while_it_lets() {
    let (fake, ts, org_id, admin) = with_provider().await;
    let required = require_sso(&admin, &org_id, &fake, Passwords::Refused).await;
    required.check_ok();
    let mut steps = Steps::of(&ts);
    steps.person("admin", &admin);
    steps.name("asked", for_a_year().to_string());
    steps.name("org", format!("/org/{org_id}"));
    let asked = r#"
admin: POST /users/me/api-tokens {asked} => 403 | because api_tokens_disallowed
admin: PATCH {org} {"allowApiTokens": true} => 200
# A session made with a password does not open the organization, nor gives it.
POST /users/me/api-tokens {asked} => 401 | because sso_required
admin: POST /users/me/api-tokens {asked} => 201"#;
    let issued: IssuedApiToken = steps.run(asked).await.json();
    let lasts = issued.api_token.expires_at - issued.api_token.created_at;
    // It is cut to the 90 days of such an organization.
    assert_eq!(lasts, 90 * 86_400_000, "cut to 90 days");
    let reader = agent(&ts, &issued);
    steps.person("reader", &reader);
    steps.name("id", &issued.api_token.id);
    steps.run("reader: GET {root}/boards => 200").await;
    check_given_to_the_agent(&reader).await;

    // Switched off, the token opens nothing of the organization until it is on again.
    let asked = r#"
admin: PATCH {org} {"allowApiTokens": false} => 200
reader: GET {root}/boards => 403 | because api_tokens_disallowed"#;
    steps.run(asked).await;
    check_kept_from_the_agent(&reader).await;
    let asked = r#"
admin: PATCH {org} {"allowApiTokens": true} => 200
reader: GET {root}/boards => 200
# Its administrators see it, and take it back.
admin: GET {org}/api-tokens => 200 | /0/id is "{id}"
member: GET {org}/api-tokens => 404
admin: DELETE {org}/api-tokens/{id} => 204
reader: GET {root}/boards => 401"#;
    steps.run(asked).await;

    // The organization's records say who let tokens in, stopped them and took one out.
    let records = admin.get(&format!("/org/{org_id}/audit")).await;
    let records: Vec<AuditRecord> = records.ok_json();
    let of_tokens = |record: &&AuditRecord| record.action.as_str().contains("api_token");
    let tokens = records.iter().filter(of_tokens).map(|record| {
        let subject = record.subject.as_ref().map(|subject| subject.id.as_str());
        (
            record.action.as_str(),
            subject,
            record.token_prefix.as_deref(),
        )
    });
    let owner = issued.api_token.user_id.as_str();
    let prefix = issued.api_token.token_prefix.as_str();
    let expected = [
        ("api_token_revoked", Some(owner), Some(prefix)),
        ("api_tokens_enabled", None, None),
        ("api_tokens_disabled", None, None),
        ("api_tokens_enabled", None, None),
    ];
    assert_eq!(tokens.collect::<Vec<_>>(), expected, "{records:?}");

    ts.teardown().await;
}

/// A token made to last a year before its organization took only sessions made through
/// its provider still opens it while it is younger than the 90 days such an
/// organization gives a token, and not after.
#[tokio::test]
async fn a_token_made_before_an_organization_took_only_its_provider_lasts_its_90_days_there() {
    let (fake, ts, org_id, admin) = with_provider().await;
    let made = admin.post("/users/me/api-tokens", &for_a_year()).await;
    let issued: IssuedApiToken = made.created_json();
    let required = require_sso(&admin, &org_id, &fake, Passwords::Refused).await;
    required.check_ok();
    let mut steps = Steps::of(&ts);
    let reader = agent(&ts, &issued);
    steps.person("admin", &admin).person("reader", &reader);
    steps.name("org", org_id);
    let asked = r#"
admin: PATCH /org/{org} {"allowApiTokens": true} => 200
reader: GET {root}/boards => 200"#;
    steps.run(asked).await;

    let older = format!(
        "UPDATE api_tokens SET created_at = created_at - {} WHERE id = '{}'",
        duration_sql(91 * 86_400_000_i64),
        issued.api_token.id
    );
    let updated = ts.app.store().execute_unchecked(&older).await;
    updated.expect("the token is older");
    let asked = "reader: GET {root}/boards => 401 | because token_expired_for_organization";
    steps.run(asked).await;

    ts.teardown().await;
}

/// A token of `client`'s user that reads the root workspace, as an agent holds it.
pub(crate) async fn agent_reading(ts: &TestServer, client: &Client) -> Client {
    let issued = make_token(client, "read", &[ROOT_WORKSPACE_ID]).await;
    let agent = agent(ts, &issued);
    let boards = agent.get(&format!("{ROOT_WS}/boards")).await;
    boards.check_ok();
    agent
}

/// Checks that the agent's token opens nothing any more.
pub(crate) async fn check_token_ended(agent: &Client) {
    let boards = agent.get(&format!("{ROOT_WS}/boards")).await;
    boards.check_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_token_is_held_to_its_requests_a_minute_and_its_owner_is_not() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    an_agent(&ts, &mut steps, "held", "read").await;
    an_agent(&ts, &mut steps, "other", "read").await;
    for _ in 0..120 {
        steps.run("held: GET {ws}/boards => 200").await;
    }
    let refused = "held: GET {ws}/boards => 429 | because token_rate_limited";
    let refused = steps.run(refused).await;
    let wait = refused.header("retry-after").parse::<u64>();
    let wait = wait.expect("a wait in seconds");
    assert!((1..=60).contains(&wait), "{wait}");
    steps.run("other: GET {ws}/boards => 200").await;
    steps.run("GET {ws}/boards => 200").await;

    ts.teardown().await;
}

/// An upload of an archive is its opener's, as a person: their token, which opens
/// their uploads of files, is refused on it, and the upload is left as it was.
#[tokio::test]
async fn a_token_is_refused_an_upload_of_an_archive() {
    let ts = Setup::native().start().await.init_basic().await;
    let opened = tus_create_import(&ts.client, TEST_WORKSPACE_ID, "archive.fvoci", 10).await;
    opened.check_created();
    let upload_id = opened.header("fvoci-upload-id");
    let agent = agent_writing(&ts, &ts.client).await;
    let head = tus_head(&agent, TEST_WORKSPACE_ID, &upload_id).await;
    assert_eq!(head.status, StatusCode::FORBIDDEN);
    let reason = head.header("fvoci-problem-reason");
    assert_eq!(reason, "token_forbidden_endpoint");
    let (ws, sent) = (TEST_WORKSPACE_ID, b"1234567890");
    for refused in [
        tus_create_import(&agent, ws, "archive.fvoci", 10).await,
        tus_patch(&agent, ws, &upload_id, 0, sent, None).await,
        tus_terminate(&agent, ws, &upload_id).await,
    ] {
        check_refused(&refused, StatusCode::FORBIDDEN, "token_forbidden_endpoint");
    }
    let head = tus_head(&ts.client, TEST_WORKSPACE_ID, &upload_id).await;
    head.check_ok();

    ts.teardown().await;
}

/// A token of `client`'s user that writes in the test workspace, as an agent holds it.
pub(crate) async fn agent_writing(ts: &TestServer, client: &Client) -> Client {
    agent(ts, &make_token(client, "write", &[TEST_WORKSPACE_ID]).await)
}

/// The root workspace is listed to the agent of `reader`, and its overview given.
async fn check_given_to_the_agent(reader: &Client) {
    let listed = listed(reader).await;
    assert_eq!(listed, [ROOT_WORKSPACE_ID], "and to its agent");
    let overview = json!({"workspaceId": ROOT_WORKSPACE_ID});
    called(reader, "get_workspace_overview", &overview).await;
}

/// The root workspace is not listed to the agent of `reader`, and its overview is
/// refused for the organization that lets no token in.
async fn check_kept_from_the_agent(reader: &Client) {
    let listed = listed(reader).await;
    assert_eq!(listed, Vec::<String>::new(), "nor to its agent");
    let overview = json!({"workspaceId": ROOT_WORKSPACE_ID});
    let problem = refused(reader, "get_workspace_overview", &overview).await;
    assert_eq!(problem["reason"], "api_tokens_disallowed", "{problem}");
}
