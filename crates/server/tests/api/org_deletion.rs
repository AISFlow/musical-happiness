//! An organization deleted by its administrators: asked after a step-up and its name
//! typed out, out of use for 30 days, taken back with one more step-up; removed for good
//! by the housekeeping after the wait or by an operator at once, with nothing of it left
//! but a register's digest. And the passkey an organization may require of its
//! administrators.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_model::{ContainerVisibility, UserWorkspace, WorkspaceRole};
use fvoci_server::auth::webauthn::soft::SoftAuthenticator;
use fvoci_server::config::Configuration;
use fvoci_store::{StoredProvider, Tenant};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::boards::new_board;
use crate::common::{ApiResponse, Client, PASSWORD, Setup, TestServer};
use crate::fake_oidc::{CLIENT_ID, CLIENT_SECRET, FakeProvider, Person};
use crate::fake_smtp::FakeSmtp;
use crate::files::upload_in;
use crate::oidc::{Browser, Outcome, set_provider, with_key_and_private_addresses};
use crate::passkeys::{ORIGIN, RP, make_passkey, step_up, with_password_step_up};
use crate::plans::on;
use crate::sso::{ADMIN_SUBJECT, through_provider, tie};
use crate::steps::Steps;

/// The name of the organization the tests delete.
const DOOMED: &str = "Doomed Co";

/// The sessions that the steps of any test go on with once they confirm who asks.
impl Steps {
    /// Lets `who` give their password once more, which their session is renewed for.
    pub(crate) async fn confirm_password(&mut self, ts: &TestServer, who: &str) {
        let confirm = r#"POST /users/me/password/confirm {"password": "{password}"} => 204"#;
        let answer = self.run(&format!("{who}: {confirm}")).await;
        self.goes_on(ts, who, &answer);
    }

    /// Lets `who` ask from now on with the session of an answer.
    #[track_caller]
    pub(crate) fn goes_on(&mut self, ts: &TestServer, who: &str, answer: &ApiResponse) {
        let session = answer.session_cookie().expect("a session");
        self.person(who, &ts.client_with_token(&session));
    }
}

fn open(config: &mut Configuration) {
    "open".clone_into(&mut config.org_creation);
}

fn open_with_plans(config: &mut Configuration) {
    open(config);
    on(config);
}

/// A server where anybody starts organizations, and its steps: `admin` is the first user and
/// `stranger` the second, both in a session of its own, stepped up with the password.
async fn started(setup: Setup) -> (TestServer, Steps) {
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    for (who, username) in [("admin", "user1"), ("stranger", "user2")] {
        let session = ts.login(username, PASSWORD).await;
        steps.person(who, &with_password_step_up(&ts, &session).await);
    }
    steps.name("doomed", DOOMED);
    (ts, steps)
}

/// `who` starts the organization, `{org}`, with its first workspace, `{doomed-ws}`. What asks
/// for its deletion is `{deletion}`, and what tells and ends its wait `{waits}`.
async fn start_org(steps: &mut Steps, who: &str) {
    let start =
        format!(r#"{who}: POST /org {{"name": "{DOOMED}"}} => 201 | org=/orgId | doomed-ws=/id"#);
    steps.run(&start).await;
    let org = steps.named("org").to_owned();
    steps.name("deletion", format!("/org/{org}/deletion"));
    steps.name("waits", "/users/me/organization-deletions");
}

/// Runs the statement past the wall.
async fn as_the_system(ts: &TestServer, statement: &str) {
    let ran = ts.app.store().system().execute_unchecked(statement).await;
    ran.expect("the statement runs");
}

/// Runs the statement in the organization's own rows.
async fn in_the_org(ts: &TestServer, steps: &Steps, statement: &str) {
    let org = Tenant::org(steps.named("org")).expect("an organization");
    let app = ts.app.scoped(org);
    let ran = app.store().execute_unchecked(statement).await;
    ran.expect("the statement runs");
}

/// Lets the second user into the workspace of the organization, a member of it and `role` of
/// the organization, past the routes.
async fn let_in(ts: &TestServer, steps: &Steps, role: &str) {
    let user_id = ts.client2.me().await.id;
    let org_id = steps.named("org");
    let member = format!(
        "INSERT INTO organization_members (org_id, user_id, role, created_at) \
         VALUES ('{org_id}', '{user_id}', '{role}', now())"
    );
    in_the_org(ts, steps, &member).await;
    let app = ts.app.scoped(Tenant::org(org_id).expect("an organization"));
    let workspace = steps.named("doomed-ws");
    let store = app.store();
    let let_in = store.add_workspace_member(workspace, &user_id, WorkspaceRole::Member);
    let_in.await.expect("a member of the workspace");
}

/// How many rows the statement counts, read past the wall.
async fn count(ts: &TestServer, query: &str) -> i64 {
    let query = format!("SELECT CAST(({query}) AS TEXT)");
    let texts = ts.app.store().system().texts_unchecked(&query).await;
    texts.expect("a count")[0].parse().expect("a number")
}

/// The actions the operator's audit log holds of the organization, oldest first.
async fn operator_actions(ts: &TestServer, org_id: &str) -> Vec<String> {
    let actions = format!(
        "SELECT action || '/' || actor_channel || '/' || outcome FROM operator_audit_log \
         WHERE target_org_id = '{org_id}' ORDER BY created_at, id"
    );
    let actions = ts.app.store().system().texts_unchecked(&actions).await;
    actions.expect("the operator's audit log")
}

/// Asks to delete the organization as `client`.
pub(crate) async fn ask(client: &Client, org_id: &str, name: &str) -> ApiResponse {
    let named = json!({"organizationName": name});
    client
        .post(&format!("/org/{org_id}/deletion"), &named)
        .await
}

/// An administrator who stepped up and typed the name out asks to delete the
/// organization: its members are let into it no more and it is in no list, its
/// administrator sees it wait and takes it back after another step-up, and both are
/// recorded in its audit log and the operator's. A member who does not administer it
/// is told so; the wrong name and a session that did not step up are refused.
#[tokio::test]
async fn an_administrator_asks_to_delete_the_organization_and_takes_it_back() {
    let (ts, mut steps) = started(Setup::native().configure(open)).await;
    start_org(&mut steps, "admin").await;
    let_in(&ts, &steps, "member").await;
    let asked = r#"
GET {deletion} => 200 | /graceDays is 30 | lacks refusal | lacks scheduled
POST {deletion} {"organizationName": "{doomed}"} => 403 | because step_up_required
stranger: POST {deletion} {"organizationName": "{doomed}"} => 403 | because admin_required
admin: POST {deletion} {"organizationName": "Doomed"} => 400 | at /organizationName
admin: POST {deletion} {"organizationName": "  {doomed} "} => 200"#;
    let asked = steps.run(asked).await.value();
    let scheduled = &asked["scheduled"];
    let wait = scheduled["purgeAfter"].as_i64().expect("when")
        - scheduled["requestedAt"].as_i64().expect("asked");
    assert_eq!(wait, 30 * 24 * 60 * 60 * 1000, "{asked}");
    let asked = r#"
member: GET /users/me/workspaces => 200 | /0 not null | without {doomed-ws}
member: GET /w/{doomed-ws}/containers => 404
admin: GET {waits} => 200 | len 1 | /0/orgId is "{org}"
# A member administers none.
member: GET {waits} => 200 | is []
member: DELETE {waits}/{org} => 404"#;
    steps.run(asked).await;
    steps.person("fresh", &ts.login("user1", PASSWORD).await);
    let asked = r#"
fresh: DELETE {waits}/{org} => 403 | because step_up_required
admin: DELETE {waits}/{org} => 204
admin: DELETE {waits}/{org} => 404
member: GET /users/me/workspaces => 200 | with {doomed-ws}
member: GET /w/{doomed-ws}/containers => 200
admin: GET /org/{org}/audit => 200 | some {"action": "org_deletion_scheduled"}
  | some {"action": "org_deletion_cancelled"}"#;
    steps.run(asked).await;
    assert_eq!(
        operator_actions(&ts, steps.named("org")).await,
        [
            "org_deletion_scheduled/org_admin/succeeded",
            "org_deletion_cancelled/org_admin/succeeded"
        ]
    );
    ts.teardown().await;
}

/// An organization that waits keeps its provider: when it takes only sessions made
/// through it, a password session of its administrator takes nothing back, as it would
/// have asked nothing of it in use, and is told so; once it takes passwords again, the
/// same session takes it back.
#[tokio::test]
async fn a_waiting_organization_is_taken_back_only_by_a_session_it_opens() {
    let (ts, mut steps) = started(Setup::native().configure(open)).await;
    start_org(&mut steps, "admin").await;
    let asked = r#"
admin: POST {deletion} {"organizationName": "{doomed}"} => 200"#;
    steps.run(asked).await;
    let org_id = steps.named("org").to_owned();
    let org = ts
        .app
        .scoped(Tenant::org(&org_id).expect("an organization"));
    let its_provider = StoredProvider {
        id: String::new(),
        org_id,
        issuer: "https://idp.example.test".to_owned(),
        client_id: "fvoci".to_owned(),
        sealed_client_secret: String::new(),
        auto_join: false,
        enabled: true,
        created_at: 0,
        updated_at: 0,
        sso_required: true,
        revision: 0,
    };
    let put = org.store().put_oidc_provider(&its_provider).await;
    put.expect("its provider, which alone it takes");
    let asked = r"
admin: DELETE {waits}/{org} => 401 | because sso_required
admin: GET {waits} => 200 | len 1";
    steps.run(asked).await;
    in_the_org(
        &ts,
        &steps,
        "UPDATE oidc_providers SET sso_required = false",
    )
    .await;
    steps.run("admin: DELETE {waits}/{org} => 204").await;
    ts.teardown().await;
}

/// An organization that takes no password and waits to be deleted lets its
/// administrators sign in through its provider again, to take it back: a member who
/// does not administer it is not let in, and nobody is made by it.
#[tokio::test]
async fn a_waiting_organization_lets_its_administrators_sign_in_to_take_it_back() {
    let fake = FakeProvider::start().await;
    let setup = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(with_key_and_private_addresses)
        .configure(open);
    let (ts, mut steps) = started(setup).await;
    start_org(&mut steps, "admin").await;
    let_in(&ts, &steps, "member").await;
    let org_id = steps.named("org").to_owned();
    set_provider(&ts, &org_id, &fake).await;
    tie(&ts, &ts.client, &fake, ADMIN_SUBJECT).await;
    tie(&ts, &ts.client2, &fake, "subject-of-user2").await;
    let asked = r#"
admin: POST {deletion} {"organizationName": "{doomed}"} => 200"#;
    steps.run(asked).await;
    in_the_org(&ts, &steps, "UPDATE oidc_providers SET sso_required = true").await;

    for (subject, email) in [
        ("subject-of-user2", "user2@example.com"),
        ("a-newcomer", "newcomer@example.com"),
    ] {
        fake.sign_in_as(Person::new(subject, email));
        let let_in = Browser::new(&ts, &fake).sign_in(&org_id).await;
        assert_eq!(let_in, Outcome::Refused("oidc-unavailable".to_owned()));
    }
    let through = through_provider(&ts, &fake, &org_id, ADMIN_SUBJECT).await;
    steps.person("through it", &through);
    steps
        .run("through it: DELETE {waits}/{org} => 403 | because step_up_required")
        .await;
    steps.confirm_password(&ts, "through it").await;
    let asked = r"
through it: DELETE {waits}/{org} => 204
member: GET /users/me/workspaces => 200 | with {doomed-ws}";
    steps.run(asked).await;
    ts.teardown().await;
}

/// The server's first organization, which names its administrators, and an account's
/// own space, which nobody administers, are not deleted so; nor is an organization of
/// which the account is no member, which is not there for it.
#[tokio::test]
async fn the_first_organization_and_an_own_space_stay() {
    let (ts, mut steps) = started(Setup::native().configure(open)).await;
    let listed = steps.run("admin: GET /users/me/workspaces => 200").await;
    let listed: Vec<UserWorkspace> = listed.ok_json();
    for (kind, name) in [("shared", "first"), ("personal", "own")] {
        let space = listed.iter().find(|space| json!(space.kind) == kind);
        let space = space.expect("a space of the kind");
        steps.name(name, space.org_id.as_str());
        steps.name(&format!("{name}-name"), space.name.as_str());
    }
    start_org(&mut steps, "stranger").await;
    let asked = r#"
admin: GET /org/{first}/deletion => 200 | /refusal is "server_organization" | first-name=/name
admin: POST /org/{first}/deletion {"organizationName": "{first-name}"} => 409 | because org_deletion_refused
admin: GET /org/{own}/deletion => 404
admin: POST /org/{own}/deletion {"organizationName": "{own-name}"} => 404
admin: POST {deletion} {"organizationName": "{doomed}"} => 404"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// After its 30 days the housekeeping removes the organization for good, with its
/// members' work in it and its files: no row of any table names it, its file objects
/// are removed after the commit, and the registers hold a digest of it, not its
/// identifier. Before then it waits.
#[tokio::test]
async fn an_organization_goes_for_good_after_its_wait() {
    let (ts, mut steps) = started(Setup::native().configure(open)).await;
    start_org(&mut steps, "admin").await;
    let_in(&ts, &steps, "member").await;
    // A second workspace with a file of its own: the purge goes through both, a file's
    // object in each.
    let asked = r#"
POST /org/{org}/workspaces {"name": "Archive"} => 201 | second=/id
POST /org/{org}/workspaces/{second}/join {} => 200"#;
    steps.run(asked).await;
    for (workspace, file) in [("doomed-ws", "plan.txt"), ("second", "old.txt")] {
        let workspace = steps.named(workspace);
        let board = new_board(workspace, ContainerVisibility::Open, "Plans");
        let board: Value = ts.client.create_board(&board).await.created_json();
        let board = board["id"].as_str().expect("a board");
        let uploaded = upload_in(&ts.client, workspace, board, file, file.as_bytes()).await;
        uploaded.check_created();
    }
    let org_id = steps.named("org").to_owned();
    let blobs = format!("SELECT count(*) FROM blobs WHERE org_id = '{org_id}' AND ref_count = 1");
    assert_eq!(count(&ts, &blobs).await, 2);
    let asked = r#"
admin: POST {deletion} {"organizationName": "{doomed}"} => 200"#;
    steps.run(asked).await;
    ts.app.purge_due_organizations().await;
    let row = format!("SELECT count(*) FROM organizations WHERE id = '{org_id}'");
    assert_eq!(count(&ts, &row).await, 1, "it waits");
    let over = format!(
        "UPDATE organizations SET purge_after = now() - interval '1 minute' WHERE id = '{org_id}'"
    );
    as_the_system(&ts, &over).await;
    ts.app.purge_due_organizations().await;
    check_nothing_left(&ts, &org_id).await;
    let doomed = format!("SELECT count(*) FROM loose_objects WHERE org_id = '{org_id}'");
    assert_eq!(
        count(&ts, &doomed).await,
        0,
        "purging immediately removes doomed blob objects and clears loose_objects"
    );
    let digest = format!(
        "SELECT count(*) FROM privacy_destruction_log WHERE kind = 'org_purged_grace' \
         AND actor_channel = 'housekeeping' AND subject_ref <> '{org_id}' \
         AND position('{org_id}' IN destroyed_items::text) = 0"
    );
    assert_eq!(count(&ts, &digest).await, 1);
    let actions = operator_actions(&ts, &org_id).await;
    let purged = "org_purged/housekeeping/succeeded".to_owned();
    assert!(actions.contains(&purged), "{actions:?}");
    steps
        .run("member: GET /users/me/workspaces => 200 | /0 not null | without {doomed-ws}")
        .await;
    ts.teardown().await;
}

/// An operator of the server removes an organization that waits at once, with a
/// reason, which a blank one is not and which is recorded refused; one in use is not
/// there to remove, and nobody else removes one.
#[tokio::test]
async fn an_operator_removes_an_organization_that_waits_at_once() {
    let (ts, mut steps) = started(Setup::native().configure(open)).await;
    start_org(&mut steps, "stranger").await;
    let asked = r#"
admin: POST /operator/organizations/{org}/purge {"reason": "asked"} => 404
stranger: POST {deletion} {"organizationName": "{doomed}"} => 200
stranger: POST /operator/organizations/{org}/purge {"reason": "mine"} => 403 | because admin_required
admin: POST /operator/organizations/{org}/purge {"reason": "  "} => 400
admin: POST /operator/organizations/{org}/purge {"reason": "asked by its owner"} => 204"#;
    steps.run(asked).await;
    let org_id = steps.named("org");
    check_nothing_left(&ts, org_id).await;
    let digest = "SELECT count(*) FROM privacy_destruction_log WHERE kind = 'org_purged_operator' \
                  AND actor_channel = 'web_admin'";
    assert_eq!(count(&ts, digest).await, 1);
    let actions = operator_actions(&ts, org_id).await;
    for outcome in ["refused", "succeeded"] {
        let purged = format!("org_purged/web_admin/{outcome}");
        assert!(actions.contains(&purged), "{actions:?}");
    }
    ts.teardown().await;
}

/// Checks that no table that has an organization's rows has one of `org_id` but those
/// the removal leaves to the file storage (and the list of what a search is to be told,
/// which no server keeps now).
async fn check_nothing_left(ts: &TestServer, org_id: &str) {
    let tables = ts
        .app
        .store()
        .system()
        .texts_unchecked(
            "SELECT table_name FROM information_schema.columns WHERE table_schema = 'public' \
             AND column_name = 'org_id' AND table_name NOT IN ('loose_objects') \
             ORDER BY table_name",
        )
        .await
        .expect("the tables");
    assert!(tables.len() > 20, "{tables:?}");
    for table in tables {
        let left = count(
            ts,
            &format!("SELECT count(*) FROM {table} WHERE org_id = '{org_id}'"),
        )
        .await;
        assert_eq!(left, 0, "{table} holds a row of the removed organization");
    }
}

/// `who` steps up with the passkey, for a session of its own that goes on as `stepped`.
async fn with_passkey(
    ts: &TestServer,
    steps: &mut Steps,
    who: &str,
    key: &mut SoftAuthenticator,
    stepped: &str,
) {
    let answer = step_up(steps.client(who), key).await;
    answer.check_no_content();
    steps.goes_on(ts, stepped, &answer);
}

/// An organization whose plan lets it requires passkeys of its administrators: who
/// switches it on stepped up with one, and from then on its deletion, its single
/// sign-on and its AI assistant ask a passkey's step-up, not the password's. A plan
/// that does not let it refuses it.
#[tokio::test]
async fn an_organization_that_requires_passkeys_asks_its_administrators_for_one() {
    let (ts, mut steps) = started(Setup::native().configure(open_with_plans)).await;
    start_org(&mut steps, "admin").await;
    let mut key = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(steps.client("admin"), &mut key, "Key").await;
    let asked = r#"
admin: GET /org/{org}/passkey-policy => 200 | is {"required": false, "canRequire": false}
admin: PUT /org/{org}/passkey-policy {"required": true} => 403 | because plan_limit
admin: PUT /operator/orgs/{org}/entitlements {"tier": "enterprise", "reason": "passkeys"} => 200
admin: PUT /org/{org}/passkey-policy {"required": true} => 403 | because passkey_step_up_required"#;
    steps.run(asked).await;
    for who in ["keyed", "by password"] {
        steps.person(who, &ts.login("user1", PASSWORD).await);
    }
    with_passkey(&ts, &mut steps, "keyed", &mut key, "keyed").await;
    steps.confirm_password(&ts, "by password").await;
    let asked = r#"
keyed: PUT /org/{org}/passkey-policy {"required": true} => 200 | is {"required": true, "canRequire": true}
by password: POST {deletion} {"organizationName": "{doomed}"} => 403 | because passkey_step_up_required
by password: PUT /org/{org}/ai {"enabled": false, "model": "", "clearApiKey": false}
  => 403 | because passkey_step_up_required
keyed: POST {deletion} {"organizationName": "{doomed}"} => 200
by password: DELETE {waits}/{org} => 403 | because passkey_step_up_required
keyed: DELETE {waits}/{org} => 204"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// An organization of two administrators, whose first requires passkeys of both, stepped up
/// with the key it answers, as `keyed`. `by password` is the first in a session of the
/// password alone.
async fn passkeys_required(ts: &TestServer, steps: &mut Steps) -> SoftAuthenticator {
    start_org(steps, "admin").await;
    let_in(ts, steps, "admin").await;
    let mut key = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(steps.client("admin"), &mut key, "Admin1 Key1").await;
    let asked = r#"
admin: PUT /operator/orgs/{org}/entitlements {"tier": "enterprise", "reason": "passkey policy"} => 200"#;
    steps.run(asked).await;
    with_passkey(ts, steps, "admin", &mut key, "keyed").await;
    let asked = r#"
keyed: PUT /org/{org}/passkey-policy {"required": true} => 200"#;
    steps.run(asked).await;
    steps.person("by password", &ts.login("user1", PASSWORD).await);
    steps.confirm_password(ts, "by password").await;
    key
}

/// Probe C(b): an admin with 0 passkeys in an organization that already requires passkeys
/// cannot bypass `require_passkey` by minting a passkey via password step-up and
/// immediately stepping up with it (`403 passkey_step_up_required` for 24h, even if
/// chained to a second passkey); passkeys registered before the policy or via
/// `PasskeyOnly` work immediately, and the password-minted passkey works after 24h.
#[tokio::test]
async fn a_passkey_minted_with_a_password_after_the_policy_is_on_waits_a_day() {
    let smtp = FakeSmtp::start_on(0).await;
    let setup = Setup::native()
        .smtp(smtp.settings())
        .configure(open_with_plans);
    let (ts, mut steps) = started(setup).await;
    passkeys_required(&ts, &mut steps).await;

    // Admin 2 has 0 passkeys: mints first passkey via password step-up after policy is on.
    steps.confirm_password(&ts, "stranger").await;
    let mut minted = SoftAuthenticator::new(RP, ORIGIN);
    let made = make_passkey(steps.client("stranger"), &mut minted, "Minted Key").await;
    let minted_id = made["id"].as_str().expect("passkey id");
    let drained = ts.app.finish_background(Duration::from_secs(10)).await;
    assert!(drained, "passkey notice drained");
    let mut alerts = smtp.messages().await;
    alerts.retain(|mail| mail.recipient == "user2@sample.com");
    assert_eq!(
        alerts.len(),
        1,
        "admin2 receives security notice: {alerts:?}"
    );
    assert!(alerts[0].decoded.contains("Minted Key"));

    // Immediate passkey step-up with the password-minted passkey is refused for 24h.
    with_passkey(&ts, &mut steps, "stranger", &mut minted, "second").await;
    let asked = r#"
second: PUT /org/{org}/passkey-policy {"required": false} => 403 | because passkey_step_up_required
second: POST {deletion} {"organizationName": "{doomed}"} => 403 | because passkey_step_up_required
second: PUT /org/{org}/ai {"enabled": false, "model": "", "clearApiKey": false} => 403
  | because passkey_step_up_required"#;
    steps.run(asked).await;
    // Chaining a second passkey from the cooldown passkey does not bypass the 24h wait.
    let mut laundered = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(steps.client("second"), &mut laundered, "Laundered Key").await;
    with_passkey(&ts, &mut steps, "second", &mut laundered, "second").await;
    // Admin 1's second passkey registered via PasskeyOnly works immediately.
    let mut other = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(steps.client("keyed"), &mut other, "Admin1 Key2").await;
    with_passkey(&ts, &mut steps, "keyed", &mut other, "keyed").await;
    let asked = r#"
second: PUT /org/{org}/passkey-policy {"required": false} => 403 | because passkey_step_up_required
keyed: PUT /org/{org}/ai {"enabled": false, "model": "", "clearApiKey": false} => 200"#;
    steps.run(asked).await;
    // Once 24 hours pass (even with created_at still after require_passkey_at), Admin 2's
    // password-minted passkey satisfies the policy.
    let org_id = steps.named("org");
    let policy_from = format!(
        "UPDATE organizations SET require_passkey_at = now() - interval '26 hours' \
         WHERE id = '{org_id}'"
    );
    as_the_system(&ts, &policy_from).await;
    let made_at = format!(
        "UPDATE user_passkeys SET created_at = now() - interval '25 hours' WHERE id = '{minted_id}'"
    );
    let backdated = ts.app.store().execute_unchecked(&made_at).await;
    backdated.expect("backdated passkey past 24h cooldown");
    with_passkey(&ts, &mut steps, "second", &mut minted, "second").await;
    let asked = r#"
second: PUT /org/{org}/passkey-policy {"required": false} => 200 | is {"required": false, "canRequire": true}"#;
    steps.run(asked).await;
    ts.teardown().await;
    smtp.stop().await;
}

/// Regression for R2 P2-4: `DELETE /org/{orgId}/oidc` and `DELETE /org/{orgId}/geo-settings`
/// enforce `require_org_passkey_step_up` when the organization requires passkeys.
#[tokio::test]
async fn deleting_oidc_or_geo_settings_requires_passkey_step_up_when_org_requires_passkeys() {
    let fake = FakeProvider::start().await;
    let setup = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(open_with_plans)
        .configure(with_key_and_private_addresses);
    let (ts, mut steps) = started(setup).await;
    passkeys_required(&ts, &mut steps).await;
    steps.name("issuer", fake.issuer.as_str());
    steps.name("client", CLIENT_ID);
    steps.name_redacted("secret", CLIENT_SECRET);
    let asked = r#"
keyed: PUT /org/{org}/oidc {"issuer": "{issuer}", "clientId": "{client}", "clientSecret": "{secret}",
  "autoJoin": true, "enabled": true} => 200
keyed: PUT /org/{org}/geo-settings {"enabled": true, "apiKey": "AIzaSy-test-org-key-123456"} => 200
by password: DELETE /org/{org}/oidc => 403 | because passkey_step_up_required
by password: DELETE /org/{org}/geo-settings => 403 | because passkey_step_up_required
keyed: DELETE /org/{org}/oidc => 204
keyed: DELETE /org/{org}/geo-settings => 200 | /hasOrgApiKey is false"#;
    steps.run(asked).await;
    ts.teardown().await;
    fake.stop();
}

/// Regression for B1-2: org webhook mutations enforce `require_org_passkey_step_up` when
/// the org requires passkeys, without locking out admins on orgs without `require_passkey`.
#[tokio::test]
async fn org_webhook_mutations_enforce_passkey_step_up_only_when_org_requires_passkeys() {
    let sink = crate::webhook_sink::WebhookSink::start().await;
    let setup = Setup::native()
        .configure(open_with_plans)
        .configure(crate::webhook_sink::with_webhooks);
    let (ts, mut steps) = started(setup).await;
    passkeys_required(&ts, &mut steps).await;
    let let_webhooks = format!(
        "UPDATE org_entitlements SET can_use_org_webhooks = true, max_org_webhooks = 5 \
         WHERE org_id = '{}'",
        steps.named("org")
    );
    as_the_system(&ts, &let_webhooks).await;
    let new = json!({"url": sink.url, "events": ["card.created"]});
    steps.name("new", new.to_string());
    let asked = r#"
by password: POST /org/{org}/webhooks {new} => 403 | because passkey_step_up_required
keyed: POST /org/{org}/webhooks {new} => 201 | hook=/endpoint/id
by password: PATCH /org/{org}/webhooks/{hook} {"description": "nope"} => 403 | because passkey_step_up_required
by password: POST /org/{org}/webhooks/{hook}/rotate-secret {} => 403 | because passkey_step_up_required
by password: DELETE /org/{org}/webhooks/{hook} => 403 | because passkey_step_up_required
keyed: PATCH /org/{org}/webhooks/{hook} {"description": "ok"} => 200
keyed: POST /org/{org}/webhooks/{hook}/rotate-secret {} => 200
keyed: DELETE /org/{org}/webhooks/{hook} => 204"#;
    steps.run(asked).await;
    // On an org WITHOUT `require_passkey`, an admin without passkey step-up is NOT locked out.
    start_org(&mut steps, "member").await;
    let asked = r#"
by password: PUT /operator/orgs/{org}/entitlements {"tier": "enterprise", "reason": "open webhook test"} => 200
member: POST /org/{org}/webhooks {new} => 201 | hook=/endpoint/id
member: PATCH /org/{org}/webhooks/{hook} {"description": "ok"} => 200
member: POST /org/{org}/webhooks/{hook}/rotate-secret {} => 200
member: DELETE /org/{org}/webhooks/{hook} => 204"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// Regression for R2 P2-5: scheduling an organization for deletion immediately evicts
/// authenticated WebSocket subscribers of its workspaces (`workspaceUnsubscribed`).
#[tokio::test]
async fn scheduling_org_deletion_unsubscribes_workspace_websocket_listeners() {
    let (ts, mut steps) = started(Setup::native().configure(open)).await;
    start_org(&mut steps, "admin").await;
    let_in(&ts, &steps, "member").await;
    let workspace_id = steps.named("doomed-ws").to_owned();

    let mut member_ws = ts.client2.connect_websocket().await;
    let subscribe = json!({"type": "subscribeWorkspace", "workspaceId": workspace_id});
    let subscribe = Message::Text(subscribe.to_string().into());
    member_ws.send(subscribe).await.expect("subscribe sent");
    crate::common::carried_out(ts.app.ws(), &mut member_ws).await;
    let asked = r#"
admin: POST {deletion} {"organizationName": "{doomed}"} => 200"#;
    steps.run(asked).await;
    let unsub = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = member_ws.next().await {
            if let Message::Text(text) = frame.expect("ws frame") {
                let message: Value = serde_json::from_str(&text).expect("json");
                if message["type"] == "workspaceUnsubscribed" {
                    return message;
                }
            }
        }
        panic!("websocket closed before workspaceUnsubscribed");
    })
    .await
    .expect("workspaceUnsubscribed arrives immediately");
    assert_eq!(unsub["workspaceId"], json!(workspace_id), "{unsub}");
    ts.teardown().await;
}
