//! An organization deleted by its administrators: asked after a step-up and its name
//! typed out, out of use for 30 days, taken back with one more step-up; removed for good
//! by the housekeeping after the wait or by an operator at once, with nothing of it left
//! but a register's digest. And the passkey an organization may require of its
//! administrators.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_model::{
    Container, ContainerVisibility, OrgKind, OrgWorkspace, UserWorkspace, WorkspaceRole,
};
use fvoci_server::auth::webauthn::soft::SoftAuthenticator;
use fvoci_server::config::Configuration;
use fvoci_store::{StoredProvider, Tenant};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::boards::new_board;
use crate::common::{Client, PASSWORD, Setup, TestServer};
use crate::fake_oidc::{FakeProvider, Person};
use crate::fake_smtp::FakeSmtp;
use crate::files::upload_in;
use crate::oidc::{Browser, Outcome, set_provider, with_key_and_private_addresses};
use crate::passkeys::{ORIGIN, RP, make_passkey, step_up, with_password_step_up};
use crate::plans::{grant, on};
use crate::sso::{ADMIN_SUBJECT, through_provider, tie};

/// The name of the organization the tests delete.
const DOOMED: &str = "Doomed Co";

fn open(config: &mut Configuration) {
    "open".clone_into(&mut config.org_creation);
}

fn open_with_plans(config: &mut Configuration) {
    open(config);
    on(config);
}

/// An organization `client` starts, and its first workspace: `(org, workspace)`.
async fn start_org(client: &Client) -> (String, String) {
    let made: UserWorkspace = client
        .post("/org", &json!({"name": DOOMED}))
        .await
        .created_json();
    (made.org_id, made.id)
}

/// Lets the account of `member` into the workspace of the organization, as a member
/// both, past the routes.
async fn let_in(ts: &TestServer, org_id: &str, workspace_id: &str, member: &Client) {
    let user_id = member.me().await.id;
    let app = ts.app.scoped(Tenant::org(org_id).expect("an organization"));
    let store = app.store();
    store
        .execute_unchecked(&format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{org_id}', '{user_id}', 'member', now())"
        ))
        .await
        .expect("a member of the organization");
    store
        .add_workspace_member(workspace_id, &user_id, WorkspaceRole::Member)
        .await
        .expect("a member of the workspace");
}

/// The workspaces `client` is listed.
async fn workspaces_of(client: &Client) -> Vec<String> {
    let listed: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    listed.into_iter().map(|workspace| workspace.id).collect()
}

/// How many rows the statement counts, read past the wall.
async fn count(ts: &TestServer, query: &str) -> i64 {
    let texts = ts
        .app
        .store()
        .system()
        .texts_unchecked(&format!("SELECT CAST(({query}) AS TEXT)"))
        .await
        .expect("a count");
    texts[0].parse().expect("a number")
}

/// The actions the operator's audit log holds of the organization, oldest first.
async fn operator_actions(ts: &TestServer, org_id: &str) -> Vec<String> {
    ts.app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT action || '/' || actor_channel || '/' || outcome FROM operator_audit_log \
             WHERE target_org_id = '{org_id}' ORDER BY created_at, id"
        ))
        .await
        .expect("the operator's audit log")
}

/// Asks to delete the organization as `client`.
pub(crate) async fn ask(client: &Client, org_id: &str, name: &str) -> crate::common::ApiResponse {
    client
        .post(
            &format!("/org/{org_id}/deletion"),
            &json!({"organizationName": name}),
        )
        .await
}

/// An administrator who stepped up and typed the name out asks to delete the
/// organization: its members are let into it no more and it is in no list, its
/// administrator sees it wait and takes it back after another step-up, and both are
/// recorded in its audit log and the operator's. A member who does not administer it
/// is told so; the wrong name and a session that did not step up are refused.
#[tokio::test]
async fn an_administrator_asks_to_delete_the_organization_and_takes_it_back() {
    let ts = Setup::native()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let (org_id, workspace_id) = start_org(&ts.client).await;
    let_in(&ts, &org_id, &workspace_id, &ts.client2).await;
    let standing: Value = ts
        .client
        .get(&format!("/org/{org_id}/deletion"))
        .await
        .ok_json();
    assert_eq!(standing["graceDays"], json!(30));
    assert!(standing.get("refusal").is_none() && standing.get("scheduled").is_none());

    let not_stepped = ask(&ts.client, &org_id, DOOMED).await;
    not_stepped.check_forbidden();
    assert_eq!(not_stepped.error_reason(), "step_up_required");
    let member = with_password_step_up(&ts, &ts.client2).await;
    let not_admin = ask(&member, &org_id, DOOMED).await;
    not_admin.check_forbidden();
    assert_eq!(not_admin.error_reason(), "admin_required");
    let admin = with_password_step_up(&ts, &ts.client).await;
    let wrong = ask(&admin, &org_id, "Doomed").await;
    wrong.check_bad_request();
    assert_eq!(wrong.refused_at(), "/organizationName", "{}", wrong.text());

    let asked: Value = ask(&admin, &org_id, &format!("  {DOOMED} "))
        .await
        .ok_json();
    let scheduled = &asked["scheduled"];
    let wait = scheduled["purgeAfter"].as_i64().expect("when")
        - scheduled["requestedAt"].as_i64().expect("asked");
    assert_eq!(wait, 30 * 24 * 60 * 60 * 1000, "{asked}");
    assert!(!workspaces_of(&member).await.contains(&workspace_id));
    let boards = format!("/w/{workspace_id}/containers");
    member.get(&boards).await.check_not_found();
    let waiting: Vec<Value> = admin
        .get("/users/me/organization-deletions")
        .await
        .ok_json();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0]["orgId"], json!(org_id));
    let none: Vec<Value> = member
        .get("/users/me/organization-deletions")
        .await
        .ok_json();
    assert!(none.is_empty(), "a member administers none");

    let cancel = format!("/users/me/organization-deletions/{org_id}");
    member.delete(&cancel).await.check_not_found();
    let fresh = ts.login("user1", PASSWORD).await;
    let refused = fresh.delete(&cancel).await;
    refused.check_forbidden();
    assert_eq!(refused.error_reason(), "step_up_required");
    admin.delete(&cancel).await.check_no_content();
    admin.delete(&cancel).await.check_not_found();
    assert!(workspaces_of(&member).await.contains(&workspace_id));
    member.get(&boards).await.check_ok();

    let records: Vec<Value> = admin.get(&format!("/org/{org_id}/audit")).await.ok_json();
    let actions: Vec<&str> = records
        .iter()
        .filter_map(|record| record["action"].as_str())
        .collect();
    assert!(
        actions.contains(&"org_deletion_scheduled") && actions.contains(&"org_deletion_cancelled"),
        "{actions:?}"
    );
    assert_eq!(
        operator_actions(&ts, &org_id).await,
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
    let ts = Setup::native()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let (org_id, _) = start_org(&ts.client).await;
    let admin = with_password_step_up(&ts, &ts.client).await;
    ask(&admin, &org_id, DOOMED).await.check_ok();
    let org = ts
        .app
        .scoped(Tenant::org(&org_id).expect("an organization"));
    org.store()
        .put_oidc_provider(&StoredProvider {
            id: String::new(),
            org_id: org_id.clone(),
            issuer: "https://idp.example.test".to_owned(),
            client_id: "fvoci".to_owned(),
            sealed_client_secret: String::new(),
            auto_join: false,
            enabled: true,
            created_at: 0,
            updated_at: 0,
            sso_required: true,
            revision: 0,
        })
        .await
        .expect("its provider, which alone it takes");

    let cancel = format!("/users/me/organization-deletions/{org_id}");
    let refused = admin.delete(&cancel).await;
    refused.check_status(StatusCode::UNAUTHORIZED);
    assert_eq!(refused.error_reason(), "sso_required", "{}", refused.text());
    let waiting: Vec<Value> = admin
        .get("/users/me/organization-deletions")
        .await
        .ok_json();
    assert_eq!(waiting.len(), 1, "it still waits");

    org.store()
        .execute_unchecked("UPDATE oidc_providers SET sso_required = false")
        .await
        .expect("it takes passwords again");
    admin.delete(&cancel).await.check_no_content();
    ts.teardown().await;
}

/// An organization that takes no password and waits to be deleted lets its
/// administrators sign in through its provider again, to take it back: a member who
/// does not administer it is not let in, and nobody is made by it.
#[tokio::test]
async fn a_waiting_organization_lets_its_administrators_sign_in_to_take_it_back() {
    let fake = FakeProvider::start().await;
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(with_key_and_private_addresses)
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let (org_id, workspace_id) = start_org(&ts.client).await;
    let_in(&ts, &org_id, &workspace_id, &ts.client2).await;
    set_provider(&ts, &org_id, &fake).await;
    tie(&ts, &ts.client, &fake, ADMIN_SUBJECT).await;
    tie(&ts, &ts.client2, &fake, "subject-of-user2").await;
    let admin = with_password_step_up(&ts, &ts.client).await;
    ask(&admin, &org_id, DOOMED).await.check_ok();
    ts.app
        .scoped(Tenant::org(&org_id).expect("an organization"))
        .store()
        .execute_unchecked("UPDATE oidc_providers SET sso_required = true")
        .await
        .expect("it takes no password");

    fake.sign_in_as(Person::new("subject-of-user2", "user2@example.com"));
    let member = Browser::new(&ts, &fake).sign_in(&org_id).await;
    assert_eq!(member, Outcome::Refused("oidc-unavailable".to_owned()));
    fake.sign_in_as(Person::new("a-newcomer", "newcomer@example.com"));
    let newcomer = Browser::new(&ts, &fake).sign_in(&org_id).await;
    assert_eq!(newcomer, Outcome::Refused("oidc-unavailable".to_owned()));
    let through = through_provider(&ts, &fake, &org_id, ADMIN_SUBJECT).await;
    let cancel = format!("/users/me/organization-deletions/{org_id}");
    let unstepped = through.delete(&cancel).await;
    unstepped.check_status(StatusCode::FORBIDDEN);
    assert_eq!(unstepped.error_reason(), "step_up_required");
    let stepped = with_password_step_up(&ts, &through).await;
    stepped.delete(&cancel).await.check_no_content();
    assert!(workspaces_of(&ts.client2).await.contains(&workspace_id));
    ts.teardown().await;
}

/// The server's first organization, which names its administrators, and an account's
/// own space, which nobody administers, are not deleted so; nor is an organization of
/// which the account is no member, which is not there for it.
#[tokio::test]
async fn the_first_organization_and_an_own_space_stay() {
    let ts = Setup::native()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let admin = with_password_step_up(&ts, &ts.client).await;
    let listed: Vec<UserWorkspace> = admin.get("/users/me/workspaces").await.ok_json();
    let first = listed
        .iter()
        .find(|w| w.kind == OrgKind::Shared)
        .expect("the first");
    let own = listed
        .iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("own space");

    let standing: Value = admin
        .get(&format!("/org/{}/deletion", first.org_id))
        .await
        .ok_json();
    assert_eq!(standing["refusal"], json!("server_organization"));
    let name = standing["name"].as_str().expect("its name");
    let refused = ask(&admin, &first.org_id, name).await;
    refused.check_status(StatusCode::CONFLICT);
    assert_eq!(refused.error_reason(), "org_deletion_refused");
    admin
        .get(&format!("/org/{}/deletion", own.org_id))
        .await
        .check_not_found();
    ask(&admin, &own.org_id, &own.name).await.check_not_found();

    let (other_org, _) = start_org(&ts.client2).await;
    ask(&admin, &other_org, DOOMED).await.check_not_found();
    ts.teardown().await;
}

/// After its 30 days the housekeeping removes the organization for good, with its
/// members' work in it and its files: no row of any table names it, its file objects
/// are removed after the commit, and the registers hold a digest of it, not its
/// identifier. Before then it waits.
#[tokio::test]
async fn an_organization_goes_for_good_after_its_wait() {
    let ts = Setup::native()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let (org_id, workspace_id) = start_org(&ts.client).await;
    let_in(&ts, &org_id, &workspace_id, &ts.client2).await;
    let board: Container = ts
        .client
        .create_board(&new_board(
            &workspace_id,
            ContainerVisibility::Open,
            "Plans",
        ))
        .await
        .created_json();
    upload_in(
        &ts.client,
        &workspace_id,
        &board.id,
        "plan.txt",
        b"the plan",
    )
    .await
    .check_created();
    // A second workspace with a file of its own: the purge goes through both, a file's
    // object in each.
    let second: OrgWorkspace = ts
        .client
        .post(
            &format!("/org/{org_id}/workspaces"),
            &json!({"name": "Archive"}),
        )
        .await
        .created_json();
    ts.client
        .post(
            &format!("/org/{org_id}/workspaces/{}/join", second.id),
            &json!({}),
        )
        .await
        .check_ok();
    let shelf: Container = ts
        .client
        .create_board(&new_board(&second.id, ContainerVisibility::Open, "Shelf"))
        .await
        .created_json();
    upload_in(
        &ts.client,
        &second.id,
        &shelf.id,
        "old.txt",
        b"the old plan",
    )
    .await
    .check_created();
    let blobs = format!("SELECT count(*) FROM blobs WHERE org_id = '{org_id}' AND ref_count = 1");
    assert_eq!(count(&ts, &blobs).await, 2);
    let admin = with_password_step_up(&ts, &ts.client).await;
    ask(&admin, &org_id, DOOMED).await.check_ok();

    ts.app.purge_due_organizations().await;
    let row = format!("SELECT count(*) FROM organizations WHERE id = '{org_id}'");
    assert_eq!(count(&ts, &row).await, 1, "it waits");
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET purge_after = now() - interval '1 minute' \
             WHERE id = '{org_id}'"
        ))
        .await
        .expect("its wait is over");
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
    assert!(
        actions.contains(&"org_purged/housekeeping/succeeded".to_owned()),
        "{actions:?}"
    );
    assert!(!workspaces_of(&ts.client2).await.contains(&workspace_id));
    ts.teardown().await;
}

/// An operator of the server removes an organization that waits at once, with a
/// reason, which a blank one is not and which is recorded refused; one in use is not
/// there to remove, and nobody else removes one.
#[tokio::test]
async fn an_operator_removes_an_organization_that_waits_at_once() {
    let ts = Setup::native()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let operator = with_password_step_up(&ts, &ts.client).await;
    let (org_id, _) = start_org(&ts.client2).await;
    let purge = format!("/operator/organizations/{org_id}/purge");
    operator
        .post(&purge, &json!({"reason": "asked"}))
        .await
        .check_not_found();
    let owner = with_password_step_up(&ts, &ts.client2).await;
    ask(&owner, &org_id, DOOMED).await.check_ok();
    let not_operator = owner.post(&purge, &json!({"reason": "mine"})).await;
    not_operator.check_forbidden();
    assert_eq!(not_operator.error_reason(), "admin_required");
    operator
        .post(&purge, &json!({"reason": "  "}))
        .await
        .check_bad_request();
    operator
        .post(&purge, &json!({"reason": "asked by its owner"}))
        .await
        .check_no_content();
    check_nothing_left(&ts, &org_id).await;
    let digest = "SELECT count(*) FROM privacy_destruction_log WHERE kind = 'org_purged_operator' \
                  AND actor_channel = 'web_admin'";
    assert_eq!(count(&ts, digest).await, 1);
    let actions = operator_actions(&ts, &org_id).await;
    assert!(
        actions.contains(&"org_purged/web_admin/refused".to_owned()),
        "{actions:?}"
    );
    assert!(
        actions.contains(&"org_purged/web_admin/succeeded".to_owned()),
        "{actions:?}"
    );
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

/// An organization whose plan lets it requires passkeys of its administrators: who
/// switches it on stepped up with one, and from then on its deletion, its single
/// sign-on and its AI assistant ask a passkey's step-up, not the password's. A plan
/// that does not let it refuses it.
#[tokio::test]
async fn an_organization_that_requires_passkeys_asks_its_administrators_for_one() {
    let ts = Setup::native()
        .configure(open_with_plans)
        .start()
        .await
        .init_basic()
        .await;
    let (org_id, _) = start_org(&ts.client).await;
    let admin = with_password_step_up(&ts, &ts.client).await;
    let mut authenticator = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&admin, &mut authenticator, "Key").await;
    let policy_path = format!("/org/{org_id}/passkey-policy");
    let policy: Value = admin.get(&policy_path).await.ok_json();
    assert_eq!(policy, json!({"required": false, "canRequire": false}));
    let refused = admin.put(&policy_path, &json!({"required": true})).await;
    refused.check_forbidden();
    assert_eq!(refused.error_reason(), "plan_limit");

    grant(
        &admin,
        &org_id,
        &json!({"tier": "enterprise", "reason": "passkeys"}),
    )
    .await
    .check_ok();
    let with_password = admin.put(&policy_path, &json!({"required": true})).await;
    with_password.check_forbidden();
    assert_eq!(with_password.error_reason(), "passkey_step_up_required");
    let keyed = ts.login("user1", PASSWORD).await;
    let stepped = step_up(&keyed, &mut authenticator).await;
    stepped.check_no_content();
    let keyed = ts.client_with_token(&stepped.session_cookie().expect("its new cookie"));
    let required: Value = keyed
        .put(&policy_path, &json!({"required": true}))
        .await
        .ok_json();
    assert_eq!(required, json!({"required": true, "canRequire": true}));

    let with_password = with_password_step_up(&ts, &ts.login("user1", PASSWORD).await).await;
    for refused in [
        ask(&with_password, &org_id, DOOMED).await,
        with_password
            .put(
                &format!("/org/{org_id}/ai"),
                &json!({"enabled": false, "model": "", "clearApiKey": false}),
            )
            .await,
    ] {
        refused.check_forbidden();
        assert_eq!(
            refused.error_reason(),
            "passkey_step_up_required",
            "{}",
            refused.path
        );
    }
    ask(&keyed, &org_id, DOOMED).await.check_ok();
    let cancel = format!("/users/me/organization-deletions/{org_id}");
    let refused = with_password.delete(&cancel).await;
    assert_eq!(refused.error_reason(), "passkey_step_up_required");
    keyed.delete(&cancel).await.check_no_content();
    ts.teardown().await;
}

/// Steps `client` up with `authenticator` and returns a client using its rotated cookie.
async fn with_passkey_step_up(
    ts: &TestServer,
    client: &Client,
    authenticator: &mut SoftAuthenticator,
) -> Client {
    let stepped = step_up(client, authenticator).await;
    stepped.check_no_content();
    ts.client_with_token(&stepped.session_cookie().expect("rotated cookie"))
}

/// Grants `user2` organization-admin membership and turns `require_passkey` on via Admin 1.
async fn setup_passkey_required_org(ts: &TestServer) -> (String, Client, SoftAuthenticator) {
    let (org_id, workspace_id) = start_org(&ts.client).await;
    let_in(ts, &org_id, &workspace_id, &ts.client2).await;
    let admin2_id = ts.client2.me().await.id;
    ts.app
        .scoped(Tenant::org(&org_id).expect("an organization"))
        .store()
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'admin' \
             WHERE org_id = '{org_id}' AND user_id = '{admin2_id}'"
        ))
        .await
        .expect("user2 administers the organization");
    let admin1_pw = with_password_step_up(ts, &ts.client).await;
    let mut admin1_key1 = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&admin1_pw, &mut admin1_key1, "Admin1 Key1").await;
    grant(
        &admin1_pw,
        &org_id,
        &json!({"tier": "enterprise", "reason": "passkey policy"}),
    )
    .await
    .check_ok();
    let admin1 = with_passkey_step_up(ts, &admin1_pw, &mut admin1_key1).await;
    admin1
        .put(
            &format!("/org/{org_id}/passkey-policy"),
            &json!({"required": true}),
        )
        .await
        .check_ok();
    (org_id, admin1, admin1_key1)
}

/// Probe C(b): an admin with 0 passkeys in an organization that already requires passkeys
/// cannot bypass `require_passkey` by minting a passkey via password step-up and
/// immediately stepping up with it (`403 passkey_step_up_required` for 24h, even if
/// chained to a second passkey); passkeys registered before the policy or via
/// `PasskeyOnly` work immediately, and the password-minted passkey works after 24h.
#[tokio::test]
async fn a_passkey_minted_with_a_password_after_the_policy_is_on_waits_a_day() {
    let smtp = FakeSmtp::start_on(0).await;
    let ts = Setup::native()
        .smtp(smtp.settings())
        .configure(open_with_plans)
        .start()
        .await
        .init_basic()
        .await;
    let (org_id, admin1, _admin1_key1) = setup_passkey_required_org(&ts).await;
    let policy_path = format!("/org/{org_id}/passkey-policy");

    // Admin 2 has 0 passkeys: mints first passkey via password step-up after policy is on.
    let admin2_pw = with_password_step_up(&ts, &ts.client2).await;
    let mut admin2_key1 = SoftAuthenticator::new(RP, ORIGIN);
    let minted = make_passkey(&admin2_pw, &mut admin2_key1, "Minted Key").await;
    let minted_id = minted["id"].as_str().expect("passkey id");
    assert!(
        ts.app.finish_background(Duration::from_secs(10)).await,
        "passkey notice drained"
    );
    let alerts: Vec<_> = smtp
        .messages()
        .await
        .into_iter()
        .filter(|msg| msg.recipient == "user2@sample.com")
        .collect();
    assert_eq!(
        alerts.len(),
        1,
        "admin2 receives security notice: {alerts:?}"
    );
    assert!(alerts[0].decoded.contains("Minted Key"));

    // Immediate passkey step-up with the password-minted passkey is refused for 24h.
    let admin2 = with_passkey_step_up(&ts, &admin2_pw, &mut admin2_key1).await;
    let ai_path = format!("/org/{org_id}/ai");
    let ai_off = json!({"enabled": false, "model": "", "clearApiKey": false});
    for refused in [
        admin2.put(&policy_path, &json!({"required": false})).await,
        ask(&admin2, &org_id, DOOMED).await,
        admin2.put(&ai_path, &ai_off).await,
    ] {
        refused.check_forbidden();
        assert_eq!(
            refused.error_reason(),
            "passkey_step_up_required",
            "{}",
            refused.path
        );
    }

    // Chaining a second passkey from the cooldown passkey does not bypass the 24h wait.
    let mut admin2_key2 = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&admin2, &mut admin2_key2, "Laundered Key").await;
    let admin2_chained = with_passkey_step_up(&ts, &admin2, &mut admin2_key2).await;
    let refused_chained = admin2_chained
        .put(&policy_path, &json!({"required": false}))
        .await;
    refused_chained.check_forbidden();
    assert_eq!(refused_chained.error_reason(), "passkey_step_up_required");

    // Admin 1's second passkey registered via PasskeyOnly works immediately.
    let mut admin1_key2 = SoftAuthenticator::new(RP, ORIGIN);
    make_passkey(&admin1, &mut admin1_key2, "Admin1 Key2").await;
    let admin1_k2 = with_passkey_step_up(&ts, &admin1, &mut admin1_key2).await;
    admin1_k2.put(&ai_path, &ai_off).await.check_ok();

    // Once 24 hours pass (even with created_at still after require_passkey_at), Admin 2's
    // password-minted passkey satisfies the policy.
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET require_passkey_at = now() - interval '26 hours' \
             WHERE id = '{org_id}'"
        ))
        .await
        .expect("backdated org policy start");
    ts.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE user_passkeys SET created_at = now() - interval '25 hours' \
             WHERE id = '{minted_id}'"
        ))
        .await
        .expect("backdated passkey past 24h cooldown");
    let admin2_mature = with_passkey_step_up(&ts, &admin2_chained, &mut admin2_key1).await;
    let turned_off: Value = admin2_mature
        .put(&policy_path, &json!({"required": false}))
        .await
        .ok_json();
    assert_eq!(turned_off, json!({"required": false, "canRequire": true}));

    ts.teardown().await;
    smtp.stop().await;
}

/// Regression for R2 P2-4: `DELETE /org/{orgId}/oidc` and `DELETE /org/{orgId}/geo-settings`
/// enforce `require_org_passkey_step_up` when the organization requires passkeys.
#[tokio::test]
async fn deleting_oidc_or_geo_settings_requires_passkey_step_up_when_org_requires_passkeys() {
    let fake = FakeProvider::start().await;
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(|config| {
            open_with_plans(config);
            with_key_and_private_addresses(config);
        })
        .start()
        .await
        .init_basic()
        .await;
    let (org_id, admin1, _admin1_key) = setup_passkey_required_org(&ts).await;

    // Configure both OIDC (ssoRequired=false) and geo settings with the passkey-stepped admin.
    admin1
        .put(
            &format!("/org/{org_id}/oidc"),
            &json!({
                "issuer": fake.issuer,
                "clientId": crate::fake_oidc::CLIENT_ID,
                "clientSecret": crate::fake_oidc::CLIENT_SECRET,
                "autoJoin": true,
                "enabled": true,
            }),
        )
        .await
        .check_ok();
    admin1
        .put(
            &format!("/org/{org_id}/geo-settings"),
            &json!({"enabled": true, "apiKey": "AIzaSy-test-org-key-123456"}),
        )
        .await
        .check_ok();

    // Password-only session (no passkey step-up) is refused on both DELETE endpoints.
    let pw_only = with_password_step_up(&ts, &ts.login("user1", PASSWORD).await).await;
    for refused in [
        pw_only.delete(&format!("/org/{org_id}/oidc")).await,
        pw_only.delete(&format!("/org/{org_id}/geo-settings")).await,
    ] {
        refused.check_forbidden();
        assert_eq!(
            refused.error_reason(),
            "passkey_step_up_required",
            "{}: {}",
            refused.path,
            refused.text()
        );
    }

    // Passkey-stepped admin can delete both.
    admin1
        .delete(&format!("/org/{org_id}/oidc"))
        .await
        .check_no_content();
    let reset: Value = admin1
        .delete(&format!("/org/{org_id}/geo-settings"))
        .await
        .ok_json();
    assert_eq!(reset["hasOrgApiKey"], json!(false), "{reset}");

    ts.teardown().await;
    fake.stop();
}

/// Regression for B1-2: org webhook mutations enforce `require_org_passkey_step_up` when
/// the org requires passkeys, without locking out admins on orgs without `require_passkey`.
#[tokio::test]
async fn org_webhook_mutations_enforce_passkey_step_up_only_when_org_requires_passkeys() {
    let sink = crate::webhook_sink::WebhookSink::start().await;
    let ts = Setup::native()
        .configure(|config| {
            open_with_plans(config);
            crate::webhook_sink::with_webhooks(config);
        })
        .start()
        .await
        .init_basic()
        .await;
    let (org_id, admin1, _admin1_key) = setup_passkey_required_org(&ts).await;
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET can_use_org_webhooks = true, max_org_webhooks = 5 \
             WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("enable org webhooks");

    let base = format!("/org/{org_id}/webhooks");
    let pw_only = with_password_step_up(&ts, &ts.login("user1", PASSWORD).await).await;
    let refused_create = pw_only
        .post(&base, &json!({"url": sink.url, "events": ["card.created"]}))
        .await;
    refused_create.check_forbidden();
    assert_eq!(refused_create.error_reason(), "passkey_step_up_required");

    // Passkey-stepped admin can create, then password-only admin is refused on patch/rotate/delete.
    let made: Value = admin1
        .post(&base, &json!({"url": sink.url, "events": ["card.created"]}))
        .await
        .created_json();
    let wid = made["endpoint"]["id"].as_str().expect("webhook id");
    for refused in [
        pw_only
            .patch(&format!("{base}/{wid}"), &json!({"description": "nope"}))
            .await,
        pw_only
            .post(&format!("{base}/{wid}/rotate-secret"), &json!({}))
            .await,
        pw_only.delete(&format!("{base}/{wid}")).await,
    ] {
        refused.check_forbidden();
        assert_eq!(refused.error_reason(), "passkey_step_up_required");
    }

    // Passkey-stepped admin succeeds on patch, rotate-secret, and delete.
    admin1
        .patch(&format!("{base}/{wid}"), &json!({"description": "ok"}))
        .await
        .check_ok();
    admin1
        .post(&format!("{base}/{wid}/rotate-secret"), &json!({}))
        .await
        .check_ok();
    admin1
        .delete(&format!("{base}/{wid}"))
        .await
        .check_no_content();

    // On an org WITHOUT `require_passkey`, an admin without passkey step-up is NOT locked out.
    let (open_org, _) = start_org(&ts.client2).await;
    grant(
        &pw_only,
        &open_org,
        &json!({"tier": "enterprise", "reason": "open webhook test"}),
    )
    .await
    .check_ok();
    let open_base = format!("/org/{open_org}/webhooks");
    let open_made: Value = ts
        .client2
        .post(
            &open_base,
            &json!({"url": sink.url, "events": ["card.created"]}),
        )
        .await
        .created_json();
    let open_wid = open_made["endpoint"]["id"].as_str().expect("open wid");
    ts.client2
        .patch(
            &format!("{open_base}/{open_wid}"),
            &json!({"description": "ok"}),
        )
        .await
        .check_ok();
    ts.client2
        .post(&format!("{open_base}/{open_wid}/rotate-secret"), &json!({}))
        .await
        .check_ok();
    ts.client2
        .delete(&format!("{open_base}/{open_wid}"))
        .await
        .check_no_content();

    ts.teardown().await;
}

/// Regression for R2 P2-5: scheduling an organization for deletion immediately evicts
/// authenticated WebSocket subscribers of its workspaces (`workspaceUnsubscribed`).
#[tokio::test]
async fn scheduling_org_deletion_unsubscribes_workspace_websocket_listeners() {
    let ts = Setup::native()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let (org_id, workspace_id) = start_org(&ts.client).await;
    let_in(&ts, &org_id, &workspace_id, &ts.client2).await;

    let mut member_ws = ts.client2.connect_websocket().await;
    let subscribe = json!({"type": "subscribeWorkspace", "workspaceId": workspace_id});
    member_ws
        .send(Message::Text(subscribe.to_string().into()))
        .await
        .expect("subscribe sent");
    crate::common::carried_out(ts.app.ws(), &mut member_ws).await;

    let admin = with_password_step_up(&ts, &ts.client).await;
    ask(&admin, &org_id, DOOMED).await.check_ok();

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
