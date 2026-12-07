//! The accounting data module: off for every organization and tier until the server's
//! operator turns it on (with step-up and a reason, audited), answered as no route while
//! off, and a bridge to the operator's service that sends it the extraction and nothing
//! of who asks, and stores an export with a board through the streaming blob sink.

use fvoci_model::{
    AccountingExport, Container, ListedFile, OperatorSecretModules, UserWorkspace, WorkspaceRole,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TestServer,
};
use crate::fake_accounting::{
    BRIDGE_TOKEN, ExportBody, FakeAccounting, LICENSED_VIEW, RELEASE_ID, SMALL_CSV, SPEC_SHA256,
};
use crate::oidc::org_of;
use crate::plans::{grant, on, operator};

/// One byte over what an export may be.
const OVER: usize = 50 * 1024 * 1024 + 1;

/// A synthetic specification of an extraction, as the service reads it.
fn spec() -> Value {
    json!({
        "variables": ["v_alpha"],
        "curatedView": "panel_a",
        "periodFrom": "2020",
        "periodTo": "2021",
        "corpCodes": ["E-001"],
        "basis": "basis_a",
        "pointInTime": true,
        "selectionPolicy": "policy_a",
    })
}

/// The routes of the module, with a body each takes.
fn routes() -> [(&'static str, &'static str, Value); 5] {
    let extraction = json!({ "spec": spec() });
    [
        ("GET", "status", Value::Null),
        ("GET", "dictionary", Value::Null),
        (
            "POST",
            "preview",
            json!({ "extraction": extraction, "limit": 10 }),
        ),
        (
            "POST",
            "export-to-drive",
            json!({
                "extraction": extraction,
                "format": "csv",
                "fileName": "panel",
                "containerId": "00000000-0000-7000-8000-00000000ffff",
            }),
        ),
        ("POST", "lineage", json!({ "table": "t", "obsId": "o-1" })),
    ]
}

/// The response without the two members naming this request.
fn answer(response: &ApiResponse) -> (StatusCode, Value) {
    let mut body: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
    if let Some(object) = body.as_object_mut() {
        object.remove("instance");
        object.remove("requestId");
    }
    (response.status, body)
}

async fn ask(
    client: &Client,
    workspace: &str,
    (method, route, body): &(&str, &str, Value),
) -> ApiResponse {
    let path = format!("/w/{workspace}/accounting-data/{route}");
    match *method {
        "GET" => client.get(&path).await,
        _ => client.post(&path, body).await,
    }
}

/// Every route of the module answers `client` in `workspace` as a path no route has.
async fn check_no_route(client: &Client, workspace: &str, case: &str) {
    let none = answer(
        &client
            .get(&format!("/w/{workspace}/accounting-data/no-such-route"))
            .await,
    );
    assert_eq!(none.0, StatusCode::NOT_FOUND, "{case}");
    for route in routes() {
        let got = answer(&ask(client, workspace, &route).await);
        assert_eq!(got, none, "{case}: {} {}", route.0, route.1);
        let malformed = client
            .send_raw_body(
                route.0.parse().expect("a method"),
                &format!("/w/{workspace}/accounting-data/{}", route.1),
                "{",
            )
            .await;
        assert_eq!(answer(&malformed), none, "{case}: malformed {}", route.1);
    }
}

async fn switch(op: &Client, org_id: &str, enabled: bool, reason: &str) -> ApiResponse {
    op.put(
        &format!("/operator/orgs/{org_id}/secret-modules"),
        &json!({ "secretAccountingEnabled": enabled, "reason": reason }),
    )
    .await
}

/// The text of the user's workspaces and organizations, as the network carries them.
async fn bootstrap_text(client: &Client) -> String {
    let workspaces = client.get("/users/me/workspaces").await;
    let organizations = client.get("/users/me/organizations").await;
    format!(
        "{}{}",
        String::from_utf8_lossy(&workspaces.body),
        String::from_utf8_lossy(&organizations.body)
    )
}

/// No tier of the six turns the module on; while off, each of its routes answers as no
/// route, a malformed body too, and nothing a member reads says it is there.
#[tokio::test]
async fn every_tier_and_the_own_space_are_told_nothing_of_the_module() {
    let bridge = FakeAccounting::start().await;
    let settings = bridge.settings();
    let ts = Setup::native()
        .configure(on)
        .configure(move |config| config.accounting_data = settings)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let op = operator(&ts, &ts.client).await;
    for tier in ["free", "edu", "edu_pro", "team", "team_pro", "enterprise"] {
        grant(
            &op,
            &org_id,
            &json!({ "tier": tier, "reason": "tier sweep" }),
        )
        .await
        .check_ok();
        let modules: OperatorSecretModules = op
            .get(&format!("/operator/orgs/{org_id}/secret-modules"))
            .await
            .ok_json();
        assert!(!modules.secret_accounting_enabled, "{tier}");
        check_no_route(&op, ROOT_WORKSPACE_ID, tier).await;
    }
    let own: Vec<UserWorkspace> = op.get("/users/me/workspaces").await.ok_json();
    let own = own.last().expect("the own space is listed last");
    check_no_route(&op, &own.id, "own space").await;
    let personal = switch(&op, &own.org_id, true, "a personal space").await;
    assert_eq!(
        personal.status,
        StatusCode::NOT_FOUND,
        "no module in a space"
    );
    let text = bootstrap_text(&op).await;
    assert!(!text.contains("secretAccounting"), "{text}");
    assert!(bridge.requests().is_empty(), "nothing reached the service");
    ts.teardown().await;
}

/// The switch is the operator's, behind step-up and a reason, and recorded each time;
/// turned off, the very next request is no route again.
#[tokio::test]
async fn the_operator_switches_the_module_with_step_up_and_a_recorded_reason() {
    let ts = Setup::native().start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let refused = switch(&ts.client2, &org_id, true, "not an operator").await;
    assert_eq!(
        refused.status,
        StatusCode::FORBIDDEN,
        "a member is no operator"
    );
    let unconfirmed = switch(&ts.client, &org_id, true, "no step-up").await;
    assert_eq!(unconfirmed.status, StatusCode::FORBIDDEN, "step-up first");
    let op = operator(&ts, &ts.client).await;
    let empty = switch(&op, &org_id, true, "  ").await;
    assert_eq!(
        empty.status,
        StatusCode::BAD_REQUEST,
        "a reason is required"
    );
    let long = switch(&op, &org_id, true, &"r".repeat(501)).await;
    assert_eq!(
        long.status,
        StatusCode::BAD_REQUEST,
        "500 characters at most"
    );
    let unknown = switch(&op, "00000000-0000-7000-8000-00000000ffff", true, "x").await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    let on: OperatorSecretModules = switch(&op, &org_id, true, "research pilot").await.ok_json();
    assert!(on.secret_accounting_enabled);
    let status = op.get(&format!("{ROOT_WS}/accounting-data/status")).await;
    assert_eq!(status.ok_json::<Value>(), json!({ "configured": false }));
    let text = bootstrap_text(&op).await;
    assert!(text.contains("\"secretAccountingEnabled\":true"), "{text}");
    let off: OperatorSecretModules = switch(&op, &org_id, false, "pilot over").await.ok_json();
    assert!(!off.secret_accounting_enabled);
    check_no_route(&op, ROOT_WORKSPACE_ID, "switched off").await;

    let audit: Value = op.get("/operator/registers/audit?limit=50").await.ok_json();
    let switches: Vec<&Value> = audit["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter(|entry| entry["action"] == "set_secret_modules")
        .collect();
    let outcomes: Vec<&str> = switches
        .iter()
        .map(|entry| entry["outcome"].as_str().expect("an outcome"))
        .collect();
    assert_eq!(
        outcomes,
        ["succeeded", "succeeded", "refused", "refused", "refused"],
        "newest first: {switches:?}"
    );
    assert_eq!(
        switches[1]["detail"]["secretAccountingEnabled"],
        json!({ "before": false, "after": true })
    );
    ts.teardown().await;
}

/// A server whose organization has the module on, with the service `bridge`, and user1
/// as the operator who turned it on (by a stepped-up session).
async fn enabled_with(bridge: &FakeAccounting) -> (TestServer, Client) {
    let settings = bridge.settings();
    let ts = Setup::native()
        .configure(move |config| config.accounting_data = settings)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let op = operator(&ts, &ts.client).await;
    switch(&op, &org_id, true, "research pilot")
        .await
        .check_ok();
    (ts, op)
}

/// The body of the one request the service took at `path`, the last one.
fn sent(bridge: &FakeAccounting, path: &str) -> Value {
    bridge
        .requests()
        .into_iter()
        .rev()
        .find(|request| request.path == path)
        .map(|request| request.body)
        .unwrap_or_else(|| panic!("nothing was sent to {path}"))
}

/// What the service is sent is the extraction and the token: no cookie, no identifier
/// of the user, the workspace or the organization. Its answers are passed on as they
/// are, and its failures are told without a word of its own.
#[tokio::test]
async fn the_bridge_is_sent_the_extraction_and_nothing_of_who_asks() {
    let bridge = FakeAccounting::start().await;
    let (ts, client) = enabled_with(&bridge).await;
    let status: Value = client
        .get(&format!("{ROOT_WS}/accounting-data/status"))
        .await
        .ok_json();
    assert_eq!(status["configured"], true, "{status}");
    assert_eq!(status["health"]["latestReleaseId"], RELEASE_ID, "{status}");
    assert_eq!(status["release"]["releaseId"], RELEASE_ID, "{status}");
    let dictionary: Value = client
        .get(&format!("{ROOT_WS}/accounting-data/dictionary"))
        .await
        .ok_json();
    assert_eq!(dictionary["variables"][0]["name"], "v_alpha");
    let [_, _, preview, _, lineage] = routes();
    let previewed: Value = ask(&client, ROOT_WORKSPACE_ID, &preview).await.ok_json();
    assert_eq!(previewed["columns"][2], "v_alpha", "{previewed}");
    assert_eq!(
        previewed["rows"][1]["v_alpha"], "9007199254740993",
        "passed on as text"
    );
    assert_eq!(
        sent(&bridge, "/v1/extract/preview"),
        json!({ "spec": spec(), "limit": 10, "allowLicensed": false }),
        "the extraction, and nothing else"
    );
    let traced: Value = ask(&client, ROOT_WORKSPACE_ID, &lineage).await.ok_json();
    assert_eq!(traced["snippet"], "<synthetic>10</synthetic>");
    assert_eq!(
        sent(&bridge, "/v1/lineage/resolve"),
        json!({ "table": "t", "obsId": "o-1", "allowLicensed": false })
    );
    let raw = json!({ "rawId": "raw:synthetic/r-1", "locator": "/doc", "resolver": "xml_path" });
    ask(
        &client,
        ROOT_WORKSPACE_ID,
        &("POST", "lineage", raw.clone()),
    )
    .await
    .check_ok();
    let mut raw_sent = raw;
    raw_sent["allowLicensed"] = json!(false);
    assert_eq!(sent(&bridge, "/v1/lineage/resolve"), raw_sent);

    let me = client.me().await;
    let org_id = org_of(&ts).await;
    for request in bridge.requests() {
        let seen = format!("{request:?}");
        for private in [
            me.id.as_str(),
            org_id.as_str(),
            ROOT_WORKSPACE_ID,
            "fvoci_session",
        ] {
            assert!(
                !seen.contains(private),
                "{private} reached the service: {seen}"
            );
        }
        let token = format!("Bearer {BRIDGE_TOKEN}");
        assert!(request.headers.iter().any(|(_, value)| *value == token));
    }
    check_refusals(&bridge, &client).await;
    ts.teardown().await;
}

/// A licensed view is refused unless asked for, with the service's code alone; a failed
/// service is told without a word of its own; a service with no release is healthy.
async fn check_refusals(bridge: &FakeAccounting, client: &Client) {
    let mut licensed = json!({ "extraction": { "spec": spec() }, "limit": 5 });
    licensed["extraction"]["spec"]["curatedView"] = json!(LICENSED_VIEW);
    let preview = format!("{ROOT_WS}/accounting-data/preview");
    let refused = client.post(&preview, &licensed).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    let text = String::from_utf8_lossy(&refused.body);
    assert!(text.contains("accounting_request_refused") && text.contains("(licensed_data)"));
    assert!(
        !text.contains("allowLicensed"),
        "nothing of the detail: {text}"
    );
    licensed["allowLicensed"] = json!(true);
    client.post(&preview, &licensed).await.check_ok();

    for (status, code) in [(500, "internal"), (502, "bad_gateway")] {
        bridge.fail_with(status, code);
        let failed = client
            .get(&format!("{ROOT_WS}/accounting-data/dictionary"))
            .await;
        assert_eq!(failed.status, StatusCode::SERVICE_UNAVAILABLE);
        let text = String::from_utf8_lossy(&failed.body);
        assert!(text.contains("accounting_bridge_unavailable"), "{text}");
        for leak in [
            "stack trace",
            "/srv/",
            "leaked",
            code,
            &bridge.url,
            BRIDGE_TOKEN,
        ] {
            assert!(!text.contains(leak), "{leak} in {text}");
        }
    }
    bridge.fail_with(422, "invalid_spec");
    let refused = client
        .post(
            &preview,
            &json!({ "extraction": { "spec": spec() }, "limit": 5 }),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    let text = String::from_utf8_lossy(&refused.body);
    assert!(
        text.contains("(invalid_spec)") && !text.contains("stack trace"),
        "{text}"
    );

    let bad = json!({ "extraction": { "spec": spec() }, "limit": 501 });
    let over = client.post(&preview, &bad).await;
    assert_eq!(over.status, StatusCode::BAD_REQUEST, "500 rows at most");
    let both = json!({ "extraction": { "spec": spec(), "specToml": "[spec]" }, "limit": 5 });
    assert_eq!(
        client.post(&preview, &both).await.status,
        StatusCode::BAD_REQUEST
    );

    let before = bridge.requests().len();
    bridge.fail_with(401, "unauthorized");
    let status = client
        .get(&format!("{ROOT_WS}/accounting-data/status"))
        .await;
    assert_eq!(
        status.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "a refused token is ours"
    );
    assert!(bridge.requests().len() > before);
}

/// The service with no release built is there, and says so.
#[tokio::test]
async fn a_service_without_a_release_is_told_as_one() {
    let bridge = FakeAccounting::start().await;
    let (ts, client) = enabled_with(&bridge).await;
    bridge.without_release();
    let status: Value = client
        .get(&format!("{ROOT_WS}/accounting-data/status"))
        .await
        .ok_json();
    assert_eq!(status["configured"], true, "{status}");
    assert_eq!(status["health"]["status"], "no_release", "{status}");
    assert!(status.get("release").is_none(), "{status}");
    ts.teardown().await;
}

/// A guest of a workspace of an organization that has the module is told nothing of it.
#[tokio::test]
async fn a_guest_is_told_nothing_of_the_module() {
    let bridge = FakeAccounting::start().await;
    let (ts, _) = enabled_with(&bridge).await;
    let guest = ts.client2.me().await;
    ts.app
        .store()
        .add_workspace_member(TEST_WORKSPACE_ID, &guest.id, WorkspaceRole::Guest)
        .await
        .expect("a guest of the test workspace");
    check_no_route(&ts.client2, TEST_WORKSPACE_ID, "guest").await;
    ts.teardown().await;
}

async fn board(client: &Client) -> Container {
    client
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({ "workspaceId": ROOT_WORKSPACE_ID, "title": "Data drive" }),
        )
        .await
        .created_json()
}

async fn files_of(client: &Client, board_id: &str) -> Vec<ListedFile> {
    client
        .get(&format!("{ROOT_WS}/containers/{board_id}/files"))
        .await
        .ok_json()
}

async fn export(client: &Client, board_id: &str) -> ApiResponse {
    let [_, _, _, (_, _, mut body), _] = routes();
    body["containerId"] = json!(board_id);
    client
        .post(&format!("{ROOT_WS}/accounting-data/export-to-drive"), &body)
        .await
}

/// An export is streamed into a file of the board and attached to a new card; one over
/// 50 MiB, declared or streamed, is refused and leaves nothing behind.
#[tokio::test]
async fn an_export_streams_into_a_board_file_and_one_too_large_leaves_nothing() {
    let bridge = FakeAccounting::start().await;
    let (ts, client) = enabled_with(&bridge).await;
    let drive = board(&client).await;
    let stored: AccountingExport = export(&client, &drive.id).await.created_json();
    assert_eq!(stored.name, "panel.csv");
    assert_eq!(stored.size, u64::try_from(SMALL_CSV.len()).expect("small"));
    assert_eq!(stored.spec_sha256, SPEC_SHA256);
    assert_eq!(stored.release_id, RELEASE_ID);
    assert_eq!(stored.rows, Some(2));
    assert_eq!(
        sent(&bridge, "/v1/extract/export"),
        json!({ "spec": spec(), "format": "csv", "allowLicensed": false }),
        "no name, board or person goes to the service"
    );
    let bytes = client
        .get(&format!(
            "{ROOT_WS}/containers/{}/files/{}",
            drive.id, stored.file_id
        ))
        .await;
    assert_eq!(String::from_utf8_lossy(&bytes.body), SMALL_CSV);
    let attachments: Vec<Value> = client
        .get(&format!(
            "{ROOT_WS}/boards/{}/cards/{}/attachments",
            drive.id, stored.card_id
        ))
        .await
        .ok_json();
    assert_eq!(attachments.len(), 1, "{attachments:?}");

    let before = files_of(&client, &drive.id).await.len();
    for body in [
        ExportBody::Declared(OVER),
        ExportBody::Streamed(OVER),
        ExportBody::Refused,
    ] {
        bridge.export_with(body);
        let refused = export(&client, &drive.id).await;
        assert_eq!(refused.status, StatusCode::PAYLOAD_TOO_LARGE, "{body:?}");
        assert_eq!(files_of(&client, &drive.id).await.len(), before, "{body:?}");
    }
    let usage = ts
        .app
        .store()
        .upload_usage(&client.me().await.id, i64::MAX)
        .await;
    assert_eq!(usage.expect("usage").user_sessions, 0, "no upload is held");

    let reader = ts.client2.me().await;
    ts.app
        .store()
        .add_workspace_member(ROOT_WORKSPACE_ID, &reader.id, WorkspaceRole::Member)
        .await
        .expect("a member of the root workspace");
    let private: Container = client
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({ "workspaceId": ROOT_WORKSPACE_ID, "title": "Mine", "visibility": "private" }),
        )
        .await
        .created_json();
    bridge.export_with(ExportBody::Small);
    let denied = export(&ts.client2, &private.id).await;
    assert_eq!(
        denied.status,
        StatusCode::NOT_FOUND,
        "a private board of another"
    );
    ts.teardown().await;
}
