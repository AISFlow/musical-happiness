//! R2 hardening regression tests (part 1) for `/dav/vault/**`:
//! - `Cache-Control: private, no-store` and `Vary: Authorization` on `200`, `206`, `304`
//!   across notes, scratch files, and attachments
//! - Tagged `If` `ETag` amplification cap (`> 8 -> 400`) and `If-Match: *` on collections
//! - Lock RBAC & container projection for containers named like `Draft.tmp` + early PUT `403`
//! - Recursive scratch collection `MOVE`/`COPY`, descendant cleanup, and self-descendant `403`
//! - RFC 9110 `If-Match` + `If-Unmodified-Since` precedence, `If-Range` same-second date, and
//!   root `MKCOL` projected-name mismatch (`400`).

use reqwest::StatusCode;
use serde_json::json;

use crate::common::{Setup, TEST_WORKSPACE_ID};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{
    LOCK_XML, Mount, PROPPATCH_XML, enc, private, set_member_role, user_id_of,
};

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
    let wiki = private(&ts, "wikis", "CacheWiki").await;
    let tmp_wiki = private(&ts, "wikis", "Draft.tmp").await;
    set_member_role(&ts, &tmp_wiki.id, &bob_id, "viewer").await;

    let pinned = json!({"name": "R2Part1", "workspaceId": TEST_WORKSPACE_ID});
    let alice = issue_dav_token(&ts.client, pinned.clone()).await.token;
    let bob = issue_dav_token(&ts.client2, pinned).await.token;
    let (alice, bob) = (Mount::new(&ts, &alice), Mount::new(&ts, &bob));
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");

    verify_cache_headers_and_read_preconditions(&base, alice).await;
    verify_if_amplification_cap_and_collection_if_match(&wiki.id, &base, alice).await;
    verify_draft_tmp_container_rbac_and_root_mkcol(&base, alice, bob).await;
    verify_scratch_recursive_transfer_and_cleanup(&base, alice).await;
    ts.teardown().await;
}

async fn verify_cache_headers_and_read_preconditions(base: &str, dav: Mount<'_>) {
    let note = format!("{base}/CacheWiki/Doc.md");
    let att = format!("{base}/CacheWiki/attachments/data.bin");
    let scratch = format!("{base}/CacheWiki/.edit.tmp");
    dav.check("PUT", &note, b"Hello cache world!\n", StatusCode::CREATED)
        .await;
    dav.check("PUT", &att, b"0123456789abcdef", StatusCode::CREATED)
        .await;
    dav.check(
        "PUT",
        &scratch,
        b"scratch-payload-bytes",
        StatusCode::CREATED,
    )
    .await;

    for (label, path) in [("note", &note), ("attachment", &att), ("scratch", &scratch)] {
        verify_read_preconditions_for_resource(dav, label, path).await;
    }

    // Conditional attachment DELETE honors If-Match: stale -> 412, matching -> 204.
    let att_etag = dav
        .send("GET", &att, &[])
        .await
        .header("etag")
        .expect("att etag")
        .to_owned();
    dav.check_hdr(
        "DELETE",
        &att,
        &[("if-match", "\"stale-version\"")],
        &[],
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    dav.check_hdr(
        "DELETE",
        &att,
        &[("if-match", &att_etag)],
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
}

async fn verify_read_preconditions_for_resource(dav: Mount<'_>, label: &str, path: &str) {
    let g200 = dav.send("GET", path, &[]).await;
    assert_eq!(g200.status, StatusCode::OK, "{label} 200");
    assert_private_no_store(&g200, label);
    let etag = g200.header("etag").expect("etag").to_owned();
    let lm = g200
        .header("last-modified")
        .expect("last-modified")
        .to_owned();

    let g206 = dav
        .send_hdr(
            "GET",
            path,
            &[("range", "bytes=0-3"), ("if-range", &etag)],
            &[],
        )
        .await;
    assert_eq!(g206.status, StatusCode::PARTIAL_CONTENT, "{label} 206");
    assert_private_no_store(&g206, label);

    let g304 = dav
        .send_hdr("GET", path, &[("if-none-match", &etag)], &[])
        .await;
    assert_eq!(g304.status, StatusCode::NOT_MODIFIED, "{label} 304");
    assert_private_no_store(&g304, label);

    // RFC 9110 §13.1.4: matching If-Match overrides an ancient If-Unmodified-Since.
    let im_wins = dav
        .send_hdr(
            "GET",
            path,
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
    let weak_range = dav
        .send_hdr(
            "GET",
            path,
            &[("range", "bytes=0-3"), ("if-range", &weak_etag)],
            &[],
        )
        .await;
    assert_eq!(
        weak_range.status,
        StatusCode::OK,
        "{label} weak ETag If-Range must return full 200"
    );
    let stale_date = dav
        .send_hdr(
            "GET",
            path,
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
        let note_date_range = dav
            .send_hdr(
                "GET",
                path,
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
    _wiki_id: &str,
    base: &str,
    dav: Mount<'_>,
) {
    let note = format!("{base}/CacheWiki/Doc.md");
    // 9 distinct <Resource-Tag> ETag assertions exceed MAX_TAGGED_ETAG_LOOKUPS (8) -> 400.
    let mut big_if = String::new();
    for i in 0..9 {
        use std::fmt::Write as _;
        let _ = write!(big_if, "<{base}/CacheWiki/N{i}.md> ([\"deadbeef\"]) ");
    }
    let with = [("if", big_if.trim())];
    dav.check_hdr("GET", &note, &with, &[], StatusCode::BAD_REQUEST)
        .await;

    // RFC 9110 §13.1.1: If-Match: * succeeds on existing collections and returns 412 on absent.
    let sub = format!("{base}/CacheWiki/ColStar");
    dav.check_hdr(
        "MKCOL",
        &sub,
        &[("if-match", "*")],
        &[],
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    dav.check("MKCOL", &sub, &[], StatusCode::CREATED).await;
    dav.check_hdr(
        "PROPPATCH",
        &sub,
        &[("if-match", "*")],
        PROPPATCH_XML,
        StatusCode::MULTI_STATUS,
    )
    .await;
    dav.check_hdr(
        "DELETE",
        &sub,
        &[("if-match", "\"not-a-tag\"")],
        &[],
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    let with = [("if-match", "*")];
    dav.check_hdr("DELETE", &sub, &with, &[], StatusCode::NO_CONTENT)
        .await;
}

async fn verify_draft_tmp_container_rbac_and_root_mkcol(
    base: &str,
    alice: Mount<'_>,
    bob: Mount<'_>,
) {
    let draft_root = format!("{base}/Draft.tmp");
    let pf = alice.propfind(&format!("{draft_root}/"), "0").await;
    assert_eq!(
        pf.status,
        StatusCode::MULTI_STATUS,
        "real container named Draft.tmp must open as a collection"
    );
    // Viewer Bob cannot LOCK or PUT inside real container `Draft.tmp` (never bypassed as scratch).
    bob.check("LOCK", &draft_root, LOCK_XML, StatusCode::FORBIDDEN)
        .await;
    let at = format!("{draft_root}/Note.md");
    bob.check("LOCK", &at, LOCK_XML, StatusCode::FORBIDDEN)
        .await;
    let at = format!("{draft_root}/.swap.tmp");
    bob.check("LOCK", &at, LOCK_XML, StatusCode::FORBIDDEN)
        .await;
    let at = format!("{draft_root}/Note.md");
    bob.check("PUT", &at, b"blocked early", StatusCode::FORBIDDEN)
        .await;

    // Root MKCOL with name whose sanitized projection differs (`A#B` -> `A_B`) fails 400.
    let at = format!("{base}/{}", enc("A#B"));
    alice
        .check("MKCOL", &at, &[], StatusCode::BAD_REQUEST)
        .await;
}

async fn verify_scratch_recursive_transfer_and_cleanup(base: &str, dav: Mount<'_>) {
    let obs = format!("{base}/.obsidian");
    let leaf = format!("{obs}/plugins/config.json");
    dav.check("PUT", &leaf, br#"{"theme":"dark"}"#, StatusCode::CREATED)
        .await;

    let copy_dst = format!("{base}/.remotely-save-copy");
    dav.check_hdr(
        "COPY",
        &obs,
        &[("destination", &copy_dst)],
        &[],
        StatusCode::CREATED,
    )
    .await;
    let at = format!("{copy_dst}/plugins/config.json");
    let copied = dav.send("GET", &at, &[]).await;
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
    dav.check_hdr(
        "MOVE",
        &obs,
        &[("destination", &moved_dst)],
        &[],
        StatusCode::CREATED,
    )
    .await;
    dav.check("GET", &leaf, &[], StatusCode::NOT_FOUND).await;
    assert_eq!(
        dav.send("GET", &format!("{moved_dst}/plugins/config.json"), &[])
            .await
            .body,
        br#"{"theme":"dark"}"#,
        "recursive scratch MOVE must preserve descendant file contents"
    );

    // Moving collection into its own descendant -> 403 Forbidden.
    dav.check_hdr(
        "MOVE",
        &moved_dst,
        &[("destination", &format!("{moved_dst}/sub"))],
        &[],
        StatusCode::FORBIDDEN,
    )
    .await;
}
