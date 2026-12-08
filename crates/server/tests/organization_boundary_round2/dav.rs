//! Organization and personal-space tenancy boundaries for `/dav/**`:
//! - A token of Organization A reaches nothing of Organization B (404 / 403).
//! - Member A's `/dav/personal/` is completely isolated from Member B's `/dav/personal/`
//!   in the same shared organization.
//! - Browser session cookies NEVER authenticate `/dav/**`.
//! - A guest of a workspace reaches nothing of its drive, whichever token they present.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fvoci_model::dav::IssuedDavToken;
use fvoci_model::{OrgRole, Workspace, WorkspaceRole, new_id};
use fvoci_store::Tenant;
use reqwest::{Method, StatusCode};
use serde_json::json;

use super::common::{Client, Setup, TEST_WORKSPACE_ID, TestServer};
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
    // No token is issued into an organization the account is not of, and one account's
    // token is revoked by nobody else: alice's still opens her drive below.
    ts.client
        .post(
            "/users/me/dav-tokens",
            &json!({"name": "in", "orgId": second_org}),
        )
        .await
        .check_not_found();
    for other in [&outsider, &ts.client2] {
        let revoke = format!("/users/me/dav-tokens/{}", alice_tok.dav_token.id);
        other.delete(&revoke).await.check_not_found();
    }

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

    let secret = format!("/dav/w/{second_ws}/org-b-secret.txt");
    let proppatch = br#"<?xml version="1.0"?><D:propertyupdate xmlns:D="DAV:"><D:set><D:prop><x:t xmlns:x="urn:x">1</x:t></D:prop></D:set></D:propertyupdate>"#;
    let lock = br#"<?xml version="1.0"?><D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>"#;
    for (m, p, b) in [
        ("GET", secret.clone(), vec![]),
        (
            "PUT",
            format!("/dav/w/{second_ws}/intruder.txt"),
            b"no".to_vec(),
        ),
        ("DELETE", secret.clone(), vec![]),
        ("MKCOL", format!("/dav/w/{second_ws}/intruder/"), vec![]),
        ("PROPFIND", format!("/dav/w/{second_ws}/"), vec![]),
        ("PROPPATCH", secret.clone(), proppatch.to_vec()),
        ("LOCK", secret.clone(), lock.to_vec()),
        ("UNLOCK", secret.clone(), vec![]),
        ("COPY", secret.clone(), vec![]),
        ("MOVE", secret.clone(), vec![]),
    ] {
        let dest = [
            ("destination", "/dav/personal/stolen.txt"),
            (
                "lock-token",
                "<urn:uuid:00000000-0000-0000-0000-000000000000>",
            ),
        ];
        let (s, _) = dav_req(base, m, &p, Some(alice_tok), None, &dest, b).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{m} {p}");
    }
    // Nor is a file of the token's own reach copied or moved into another organization,
    // with the very form of `Destination` that copies it within its own.
    let (s, _) = dav_req(
        base,
        "COPY",
        "/dav/personal/u1-secret.txt",
        Some(alice_tok),
        None,
        &[("destination", "/dav/personal/u1-copy.txt")],
        vec![],
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "a copy within the token's reach");
    for m in ["COPY", "MOVE"] {
        let into = format!("/dav/w/{second_ws}/stolen.txt");
        let dest = [("destination", into.as_str())];
        let (s, _) = dav_req(
            base,
            m,
            "/dav/personal/u1-secret.txt",
            Some(alice_tok),
            None,
            &dest,
            vec![],
        )
        .await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{m} into another organization");
    }

    for path in [
        "/dav/personal/u1-secret.txt",
        &format!("/dav/w/{TEST_WORKSPACE_ID}/"),
    ] {
        let (s, _) = dav_req(base, "GET", path, None, Some(cookie), &[], vec![]).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{path}");
    }
}

/// A guest of a workspace sees the boards they were invited to and nothing else of it:
/// not its drive, through a token pinned to it while they were a member, nor through
/// one of the organization.
#[tokio::test]
async fn a_workspace_guest_reaches_nothing_of_its_drive() {
    let ts = Setup::native()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let alice = ts.client.me().await.id;
    let bob = ts.client2.me().await.id;
    let org_id = ts
        .app
        .store()
        .resolve_workspace(&alice, TEST_WORKSPACE_ID)
        .await
        .expect("resolve")
        .expect("ws")
        .org_id;
    let org_wide = json!({"name": "org", "orgId": org_id});
    let alice_tok = issue_token(&ts.client, org_wide.clone()).await;
    let pinned = json!({"name": "pin", "orgId": org_id, "workspaceId": TEST_WORKSPACE_ID});
    let bob_pinned = issue_token(&ts.client2, pinned).await;
    let file = format!("/dav/w/{TEST_WORKSPACE_ID}/team-secret.txt");
    let (s, _) = dav_req(
        &ts.base_url,
        "PUT",
        &file,
        Some(&alice_tok.token),
        None,
        &[],
        b"top secret".to_vec(),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "alice PUT");
    let (s, _) = dav_req(
        &ts.base_url,
        "GET",
        &file,
        Some(&bob_pinned.token),
        None,
        &[],
        vec![],
    )
    .await;
    assert_eq!(s, StatusCode::OK, "a member reads the drive");
    // An upload a member opened is finished by no guest.
    let upload = opened_upload(&ts, &org_id, &bob, &bob_pinned.token).await;

    ts.app
        .scoped(Tenant::org(&org_id).expect("org"))
        .store()
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = 'guest' WHERE user_id = '{bob}' \
             AND workspace_id = '{TEST_WORKSPACE_ID}'"
        ))
        .await
        .expect("bob is a guest");
    let bob_org = issue_token(&ts.client2, org_wide).await;
    let root = format!("/dav/w/{TEST_WORKSPACE_ID}/");
    for token in [&bob_pinned.token, &bob_org.token] {
        for (m, p) in [("GET", &file), ("PROPFIND", &root), ("PUT", &file)] {
            let (s, body) = dav_req(
                &ts.base_url,
                m,
                p,
                Some(token),
                None,
                &[("depth", "1")],
                vec![],
            )
            .await;
            assert_eq!(s, StatusCode::NOT_FOUND, "{m} {p}: {body}");
        }
    }
    finishes_nothing(&ts, &upload, &bob_pinned.token, &alice_tok.token).await;
    ts.teardown().await;
}

/// The `/dav/_tus/{id}` of the upload of 4 bytes (`t.bin`, base64 `dC5iaW4=`) that
/// `user_id` opens in the test workspace with `token`.
async fn opened_upload(ts: &TestServer, org_id: &str, user_id: &str, token: &str) -> String {
    let tus = [
        ("tus-resumable", "1.0.0"),
        ("upload-length", "4"),
        ("upload-metadata", "filename dC5iaW4="),
    ];
    let drive = format!("/dav/w/{TEST_WORKSPACE_ID}/");
    let opened = dav_req(
        &ts.base_url,
        "POST",
        &drive,
        Some(token),
        None,
        &tus,
        vec![],
    );
    assert_eq!(opened.await.0, StatusCode::CREATED, "the upload is opened");
    let org_app = ts.app.scoped(Tenant::org(org_id).expect("org"));
    let of_user = format!("SELECT id::text FROM uploads WHERE user_id = '{user_id}'");
    let upload = org_app
        .store()
        .texts_unchecked(&of_user)
        .await
        .expect("upload");
    format!("/dav/_tus/{}", upload.first().expect("one"))
}

/// Asserts that `token` reaches nothing of `upload` and makes no `t.bin` of it, which
/// `reader` would see.
async fn finishes_nothing(ts: &TestServer, upload: &str, token: &str, reader: &str) {
    let patch = [
        ("tus-resumable", "1.0.0"),
        ("upload-offset", "0"),
        ("content-type", "application/offset+octet-stream"),
    ];
    for m in ["HEAD", "PATCH", "DELETE"] {
        let body = b"data".to_vec();
        let (s, _) = dav_req(&ts.base_url, m, upload, Some(token), None, &patch, body).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{m} {upload}");
    }
    let file = format!("/dav/w/{TEST_WORKSPACE_ID}/t.bin");
    let (s, _) = dav_req(&ts.base_url, "GET", &file, Some(reader), None, &[], vec![]).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "nothing written");
}
