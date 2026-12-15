//! `version.json` is never stored, and the built page's policy names its inline script by
//! hash, and workers only where the shell runs them.

use super::*;

#[tokio::test]
async fn version_json_is_served_with_no_store_on_every_path_and_revalidation() {
    let fixture = Fixture::new("http://localhost:8000");
    std::fs::write(
        fixture.dir.join("static/version.json"),
        "{\"version\":\"0123456789abcdef\"}\n",
    )
    .expect("version.json written");
    std::fs::write(
        fixture.dir.join("static/editor-frame.html"),
        "<!doctype html><title>editor</title>",
    )
    .expect("editor-frame.html written");

    for path in [
        "version.json",
        "version%2Ejson",
        "./version.json",
        ".%2Fversion.json",
        "/./version.json",
    ] {
        let response = fixture.get(path, &[]).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(header(&response, &CACHE_CONTROL), "no-store", "{path}");
        let etag = header(&response, &ETAG).to_owned();
        assert_eq!(
            body_text(response).await,
            "{\"version\":\"0123456789abcdef\"}\n",
            "{path}"
        );

        let revalidated = fixture.get(path, &[(IF_NONE_MATCH, &etag)]).await;
        assert_eq!(revalidated.status(), StatusCode::NOT_MODIFIED, "{path}");
        assert_eq!(header(&revalidated, &CACHE_CONTROL), "no-store", "{path}");
    }

    // A file of that name in a folder is another file, revalidated as any.
    std::fs::create_dir_all(fixture.dir.join("static/sub")).expect("a folder");
    std::fs::write(fixture.dir.join("static/sub/version.json"), "{}\n").expect("written");
    let other = fixture.get("sub/version.json", &[]).await;
    assert_eq!(other.status(), StatusCode::OK);
    assert_eq!(header(&other, &CACHE_CONTROL), "no-cache");
}

/// The inline `<script>` of a page.
fn inline_script(html: &str) -> &str {
    let open = html.find("<script>").expect("an inline script") + "<script>".len();
    let end = html[open..].find("</script>").expect("its end") + open;
    &html[open..end]
}

/// The `script-src` source that allows `script` to run.
fn hash_source(script: &str) -> String {
    use base64::Engine as _;
    use sha2::{Digest as _, Sha256};

    let digest = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(script));
    format!("'sha256-{digest}'")
}

/// The router serves `apps/web/index.html` with the policy of its `csp.json`: a page's
/// `script-src` allows the very script the page is served with, hashed from the answer;
/// `worker-src 'self' blob:` is on the app shell alone (never on sandboxed frames or API
/// answers), and `/static/version.json` is never stored. That the build writes the hash
/// of the script it ships is checked where the built app runs against the server, by the
/// live end-to-end tests that watch for refusals (`e2e-live/policy.spec.ts`).
#[tokio::test]
async fn router_serves_each_page_with_a_policy_that_allows_its_own_inline_script() {
    let real_index = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/web/index.html"),
    )
    .expect("apps/web/index.html exists");
    let hash_token = hash_source(inline_script(&real_index));

    let fixture = Fixture::new("https://fvoci.example");
    std::fs::write(fixture.dir.join("index.html"), &real_index).expect("index.html written");
    std::fs::write(
        fixture.dir.join("csp.json"),
        format!("{{\"script-src\":[\"{hash_token}\"]}}\n"),
    )
    .expect("csp.json written");
    std::fs::write(
        fixture.dir.join("static/version.json"),
        "{\"version\":\"0123456789abcdef\"}\n",
    )
    .expect("version.json written");
    std::fs::write(
        fixture.dir.join("static/editor-frame.html"),
        "<!doctype html><title>editor</title>",
    )
    .expect("editor-frame.html written");

    let database = fvoci_store::testing::TestDatabase::create().await;
    let data_dir = fixture.dir.join(new_id());
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let mut cfg = fvoci_server::config::Configuration::default();
    "https://fvoci.example".clone_into(&mut cfg.server_url);
    cfg.web_app_path = fixture.dir.display().to_string();
    database
        .database_connection()
        .clone_into(&mut cfg.database_connection);
    cfg.file_storage_path = data_dir.join("files").display().to_string();
    cfg.skip_template_init = true;
    cfg.trusted_proxies = vec!["127.0.0.1/32".to_owned()];

    let server = fvoci_server::Server::new(cfg, "").await.expect("server");
    let router = server.router();
    let expected_csp = strict_policy(&format!("script-src 'self' {hash_token}"));

    for app_route in ["/", "/login", "/w/00000000-0000-7000-8000-000000000001"] {
        let res = router
            .clone()
            .oneshot(Request::get(app_route).body(Body::empty()).expect("req"))
            .await
            .expect("res");
        assert_eq!(res.status(), StatusCode::OK, "{app_route}");
        let csp = header(&res, &CONTENT_SECURITY_POLICY).to_owned();
        assert_eq!(csp, expected_csp, "{app_route}");
        assert!(!csp.contains("unsafe-eval"), "{app_route}: {csp}");
        assert!(!csp.contains("script-src 'unsafe-inline'"), "{app_route}");
        let page = body_text(res).await;
        let allowed = hash_source(inline_script(&page));
        assert!(
            csp.contains(&allowed),
            "{app_route}: {allowed} not in {csp}"
        );
    }

    only_the_shell_names_workers(&router).await;

    // A truncated sha256 digest in csp.json is rejected and falls back to 'self' alone.
    std::fs::write(
        fixture.dir.join("csp.json"),
        "{\"script-src\":[\"'sha256-abc='\"]}\n",
    )
    .expect("short digest csp.json");
    let bad_hash = router
        .oneshot(Request::get("/").body(Body::empty()).expect("req"))
        .await
        .expect("res");
    assert_eq!(
        header(&bad_hash, &CONTENT_SECURITY_POLICY),
        strict_policy("script-src 'self'")
    );

    server.shutdown().await;
    database.remove().await;
}

/// The sandboxed frames keep their own policy without `worker-src`, `version.json` is
/// never stored, and an API answer names no worker source.
async fn only_the_shell_names_workers(router: &axum::Router) {
    for frame in ["/static/viewer-frame.html", "/static/editor-frame.html"] {
        let res = router
            .clone()
            .oneshot(Request::get(frame).body(Body::empty()).expect("req"))
            .await
            .expect("res");
        assert_eq!(res.status(), StatusCode::OK, "{frame}");
        let csp = header(&res, &CONTENT_SECURITY_POLICY);
        assert_eq!(
            csp, "sandbox allow-scripts; frame-ancestors 'self'",
            "{frame}"
        );
        assert!(!csp.contains("worker-src 'self' blob:"), "{frame}");
    }

    let version_res = router
        .clone()
        .oneshot(
            Request::get("/static/version.json")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("res");
    assert_eq!(version_res.status(), StatusCode::OK, "version.json");
    assert_eq!(
        header(&version_res, &CACHE_CONTROL),
        "no-store",
        "version.json"
    );

    let api_res = router
        .clone()
        .oneshot(
            Request::get("/api/v1/client-config")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("res");
    assert_eq!(api_res.status(), StatusCode::OK, "client-config");
    assert!(
        api_res
            .headers()
            .get(CONTENT_SECURITY_POLICY)
            .is_none_or(|v| !v.to_str().unwrap_or("").contains("worker-src")),
        "API answers never carry worker-src"
    );
}
