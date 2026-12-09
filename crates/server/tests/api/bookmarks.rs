//! API integration tests for SSRF-safe `/북마크` unfurl (`POST /w/{workspaceId}/bookmarks/unfurl`):
//! - Private IP, loopback, link-local, metadata, hex/octal IP, and non-http(s) refusal (`400`).
//! - Redirect hops (`<= 3` allowed; a redirect that carries credentials refused with `400`
//!   before it is followed; `> 3` hops and `> 1 MiB` / non-HTML refused with `422`). A
//!   redirect to a private address and a name resolving to one are refused by the same
//!   checks as the first hop: the unit tests of `app::bookmarks` hold those, as the fake
//!   site here is itself on a private address.
//! - PIPA Zero-IP-Leak: third-party `og:image` / `favicon` URLs are omitted and cross-origin
//!   `<link rel="canonical">` domain spoofing is ignored.
//! - 0% `Diary` and `OrgKind::Personal` external egress (`403 bookmark_egress_disabled`).

use fvoci_model::OrgKind;
use fvoci_model::UserWorkspace;
use fvoci_model::bookmark::UnfurledBookmark;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WS};
use crate::fake_web::FakeWeb;

#[tokio::test]
async fn refuses_ssrf_private_ips_bad_schemes_and_private_redirects() {
    // Production default (`reader_allow_private_addresses = false` -> `Addresses::PublicOnly`).
    let ts = Setup::native().start().await.init_basic().await;
    for bad in [
        "http://127.0.0.1/",
        "https://10.0.0.1/internal",
        "http://169.254.169.254/latest/meta-data/",
        "http://[::1]:8080/",
        "https://[fe80::1]/",
        "http://0x7f.1/",
        "http://0177.0.0.1/",
        "http://2130706433/",
        "ftp://example.com/file",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://user:secret@example.com/",
    ] {
        let res = ts
            .client
            .post(&format!("{TEST_WS}/bookmarks/unfurl"), &json!({"url": bad}))
            .await;
        res.check_status(StatusCode::BAD_REQUEST);
        assert_eq!(res.error_reason(), "bookmark_url_refused", "url={bad}");
    }
    ts.teardown().await;
}

#[tokio::test]
async fn unfurls_clean_metadata_without_third_party_images_and_bounds_redirects_and_size() {
    let site = FakeWeb::start().await;
    let ts = Setup::native()
        .configure(|cfg| cfg.webhooks.reader_allow_private_addresses = true)
        .start()
        .await
        .init_basic()
        .await;

    // 3 redirect hops succeed and return sanitized plain text without any image/favicon URLs.
    let res = ts
        .client
        .post(
            &format!("{TEST_WS}/bookmarks/unfurl"),
            &json!({"url": site.at("/hop-1")}),
        )
        .await;
    res.check_ok();
    let raw_json: Value = serde_json::from_slice(&res.body).expect("json");
    let obj = raw_json.as_object().expect("object");
    assert_eq!(
        obj.keys().map(String::as_str).collect::<Vec<_>>(),
        ["description", "domain", "siteName", "title", "url"]
    );
    assert!(
        !res.text().contains("tracker.thirdparty.invalid"),
        "PIPA zero-IP-leak: third-party image/icon URLs must never appear"
    );
    let unfurled: UnfurledBookmark = serde_json::from_value(raw_json).expect("typed");
    assert_eq!(unfurled.url, site.at("/bookmark/rich"));
    assert_eq!(
        unfurled.domain, "127.0.0.1",
        "cross-origin canonical spoof ignored"
    );
    assert_eq!(unfurled.title, "Rich OG Title");
    assert_eq!(unfurled.description, "Clean summary without tracking.");
    assert_eq!(unfurled.site_name, "Example Docs");

    // 4 redirect hops (> 3) refused with 422.
    let too_many_hops = ts
        .client
        .post(
            &format!("{TEST_WS}/bookmarks/unfurl"),
            &json!({"url": site.at("/hop-0")}),
        )
        .await;
    too_many_hops.check_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(too_many_hops.error_reason(), "bookmark_fetch_failed");

    // > 1 MiB response refused with 422.
    let too_big = ts
        .client
        .post(
            &format!("{TEST_WS}/bookmarks/unfurl"),
            &json!({"url": site.at("/too-big")}),
        )
        .await;
    too_big.check_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(too_big.error_reason(), "bookmark_fetch_failed");

    // Non-HTML binary response refused with 422.
    let non_html = ts
        .client
        .post(
            &format!("{TEST_WS}/bookmarks/unfurl"),
            &json!({"url": site.at("/image.png")}),
        )
        .await;
    non_html.check_status(StatusCode::UNPROCESSABLE_ENTITY);

    // Redirect containing credentials refused with 400 before following.
    let cred_hop = ts
        .client
        .post(
            &format!("{TEST_WS}/bookmarks/unfurl"),
            &json!({"url": site.at("/to-credentials")}),
        )
        .await;
    cred_hop.check_status(StatusCode::BAD_REQUEST);
    assert_eq!(cred_hop.error_reason(), "bookmark_url_refused");

    ts.teardown().await;
}

#[tokio::test]
async fn enforces_zero_egress_in_diary_containers_and_personal_spaces() {
    let site = FakeWeb::start().await;
    let ts = Setup::native()
        .configure(|cfg| cfg.webhooks.reader_allow_private_addresses = true)
        .start()
        .await
        .init_basic()
        .await;

    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let personal_ws = workspaces
        .iter()
        .find(|ws| ws.kind == OrgKind::Personal)
        .expect("personal workspace");
    let diary = ts
        .client
        .post(
            &format!("/w/{}/diaries", personal_ws.id),
            &json!({"title": "My Journal"}),
        )
        .await
        .created_json::<fvoci_model::Container>();

    let before = site.asked().len();
    let diary_res = ts
        .client
        .post(
            &format!("/w/{}/bookmarks/unfurl", personal_ws.id),
            &json!({"url": site.at("/bookmark/rich"), "containerId": diary.id}),
        )
        .await;
    diary_res.check_status(StatusCode::FORBIDDEN);
    assert_eq!(diary_res.error_reason(), "bookmark_egress_disabled");

    let personal_res = ts
        .client
        .post(
            &format!("/w/{}/bookmarks/unfurl", personal_ws.id),
            &json!({"url": site.at("/bookmark/rich")}),
        )
        .await;
    personal_res.check_status(StatusCode::FORBIDDEN);
    assert_eq!(personal_res.error_reason(), "bookmark_egress_disabled");
    assert_eq!(
        site.asked().len(),
        before,
        "zero outbound HTTP requests may be made from diaries or personal spaces"
    );

    ts.teardown().await;
}
