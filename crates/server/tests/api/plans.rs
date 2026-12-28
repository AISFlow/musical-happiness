//! Organization plans over the API (`entitlements`): 403 `plan_limit`, 429 `form_quota`,
//! 507 `storage_full`, 413 `file_too_large`, mail quota, `/org/{orgId}/usage`, and grants.

use std::time::Duration;

use fvoci_model::UserWorkspace;
use reqwest::multipart::{Form, Part};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
};
use crate::fake_smtp::FakeSmtp;
use crate::oidc::org_of;
use crate::steps::Steps;
use crate::uploads::{tus_checksum, tus_head, tus_patch};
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

/// Opens a TUS upload of a file of `bytes` bytes to the board `board_id`.
async fn open_upload(client: &Client, board_id: &str, bytes: usize) -> ApiResponse {
    let ws = TEST_WORKSPACE_ID;
    crate::uploads::tus_create_file(client, ws, board_id, "plan.txt", bytes).await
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

/// The organization of `client`'s own space.
pub(crate) async fn personal_org(client: &Client) -> String {
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    workspaces
        .into_iter()
        .find(|each| each.kind == fvoci_model::OrgKind::Personal)
        .expect("an own space")
        .org_id
}

/// A server whose plans are enforced, as [`with_a_board`].
async fn with_plans(setup: Setup) -> (TestServer, Steps) {
    with_a_board(setup.configure(on)).await
}

/// A server, and steps on it: `org` is its organization, and `board` an open board of the
/// workspace.
async fn with_a_board(setup: Setup) -> (TestServer, Steps) {
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("org", org_of(&ts).await);
    let board = r#"POST {ws}/boards {"visibility": "open"} => 201 | board=/id"#;
    steps.run(board).await;
    (ts, steps)
}

/// The first user's session, confirmed as the operator's endpoints ask.
async fn operating(steps: &mut Steps, ts: &TestServer) -> Client {
    steps.confirm_password(ts, "").await;
    steps.client("").clone()
}

const FULL: &str = "507 | because storage_full";
const TOO_LARGE: &str = "413 | because file_too_large";

/// Sends a file of so many bytes to the board, and holds the answer to `told`.
async fn sends(steps: &mut Steps, bytes: usize, told: &str) -> ApiResponse {
    let answer = upload(steps.client(""), steps.named("board"), bytes).await;
    steps.check(&format!("a file of {bytes}"), &answer, told);
    answer
}

/// As [`sends`], opened as an upload in parts.
async fn opens(steps: &mut Steps, bytes: usize, told: &str) -> ApiResponse {
    let answer = open_upload(steps.client(""), steps.named("board"), bytes).await;
    steps.check(&format!("an upload of {bytes}"), &answer, told);
    answer
}

const A_TOKEN: &str = r#"POST /users/me/api-tokens {"name": "agent", "scope": "read", "workspaceIds": ["{workspace}"]}"#;
const THIRD_JOINS: &str = r#"nobody: POST /invitations/accept {"token": "{invited}",
  "account": {"username": "user3", "email": "user3@sample.com", "password": "{password}"}}"#;

/// A full organization refuses new member invitations and join-acceptances with `max_members`.
#[tokio::test]
async fn a_full_organization_refuses_a_member_with_plan_limit() {
    let (ts, mut steps) = with_plans(Setup::native()).await;
    steps.name_redacted("invited", ts.member_link().await);
    set_plan(&ts, "max_members", "2").await;
    let asked = r#"
POST {root}/invitations {"role": "member"} => 403 | because plan_limit | /capability is "max_members""#;
    steps.run(asked).await;
    let full = r#"403 | because plan_limit | /capability is "max_members""#;
    steps.run(&format!("{THIRD_JOINS} => {full}")).await;
    steps
        .run("GET /org/{org}/usage => 200 | /usage/members is 2")
        .await;
    ts.teardown().await;
}

/// A file of the plan's largest size is taken and one byte more is refused, sent whole
/// or opened in parts; past the bytes the plan stores, any file is refused.
#[tokio::test]
async fn a_file_past_the_plan_is_refused_with_plan_limit() {
    let (ts, mut steps) = with_plans(Setup::native()).await;
    set_plan(&ts, "max_file_bytes", "10").await;
    set_plan(&ts, "max_storage_bytes", "25").await;
    sends(&mut steps, 10, "201").await;
    sends(&mut steps, 11, TOO_LARGE).await;
    opens(&mut steps, 11, TOO_LARGE).await;
    sends(&mut steps, 10, "201").await;
    sends(&mut steps, 6, FULL).await;
    sends(&mut steps, 5, "201").await;
    ts.teardown().await;
}

/// FREE lets a member have one token that reaches the organization's workspaces.
#[tokio::test]
async fn a_token_past_the_plan_is_refused_with_plan_limit() {
    let (ts, mut steps) = with_plans(Setup::native()).await;
    let past = r#"403 | because plan_limit | /capability is "max_api_tokens_per_member""#;
    steps.run(&format!("{A_TOKEN} => 201")).await;
    steps.run(&format!("{A_TOKEN} => {past}")).await;
    steps.run(&format!("member: {A_TOKEN} => 201")).await;
    ts.teardown().await;
}

/// With the plans off nothing of a plan is refused, and what was used is read with
/// every limit but the server's open.
#[tokio::test]
async fn with_the_plans_off_nothing_is_refused() {
    let (ts, mut steps) = with_a_board(Setup::native()).await;
    set_plan(&ts, "max_members", "2").await;
    set_plan(&ts, "max_file_bytes", "10").await;
    set_plan(&ts, "max_api_tokens_per_member", "1").await;
    steps.name_redacted("invited", ts.member_link().await);
    steps.run(&format!("{THIRD_JOINS} => 200")).await;
    sends(&mut steps, 11, "201").await;
    steps.run(&format!("{A_TOKEN} => 201")).await;
    steps.run(&format!("{A_TOKEN} => 201")).await;
    let asked = r#"
GET /org/{org}/usage => 200 | has {"enforced": false, "tier": "free"} | /entitlements/maxMembers is null
  | /usage/members is 3"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// The administrators read the plan and what was used; a member who administers
/// nothing finds no such page, nor anybody of an account's own space.
#[tokio::test]
async fn the_admins_read_what_their_organization_used() {
    let (ts, mut steps) = with_plans(Setup::native()).await;
    sends(&mut steps, 12, "201").await;
    steps.name("own", personal_org(&ts.client).await);
    let asked = r#"
member: GET /org/{org}/usage => 404
GET /org/{own}/usage => 404
GET /org/{org}/usage => 200 | has {"enforced": true, "tier": "free"} | /entitlements/maxMembers is 3
  | /usage has {"members": 2, "storageBytes": 12}"#;
    let usage = steps.run(asked).await.value();
    let period = usage["period"].as_str().expect("the month");
    assert_eq!(period.len(), 7, "YYYY-MM: {period}");
    assert!(usage["resetsAt"].as_i64().expect("a time") > 0, "{usage}");
    ts.teardown().await;
}

/// A form of a board of that visibility and title in the test's workspace that takes
/// cards: `form` is its token.
async fn intake_form(steps: &mut Steps, visibility: &str, title: &str) {
    let kind = crate::board_forms::select("kind", &["bug", "idea"]);
    steps.name("kind", kind.to_string());
    steps.name("visibility", visibility);
    steps.name("title", title);
    let asked = r#"
POST {ws}/boards {"visibility": "{visibility}", "title": "{title}", "cardProperties": [{kind}]} => 201 | intake=/id
POST {ws}/boards/{intake}/forms {"title": "Ask", "description": "", "thankYouMessage": "Thanks", "fields": [
  {"propertyId": "kind", "label": "", "helpText": "", "required": true}]} => 201 | form=/token"#;
    steps.run(asked).await;
}

const A_CARD: &str = r#"nobody: POST /forms/{form}/submit {"title": "An idea", "note": "", "values": {"kind": "idea"}}"#;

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
    let (ts, mut steps) = with_plans(Setup::local_mode()).await;
    set_plan(&ts, "form_submissions_per_month", "1").await;
    intake_form(&mut steps, "open", "Intake").await;
    steps.run(&format!("{A_CARD} => 200")).await;
    let refused = steps
        .run(&format!("{A_CARD} => 429 | because form_quota"))
        .await;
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
    let (ts, mut steps) = with_plans(Setup::local_mode()).await;
    set_plan(&ts, "form_submissions_per_month", "1").await;
    intake_form(&mut steps, "open", "Intake").await;
    let mut socket = Socket::connect_as(&ts.client).await;
    steps.run(&format!("{A_CARD} => 200")).await;
    let heard = hears_notifications(&mut socket).await;
    let queued = ts.app.store();
    let queued = queued.texts_unchecked("SELECT kind FROM mail_outbox").await;
    let queued = queued.expect("the outbox is read");
    let nothing: [String; 0] = [];
    assert!(heard, "the administrator hears of their notifications");
    assert_eq!(queued, nothing, "queued without mail");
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
    let (ts, mut steps) = with_plans(Setup::native()).await;
    set_plan(&ts, "max_file_bytes", "0").await;
    sends(&mut steps, 1, TOO_LARGE).await;
    opens(&mut steps, 1, TOO_LARGE).await;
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
    let (ts, mut steps) = with_plans(Setup::native()).await;
    steps.name("own", personal_org(&ts.client2).await);
    let alpha = r#"{"alphaEarlyAdopter": true, "overrides": {"maxFileBytes": 10}, "reason": "Alpha early adopter"}"#;
    steps.name("alpha", alpha);
    let asked = r"
PUT /operator/orgs/{org}/entitlements {alpha} => 403 | because password_confirmation_required";
    steps.run(asked).await;
    let operator = operating(&mut steps, &ts).await;
    sends(&mut steps, 11, "201").await;
    steps.name("me", operator.me().await.id);
    // An organization there is none of answers as one's own space, and is recorded refused.
    let asked = r#"
PUT /operator/orgs/{org}/entitlements {"alphaEarlyAdopter": true, "tier": "edu", "reason": "both"} => 400
  | at /alphaEarlyAdopter
PUT /operator/orgs/{org}/entitlements {"tier": "team", "reason": " "} => 400
PUT /operator/orgs/{own}/entitlements {alpha} => 404
PUT /operator/orgs/{unknown}/entitlements {alpha} => 404
GET /operator/orgs/{own}/entitlements => 404
PUT /operator/orgs/{org}/entitlements {alpha} => 200 | set=/
  | has {"tier": "team", "alphaEarlyAdopter": true, "grantedBy": "{me}"}
  | /entitlements/maxFileBytes is 10 | /entitlements/maxMembers is null"#;
    steps.run(asked).await;
    sends(&mut steps, 11, TOO_LARGE).await;
    let asked = r#"
GET /operator/orgs/{org}/entitlements => 200 | is {set}
GET /operator/registers/audit => 200 | /entries some {"action": "grant_entitlements", "outcome": "succeeded",
  "reason": "Alpha early adopter"}"#;
    let audit = steps.run(asked).await.value();
    let entries = audit["entries"].as_array().expect("entries").iter();
    let grants = entries.filter(|entry| entry["action"] == "grant_entitlements");
    assert_eq!(grants.count(), 5, "the refused ones too: {audit}");
    let tiers = ts.app.store().texts_unchecked(
        "SELECT concat_ws(' ', detail #>> '{before,tier}', \
         detail #>> '{before,alphaEarlyAdopter}', detail #>> '{after,tier}', \
         detail #>> '{after,alphaEarlyAdopter}', detail #>> '{after,overrides,maxFileBytes}') \
         FROM operator_audit_log \
         WHERE action = 'grant_entitlements' AND outcome = 'succeeded'",
    );
    let tiers = tiers.await.expect("the register is read");
    let before_and_after = "free false team true 10";
    assert_eq!(
        tiers,
        [before_and_after],
        "the plan before the alpha grant and after it"
    );
    ts.teardown().await;
}

/// Past its month's workspace mail, an organization's invitation is held: written
/// `over_quota`, never sent and counted nowhere. A cap of none holds the first.
#[tokio::test]
async fn past_its_months_mail_an_organizations_invitation_is_held_unsent() {
    let smtp = FakeSmtp::start_on(0).await;
    let (ts, mut steps) = with_plans(Setup::native().smtp(smtp.settings())).await;
    steps.name("root-id", ROOT_WORKSPACE_ID);
    let of_root = r#"GET /users/me/workspaces => 200 | some {"id": "{root-id}", "orgId": "{org}"}"#;
    steps.run(of_root).await;
    set_plan(&ts, "workspace_mail_per_month", "0").await;
    let asked = r#"
POST {root}/boards {"visibility": "open"} => 201 | of-root=/id
POST {root}/invitations {"role": "guest", "containerId": "{of-root}", "containerRole": "viewer"} => 201 | link=/token
POST {root}/invitations/mail {"token": "{link}", "recipients": ["held@example.test"]} => 204"#;
    steps.run(asked).await;
    assert!(ts.app.finish_background(Duration::from_secs(10)).await);
    let outbox = "SELECT kind || ' ' || coalesce(outcome, 'waits') FROM mail_outbox";
    let outbox = ts.app.store().texts_unchecked(outbox).await;
    let outbox = outbox.expect("the outbox is read");
    assert_eq!(outbox, ["invitation over_quota"]);
    assert!(smtp.messages().await.is_empty(), "nothing was sent");
    let asked = r"
GET /org/{org}/usage => 200 | /usage/workspaceMail is 0 | /entitlements/workspaceMailPerMonth is 0";
    steps.run(asked).await;
    ts.teardown().await;
}

/// How many of twelve requests at once are answered with `taken`; the others are refused
/// for the organization's storage, which is full.
async fn taken_of_twelve<A>(steps: &mut Steps, asked: Vec<A>, taken: StatusCode) -> u64
where
    A: Future<Output = ApiResponse> + Send + 'static,
{
    assert_eq!(asked.len(), 12, "twelve are asked");
    let mut tasks: tokio::task::JoinSet<ApiResponse> = asked.into_iter().collect();
    let mut count = 0;
    while let Some(answer) = tasks.join_next().await {
        let answer = answer.expect("the request is answered");
        if answer.status == taken {
            count += 1;
        } else {
            steps.check("one that does not fit", &answer, FULL);
        }
    }
    count
}

/// Concurrent uploads stay within the plan's storage cap: at most as many succeed as
/// fit in the remaining bytes, and stored bytes never exceed the cap.
#[tokio::test]
async fn concurrent_uploads_stay_within_the_plans_storage_cap() {
    let (ts, mut steps) = with_plans(Setup::native()).await;
    set_plan(&ts, "max_storage_bytes", "10").await;
    let one = || {
        let (client, board) = (ts.client.clone(), steps.named("board").to_owned());
        async move { upload(&client, &board, 2).await }
    };
    let uploads = (0..12).map(|_| one()).collect();
    let created = taken_of_twelve(&mut steps, uploads, StatusCode::CREATED).await;
    assert!((1..=5).contains(&created), "created={created}");
    let stored = storage_bytes(&mut steps).await;
    assert_eq!(stored, created * 2, "no more than the cap of 10");
    ts.teardown().await;
}

async fn storage_bytes(steps: &mut Steps) -> u64 {
    let usage = "GET /org/{org}/usage => 200 | /usage/storageBytes number";
    let usage = steps.run(usage).await.value();
    usage["usage"]["storageBytes"].as_u64().expect("bytes")
}

/// Sets the bytes the organization may store, as the operator.
async fn cap_storage(steps: &mut Steps, bytes: u64) {
    steps.name("cap", bytes.to_string());
    let asked = r#"
PUT /operator/orgs/{org}/entitlements {"overrides": {"maxStorageBytes": {cap}}, "reason": "tight"} => 200"#;
    steps.run(asked).await;
}

/// Concurrent file-version restores across files stay within the plan's storage cap.
#[tokio::test]
async fn concurrent_file_version_restores_stay_within_the_plans_storage_cap() {
    let (ts, mut steps) = with_plans(Setup::native()).await;
    let mut restores = Vec::new();
    for _ in 0..12 {
        sends(&mut steps, 2, "201 | file=/fileId").await;
        sends(&mut steps, 1, "201 | next=/fileId").await;
        let asked = r#"
POST {ws}/containers/{board}/files/{file}/versions {"baseVersion": 1, "fileId": "{next}"} => 201"#;
        steps.run(asked).await;
        restores.push(steps.filled("{ws}/containers/{board}/files/{file}/versions/1/restore"));
    }
    let cap = storage_bytes(&mut steps).await + 10;
    let operator = operating(&mut steps, &ts).await;
    cap_storage(&mut steps, cap).await;
    let one = |path: String| {
        let client = operator.clone();
        async move { client.post(&path, &json!({"baseVersion": 2})).await }
    };
    let restores = restores.into_iter().map(one).collect();
    let taken = taken_of_twelve(&mut steps, restores, StatusCode::OK).await;
    assert!((1..=5).contains(&taken), "restored={taken}");
    assert!(storage_bytes(&mut steps).await <= cap);
    ts.teardown().await;
}

/// Adding a version from an upload does not double-count bytes; restore enforces `507`.
#[tokio::test]
async fn adding_a_larger_file_version_respects_max_storage_bytes() {
    let (ts, mut steps) = with_plans(Setup::native()).await;
    operating(&mut steps, &ts).await;
    sends(&mut steps, 20, "201 | file=/fileId").await;
    sends(&mut steps, 10, "201 | second=/fileId").await;
    steps.name(
        "versions",
        steps.filled("{ws}/containers/{board}/files/{file}/versions"),
    );
    steps
        .run(r#"POST {versions} {"baseVersion": 1, "fileId": "{second}"} => 201"#)
        .await;
    sends(&mut steps, 20, "201 | third=/fileId").await;
    assert_eq!(storage_bytes(&mut steps).await, 50);

    cap_storage(&mut steps, 55).await;
    steps
        .run(r#"POST {versions} {"baseVersion": 2, "fileId": "{third}"} => 201"#)
        .await;
    assert_eq!(storage_bytes(&mut steps).await, 50);
    let restore = r#"POST {versions}/1/restore {"baseVersion": 3}"#;
    steps.run(&format!("{restore} => {FULL}")).await;
    cap_storage(&mut steps, 70).await;
    steps.run(&format!("{restore} => 200")).await;
    assert_eq!(storage_bytes(&mut steps).await, 70);
    ts.teardown().await;
}

/// Duplicating a card with an attachment (`pre_copy_files_to_container`) and duplicating
/// a wiki page displaying a file (`copy_card_files_into` -> `copy_file`) both respect
/// `max_storage_bytes`.
#[tokio::test]
async fn copying_cards_and_pages_with_files_respects_max_storage_bytes() {
    let (ts, mut steps) = with_plans(Setup::native()).await;
    let operator = operating(&mut steps, &ts).await;
    sends(&mut steps, 6, "201 | file=/fileId").await;
    let asked = r#"
POST {ws}/boards/{board}/cards {"title": "With file"} => 201 | card=/id
POST {ws}/boards/{board}/cards/{card}/attachments {"fileId": "{file}"} => 201
POST {ws}/wikis {"visibility": "open"} => 201 | wiki=/id
POST {ws}/wikis/{wiki}/pages {"parentId": "", "title": "Spec"} => 201 | page=/id | read=/updatedAt"#;
    steps.run(asked).await;
    let shown = upload(&operator, steps.named("wiki"), 6).await;
    steps.check("a file of the wiki", &shown, "201 | shown=/fileId");
    let asked = r#"
PATCH {ws}/wikis/{wiki}/pages/{page} {"readAt": {read}, "body": {"type": "doc", "content": [
  {"type": "file", "attrs": {"fileId": "{shown}"}}]}} => 200"#;
    steps.run(asked).await;
    // 12 bytes stored across the board and wiki; cap at 15 so neither 6-byte copy fits.
    cap_storage(&mut steps, 15).await;
    let copied = "POST {ws}/boards/{board}/cards/{card}/duplicate {}";
    steps.run(&format!("{copied} => {FULL}")).await;
    // Repeated wiki page duplicates exercise `copy_file` directly and must never exceed 15 bytes.
    let copied = "POST {ws}/wikis/{wiki}/pages/{page}/duplicate {} => 201";
    steps.run(&format!("{copied}\n{copied}")).await;
    assert_eq!(storage_bytes(&mut steps).await, 12);
    ts.teardown().await;
}

/// An upload opened under a higher `max_file_bytes` is refused at completion once the
/// plan is lowered below `upload.size`, and its session is discarded.
#[tokio::test]
async fn completing_an_upload_enforces_the_current_file_size_limit() {
    let (ts, mut steps) = with_plans(Setup::native()).await;
    let operator = operating(&mut steps, &ts).await;
    let part = [b'z'; 10];
    let sum = tus_checksum(&part);
    let opened = opens(&mut steps, 20, "201").await;
    let id = opened.header("fvoci-upload-id");
    let sent = tus_patch(&operator, TEST_WORKSPACE_ID, &id, 0, &part, Some(&sum)).await;
    sent.check_no_content();
    let asked = r#"
PUT /operator/orgs/{org}/entitlements {"overrides": {"maxFileBytes": 10}, "reason": "lower max"} => 200"#;
    steps.run(asked).await;
    let sent = tus_patch(&operator, TEST_WORKSPACE_ID, &id, 10, &part, Some(&sum)).await;
    steps.check("the last part", &sent, TOO_LARGE);
    let discarded = tus_head(&operator, TEST_WORKSPACE_ID, &id).await;
    assert_eq!(
        discarded.status,
        StatusCode::NOT_FOUND,
        "discarded upload is 404"
    );
    ts.teardown().await;
}

/// An organization administrator who is not a member of an invite-only board still sees
/// the `form_quota_reached` notification (without leaking the private card title), while
/// an admin who can read the board sees the card and a demoted admin sees `subject: null`.
#[tokio::test]
async fn form_quota_notification_stays_visible_for_an_admin_outside_an_invite_only_board() {
    let (ts, mut steps) = with_plans(Setup::local_mode()).await;
    steps.identify("member").await;
    let of_org = |role: &str| {
        let (org, member) = (steps.named("org"), steps.named("member"));
        format!(
            "UPDATE organization_members SET role = '{role}' \
             WHERE org_id = '{org}' AND user_id = '{member}'"
        )
    };
    let (promoted, demoted) = (of_org("admin"), of_org("member"));
    let system = ts.app.store().system();
    system
        .execute_unchecked(&promoted)
        .await
        .expect("an org admin");
    set_plan(&ts, "form_submissions_per_month", "1").await;

    // Private board owned only by user1: user2 administers the org but cannot read this board.
    intake_form(&mut steps, "private", "Secret Intake").await;
    steps.run(&format!("{A_CARD} => 200")).await;
    let reached = async |steps: &mut Steps, who: &str| {
        let listed = steps
            .run(&format!("{who}GET /notifications => 200"))
            .await
            .value();
        let mut subjects = listed.as_array().expect("a list").iter();
        let reached = subjects.find(|note| note["subject"]["kind"] == "form_quota_reached");
        reached.expect("they see form_quota_reached")["subject"].clone()
    };
    let told = reached(&mut steps, "").await;
    assert_eq!(told["title"], "An idea");
    assert_ne!(told["blockId"].as_str().unwrap_or(""), "");
    let told = reached(&mut steps, "member: ").await;
    let named = (&told["blockId"], &told["title"], &told["containerId"]);
    let org = json!(steps.named("org"));
    assert_eq!(
        named,
        (&json!(""), &json!(""), &org),
        "despite private board"
    );

    // Demoting user2 hides the org-admin quota notice (`subject: null`).
    system.execute_unchecked(&demoted).await.expect("demoted");
    let told = steps.run("member: GET /notifications => 200").await.value();
    let mut told = told.as_array().expect("a list").iter();
    assert!(told.all(|note| note["subject"].is_null()), "{told:?}");
    ts.teardown().await;
}
