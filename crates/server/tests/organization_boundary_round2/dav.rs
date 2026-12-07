//! Organization and personal-space tenancy boundaries for `/dav/**`:
//! - A token of Organization A reaches nothing of Organization B (404 / 403).
//! - Member A's `/dav/personal/` is completely isolated from Member B's `/dav/personal/`
//!   in the same shared organization.
//! - Browser session cookies NEVER authenticate `/dav/**`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fvoci_model::dav::IssuedDavToken;
use fvoci_model::{OrgRole, Workspace, WorkspaceRole, new_id};
use fvoci_store::Tenant;
use reqwest::{Method, StatusCode};
use serde_json::json;

use super::common::{Client, Setup, TEST_WORKSPACE_ID};
use super::open;

async fn issue_token(client: &Client, payload: serde_json::Value) -> IssuedDavToken {
    let resp = client.post("/users/me/dav-tokens", &payload).await;
    resp.check_created();
    serde_json::from_slice(&resp.body).expect("IssuedDavToken")
}

async fn dav_req(
    base_url: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    cookie: Option<&str>,
    extra: &[(&str, &str)],
    body: Vec<u8>,
) -> (StatusCode, String) {
    let http = reqwest::Client::new();
    let m = Method::from_bytes(method.as_bytes()).expect("method");
    let mut req = http.request(m, format!("{base_url}{path}")).body(body);
    if let Some(secret) = token {
        let cred = STANDARD.encode(format!("u:{secret}"));
        req = req.header("authorization", format!("Basic {cred}"));
    }
    if let Some(c) = cookie {
        req = req.header("cookie", format!("fvoci_session={c}"));
    }
    for &(k, v) in extra {
        req = req.header(k, v);
    }
    let resp = req.send().await.expect("send");
    let status = resp.status();
    let text = resp.text().await.expect("text");
    (status, text)
}

#[tokio::test]
async fn dav_tokens_respect_org_wall_personal_isolation_and_never_accept_session_cookie() {
    let ts = Setup::native()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let first_org = ts
        .app
        .store()
        .resolve_workspace(&ts.client.me().await.id, TEST_WORKSPACE_ID)
        .await
        .expect("resolve")
        .expect("ws")
        .org_id;

    let outsider = ts.add_user("dav_org_b").await;
    let outsider_id = outsider.me().await.id;
    let ws_b = Workspace {
        id: new_id(),
        title: "Org B WS".to_owned(),
        ..Workspace::default()
    };
    let second_org = ts
        .app
        .store()
        .create_organization("Org B", &ws_b)
        .await
        .expect("second org");
    let b_app = ts.app.scoped(Tenant::org(&second_org).expect("org B"));
    b_app
        .store()
        .add_organization_member(&outsider_id, OrgRole::Admin)
        .await
        .expect("admit outsider to org B");
    b_app
        .store()
        .add_workspace_member(&ws_b.id, &outsider_id, WorkspaceRole::Admin)
        .await
        .expect("admit outsider to ws B");
    let second_ws = ws_b.id;

    let alice_tok = issue_token(&ts.client, json!({"name": "A1", "orgId": first_org})).await;
    let bob_tok = issue_token(&ts.client2, json!({"name": "A2", "orgId": first_org})).await;
    let outsider_tok = issue_token(&outsider, json!({"name": "B3", "orgId": second_org})).await;

    seed_isolated_files(
        &ts.base_url,
        &alice_tok.token,
        &outsider_tok.token,
        &second_ws,
    )
    .await;
    verify_cross_boundary_refusals(
        &ts.base_url,
        &alice_tok.token,
        &bob_tok.token,
        &ts.client.token,
        &second_ws,
    )
    .await;
    ts.teardown().await;
}

async fn seed_isolated_files(base: &str, alice_tok: &str, outsider_tok: &str, second_ws: &str) {
    let (s, _) = dav_req(
        base,
        "PUT",
        "/dav/personal/u1-secret.txt",
        Some(alice_tok),
        None,
        &[],
        b"u1-only".to_vec(),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "alice personal PUT");
    let (s, _) = dav_req(
        base,
        "PUT",
        &format!("/dav/w/{second_ws}/org-b-secret.txt"),
        Some(outsider_tok),
        None,
        &[],
        b"org-b-only".to_vec(),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "org B PUT");
}

async fn verify_cross_boundary_refusals(
    base: &str,
    alice_tok: &str,
    bob_tok: &str,
    cookie: &str,
    second_ws: &str,
) {
    let (s, _) = dav_req(
        base,
        "GET",
        "/dav/personal/u1-secret.txt",
        Some(bob_tok),
        None,
        &[],
        vec![],
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "bob cannot read alice personal");
    let (s, body) = dav_req(
        base,
        "PROPFIND",
        "/dav/personal/",
        Some(bob_tok),
        None,
        &[("depth", "1")],
        vec![],
    )
    .await;
    assert_eq!(s, StatusCode::MULTI_STATUS, "bob personal PROPFIND");
    assert!(!body.contains("u1-secret.txt"), "{body}");

    for (m, p, b) in [
        (
            "GET",
            format!("/dav/w/{second_ws}/org-b-secret.txt"),
            vec![],
        ),
        (
            "PUT",
            format!("/dav/w/{second_ws}/intruder.txt"),
            b"no".to_vec(),
        ),
    ] {
        let (s, _) = dav_req(base, m, &p, Some(alice_tok), None, &[], b).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{m} {p}");
    }

    for path in [
        "/dav/personal/u1-secret.txt",
        &format!("/dav/w/{TEST_WORKSPACE_ID}/"),
    ] {
        let (s, _) = dav_req(base, "GET", path, None, Some(cookie), &[], vec![]).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{path}");
    }
}
