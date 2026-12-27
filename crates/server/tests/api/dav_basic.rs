//! Integration tests for core WebDAV (RFC 4918 Class 1 & 3, RFC 4331 quota, RFC 5689
//! extended `MKCOL`), device token lifecycle, HTTP Basic auth isolation, streaming `PUT` /
//! `GET` / `Range` / `Content-Range` refusal, HTML/SVG sandboxing, and trusted-proxy
//! `Destination` handling.

use fvoci_model::dav::{DavToken, DavTokenScope, IssuedDavToken};
use reqwest::StatusCode;
use serde_json::json;

use crate::common::{
    PASSWORD, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer, USER2_USERNAME,
};

pub(crate) use crate::dav_client::{DavResp, dav_send, issue_dav_token};

#[tokio::test]
async fn dav_tokens_lifecycle_basic_auth_isolation_and_rate_limit() {
    let ts = Setup::native()
        .configure(|cfg| {
            cfg.login_address_attempts_per_minute = 8;
        })
        .start()
        .await
        .init_basic()
        .await;

    let personal = issue_dav_token(&ts.client, json!({"name": "Mac Finder"})).await;
    let listed: Vec<DavToken> = ts.client.get("/users/me/dav-tokens").await.ok_json();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, personal.dav_token.id);
    assert!(listed[0].token_prefix.starts_with("fvoci_dav_"));

    // Missing auth -> 401 Basic challenge; session cookie NEVER authenticates /dav/**.
    let unauth = dav_send(&ts.base_url, "OPTIONS", "/dav/personal/", None, &[], vec![]).await;
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        unauth.header("www-authenticate"),
        Some(r#"Basic realm="FVOCI WebDAV", charset="UTF-8""#)
    );
    let cookie_header = format!("fvoci_session={}", ts.client.token);
    let with_cookie = dav_send(
        &ts.base_url,
        "PROPFIND",
        "/dav/personal/",
        None,
        &[("cookie", &cookie_header), ("depth", "0")],
        vec![],
    )
    .await;
    assert_eq!(with_cookie.status, StatusCode::UNAUTHORIZED);

    // Valid Basic auth succeeds on OPTIONS & PROPFIND.
    let ok_opts = dav_send(
        &ts.base_url,
        "OPTIONS",
        "/dav/personal/",
        Some(&personal.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(ok_opts.status, StatusCode::OK);
    // Class 2 with its LOCK and UNLOCK, and TUS's POST and PATCH.
    assert_eq!(ok_opts.header("dav"), Some("1, 2, 3, extended-mkcol"));
    let allow = ok_opts.header("allow").expect("Allow");
    for method in ["PROPFIND", "LOCK", "UNLOCK", "POST", "PATCH"] {
        assert!(allow.split(", ").any(|m| m == method), "{method}: {allow}");
    }
    assert_eq!(ok_opts.header("ms-author-via"), Some("DAV"));

    // library_sync-only token rejected on /dav/** with 403, but accepted by verify_dav_token.
    let lib_tok = issue_dav_token(
        &ts.client,
        json!({"name": "Zotero Sync", "scopes": ["library_sync"]}),
    )
    .await;
    let denied = dav_send(
        &ts.base_url,
        "OPTIONS",
        "/dav/personal/",
        Some(&lib_tok.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    let verified = ts
        .app
        .verify_dav_token(&lib_tok.token, DavTokenScope::LibrarySync, None)
        .await
        .expect("library_sync verifies outside /dav/**");
    assert_eq!(verified.token_id, lib_tok.dav_token.id);

    verify_workspace_scope_revocation_and_rate_limit(&ts, &personal).await;
    ts.teardown().await;
}

async fn verify_workspace_scope_revocation_and_rate_limit(
    ts: &TestServer,
    personal: &IssuedDavToken,
) {
    let ws_token = issue_dav_token(
        &ts.client,
        json!({"name": "Workspace rclone", "workspaceId": TEST_WORKSPACE_ID}),
    )
    .await;
    let allowed = dav_send(
        &ts.base_url,
        "OPTIONS",
        &format!("/dav/w/{TEST_WORKSPACE_ID}/"),
        Some(&ws_token.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(
        allowed.status,
        StatusCode::OK,
        "workspace token opens its ws"
    );
    let ws_personal = dav_send(
        &ts.base_url,
        "OPTIONS",
        "/dav/personal/",
        Some(&ws_token.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(
        ws_personal.status,
        StatusCode::FORBIDDEN,
        "workspace-pinned token cannot open /dav/personal/"
    );
    let ws_other = dav_send(
        &ts.base_url,
        "OPTIONS",
        &format!("/dav/w/{ROOT_WORKSPACE_ID}/"),
        Some(&ws_token.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(
        ws_other.status,
        StatusCode::FORBIDDEN,
        "workspace-pinned token cannot open another workspace"
    );

    // Revoke token -> immediate 401.
    ts.client
        .delete(&format!("/users/me/dav-tokens/{}", personal.dav_token.id))
        .await
        .check_no_content();
    let revoked = dav_send(
        &ts.base_url,
        "OPTIONS",
        "/dav/personal/",
        Some(&personal.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(revoked.status, StatusCode::UNAUTHORIZED, "revoked -> 401");

    // Failed Basic auth guesses of unknown credentials rate-limit per IP with 429 +
    // Retry-After (revoked known tokens use their own per-token budget instead of the IP
    // unknown-guess budget).
    for _ in 0..8 {
        let bad = dav_send(
            &ts.base_url,
            "OPTIONS",
            "/dav/personal/",
            Some("fvoci_dav_invalid_guess"),
            &[],
            vec![],
        )
        .await;
        assert_eq!(bad.status, StatusCode::UNAUTHORIZED, "bad guess -> 401");
    }
    let limited = dav_send(
        &ts.base_url,
        "OPTIONS",
        "/dav/personal/",
        Some("fvoci_dav_invalid_guess"),
        &[],
        vec![],
    )
    .await;
    assert_eq!(
        limited.status,
        StatusCode::TOO_MANY_REQUESTS,
        "4th bad guess hits per-IP rate limit"
    );
    assert!(
        limited.header("retry-after").is_some(),
        "429 carries Retry-After"
    );
}

#[tokio::test]
async fn dav_put_get_head_range_sandbox_content_range_and_dedup_race() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "Client"})).await;

    // 0-byte PUT succeeds without touching S3, then full PUT replaces it (204).
    let empty = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/hello.txt",
        Some(&tok.token),
        &[("content-type", "text/plain")],
        vec![],
    )
    .await;
    assert_eq!(empty.status, StatusCode::CREATED);
    assert!(empty.header("etag").is_some());
    let get_empty = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/hello.txt",
        Some(&tok.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(get_empty.status, StatusCode::OK);
    assert_eq!(get_empty.body, Vec::<u8>::new());

    let put = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/hello.txt",
        Some(&tok.token),
        &[("content-type", "text/plain")],
        b"0123456789".to_vec(),
    )
    .await;
    assert_eq!(put.status, StatusCode::NO_CONTENT);
    let etag = put.header("etag").expect("etag").to_owned();

    // Content-Range on PUT is refused with 400 and preserves existing content untouched.
    let partial_put = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/hello.txt",
        Some(&tok.token),
        &[("content-range", "bytes 0-3/10")],
        b"XXXX".to_vec(),
    )
    .await;
    assert_eq!(partial_put.status, StatusCode::BAD_REQUEST);
    let intact = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/hello.txt",
        Some(&tok.token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(intact.body, b"0123456789");

    verify_ranges_sandbox_and_dedup_race(&ts, &tok.token, &etag).await;
    ts.teardown().await;
}

async fn verify_ranges_sandbox_and_dedup_race(ts: &TestServer, token: &str, etag: &str) {
    let head = dav_send(
        &ts.base_url,
        "HEAD",
        "/dav/personal/hello.txt",
        Some(token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(head.status, StatusCode::OK, "HEAD 200");
    assert_eq!(head.header("content-length"), Some("10"), "HEAD length");
    assert_eq!(head.header("accept-ranges"), Some("bytes"), "Accept-Ranges");
    assert_eq!(head.body, Vec::<u8>::new(), "HEAD has empty body");

    let range = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/hello.txt",
        Some(token),
        &[("range", "bytes=2-5"), ("if-range", etag)],
        vec![],
    )
    .await;
    assert_eq!(range.status, StatusCode::PARTIAL_CONTENT, "206 slice");
    assert_eq!(range.header("content-range"), Some("bytes 2-5/10"), "CR");
    assert_eq!(range.body, b"2345", "slice bytes");

    let mismatch_if_range = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/hello.txt",
        Some(token),
        &[("range", "bytes=2-5"), ("if-range", "\"stale\"")],
        vec![],
    )
    .await;
    assert_eq!(
        mismatch_if_range.status,
        StatusCode::OK,
        "stale If-Range serves full 200"
    );
    assert_eq!(mismatch_if_range.body, b"0123456789", "full body");

    let bad_range = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/hello.txt",
        Some(token),
        &[("range", "bytes=50-60")],
        vec![],
    )
    .await;
    assert_eq!(bad_range.status, StatusCode::RANGE_NOT_SATISFIABLE, "416");
    assert_eq!(
        bad_range.header("content-range"),
        Some("bytes */10"),
        "*/10"
    );

    verify_html_svg_sandbox_and_dedup_race(ts, token).await;
}

async fn verify_html_svg_sandbox_and_dedup_race(ts: &TestServer, token: &str) {
    // HTML and SVG downloads carry CSP: sandbox and nosniff.
    for (name, ct, payload) in [
        (
            "page.html",
            "text/html",
            b"<script>alert(1)</script>".as_slice(),
        ),
        (
            "pic.svg",
            "image/svg+xml",
            b"<svg onload='alert(1)'/>".as_slice(),
        ),
    ] {
        let p = dav_send(
            &ts.base_url,
            "PUT",
            &format!("/dav/personal/{name}"),
            Some(token),
            &[("content-type", ct)],
            payload.to_vec(),
        )
        .await;
        assert_eq!(p.status, StatusCode::CREATED, "put {name}");
        let g = dav_send(
            &ts.base_url,
            "GET",
            &format!("/dav/personal/{name}"),
            Some(token),
            &[],
            vec![],
        )
        .await;
        assert_eq!(g.status, StatusCode::OK, "get {name}");
        assert_eq!(
            g.header("content-security-policy"),
            Some("sandbox; frame-ancestors 'none'"),
            "{name} must be sandboxed"
        );
        assert_eq!(
            g.header("x-content-type-options"),
            Some("nosniff"),
            "{name} must carry nosniff"
        );
    }

    // Two identical PUTs racing concurrently share one deduplicated blob cleanly.
    let shared_bytes = vec![0xAB_u8; 32 * 1024];
    let (r1, r2) = tokio::join!(
        dav_send(
            &ts.base_url,
            "PUT",
            "/dav/personal/race-a.bin",
            Some(token),
            &[],
            shared_bytes.clone(),
        ),
        dav_send(
            &ts.base_url,
            "PUT",
            "/dav/personal/race-b.bin",
            Some(token),
            &[],
            shared_bytes.clone(),
        ),
    );
    assert_eq!(r1.status, StatusCode::CREATED, "race-a created");
    assert_eq!(r2.status, StatusCode::CREATED, "race-b created");
    let g1 = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/race-a.bin",
        Some(token),
        &[],
        vec![],
    )
    .await;
    let g2 = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/race-b.bin",
        Some(token),
        &[],
        vec![],
    )
    .await;
    assert_eq!(g1.body, shared_bytes, "race-a bytes intact");
    assert_eq!(g2.body, shared_bytes, "race-b bytes intact");
}

#[tokio::test]
async fn dav_mkcol_propfind_quota_proppatch_copy_move_and_proxy_destination() {
    let ts = Setup::native()
        .configure(|cfg| {
            cfg.trusted_proxies = vec!["127.0.0.1".to_owned(), "::1".to_owned()];
        })
        .start()
        .await
        .init_basic()
        .await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "WS Client", "workspaceId": TEST_WORKSPACE_ID}),
    )
    .await;
    let base = format!("/dav/w/{TEST_WORKSPACE_ID}");

    // Plain MKCOL + duplicate 405 + missing parent 409 + non-XML 415.
    assert_eq!(
        dav_send(
            &ts.base_url,
            "MKCOL",
            &format!("{base}/docs"),
            Some(&tok.token),
            &[],
            vec![]
        )
        .await
        .status,
        StatusCode::CREATED
    );
    assert_eq!(
        dav_send(
            &ts.base_url,
            "MKCOL",
            &format!("{base}/docs"),
            Some(&tok.token),
            &[],
            vec![]
        )
        .await
        .status,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        dav_send(
            &ts.base_url,
            "MKCOL",
            &format!("{base}/missing/sub"),
            Some(&tok.token),
            &[],
            vec![]
        )
        .await
        .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        dav_send(
            &ts.base_url,
            "MKCOL",
            &format!("{base}/bad"),
            Some(&tok.token),
            &[("content-type", "text/plain")],
            b"not xml".to_vec()
        )
        .await
        .status,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    verify_extended_mkcol(&ts, &base, &tok.token).await;
    verify_propfind_and_proppatch(&ts, &base, &tok.token).await;
    verify_a_property_name_too_long(&ts, &base, &tok.token).await;
    verify_copy_move_delete(&ts, &base, &tok.token).await;

    // Shared org WebDAV activity recorded in org_daily_activity (product stats).
    let day = fvoci_model::product_stats::UtcDay::from(jiff::Timestamp::now());
    ts.app
        .store()
        .compute_product_daily_stats(day, ts.app.config().max_org_storage_bytes)
        .await
        .expect("product stats recompute succeeds");
    let rows = ts
        .app
        .store()
        .product_daily_stats(day)
        .await
        .expect("product stats read succeeds");
    assert!(
        rows.iter()
            .any(|r| r.metric == fvoci_model::product_stats::ProductStatMetric::ActiveOrgsWebdav),
        "product_daily_stats must include active_orgs_webdav"
    );
    ts.teardown().await;
}

async fn verify_extended_mkcol(ts: &TestServer, base: &str, token: &str) {
    // Extended MKCOL (RFC 5689): valid, unsupported resourcetype (403), unclosed XML (400).
    let ext_ok = br#"<?xml version="1.0"?>
        <D:mkcol xmlns:D="DAV:" xmlns:x="urn:x">
          <D:set><D:prop>
            <D:resourcetype><D:collection/></D:resourcetype>
            <x:tag>alpha</x:tag>
          </D:prop></D:set>
        </D:mkcol>"#;
    let mk_ext = dav_send(
        &ts.base_url,
        "MKCOL",
        &format!("{base}/ext"),
        Some(token),
        &[("content-type", "application/xml")],
        ext_ok.to_vec(),
    )
    .await;
    assert_eq!(mk_ext.status, StatusCode::CREATED, "extended MKCOL 201");
    assert!(
        mk_ext.text().contains("mkcol-response"),
        "mkcol-response body"
    );

    let ext_bad_rt = br#"<?xml version="1.0"?>
        <D:mkcol xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
          <D:set><D:prop>
            <D:resourcetype><D:collection/><C:calendar/></D:resourcetype>
          </D:prop></D:set>
        </D:mkcol>"#;
    let bad_rt = dav_send(
        &ts.base_url,
        "MKCOL",
        &format!("{base}/cal"),
        Some(token),
        &[("content-type", "application/xml")],
        ext_bad_rt.to_vec(),
    )
    .await;
    assert_eq!(bad_rt.status, StatusCode::FORBIDDEN, "bad resourcetype 403");
    assert!(
        bad_rt.text().contains("valid-resourcetype"),
        "valid-resourcetype precondition"
    );

    let unclosed = dav_send(
        &ts.base_url,
        "MKCOL",
        &format!("{base}/broken"),
        Some(token),
        &[("content-type", "application/xml")],
        b"<D:mkcol xmlns:D=\"DAV:\">".to_vec(),
    )
    .await;
    assert_eq!(unclosed.status, StatusCode::BAD_REQUEST, "unclosed XML 400");
}

async fn verify_propfind_and_proppatch(ts: &TestServer, base: &str, token: &str) {
    let put = dav_send(
        &ts.base_url,
        "PUT",
        &format!("{base}/docs/a.txt"),
        Some(token),
        &[],
        b"hello world".to_vec(),
    )
    .await;
    assert_eq!(put.status, StatusCode::CREATED, "put a.txt");

    // PROPFIND Depth: infinity -> 403 <D:propfind-finite-depth/>; Depth: 1 + RFC 4331 quota.
    let inf = dav_send(
        &ts.base_url,
        "PROPFIND",
        &format!("{base}/docs/"),
        Some(token),
        &[("depth", "infinity")],
        vec![],
    )
    .await;
    assert_eq!(inf.status, StatusCode::FORBIDDEN, "Depth: infinity refused");
    assert!(
        inf.text().contains("propfind-finite-depth"),
        "finite depth precondition"
    );

    let quota_body = br#"<?xml version="1.0"?>
        <D:propfind xmlns:D="DAV:">
          <D:prop><D:quota-used-bytes/><D:quota-available-bytes/><D:getetag/></D:prop>
        </D:propfind>"#;
    let pf = dav_send(
        &ts.base_url,
        "PROPFIND",
        &format!("{base}/docs/"),
        Some(token),
        &[("depth", "1")],
        quota_body.to_vec(),
    )
    .await;
    assert_eq!(pf.status, StatusCode::MULTI_STATUS, "PROPFIND 207");
    let pf_text = pf.text();
    assert!(pf_text.contains("quota-used-bytes"), "{pf_text}");
    assert!(pf_text.contains("a.txt"), "{pf_text}");

    // PROPPATCH sets dead property, then rejects protected property atomically (403 + 424).
    let patch_ok = br#"<?xml version="1.0"?>
        <D:propertyupdate xmlns:D="DAV:" xmlns:x="urn:x">
          <D:set><D:prop><x:note>kept</x:note></D:prop></D:set>
        </D:propertyupdate>"#;
    let pp1 = dav_send(
        &ts.base_url,
        "PROPPATCH",
        &format!("{base}/docs/a.txt"),
        Some(token),
        &[],
        patch_ok.to_vec(),
    )
    .await;
    assert_eq!(pp1.status, StatusCode::MULTI_STATUS, "PROPPATCH 207");
    assert!(pp1.text().contains("200 OK"), "{}", pp1.text());

    let patch_protected = br#"<?xml version="1.0"?>
        <D:propertyupdate xmlns:D="DAV:" xmlns:x="urn:x">
          <D:set><D:prop>
            <x:note>should-rollback</x:note>
            <D:getetag>fake</D:getetag>
          </D:prop></D:set>
        </D:propertyupdate>"#;
    let pp2 = dav_send(
        &ts.base_url,
        "PROPPATCH",
        &format!("{base}/docs/a.txt"),
        Some(token),
        &[],
        patch_protected.to_vec(),
    )
    .await;
    assert_eq!(pp2.status, StatusCode::MULTI_STATUS, "protected 207");
    let pp2_text = pp2.text();
    assert!(
        pp2_text.contains("cannot-modify-protected-property"),
        "{pp2_text}"
    );
    assert!(pp2_text.contains("424 Failed Dependency"), "{pp2_text}");
}

/// A name too long to keep fails, though it is removed after, and what is asked beside it.
async fn verify_a_property_name_too_long(ts: &TestServer, base: &str, token: &str) {
    let long = "n".repeat(256);
    let patch_long = format!(
        "<D:propertyupdate xmlns:D=\"DAV:\" xmlns:x=\"urn:x\">\
         <D:set><D:prop><x:beside>no</x:beside><x:{long}>v</x:{long}></D:prop></D:set>\
         <D:remove><D:prop><x:{long}/></D:prop></D:remove></D:propertyupdate>"
    );
    let file = format!("{base}/docs/a.txt");
    let send = async |method: &str, body: String| {
        let headers = [("depth", "0")];
        dav_send(
            &ts.base_url,
            method,
            &file,
            Some(token),
            &headers,
            body.into_bytes(),
        )
        .await
    };
    let refused = send("PROPPATCH", patch_long).await;
    assert_eq!(refused.status, StatusCode::MULTI_STATUS, "a name too long");
    let told = refused.text();
    assert!(told.contains("400 Bad Request"), "{told}");
    assert!(told.contains("424 Failed Dependency"), "{told}");
    let kept = send("PROPFIND", String::new()).await.text();
    assert!(kept.contains("kept") && !kept.contains("beside"), "{kept}");
}

async fn verify_copy_move_delete(ts: &TestServer, base: &str, token: &str) {
    // Trusted-proxy HTTPS Destination succeeds on COPY; Overwrite: F -> 412; foreign host -> 502.
    let copy = dav_send(
        &ts.base_url,
        "COPY",
        &format!("{base}/docs/a.txt"),
        Some(token),
        &[
            ("x-forwarded-proto", "https"),
            ("x-forwarded-host", "dav.example.com"),
            (
                "destination",
                &format!("https://dav.example.com{base}/docs/b.txt"),
            ),
            ("overwrite", "F"),
        ],
        vec![],
    )
    .await;
    assert_eq!(copy.status, StatusCode::CREATED, "proxy COPY 201");

    let no_overwrite = dav_send(
        &ts.base_url,
        "COPY",
        &format!("{base}/docs/a.txt"),
        Some(token),
        &[
            ("destination", &format!("{base}/docs/b.txt")),
            ("overwrite", "F"),
        ],
        vec![],
    )
    .await;
    assert_eq!(no_overwrite.status, StatusCode::PRECONDITION_FAILED, "412");

    let foreign = dav_send(
        &ts.base_url,
        "COPY",
        &format!("{base}/docs/a.txt"),
        Some(token),
        &[(
            "destination",
            &format!("https://evil.example{base}/docs/c.txt"),
        )],
        vec![],
    )
    .await;
    assert_eq!(foreign.status, StatusCode::BAD_GATEWAY, "foreign host 502");

    let moved = dav_send(
        &ts.base_url,
        "MOVE",
        &format!("{base}/docs/b.txt"),
        Some(token),
        &[("destination", &format!("{base}/docs/c.txt"))],
        vec![],
    )
    .await;
    assert_eq!(moved.status, StatusCode::CREATED, "MOVE 201");
    assert_eq!(
        dav_send(
            &ts.base_url,
            "DELETE",
            &format!("{base}/docs/c.txt"),
            Some(token),
            &[],
            vec![]
        )
        .await
        .status,
        StatusCode::NO_CONTENT,
        "DELETE 204"
    );
}

/// Every name that starts with a dot is a file of its own, as Git, Obsidian and Finder
/// keep them: stored, read back and listed. Finder's `AppleDouble` chatter is the one kind
/// hidden.
#[tokio::test]
async fn dav_dotfiles_store_like_any_file() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "Dots"})).await;
    let send = |method: &'static str, path: String, body: Vec<u8>| {
        let (base, token) = (ts.base_url.clone(), tok.token.clone());
        async move { dav_send(&base, method, &path, Some(&token), &[("depth", "1")], body).await }
    };
    for name in [".gitignore", ".env", ".Trashes", "._notes.md"] {
        let put = send("PUT", format!("/dav/personal/{name}"), b"x".to_vec()).await;
        assert_eq!(put.status, StatusCode::CREATED, "{name}");
    }
    let mkcol = send("MKCOL", "/dav/personal/.obsidian".to_owned(), vec![]).await;
    assert_eq!(mkcol.status, StatusCode::CREATED, ".obsidian");
    let get = send("GET", "/dav/personal/.gitignore".to_owned(), vec![]).await;
    assert_eq!((get.status, get.body), (StatusCode::OK, b"x".to_vec()));
    let listing = send("PROPFIND", "/dav/personal/".to_owned(), vec![])
        .await
        .text();
    for name in [".gitignore", ".env", ".Trashes", ".obsidian"] {
        assert!(listing.contains(name), "{name} listed: {listing}");
    }
    ts.teardown().await;
}

/// A device token takes what the account's other ways in take: its own space only from
/// a session that has shown the password, and nothing while its processing is suspended.
#[tokio::test]
async fn dav_tokens_take_the_own_space_wall_and_a_suspension() {
    let fake = crate::fake_oidc::FakeProvider::start().await;
    let th = crate::oidc::server_for(&fake).await;
    let org_id = crate::oidc::org_of(&th).await;
    crate::oidc::set_provider(&th, &org_id, &fake).await;
    let me = th.client.me().await;
    let own = th.app.store().user_personal_org_id(&me.id).await;
    let own = own.expect("read").expect("an own space");
    let sso = crate::sso::admin_through_provider(&th, &fake, &org_id).await;
    for asked in [json!({"name": "d"}), json!({"name": "d", "orgId": own})] {
        let refused = sso.post("/users/me/dav-tokens", &asked).await;
        refused.check_status(StatusCode::UNAUTHORIZED);
        assert_eq!(
            refused.error_reason(),
            "password_sign_in_required",
            "{asked}"
        );
    }
    let tok = issue_dav_token(&th.client, json!({"name": "d"})).await;
    let list = |th: &TestServer| {
        let (base, token) = (th.base_url.clone(), tok.token.clone());
        async move {
            dav_send(
                &base,
                "PROPFIND",
                "/dav/personal/",
                Some(&token),
                &[("depth", "0")],
                vec![],
            )
            .await
        }
    };
    assert_eq!(list(&th).await.status, StatusCode::MULTI_STATUS);
    let suspend = |at: &str, why: &str| {
        format!(
            "UPDATE users SET processing_suspended_at = {at}, \
             processing_suspended_reason = {why} WHERE id = '{}'",
            me.id
        )
    };
    let system = th.app.store().system();
    system
        .execute_unchecked(&suspend("now()", "'pipa'"))
        .await
        .expect("suspended");
    let refused = list(&th).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(
        refused.text().contains("processing_suspended"),
        "{}",
        refused.text()
    );
    system
        .execute_unchecked(&suspend("NULL", "NULL"))
        .await
        .expect("lifted");
    assert_eq!(list(&th).await.status, StatusCode::MULTI_STATUS);
    th.teardown().await;
    fake.stop();
}

/// Served under a base path (`FVOCI_BASE_PATH`) that the configured URL does not have,
/// as behind a proxy that strips it, `/dav` is routed from the path the server takes.
#[tokio::test]
async fn dav_is_routed_below_the_base_path_the_server_takes() {
    let ts = Setup::native()
        .base_path("/boards")
        .start()
        .await
        .init_basic()
        .await;
    let tok = issue_dav_token(&ts.client, json!({"name": "proxied"})).await;
    let made = dav_send(
        &ts.base_url,
        "MKCOL",
        "/dav/personal/in",
        Some(&tok.token),
        &[],
        vec![],
    );
    assert_eq!(made.await.status, StatusCode::CREATED);
    let depth = [("depth", "1")];
    let listed = dav_send(
        &ts.base_url,
        "PROPFIND",
        "/dav/personal/",
        Some(&tok.token),
        &depth,
        vec![],
    );
    let listed = listed.await;
    assert_eq!(listed.status, StatusCode::MULTI_STATUS);
    assert!(
        listed.text().contains("/dav/personal/in/"),
        "{}",
        listed.text()
    );
    ts.teardown().await;
}

/// A file saved again near the storage cap fits as it did: the reservation is of what
/// the `PUT` adds to the file it replaces, and a new file still finds the cap.
#[tokio::test]
async fn dav_put_over_a_file_near_the_cap_reserves_what_it_adds() {
    let ts = Setup::native()
        .configure(|config| {
            config.max_file_bytes = 1_000;
            config.max_org_storage_bytes = 1_000;
        })
        .start()
        .await
        .init_basic()
        .await;
    let ws = json!({"name": "near the cap", "workspaceId": TEST_WORKSPACE_ID});
    let tok = issue_dav_token(&ts.client, ws).await;
    let put = |path: String, byte: u8| {
        let (base, token) = (ts.base_url.clone(), tok.token.clone());
        async move {
            dav_send(&base, "PUT", &path, Some(&token), &[], vec![byte; 600])
                .await
                .status
        }
    };
    let file = format!("/dav/w/{TEST_WORKSPACE_ID}/a.bin");
    assert_eq!(put(file.clone(), b'a').await, StatusCode::CREATED);
    assert_eq!(
        put(file, b'b').await,
        StatusCode::NO_CONTENT,
        "600 of 1000 replaced"
    );
    let other = format!("/dav/w/{TEST_WORKSPACE_ID}/b.bin");
    assert_eq!(put(other, b'c').await, StatusCode::INSUFFICIENT_STORAGE);
    ts.teardown().await;
}

/// A `Range` of a unit the server does not know is not read (RFC 9110 §14.2): the whole
/// file is the answer, `200`.
#[tokio::test]
async fn dav_get_takes_no_range_of_an_unknown_unit() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "ranges"})).await;
    let (base, file) = (&ts.base_url, "/dav/personal/r.txt");
    let put = dav_send(base, "PUT", file, Some(&tok.token), &[], b"hello".to_vec());
    assert_eq!(put.await.status, StatusCode::CREATED);
    let items = [("range", "items=0-1")];
    let got = dav_send(base, "GET", file, Some(&tok.token), &items, vec![]).await;
    assert_eq!(
        (got.status, got.text()),
        (StatusCode::OK, "hello".to_owned())
    );
    ts.teardown().await;
}

/// A DAV device token stops reading and writing as soon as its owner asks for deletion.
#[tokio::test]
async fn dav_token_stops_while_account_deletion_waits() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client2, json!({"name": "waiting"})).await;
    let (base, file) = (&ts.base_url, "/dav/personal/before.txt");
    let put = dav_send(base, "PUT", file, Some(&tok.token), &[], b"ok".to_vec());
    assert_eq!(put.await.status, StatusCode::CREATED);
    let body = json!({"username": USER2_USERNAME, "password": PASSWORD});
    ts.client2
        .post("/users/me/deletion", &body)
        .await
        .check_ok();
    for (method, path, payload) in [
        ("PROPFIND", "/dav/personal/", vec![]),
        ("GET", file, vec![]),
        ("PUT", "/dav/personal/after.txt", b"no".to_vec()),
    ] {
        let resp = dav_send(base, method, path, Some(&tok.token), &[], payload).await;
        assert_eq!(resp.status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    ts.teardown().await;
}
