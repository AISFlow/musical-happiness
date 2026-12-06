//! The plans of the organizations over the API (`entitlements`): with them on, what an
//! organization's plan does not let it have is refused with 403 `plan_limit` naming the
//! capability, and a form past its month's cards with 429 `form_quota`, which names
//! nothing of the plan, and its workspaces' mail past the month's is held unsent; with them
//! off nothing is. Its administrators read what it used;
//! an operator sets its plan, with a reason, and the server checks the new plan at once.

use std::time::Duration;

use fvoci_model::{ContainerVisibility, UserWorkspace};
use reqwest::Method;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
};
use crate::fake_smtp::FakeSmtp;
use crate::oidc::org_of;
use crate::websocket::{Event, Socket};

/// Bounds the organizations by their plans.
pub(crate) fn on(config: &mut fvoci_server::config::Configuration) {
    "on".clone_into(&mut config.entitlements);
}

/// Sets the override `column` of the plan of the test's organization to `value`, before
/// the server has read the plan: what it reads is kept for a while.
pub(crate) async fn set_plan(ts: &TestServer, column: &str, value: &str) {
    let org_id = org_of(ts).await;
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET {column} = {value} WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("the plan is set");
}

/// Checks a refusal for the plan: 403 `plan_limit`, naming `capability`.
#[track_caller]
pub(crate) fn check_plan_limit(response: &ApiResponse, capability: &str) {
    response.check_forbidden();
    let problem = response.check_problem();
    assert_eq!(
        (&problem["reason"], &problem["capability"]),
        (&json!("plan_limit"), &json!(capability)),
        "{problem}"
    );
}

/// Sends a file of `bytes` bytes to the board `board_id` in one request.
async fn upload(client: &Client, board_id: &str, bytes: usize) -> ApiResponse {
    let file = Part::bytes(vec![b'x'; bytes]).file_name("plan.txt");
    Client::send(
        client
            .request(
                Method::POST,
                &format!("{TEST_WS}/containers/{board_id}/files"),
            )
            .multipart(Form::new().part("file", file)),
    )
    .await
}

/// Opens an upload in parts of a file of `bytes` bytes to the board `board_id`.
async fn open_upload(client: &Client, board_id: &str, bytes: u64) -> ApiResponse {
    client
        .post(
            &format!("{TEST_WS}/containers/{board_id}/uploads"),
            &json!({"name": "plan.txt", "size": bytes}),
        )
        .await
}

/// The third person to join through the link for members, as a new account.
async fn third_joins(ts: &TestServer) -> ApiResponse {
    let request = json!({
        "token": ts.member_link().await,
        "account": {"username": "user3", "email": "user3@sample.com", "password": PASSWORD},
    });
    ts.anonymous().post("/invitations/accept", &request).await
}

async fn make_token(client: &Client) -> ApiResponse {
    let body = json!({"name": "agent", "scope": "read", "workspaceIds": [TEST_WORKSPACE_ID]});
    client.post("/users/me/api-tokens", &body).await
}

/// Confirms the session's password, as the operator's endpoints ask: a client of the
/// session as it is after.
pub(crate) async fn operator(ts: &TestServer, client: &Client) -> Client {
    let confirmed = client
        .post("/users/me/password/confirm", &json!({"password": PASSWORD}))
        .await;
    confirmed.check_no_content();
    ts.client_with_token(&confirmed.session_cookie().expect("a rotated session"))
}

/// Sets the plan of the organization `org_id` as the operator `client`.
pub(crate) async fn grant(client: &Client, org_id: &str, body: &Value) -> ApiResponse {
    client
        .put(&format!("/operator/orgs/{org_id}/entitlements"), body)
        .await
}

/// A full organization takes no one more, and one past the plan's members is refused.
#[tokio::test]
async fn a_full_organization_refuses_a_member_with_plan_limit() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    set_plan(&ts, "max_members", "2").await;

    check_plan_limit(&third_joins(&ts).await, "max_members");
    let usage: Value = ts
        .client
        .get(&format!("/org/{}/usage", org_of(&ts).await))
        .await
        .ok_json();
    assert_eq!(usage["usage"]["members"], json!(2), "{usage}");

    ts.teardown().await;
}

/// A file of the plan's largest size is taken and one byte more is refused, sent whole
/// or opened in parts; past the bytes the plan stores, any file is refused.
#[tokio::test]
async fn a_file_past_the_plan_is_refused_with_plan_limit() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    set_plan(&ts, "max_file_bytes", "10").await;
    set_plan(&ts, "max_storage_bytes", "25").await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    upload(&ts.client, &board.id, 10).await.check_created();
    check_plan_limit(&upload(&ts.client, &board.id, 11).await, "max_file_bytes");
    check_plan_limit(
        &open_upload(&ts.client, &board.id, 11).await,
        "max_file_bytes",
    );
    upload(&ts.client, &board.id, 10).await.check_created();
    check_plan_limit(&upload(&ts.client, &board.id, 6).await, "max_storage_bytes");
    upload(&ts.client, &board.id, 5).await.check_created();

    ts.teardown().await;
}

/// FREE lets a member have one token that reaches the organization's workspaces.
#[tokio::test]
async fn a_token_past_the_plan_is_refused_with_plan_limit() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;

    make_token(&ts.client).await.check_created();
    check_plan_limit(&make_token(&ts.client).await, "max_api_tokens_per_member");
    make_token(&ts.client2).await.check_created();

    ts.teardown().await;
}

/// With the plans off nothing of a plan is refused, and what was used is read with
/// every limit but the server's open.
#[tokio::test]
async fn with_the_plans_off_nothing_is_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    set_plan(&ts, "max_members", "2").await;
    set_plan(&ts, "max_file_bytes", "10").await;
    set_plan(&ts, "max_api_tokens_per_member", "1").await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    third_joins(&ts).await.check_ok();
    upload(&ts.client, &board.id, 11).await.check_created();
    make_token(&ts.client).await.check_created();
    make_token(&ts.client).await.check_created();
    let usage: Value = ts
        .client
        .get(&format!("/org/{}/usage", org_of(&ts).await))
        .await
        .ok_json();
    assert_eq!(
        (
            &usage["enforced"],
            &usage["tier"],
            &usage["entitlements"]["maxMembers"],
            &usage["usage"]["members"],
        ),
        (&json!(false), &json!("free"), &Value::Null, &json!(3)),
        "{usage}"
    );

    ts.teardown().await;
}

/// The administrators read the plan and what was used; a member who administers
/// nothing finds no such page, nor anybody of an account's own space.
#[tokio::test]
async fn the_admins_read_what_their_organization_used() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    upload(&ts.client, &board.id, 12).await.check_created();

    let usage: Value = ts
        .client
        .get(&format!("/org/{org_id}/usage"))
        .await
        .ok_json();
    assert_eq!(
        (&usage["enforced"], &usage["tier"]),
        (&json!(true), &json!("free"))
    );
    assert_eq!(
        usage["entitlements"]["maxMembers"],
        json!(7),
        "FREE's: {usage}"
    );
    assert_eq!(
        (&usage["usage"]["members"], &usage["usage"]["storageBytes"]),
        (&json!(2), &json!(12)),
        "{usage}"
    );
    let period = usage["period"].as_str().expect("the month");
    assert_eq!(period.len(), 7, "YYYY-MM: {period}");
    assert!(usage["resetsAt"].as_i64().expect("a time") > 0, "{usage}");

    ts.client2
        .get(&format!("/org/{org_id}/usage"))
        .await
        .check_not_found();
    let own = personal_org(&ts.client).await;
    ts.client
        .get(&format!("/org/{own}/usage"))
        .await
        .check_not_found();

    ts.teardown().await;
}

/// The organization of `client`'s own space.
pub(crate) async fn personal_org(client: &Client) -> String {
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    workspaces
        .into_iter()
        .find(|each| each.kind == fvoci_model::OrgKind::Personal)
        .expect("an own space")
        .org_id
}

/// A form of a board of the test's workspace that takes cards: the address a card is
/// sent to, and a card.
async fn intake_form(ts: &TestServer) -> (String, Value) {
    let board: fvoci_model::Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID, "visibility": "open", "title": "Intake",
                "cardProperties": [crate::board_forms::select("kind", &["bug", "idea"])],
            }),
        )
        .await
        .created_json();
    let form: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/forms", board.id),
            &json!({
                "title": "Ask", "description": "",
                "fields": [{"propertyId": "kind", "label": "", "helpText": "", "required": true}],
                "thankYouMessage": "Thanks",
            }),
        )
        .await
        .created_json();
    let address = format!("/forms/{}/submit", form["token"].as_str().expect("a token"));
    let card = json!({"title": "An idea", "note": "", "values": {"kind": "idea"}});
    (address, card)
}

/// Whether `socket` hears `notificationsChanged` within five seconds, other messages
/// and pings passed over.
async fn hears_notifications(socket: &mut Socket) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            return false;
        }
        match socket.next(left).await {
            Event::Json(message) if message["type"] == "notificationsChanged" => return true,
            Event::Json(_) | Event::Ping => {}
            Event::Closed | Event::Nothing => return false,
        }
    }
}

/// A form takes its month's cards and a tenth more, then answers 429 `form_quota`,
/// which says nothing of the plan to whoever sends it.
#[tokio::test]
async fn a_form_past_its_month_answers_429_and_names_no_plan() {
    let ts = Setup::local_mode()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    set_plan(&ts, "form_submissions_per_month", "1").await;
    let (address, card) = intake_form(&ts).await;

    ts.anonymous().post(&address, &card).await.check_ok();
    let refused = ts.anonymous().post(&address, &card).await;
    refused.check_status(reqwest::StatusCode::TOO_MANY_REQUESTS);
    let problem = refused.check_problem();
    assert_eq!(problem["reason"], json!("form_quota"), "{problem}");
    let said = refused.text().to_lowercase();
    for word in ["plan", "tier", "free", "capability", "month"] {
        assert!(!said.contains(word), "{word} in {said}");
    }

    ts.teardown().await;
}

/// The administrators hear at once that their notifications changed as a form takes
/// the cap, and a server that sends no mail queues none for them: the message would
/// wait unsent and unpruned, and be sent in another month once mail is on.
#[tokio::test]
async fn the_cap_is_told_live_and_queues_no_mail_on_a_server_without_mail() {
    let ts = Setup::local_mode()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    set_plan(&ts, "form_submissions_per_month", "1").await;
    let (address, card) = intake_form(&ts).await;
    let mut socket = Socket::connect_as(&ts.client).await;

    ts.anonymous().post(&address, &card).await.check_ok();
    let mut wrong = Vec::new();
    if !hears_notifications(&mut socket).await {
        wrong.push("the administrator heard nothing of their notifications".to_owned());
    }
    let queued = ts
        .app
        .store()
        .texts_unchecked("SELECT kind FROM mail_outbox")
        .await
        .expect("the outbox is read");
    if !queued.is_empty() {
        wrong.push(format!("queued without mail: {queued:?}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    ts.teardown().await;
}

/// A notice of a month that is over is withdrawn as its turn comes, not sent: a
/// message that waited past its month (mail was off, or the way closed) tells nothing
/// true any more.
#[tokio::test]
async fn a_notice_of_a_month_that_is_over_is_withdrawn_not_sent() {
    let smtp = FakeSmtp::start_on(0).await;
    let ts = Setup::native()
        .smtp(smtp.settings())
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let (org_id, me) = (org_of(&ts).await, ts.client.me().await);
    let (id, payload) = (
        fvoci_model::new_id(),
        fvoci_store::MailPayload::new(json!({"period": "2000-01", "language": ""}).to_string()),
    );
    ts.app
        .store()
        .for_org(&org_id)
        .expect("the organization")
        .queue_mail(&[fvoci_store::NewMail {
            id: &id,
            kind: fvoci_model::MailKind::FormQuota,
            recipient: "user1@sample.com",
            user_id: Some(&me.id),
            org_id: Some(&org_id),
            payload: &payload,
            now: fvoci_server::auth::now_millis(),
        }])
        .await
        .expect("queued");
    // A message a request queues wakes the drain, which takes up the notice too.
    ts.anonymous()
        .post(
            "/password-reset/request",
            &json!({"email": "user2@sample.com"}),
        )
        .await
        .check_no_content();

    let ended = || async {
        ts.app
            .store()
            .texts_unchecked(&format!(
                "SELECT coalesce(outcome, 'waits') FROM mail_outbox WHERE id = '{id}'"
            ))
            .await
            .expect("the outbox is read")
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while ended().await == ["waits"] && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(ended().await, ["withdrawn"]);
    let sent = smtp.messages().await;
    assert!(
        sent.iter()
            .all(|message| message.recipient != "user1@sample.com"),
        "nothing was sent to the administrator"
    );

    ts.teardown().await;
}

/// A plan of no bytes a file is a limit too: a file of one byte is refused, sent whole
/// or opened in parts.
#[tokio::test]
async fn a_plan_of_no_bytes_a_file_refuses_one_byte() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    set_plan(&ts, "max_file_bytes", "0").await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    check_plan_limit(&upload(&ts.client, &board.id, 1).await, "max_file_bytes");
    check_plan_limit(
        &open_upload(&ts.client, &board.id, 1).await,
        "max_file_bytes",
    );

    ts.teardown().await;
}

/// The contract lets a grant leave out any override, as the server takes it: a client
/// typed by the contract sends only those it sets.
#[test]
fn the_contract_lets_a_grant_leave_out_any_override() {
    let contract: Value =
        serde_json::from_str(include_str!("../../../../contracts/openapi.json")).expect("JSON");
    let schemas = &contract["components"]["schemas"];
    let raw = &schemas["EntitlementGrantRequest"]["properties"]["overrides"];
    if let Some(branches) = raw["allOf"].as_array() {
        for branch in branches {
            assert_ne!(
                branch.get("additionalProperties"),
                Some(&json!(true)),
                "{raw}"
            );
        }
    }
    assert_ne!(raw.get("additionalProperties"), Some(&json!(true)), "{raw}");
    let mut overrides = raw;
    if let Some(first) = overrides["allOf"].get(0) {
        overrides = first;
    }
    if let Some(named) = overrides["$ref"].as_str() {
        let name = named.rsplit('/').next().expect("a name");
        overrides = &schemas[name];
    }
    assert!(
        overrides["properties"]["maxMembers"].is_object(),
        "{overrides}"
    );
    assert_eq!(overrides.get("required"), None, "{overrides}");
    assert_eq!(
        overrides.get("additionalProperties"),
        Some(&json!(false)),
        "{overrides}"
    );
}

/// An operator sets a plan with a reason, which is recorded, and the server checks the
/// new plan from the next request on; what is no shared organization is not found.
#[tokio::test]
async fn an_operator_sets_a_plan_and_the_server_checks_it_at_once() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let own = personal_org(&ts.client2).await;
    let alpha = json!({
        "alphaEarlyAdopter": true, "overrides": {"maxFileBytes": 10}, "reason": "Alpha early adopter",
    });
    let unconfirmed = grant(&ts.client, &org_id, &alpha).await;
    unconfirmed.check_forbidden();
    assert_eq!(unconfirmed.error_reason(), "password_confirmation_required");
    let operator = operator(&ts, &ts.client).await;
    upload(&operator, &board.id, 11).await.check_created();

    let mixed = json!({"alphaEarlyAdopter": true, "tier": "edu", "reason": "both"});
    let refused = grant(&operator, &org_id, &mixed).await;
    refused.check_bad_request();
    assert_eq!(
        refused.refused_place().as_deref(),
        Some("/alphaEarlyAdopter")
    );
    grant(&operator, &org_id, &json!({"tier": "team", "reason": " "}))
        .await
        .check_bad_request();
    grant(&operator, &own, &alpha).await.check_not_found();
    // An organization there is none of answers the same, and is recorded refused.
    let none = fvoci_model::new_id();
    grant(&operator, &none, &alpha).await.check_not_found();
    operator
        .get(&format!("/operator/orgs/{own}/entitlements"))
        .await
        .check_not_found();

    let set: Value = grant(&operator, &org_id, &alpha).await.ok_json();
    let me = operator.me().await;
    assert_eq!(
        (&set["tier"], &set["alphaEarlyAdopter"], &set["grantedBy"]),
        (&json!("team"), &json!(true), &json!(me.id)),
        "{set}"
    );
    assert_eq!(set["entitlements"]["maxFileBytes"], json!(10), "{set}");
    assert_eq!(
        set["entitlements"]["maxMembers"],
        json!(50),
        "TEAM's: {set}"
    );
    check_plan_limit(&upload(&operator, &board.id, 11).await, "max_file_bytes");
    let read: Value = operator
        .get(&format!("/operator/orgs/{org_id}/entitlements"))
        .await
        .ok_json();
    assert_eq!(read, set);

    let audit: Value = operator.get("/operator/registers/audit").await.ok_json();
    let grants: Vec<(&Value, &Value)> = audit["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter(|entry| entry["action"] == "grant_entitlements")
        .map(|entry| (&entry["outcome"], &entry["reason"]))
        .collect();
    assert!(
        grants.contains(&(&json!("succeeded"), &json!("Alpha early adopter"))),
        "{audit}"
    );
    assert_eq!(grants.len(), 5, "the refused ones too: {audit}");
    let tiers = ts
        .app
        .store()
        .texts_unchecked(
            "SELECT concat_ws(' ', detail #>> '{before,tier}', \
             detail #>> '{before,alphaEarlyAdopter}', detail #>> '{after,tier}', \
             detail #>> '{after,alphaEarlyAdopter}', detail #>> '{after,overrides,maxFileBytes}') \
             FROM operator_audit_log \
             WHERE action = 'grant_entitlements' AND outcome = 'succeeded'",
        )
        .await
        .expect("the register is read");
    assert_eq!(
        tiers,
        ["free false team true 10"],
        "the plan before the alpha grant and after it"
    );

    ts.teardown().await;
}

/// Past its month's workspace mail, an organization's invitation is held: written
/// `over_quota`, never sent and counted nowhere. A cap of none holds the first.
#[tokio::test]
async fn past_its_months_mail_an_organizations_invitation_is_held_unsent() {
    let smtp = FakeSmtp::start_on(0).await;
    let ts = Setup::native()
        .smtp(smtp.settings())
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let root = workspaces
        .iter()
        .find(|workspace| workspace.id == ROOT_WORKSPACE_ID)
        .expect("user1 is in the root workspace");
    assert_eq!(root.org_id, org_of(&ts).await, "the plan set is the root's");
    set_plan(&ts, "workspace_mail_per_month", "0").await;
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let links = format!("/w/{ROOT_WORKSPACE_ID}/invitations");
    let link: Value = ts
        .client
        .post(
            &links,
            &json!({"role": "guest", "containerId": board.id, "containerRole": "viewer"}),
        )
        .await
        .created_json();
    ts.client
        .post(
            &format!("{links}/mail"),
            &json!({"token": link["token"], "recipients": ["held@example.test"]}),
        )
        .await
        .check_no_content();

    assert!(ts.app.finish_background(Duration::from_secs(10)).await);
    let outbox = ts
        .app
        .store()
        .texts_unchecked("SELECT kind || ' ' || coalesce(outcome, 'waits') FROM mail_outbox")
        .await
        .expect("the outbox is read");
    assert_eq!(outbox, ["invitation over_quota"]);
    assert!(smtp.messages().await.is_empty(), "nothing was sent");
    let usage: Value = ts
        .client
        .get(&format!("/org/{}/usage", root.org_id))
        .await
        .ok_json();
    assert_eq!(
        (
            &usage["usage"]["workspaceMail"],
            &usage["entitlements"]["workspaceMailPerMonth"]
        ),
        (&json!(0), &json!(0)),
        "{usage}"
    );

    ts.teardown().await;
}

/// Concurrent uploads stay within the plan's storage cap: at most as many succeed as
/// fit in the remaining bytes, and stored bytes never exceed the cap.
#[tokio::test]
async fn concurrent_uploads_stay_within_the_plans_storage_cap() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    set_plan(&ts, "max_storage_bytes", "10").await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let client = ts.client.clone();
        let board_id = board.id.clone();
        tasks.spawn(async move { upload(&client, &board_id, 2).await });
    }
    let mut created = 0_u64;
    let mut refused = 0_u64;
    while let Some(result) = tasks.join_next().await {
        let response = result.expect("upload task completed");
        if response.status == reqwest::StatusCode::CREATED {
            created += 1;
        } else {
            check_plan_limit(&response, "max_storage_bytes");
            refused += 1;
        }
    }

    let usage: Value = ts
        .client
        .get(&format!("/org/{org_id}/usage"))
        .await
        .ok_json();
    let stored = usage["usage"]["storageBytes"]
        .as_u64()
        .expect("storageBytes");
    assert!(
        created <= 5 && created > 0,
        "created={created} refused={refused} stored={stored}"
    );
    assert_eq!(created + refused, 12);
    assert!(
        stored <= 10,
        "stored={stored} exceeded cap 10 (created={created})"
    );
    assert_eq!(stored, created * 2);

    ts.teardown().await;
}

/// Concurrent file-version restores across files stay within the plan's storage cap.
#[tokio::test]
async fn concurrent_file_version_restores_stay_within_the_plans_storage_cap() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    let mut file_ids = Vec::with_capacity(12);
    for _ in 0..12 {
        let first: Value = upload(&ts.client, &board.id, 2).await.created_json();
        let file_id = first["fileId"].as_str().expect("fileId").to_owned();
        let second: Value = upload(&ts.client, &board.id, 1).await.created_json();
        let next_id = second["fileId"].as_str().expect("fileId").to_owned();
        ts.client
            .post(
                &format!("{TEST_WS}/containers/{}/files/{file_id}/versions", board.id),
                &json!({"baseVersion": 1, "fileId": next_id}),
            )
            .await
            .check_created();
        file_ids.push(file_id);
    }

    let before: Value = ts
        .client
        .get(&format!("/org/{org_id}/usage"))
        .await
        .ok_json();
    let base_bytes = before["usage"]["storageBytes"]
        .as_u64()
        .expect("storageBytes");
    let cap = base_bytes + 10;
    let op = operator(&ts, &ts.client).await;
    grant(
        &op,
        &org_id,
        &json!({"overrides": {"maxStorageBytes": cap}, "reason": "tight cap for restore race"}),
    )
    .await
    .check_ok();

    let mut tasks = tokio::task::JoinSet::new();
    for file_id in file_ids {
        let client = op.clone();
        let path = format!(
            "{TEST_WS}/containers/{}/files/{file_id}/versions/1/restore",
            board.id
        );
        tasks.spawn(async move { client.post(&path, &json!({"baseVersion": 2})).await });
    }
    let mut restored = 0_usize;
    let mut refused = 0_usize;
    while let Some(result) = tasks.join_next().await {
        let response = result.expect("restore task completed");
        if response.status == reqwest::StatusCode::OK {
            restored += 1;
        } else {
            check_plan_limit(&response, "max_storage_bytes");
            refused += 1;
        }
    }

    let after: Value = op.get(&format!("/org/{org_id}/usage")).await.ok_json();
    let stored = after["usage"]["storageBytes"]
        .as_u64()
        .expect("storageBytes");
    assert!(
        restored <= 5 && restored > 0,
        "restored={restored} refused={refused} stored={stored} cap={cap}"
    );
    assert_eq!(restored + refused, 12);
    assert!(
        stored <= cap,
        "stored={stored} exceeded cap {cap} (restored={restored})"
    );

    ts.teardown().await;
}

/// Replacing a smaller head version with a larger upload cannot exceed `max_storage_bytes`,
/// either on the first version (which also stores v1 in `file_versions`) or on later
/// versions (which grow the total by the head size increase).
#[tokio::test]
async fn adding_a_larger_file_version_respects_max_storage_bytes() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let op = operator(&ts, &ts.client).await;

    // Seed v1 (20 bytes) -> v2 (10 bytes) so the file already has `file_versions` rows.
    let v1: Value = upload(&op, &board.id, 20).await.created_json();
    let file_id = v1["fileId"].as_str().expect("fileId").to_owned();
    let v2: Value = upload(&op, &board.id, 10).await.created_json();
    let v2_id = v2["fileId"].as_str().expect("fileId").to_owned();
    op.post(
        &format!("{TEST_WS}/containers/{}/files/{file_id}/versions", board.id),
        &json!({"baseVersion": 1, "fileId": v2_id}),
    )
    .await
    .check_created();

    // Upload a 20-byte candidate for v3 while storage is still open, then tighten the cap
    // below the +10 byte head growth (`20 - 10`).
    let v3: Value = upload(&op, &board.id, 20).await.created_json();
    let v3_id = v3["fileId"].as_str().expect("fileId").to_owned();
    let before: Value = op.get(&format!("/org/{org_id}/usage")).await.ok_json();
    let base_bytes = before["usage"]["storageBytes"]
        .as_u64()
        .expect("storageBytes");
    let tight_cap = base_bytes + 5;
    grant(
        &op,
        &org_id,
        &json!({"overrides": {"maxStorageBytes": tight_cap}, "reason": "tight cap for version add"}),
    )
    .await
    .check_ok();

    let refused = op
        .post(
            &format!("{TEST_WS}/containers/{}/files/{file_id}/versions", board.id),
            &json!({"baseVersion": 2, "fileId": v3_id}),
        )
        .await;
    check_plan_limit(&refused, "max_storage_bytes");
    let after_refusal: Value = op.get(&format!("/org/{org_id}/usage")).await.ok_json();
    assert_eq!(after_refusal["usage"]["storageBytes"], json!(base_bytes));

    // Grant exact room for the +10 byte net growth: add_file_version now succeeds at cap.
    let exact_cap = base_bytes + 10;
    grant(
        &op,
        &org_id,
        &json!({"overrides": {"maxStorageBytes": exact_cap}, "reason": "exact room for version add"}),
    )
    .await
    .check_ok();
    op.post(
        &format!("{TEST_WS}/containers/{}/files/{file_id}/versions", board.id),
        &json!({"baseVersion": 2, "fileId": v3_id}),
    )
    .await
    .check_created();
    let after_ok: Value = op.get(&format!("/org/{org_id}/usage")).await.ok_json();
    assert_eq!(after_ok["usage"]["storageBytes"], json!(exact_cap));

    ts.teardown().await;
}

/// Duplicating a card with an attachment (`pre_copy_files_to_container`) and duplicating
/// a wiki page displaying a file (`copy_card_files_into` -> `copy_file`) both respect
/// `max_storage_bytes`.
#[tokio::test]
async fn copying_cards_and_pages_with_files_respects_max_storage_bytes() {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let op = operator(&ts, &ts.client).await;
    let card: Value = op
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "With file"}),
        )
        .await
        .created_json();
    let card_id = card["id"].as_str().expect("card id");
    let uploaded: Value = upload(&op, &board.id, 6).await.created_json();
    let file_id = uploaded["fileId"].as_str().expect("fileId");
    op.post(
        &format!("{TEST_WS}/boards/{}/cards/{card_id}/attachments", board.id),
        &json!({"fileId": file_id}),
    )
    .await
    .check_created();

    let wiki: Value = op
        .post(&format!("{TEST_WS}/wikis"), &json!({"visibility": "open"}))
        .await
        .created_json();
    let wiki_id = wiki["id"].as_str().expect("wiki id");
    let page: Value = op
        .post(
            &format!("{TEST_WS}/wikis/{wiki_id}/pages"),
            &json!({"parentId": "", "title": "Spec"}),
        )
        .await
        .created_json();
    let page_id = page["id"].as_str().expect("page id");
    let page_file: Value = upload(&op, wiki_id, 6).await.created_json();
    let page_file_id = page_file["fileId"].as_str().expect("page fileId");
    op.patch(
        &format!("{TEST_WS}/wikis/{wiki_id}/pages/{page_id}"),
        &json!({
            "body": {"type": "doc", "content": [{"type": "file", "attrs": {"fileId": page_file_id}}]},
            "readAt": page["updatedAt"],
        }),
    )
    .await
    .check_ok();

    // 12 bytes stored across the board and wiki; cap at 15 so neither 6-byte copy fits.
    grant(
        &op,
        &org_id,
        &json!({"overrides": {"maxStorageBytes": 15}, "reason": "block file copies"}),
    )
    .await
    .check_ok();

    let card_dup = op
        .post(
            &format!("{TEST_WS}/boards/{}/cards/{card_id}/duplicate", board.id),
            &json!({}),
        )
        .await;
    check_plan_limit(&card_dup, "max_storage_bytes");

    // Repeated wiki page duplicates exercise `copy_file` directly and must never exceed 15 bytes.
    for _ in 0..2 {
        op.post(
            &format!("{TEST_WS}/wikis/{wiki_id}/pages/{page_id}/duplicate"),
            &json!({}),
        )
        .await
        .check_created();
    }
    let usage: Value = op.get(&format!("/org/{org_id}/usage")).await.ok_json();
    assert_eq!(usage["usage"]["storageBytes"], json!(12), "{usage}");

    ts.teardown().await;
}

/// An upload opened under a higher `max_file_bytes` is refused at completion once the
/// plan is lowered below `upload.size`, and its session is discarded.
#[tokio::test]
async fn completing_an_upload_enforces_the_current_file_size_limit() {
    use base64::Engine as _;
    use sha2::{Digest as _, Sha256};

    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let op = operator(&ts, &ts.client).await;

    let bytes = vec![b'z'; 20];
    let opened: Value = open_upload(&op, &board.id, 20).await.created_json();
    let upload_id = opened["uploadId"].as_str().expect("uploadId");
    let digest = format!(
        "sha-256=:{}:",
        base64::engine::general_purpose::STANDARD.encode(Sha256::digest(&bytes))
    );
    Client::send(
        op.request(
            Method::PUT,
            &format!("{TEST_WS}/uploads/{upload_id}/parts/1"),
        )
        .header("Content-Type", "application/octet-stream")
        .header("Content-Digest", digest)
        .body(bytes),
    )
    .await
    .check_no_content();

    grant(
        &op,
        &org_id,
        &json!({"overrides": {"maxFileBytes": 10}, "reason": "lower max file size mid-upload"}),
    )
    .await
    .check_ok();

    let completed = op
        .post_empty(&format!("{TEST_WS}/uploads/{upload_id}/complete"))
        .await;
    check_plan_limit(&completed, "max_file_bytes");
    op.get(&format!("{TEST_WS}/uploads/{upload_id}"))
        .await
        .check_not_found();

    ts.teardown().await;
}

/// An organization administrator who is not a member of an invite-only board still sees
/// the `form_quota_reached` notification (without leaking the private card title), while
/// an admin who can read the board sees the card and a demoted admin sees `subject: null`.
#[tokio::test]
async fn form_quota_notification_stays_visible_for_an_admin_outside_an_invite_only_board() {
    let ts = Setup::local_mode()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let user2 = ts.client2.me().await;
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'admin' \
             WHERE org_id = '{org_id}' AND user_id = '{}'",
            user2.id
        ))
        .await
        .expect("user2 becomes an org admin");
    set_plan(&ts, "form_submissions_per_month", "1").await;

    // Private board owned only by user1: user2 administers the org but cannot read this board.
    let board: fvoci_model::Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({
                "workspaceId": TEST_WORKSPACE_ID, "visibility": "private", "title": "Secret Intake",
                "cardProperties": [crate::board_forms::select("kind", &["bug", "idea"])],
            }),
        )
        .await
        .created_json();
    let form: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/forms", board.id),
            &json!({
                "title": "Ask", "description": "",
                "fields": [{"propertyId": "kind", "label": "", "helpText": "", "required": true}],
                "thankYouMessage": "Thanks",
            }),
        )
        .await
        .created_json();
    let address = format!("/forms/{}/submit", form["token"].as_str().expect("token"));
    let card = json!({"title": "Secret submission", "note": "", "values": {"kind": "idea"}});
    ts.anonymous().post(&address, &card).await.check_ok();

    let admin1_notes: Vec<Value> = ts.client.get("/notifications").await.ok_json();
    let note1 = admin1_notes
        .iter()
        .find(|n| n["subject"]["kind"] == "form_quota_reached")
        .expect("user1 sees form_quota_reached");
    assert_eq!(note1["subject"]["title"], json!("Secret submission"));
    assert_ne!(note1["subject"]["blockId"].as_str().unwrap_or(""), "");

    let admin2_notes: Vec<Value> = ts.client2.get("/notifications").await.ok_json();
    let note2 = admin2_notes
        .iter()
        .find(|n| n["subject"]["kind"] == "form_quota_reached")
        .expect("user2 still sees form_quota_reached despite private board");
    assert_eq!(note2["subject"]["blockId"], json!(""));
    assert_eq!(note2["subject"]["title"], json!(""));
    assert_eq!(note2["subject"]["containerId"], json!(org_id));

    // Demoting user2 hides the org-admin quota notice (`subject: null`).
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'member' \
             WHERE org_id = '{org_id}' AND user_id = '{}'",
            user2.id
        ))
        .await
        .expect("user2 demoted");
    let demoted_notes: Vec<Value> = ts.client2.get("/notifications").await.ok_json();
    assert!(
        demoted_notes.iter().all(|n| n["subject"].is_null()),
        "{demoted_notes:?}"
    );

    ts.teardown().await;
}
