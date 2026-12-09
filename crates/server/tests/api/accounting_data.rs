//! The accounting data module: off for every organization and tier until the server's
//! operator turns it on (with step-up and a reason, audited), answered as no route while
//! off and to a guest or anybody without a session, and a bridge to the operator's
//! service that sends it the extraction and nothing of who asks (its exports:
//! `accounting_export`).

use fvoci_model::accounting_data::OperatorSecretModules;
use fvoci_model::{UserWorkspace, WorkspaceRole};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, HIDDEN_WORKSPACE_ID, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer,
};
use crate::fake_accounting::{BRIDGE_TOKEN, FakeAccounting, LICENSED_VIEW, RELEASE_ID};
use crate::fake_oidc::FakeProvider;
use crate::oidc::{org_of, set_provider, with_key_and_private_addresses};
use crate::plans::{grant, on, operator};
use crate::sso::{Passwords, admin_through_provider, require_sso};

/// A synthetic specification of an extraction, as the service reads it.
pub(crate) fn spec() -> Value {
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
pub(crate) fn routes() -> [(&'static str, &'static str, Value); 5] {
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
    let mut body: Value = serde_json::from_slice(&response.body)
        .unwrap_or_else(|error| panic!("a JSON answer ({error}): {}", response.text()));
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

/// The operator's switch of the module to on, for `reason`.
pub(crate) fn switched_on(reason: &str) -> Value {
    json!({ "secretAccountingEnabled": true, "reason": reason })
}

/// The operator's switch of `org_id`'s secret modules to what `wanted` asks.
pub(crate) async fn switch(op: &Client, org_id: &str, wanted: &Value) -> ApiResponse {
    op.put(&format!("/operator/orgs/{org_id}/secret-modules"), wanted)
        .await
}

/// The text of the user's workspaces and organizations, as the network carries them.
pub(crate) async fn bootstrap_text(client: &Client) -> String {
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
    let personal = switch(&op, &own.org_id, &switched_on("a personal space")).await;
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
    let refused = switch(&ts.client2, &org_id, &switched_on("not an operator")).await;
    assert_eq!(
        refused.status,
        StatusCode::FORBIDDEN,
        "a member is no operator"
    );
    let unconfirmed = switch(&ts.client, &org_id, &switched_on("no step-up")).await;
    assert_eq!(unconfirmed.status, StatusCode::FORBIDDEN, "step-up first");
    let op = operator(&ts, &ts.client).await;
    let empty = switch(&op, &org_id, &switched_on("  ")).await;
    assert_eq!(
        empty.status,
        StatusCode::BAD_REQUEST,
        "a reason is required"
    );
    let long = switch(&op, &org_id, &switched_on(&"r".repeat(501))).await;
    assert_eq!(
        long.status,
        StatusCode::BAD_REQUEST,
        "500 characters at most"
    );
    let unknown = switch(
        &op,
        "00000000-0000-7000-8000-00000000ffff",
        &switched_on("x"),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    let on: OperatorSecretModules = switch(&op, &org_id, &switched_on("research pilot"))
        .await
        .ok_json();
    assert!(on.secret_accounting_enabled);
    let status = op.get(&format!("{ROOT_WS}/accounting-data/status")).await;
    assert_eq!(status.ok_json::<Value>(), json!({ "configured": false }));
    let text = bootstrap_text(&op).await;
    assert!(text.contains("\"secretAccountingEnabled\":true"), "{text}");
    let off: OperatorSecretModules = switch(
        &op,
        &org_id,
        &json!({ "secretAccountingEnabled": false, "reason": "pilot over" }),
    )
    .await
    .ok_json();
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

/// A server whose organization has the module on, with the service `bridge`; user1 as
/// the operator who turned it on, by the stepped-up session that is user1's only one now
/// (the step-up renews the cookie); and the organization.
pub(crate) async fn enabled_with(bridge: &FakeAccounting) -> (TestServer, Client, String) {
    let settings = bridge.settings();
    let ts = Setup::native()
        .configure(move |config| config.accounting_data = settings)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let op = operator(&ts, &ts.client).await;
    switch(&op, &org_id, &switched_on("research pilot"))
        .await
        .check_ok();
    (ts, op, org_id)
}

/// The body of the one request the service took at `path`, the last one.
pub(crate) fn sent(bridge: &FakeAccounting, path: &str) -> Value {
    bridge
        .requests()
        .into_iter()
        .rev()
        .find(|request| request.path == path)
        .map_or_else(
            || panic!("nothing was sent to {path}"),
            |request| request.body,
        )
}

/// What the service is sent is the extraction and the token: no cookie, no identifier
/// of the user, the workspace or the organization. Its answers are passed on as they
/// are, and its failures are told without a word of its own.
#[tokio::test]
async fn the_bridge_is_sent_the_extraction_and_nothing_of_who_asks() {
    let bridge = FakeAccounting::start().await;
    let (ts, client, org_id) = enabled_with(&bridge).await;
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
    let one = json!({ "extraction": { "spec": spec() }, "limit": 1 });
    let previewed: Value = ask(&client, ROOT_WORKSPACE_ID, &("POST", "preview", one))
        .await
        .ok_json();
    assert_eq!(sent(&bridge, "/v1/extract/preview")["limit"], 1);
    assert_eq!(
        previewed["rows"].as_array().map(Vec::len),
        Some(1),
        "{previewed}"
    );
    assert_eq!(previewed["totalMatchedRows"], 2, "{previewed}");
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
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "licensed data");
    let text = String::from_utf8_lossy(&refused.body);
    assert_eq!(refused.problem_type(), "/problems/bad-request", "{text}");
    assert!(text.contains("(licensed_data)"), "{text}");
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
        assert_eq!(
            failed.status,
            StatusCode::SERVICE_UNAVAILABLE,
            "the service's {status}"
        );
        let text = String::from_utf8_lossy(&failed.body);
        assert_eq!(
            failed.problem_type(),
            "/problems/service-unavailable",
            "{text}"
        );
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
    assert_eq!(
        refused.status,
        StatusCode::BAD_REQUEST,
        "an unknown variable"
    );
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
        StatusCode::BAD_REQUEST,
        "a spec and its TOML at once"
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
    assert!(bridge.requests().len() > before, "the service was asked");
}

/// The service with no release built is there, and says so; one that names a release
/// but has no route of it (a 404 that is no `no_release`) has failed.
#[tokio::test]
async fn a_service_without_a_release_is_told_as_one() {
    let bridge = FakeAccounting::start().await;
    let (ts, client, _) = enabled_with(&bridge).await;
    bridge.without_release();
    let status: Value = client
        .get(&format!("{ROOT_WS}/accounting-data/status"))
        .await
        .ok_json();
    assert_eq!(status["configured"], true, "{status}");
    assert_eq!(status["health"]["status"], "no_release", "{status}");
    assert!(status.get("release").is_none(), "{status}");
    bridge.without_release_route();
    let failed = client
        .get(&format!("{ROOT_WS}/accounting-data/status"))
        .await;
    assert_eq!(
        failed.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        failed.text()
    );
    ts.teardown().await;
}

/// A guest of a workspace of an organization that has the module is told nothing of it
/// there: the second user, a member of the organization's first two workspaces, is a guest
/// of its third, whose entry says nothing of the module and whose routes are no routes.
#[tokio::test]
async fn a_guest_is_told_nothing_of_the_module() {
    let bridge = FakeAccounting::start().await;
    let (ts, client, _) = enabled_with(&bridge).await;
    let guest = ts.client2.me().await;
    ts.app
        .store()
        .add_workspace_member(HIDDEN_WORKSPACE_ID, &guest.id, WorkspaceRole::Guest)
        .await
        .expect("a guest of the organization's other workspace");
    check_no_route(&ts.client2, HIDDEN_WORKSPACE_ID, "guest").await;
    let theirs: Vec<Value> = ts.client2.get("/users/me/workspaces").await.ok_json();
    let entry = |id: &str| {
        theirs
            .iter()
            .find(|one| one["id"] == id)
            .unwrap_or_else(|| panic!("{id} is listed: {theirs:?}"))
    };
    assert!(
        entry(HIDDEN_WORKSPACE_ID)
            .get("secretAccountingEnabled")
            .is_none(),
        "the guest's workspace says nothing of it: {theirs:?}"
    );
    assert_eq!(
        entry(ROOT_WORKSPACE_ID)["secretAccountingEnabled"],
        true,
        "where they are a member it is on: {theirs:?}"
    );
    // Nor is anybody without a session, whatever the workspace.
    let anonymous = ts.anonymous();
    check_no_route(&anonymous, ROOT_WORKSPACE_ID, "no session").await;
    let text = bootstrap_text(&client).await;
    assert!(
        text.contains("\"secretAccountingEnabled\":true"),
        "a member is: {text}"
    );
    assert!(bridge.requests().is_empty(), "nothing reached the service");
    ts.teardown().await;
}

/// Behind an SSO wall, a password session gets the no-route 404 on every accounting
/// route — whether the module is off or on — and is told nothing of the module in its
/// workspace list; only a session made through the organization's provider opens it.
#[tokio::test]
async fn an_organization_behind_the_sso_wall_keeps_the_module_behind_it() {
    let fake = FakeProvider::start().await;
    let bridge = FakeAccounting::start().await;
    let settings = bridge.settings();
    let ts = Setup::local_mode()
        .trusting_oidc_provider(&fake.certificate_der)
        .configure(with_key_and_private_addresses)
        .configure(move |config| config.accounting_data = settings)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let sso_admin = admin_through_provider(&ts, &fake, &org_id).await;
    require_sso(&sso_admin, &org_id, &fake, Passwords::Refused)
        .await
        .check_ok();

    // Off behind the wall: password and SSO sessions alike get the no-route 404.
    check_no_route(&ts.client, ROOT_WORKSPACE_ID, "sso walled, off, password").await;
    check_no_route(&sso_admin, ROOT_WORKSPACE_ID, "sso walled, off, sso").await;

    // Operator step-up turns the module on using user1's password session.
    let op = operator(&ts, &ts.client).await;
    switch(&op, &org_id, &switched_on("sso wall test"))
        .await
        .check_ok();

    // Password session still does not open the organization: no route and no bootstrap hint.
    check_no_route(&op, ROOT_WORKSPACE_ID, "sso walled, on, password").await;
    let pw_text = bootstrap_text(&op).await;
    assert!(
        !pw_text.contains("secretAccounting"),
        "a walled password session must not see the switch: {pw_text}"
    );
    assert!(bridge.requests().is_empty(), "nothing reached the service");

    // The provider's session opens the organization and its accounting module.
    let sso_text = bootstrap_text(&sso_admin).await;
    assert!(
        sso_text.contains("\"secretAccountingEnabled\":true"),
        "the provider session sees the switch: {sso_text}"
    );
    let status: Value = sso_admin
        .get(&format!("{ROOT_WS}/accounting-data/status"))
        .await
        .ok_json();
    assert_eq!(status["configured"], true, "{status}");
    ts.teardown().await;
    fake.stop();
}

/// Public unauthenticated `/problems` and `/problems/accounting-*` disclose zero strings
/// about the secret accounting module, its operation IDs, or `FVOCI_ACCOUNTING_DATA_URL`.
#[tokio::test]
async fn public_problems_disclose_nothing_about_accounting_module() {
    let ts = Setup::native().start().await;
    let http = reqwest::Client::new();
    let list = Client::send(http.get(format!("{}/problems", ts.base_url))).await;
    list.check_ok();
    let list_lower = list.text().to_ascii_lowercase();
    for secret in [
        "accounting",
        "fvoci_accounting_data_url",
        "previewaccountingextraction",
        "exportaccountingextraction",
        "resolveaccountinglineage",
        "getaccountingdictionary",
    ] {
        assert!(
            !list_lower.contains(secret),
            "public /problems leaked {secret:?}"
        );
    }
    for path in [
        "/problems/accounting-bridge-unavailable",
        "/problems/accounting-request-refused",
    ] {
        let missing = Client::send(http.get(format!("{}{path}", ts.base_url))).await;
        missing.check_error(StatusCode::NOT_FOUND, "problem type not found");
        assert_eq!(missing.problem_type(), "/problems/not-found", "{path}");
    }
    ts.teardown().await;
}

/// Normalized headers of a response for exact non-disclosure comparison (strips per-request
/// `x-request-id`, `date`, and `content-length` which can vary only by dynamic values).
fn comparable_headers(response: &ApiResponse) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = response
        .headers
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "x-request-id" | "date" | "content-length"))
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                value.to_str().unwrap_or("<binary>").to_owned(),
            )
        })
        .collect();
    pairs.sort();
    pairs
}

/// Wrong HTTP methods, missing CSRF header, foreign Origin, oversized bodies, bogus
/// bearer tokens, and regular-org sessions due for renewal all produce the exact same
/// 404 status, problem body, and response headers on `/accounting-data/*` as on an
/// unknown route.
#[tokio::test]
async fn denied_callers_cannot_fingerprint_accounting_routes_by_method_csrf_body_or_headers() {
    let bridge = FakeAccounting::start().await;
    let settings = bridge.settings();
    let ts = Setup::native()
        .configure(move |config| config.accounting_data = settings)
        .start()
        .await
        .init_basic()
        .await;
    let http = reqwest::Client::new();
    let base = format!("{}/api/v1/w/{ROOT_WORKSPACE_ID}", ts.base_url);
    let baseline = Client::send(http.get(format!("{base}/nonexistent-route"))).await;
    let want_answer = answer(&baseline);
    let want_headers = comparable_headers(&baseline);
    assert_eq!(want_answer.0, StatusCode::NOT_FOUND);

    let big = vec![b'a'; 65_537];
    let unauth_probes = [
        http.delete(format!("{base}/accounting-data/preview")),
        http.put(format!("{base}/accounting-data/dictionary")),
        http.post(format!("{base}/accounting-data/status")),
        http.get(format!("{base}/accounting-data/preview")),
        http.post(format!("{base}/accounting-data/preview"))
            .body("{}"),
        http.post(format!("{base}/accounting-data/preview"))
            .header("Origin", "https://evil.example")
            .body("{}"),
        http.post(format!("{base}/accounting-data/preview"))
            .header("X-Requested-With", "XMLHttpRequest")
            .body(big.clone()),
        http.post(format!("{base}/accounting-data/preview"))
            .header("X-Requested-With", "XMLHttpRequest")
            .header("Authorization", "Bearer invalid-token")
            .body(big.clone()),
    ];
    for (idx, req) in unauth_probes.into_iter().enumerate() {
        let got = Client::send(req).await;
        assert_eq!(answer(&got), want_answer, "unauth probe {idx}");
        assert_eq!(
            comparable_headers(&got),
            want_headers,
            "unauth headers {idx}"
        );
        assert!(got.headers.get("allow").is_none(), "no Allow header {idx}");
        assert!(
            got.headers.get("set-cookie").is_none(),
            "no Set-Cookie header {idx}"
        );
    }

    // Regular org member (module OFF): backdate session last_used_at so renewal is due,
    // then verify wrong method, missing CSRF, oversized body, and GET all match
    // `/nonexistent-route` identically with zero Set-Cookie and no session touch.
    let session = ts
        .app
        .store()
        .get_session(
            &fvoci_server::auth::secret::token_digest(&ts.client.token),
            0,
            i64::MIN,
        )
        .await
        .expect("session stored");
    let due_at = fvoci_server::auth::now_millis() - 11 * 60_000;
    ts.app
        .store()
        .set_session_last_used(&session.id, due_at)
        .await
        .expect("backdate session last_used_at");
    let cookie_header = format!("fvoci_session={}", ts.client.token);
    let member_probes = [
        http.delete(format!("{base}/accounting-data/preview"))
            .header("Cookie", &cookie_header),
        http.put(format!("{base}/accounting-data/status"))
            .header("Cookie", &cookie_header),
        http.post(format!("{base}/accounting-data/preview"))
            .header("Cookie", &cookie_header)
            .body("{}"),
        http.post(format!("{base}/accounting-data/preview"))
            .header("Cookie", &cookie_header)
            .header("X-Requested-With", "XMLHttpRequest")
            .body(big),
        http.get(format!("{base}/accounting-data/status"))
            .header("Cookie", &cookie_header),
    ];
    for (idx, req) in member_probes.into_iter().enumerate() {
        let got = Client::send(req).await;
        assert_eq!(answer(&got), want_answer, "member probe {idx}");
        assert_eq!(
            comparable_headers(&got),
            want_headers,
            "member headers {idx}"
        );
        assert!(
            got.headers.get("set-cookie").is_none(),
            "denied member must not receive Set-Cookie {idx}"
        );
    }
    assert!(bridge.requests().is_empty(), "nothing reached the service");
    ts.teardown().await;
}
