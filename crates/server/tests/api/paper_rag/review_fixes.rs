//! Regressions of the line review of the papers' api:
//! - a PDF given a property right after its `PUT` (the Windows WebDAV client) is read;
//! - a paper shared in one workspace is not taken by ingesting it in another, whether it
//!   is known by its DOI or by its arXiv identifier.

use fvoci_model::paper::IngestStatus;
use fvoci_server::app::PaperRemoteOverride;
use fvoci_server::egress::Addresses;
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::fixtures::{build_unicode_pdf, start_mock_paper_remote};
use super::{dav_put_ok, drain_personal_files, resolve_test_org_id};
use crate::common::{ROOT_WS, Setup, TEST_WS};
use crate::dav_client::{dav_send, issue_dav_token};

/// What the Windows WebDAV client sets on a file right after it puts it.
const WINDOWS_PROPPATCH: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<D:propertyupdate xmlns:D="DAV:" xmlns:Z="urn:schemas-microsoft-com:"><D:set><D:prop>
<Z:Win32LastModifiedTime>Wed, 09 Dec 2026 05:00:00 GMT</Z:Win32LastModifiedTime>
</D:prop></D:set></D:propertyupdate>"#;

/// The `PROPPATCH` gives the file a new etag, and the job queued by the `PUT` is for the
/// old one: it is queued again for the new etag and read, where it stayed `running` until
/// its lease ran out and went to the dead letters.
#[tokio::test]
async fn a_pdf_given_a_property_right_after_its_put_is_read() {
    let ts = Setup::native().start().await.init_basic().await;
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    let dav = issue_dav_token(
        &ts.client,
        json!({"name": "windows", "scopes": ["dav"], "orgId": org_id}),
    )
    .await;
    let path = "/dav/personal/patched.pdf";
    let pdf = build_unicode_pdf(&["속성을 바꾼 뒤에도 읽히는 논문"]);
    dav_put_ok(&ts, &dav.token, path, pdf, "application/pdf").await;
    let patched = dav_send(
        &ts.base_url,
        "PROPPATCH",
        path,
        Some(&dav.token),
        &[("content-type", "application/xml")],
        WINDOWS_PROPPATCH.as_bytes().to_vec(),
    )
    .await;
    assert_eq!(
        patched.status,
        StatusCode::MULTI_STATUS,
        "the property is set"
    );
    drain_personal_files(&ts, &org_id, &alice_id, &["patched.pdf"]).await;
    let org = ts.app.store().for_org(&org_id).expect("the organization");
    let root = org.ensure_personal_root(&alice_id).await.expect("a root");
    let file = org
        .resolve_dav_path(&root.id, &["patched.pdf"])
        .await
        .expect("the path")
        .target
        .expect("the file");
    let info = org
        .get_library_ingest_info(&file.id)
        .await
        .expect("its job");
    assert_eq!(info.status, IngestStatus::Done, "{info:?}");
    ts.teardown().await;
}

/// An item is in one workspace at most. Ingested again in another, a paper shared in the
/// first is refused (409) and stays shared there, where it went to the second workspace
/// (or, with a file, failed with 500). The paper is known again by its DOI, or by its
/// arXiv identifier when it has none: never by the citekey made for it.
#[tokio::test]
async fn a_paper_shared_in_one_workspace_is_not_taken_by_ingesting_it_in_another() {
    let ts = Setup::native().start().await.init_basic().await;
    let (mock_base, _hits, mock) = start_mock_paper_remote(build_unicode_pdf(&["본문"])).await;
    ts.app.set_paper_remote_override(Some(PaperRemoteOverride {
        crossref_base: mock_base.clone(),
        arxiv_api_base: mock_base.clone(),
        arxiv_pdf_base: mock_base,
        allowed_hosts: vec!["127.0.0.1".to_owned()],
        addresses: Addresses::Any,
    }));
    // The arXiv paper of the mock has no DOI.
    for identifier in ["10.1000/reingest-vis", "arXiv:2401.12345"] {
        let body = json!({"identifier": identifier, "visibility": "workspace"});
        let ingest = format!("{TEST_WS}/library/ingest/identifier");
        let shared: Value = ts.client.post(&ingest, &body).await.created_json();
        let key = shared["item"]["itemKey"]
            .as_str()
            .expect("a key")
            .to_owned();
        let elsewhere = ts
            .client
            .post(&format!("{ROOT_WS}/library/ingest/identifier"), &body)
            .await;
        assert_eq!(
            elsewhere.status,
            StatusCode::CONFLICT,
            "{identifier}: {}",
            elsewhere.text()
        );
        let seen: Value = ts
            .client
            .get(&format!("{TEST_WS}/library/items/{key}"))
            .await
            .ok_json();
        assert_eq!(
            seen["item"]["visibility"], "workspace",
            "{identifier}: {seen}"
        );
    }
    mock.abort();
    ts.teardown().await;
}
