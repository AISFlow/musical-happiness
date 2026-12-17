//! R2 hardening regression tests (part 1) for `/dav/vault/**`:
//! - `Cache-Control: private, no-store` and `Vary: Authorization` on `200`, `206`, `304`
//!   across notes, scratch files, and attachments
//! - Tagged `If` `ETag` amplification cap (`> 8 -> 400`) and `If-Match: *` on collections
//! - Lock RBAC & container projection for containers named like `Draft.tmp` + early PUT `403`
//! - Recursive scratch collection `MOVE`/`COPY`, descendant cleanup, and self-descendant `403`
//! - RFC 9110 `If-Match` + `If-Unmodified-Since` precedence, `If-Range` same-second date, and
//!   root `MKCOL` projected-name mismatch (`400`).

use fvoci_model::Container;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{check, check_hdr, enc, propfind, send, send_hdr};

const LOCK_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<D:lockinfo xmlns:D="DAV:">
  <D:lockscope><D:exclusive/></D:lockscope>
  <D:locktype><D:write/></D:locktype>
  <D:owner><D:href>mailto:r2@fvoci.test</D:href></D:owner>
</D:lockinfo>"#;

const PROPPATCH_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<D:propertyupdate xmlns:D="DAV:">
  <D:set><D:prop><Z:custom xmlns:Z="http://example.test/ns">ok</Z:custom></D:prop></D:set>
</D:propertyupdate>"#;

async fn user_id_of(client: &crate::common::Client) -> String {
    let me: Value = client.get("/users/me").await.ok_json();
    me["id"].as_str().expect("user id").to_owned()
}

async fn set_member_role(ts: &TestServer, container_id: &str, user_id: &str, role: &str) {
    ts.client
        .post(
            &format!("{TEST_WS}/containers/{container_id}/members"),
            &json!({"userId": user_id, "role": role}),
        )
        .await
        .check_ok();
}

fn assert_private_no_store(resp: &crate::dav_client::DavResp, label: &str) {
    assert_eq!(
        resp.header("cache-control"),
        Some("private, no-store"),
        "{label}: Cache-Control must be private, no-store"
    );
    assert_eq!(
        resp.header("vary"),
        Some("Authorization"),
        "{label}: Vary must include Authorization"
    );
}

#[tokio::test]
async fn dav_vault_r2_cache_headers_if_limits_collection_if_match_and_draft_tmp_rbac() {
    let ts = Setup::native().start().await.init_basic().await;
    let bob_id = user_id_of(&ts.client2).await;
    let wiki: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "CacheWiki", "visibility": "private"}),
        )
        .await
        .created_json();
    let tmp_wiki: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "Draft.tmp", "visibility": "private"}),
        )
        .await
        .created_json();
    set_member_role(&ts, &tmp_wiki.id, &bob_id, "viewer").await;

    let pinned = json!({"name": "R2Part1", "workspaceId": TEST_WORKSPACE_ID});
    let alice = issue_dav_token(&ts.client, pinned.clone()).await.token;
    let bob = issue_dav_token(&ts.client2, pinned).await.token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");

    verify_cache_headers_and_read_preconditions(&ts, &base, &alice).await;
    verify_if_amplification_cap_and_collection_if_match(&ts, &wiki.id, &base, &alice).await;
    verify_draft_tmp_container_rbac_and_root_mkcol(&ts, &base, &alice, &bob).await;
    verify_scratch_recursive_transfer_and_cleanup(&ts, &base, &alice).await;
    ts.teardown().await;
}

async fn verify_cache_headers_and_read_preconditions(ts: &TestServer, base: &str, tok: &str) {
    let note = format!("{base}/CacheWiki/Doc.md");
    let att = format!("{base}/CacheWiki/attachments/data.bin");
    let scratch = format!("{base}/CacheWiki/.edit.tmp");
    check(
        ts,
        "PUT",
        &note,
        tok,
        b"Hello cache world!\n",
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "PUT",
        &att,
        tok,
        b"0123456789abcdef",
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "PUT",
        &scratch,
        tok,
        b"scratch-payload-bytes",
        StatusCode::CREATED,
    )
    .await;

    for (label, path) in [("note", &note), ("attachment", &att), ("scratch", &scratch)] {
        verify_read_preconditions_for_resource(ts, tok, label, path).await;
    }

    // Conditional attachment DELETE honors If-Match: stale -> 412, matching -> 204.
    let att_etag = send(ts, "GET", &att, tok, &[])
        .await
        .header("etag")
        .expect("att etag")
        .to_owned();
    check_hdr(
        ts,
        "DELETE",
        &att,
        tok,
        &[("if-match", "\"stale-version\"")],
        &[],
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    check_hdr(
        ts,
        "DELETE",
        &att,
        tok,
        &[("if-match", &att_etag)],
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
}

async fn verify_read_preconditions_for_resource(
    ts: &TestServer,
    tok: &str,
    label: &str,
    path: &str,
) {
    let g200 = send(ts, "GET", path, tok, &[]).await;
    assert_eq!(g200.status, StatusCode::OK, "{label} 200");
    assert_private_no_store(&g200, label);
    let etag = g200.header("etag").expect("etag").to_owned();
    let lm = g200
        .header("last-modified")
        .expect("last-modified")
        .to_owned();

    let g206 = send_hdr(
        ts,
        "GET",
        path,
        tok,
        &[("range", "bytes=0-3"), ("if-range", &etag)],
        &[],
    )
    .await;
    assert_eq!(g206.status, StatusCode::PARTIAL_CONTENT, "{label} 206");
    assert_private_no_store(&g206, label);

    let g304 = send_hdr(ts, "GET", path, tok, &[("if-none-match", &etag)], &[]).await;
    assert_eq!(g304.status, StatusCode::NOT_MODIFIED, "{label} 304");
    assert_private_no_store(&g304, label);

    // RFC 9110 §13.1.4: matching If-Match overrides an ancient If-Unmodified-Since.
    let im_wins = send_hdr(
        ts,
        "GET",
        path,
        tok,
        &[
            ("if-match", &etag),
            ("if-unmodified-since", "Thu, 01 Jan 1970 00:00:00 GMT"),
        ],
        &[],
    )
    .await;
    assert_eq!(
        im_wins.status,
        StatusCode::OK,
        "{label} If-Match overrides IUS"
    );

    // RFC 9110 §13.1.5: weak ETag and stale HTTP-date If-Range must return full 200.
    let weak_etag = format!("W/{etag}");
    let weak_range = send_hdr(
        ts,
        "GET",
        path,
        tok,
        &[("range", "bytes=0-3"), ("if-range", &weak_etag)],
        &[],
    )
    .await;
    assert_eq!(
        weak_range.status,
        StatusCode::OK,
        "{label} weak ETag If-Range must return full 200"
    );
    let stale_date = send_hdr(
        ts,
        "GET",
        path,
        tok,
        &[
            ("range", "bytes=0-3"),
            ("if-range", "Thu, 01 Jan 1970 00:00:00 GMT"),
        ],
        &[],
    )
    .await;
    assert_eq!(
        stale_date.status,
        StatusCode::OK,
        "{label} stale HTTP-date If-Range must return full 200"
    );
    if label == "note" {
        let note_date_range = send_hdr(
            ts,
            "GET",
            path,
            tok,
            &[("range", "bytes=0-3"), ("if-range", &lm)],
            &[],
        )
        .await;
        assert_eq!(
            note_date_range.status,
            StatusCode::OK,
            "dynamic Markdown note HTTP-date If-Range must return full 200"
        );
    }
}

async fn verify_if_amplification_cap_and_collection_if_match(
    ts: &TestServer,
    _wiki_id: &str,
    base: &str,
    tok: &str,
) {
    let note = format!("{base}/CacheWiki/Doc.md");
    // 9 distinct <Resource-Tag> ETag assertions exceed MAX_TAGGED_ETAG_LOOKUPS (8) -> 400.
    let mut big_if = String::new();
    for i in 0..9 {
        use std::fmt::Write as _;
        let _ = write!(big_if, "<{base}/CacheWiki/N{i}.md> ([\"deadbeef\"]) ");
    }
    check_hdr(
        ts,
        "GET",
        &note,
        tok,
        &[("if", big_if.trim())],
        &[],
        StatusCode::BAD_REQUEST,
    )
    .await;

    // RFC 9110 §13.1.1: If-Match: * succeeds on existing collections and returns 412 on absent.
    let sub = format!("{base}/CacheWiki/ColStar");
    check_hdr(
        ts,
        "MKCOL",
        &sub,
        tok,
        &[("if-match", "*")],
        &[],
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    check(ts, "MKCOL", &sub, tok, &[], StatusCode::CREATED).await;
    check_hdr(
        ts,
        "PROPPATCH",
        &sub,
        tok,
        &[("if-match", "*")],
        PROPPATCH_XML,
        StatusCode::MULTI_STATUS,
    )
    .await;
    check_hdr(
        ts,
        "DELETE",
        &sub,
        tok,
        &[("if-match", "\"not-a-tag\"")],
        &[],
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    check_hdr(
        ts,
        "DELETE",
        &sub,
        tok,
        &[("if-match", "*")],
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
}

async fn verify_draft_tmp_container_rbac_and_root_mkcol(
    ts: &TestServer,
    base: &str,
    alice: &str,
    bob: &str,
) {
    let draft_root = format!("{base}/Draft.tmp");
    let pf = propfind(ts, &format!("{draft_root}/"), alice, "0").await;
    assert_eq!(
        pf.status,
        StatusCode::MULTI_STATUS,
        "real container named Draft.tmp must open as a collection"
    );
    // Viewer Bob cannot LOCK or PUT inside real container `Draft.tmp` (never bypassed as scratch).
    check(
        ts,
        "LOCK",
        &draft_root,
        bob,
        LOCK_XML,
        StatusCode::FORBIDDEN,
    )
    .await;
    check(
        ts,
        "LOCK",
        &format!("{draft_root}/Note.md"),
        bob,
        LOCK_XML,
        StatusCode::FORBIDDEN,
    )
    .await;
    check(
        ts,
        "LOCK",
        &format!("{draft_root}/.swap.tmp"),
        bob,
        LOCK_XML,
        StatusCode::FORBIDDEN,
    )
    .await;
    check(
        ts,
        "PUT",
        &format!("{draft_root}/Note.md"),
        bob,
        b"blocked early",
        StatusCode::FORBIDDEN,
    )
    .await;

    // Root MKCOL with name whose sanitized projection differs (`A#B` -> `A_B`) fails 400.
    check(
        ts,
        "MKCOL",
        &format!("{base}/{}", enc("A#B")),
        alice,
        &[],
        StatusCode::BAD_REQUEST,
    )
    .await;
}

async fn verify_scratch_recursive_transfer_and_cleanup(ts: &TestServer, base: &str, tok: &str) {
    let obs = format!("{base}/.obsidian");
    let leaf = format!("{obs}/plugins/config.json");
    check(
        ts,
        "PUT",
        &leaf,
        tok,
        br#"{"theme":"dark"}"#,
        StatusCode::CREATED,
    )
    .await;

    let copy_dst = format!("{base}/.remotely-save-copy");
    check_hdr(
        ts,
        "COPY",
        &obs,
        tok,
        &[("destination", &copy_dst)],
        &[],
        StatusCode::CREATED,
    )
    .await;
    let copied = send(
        ts,
        "GET",
        &format!("{copy_dst}/plugins/config.json"),
        tok,
        &[],
    )
    .await;
    assert_eq!(
        copied.status,
        StatusCode::OK,
        "copied scratch subtree child"
    );
    assert_eq!(
        copied.body, br#"{"theme":"dark"}"#,
        "recursive scratch COPY must copy descendant file contents"
    );

    let moved_dst = format!("{base}/.remotely-save-moved");
    check_hdr(
        ts,
        "MOVE",
        &obs,
        tok,
        &[("destination", &moved_dst)],
        &[],
        StatusCode::CREATED,
    )
    .await;
    check(ts, "GET", &leaf, tok, &[], StatusCode::NOT_FOUND).await;
    assert_eq!(
        send(
            ts,
            "GET",
            &format!("{moved_dst}/plugins/config.json"),
            tok,
            &[]
        )
        .await
        .body,
        br#"{"theme":"dark"}"#,
        "recursive scratch MOVE must preserve descendant file contents"
    );

    // Moving collection into its own descendant -> 403 Forbidden.
    check_hdr(
        ts,
        "MOVE",
        &moved_dst,
        tok,
        &[("destination", &format!("{moved_dst}/sub"))],
        &[],
        StatusCode::FORBIDDEN,
    )
    .await;
}
