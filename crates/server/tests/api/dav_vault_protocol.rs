//! Protocol, precondition, and lossless round-trip regression tests for `/dav/vault/**`:
//! - `If-Match` stale `ETag` on `PUT` / `DELETE` / `MOVE` (`412`) and tagged `If` `ETag` (`412`)
//! - `Range: bytes=0-0` on 0-byte resource (`416` with `Content-Range: bytes */0`)
//! - `MOVE` `Depth` validation (`400`), folder-overwrite rejection (`405`), single-page Wiki
//!   `COPY` (no descendant duplication), and Trip `section: day -> overview` `dayDate` clearing
//! - Lossless `GET -> PUT` round-trip of `transclusion`, `@mention`, and non-Wiki /
//!   cross-container `[[reference]]`
//! - Cross-container `MOVE` RBAC (`src Viewer` + `dst Editor` -> `403`, zero mutation to `dst`),
//!   complex-block guard (`409`), and `PROPPATCH` RBAC/existence (`403`/`404`/`207`).

use fvoci_model::{Card, Container, Page, PageNode, TripSnapshot};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{
    check, check_hdr, enc, parse_propfind_entries, propfind, send, send_hdr,
};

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

#[tokio::test]
async fn dav_vault_preconditions_empty_range_416_and_transfer_rules() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Proto", "workspaceId": TEST_WORKSPACE_ID}),
    )
    .await
    .token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");
    let wiki: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "ProtoWiki", "visibility": "private"}),
        )
        .await
        .created_json();

    let note = verify_if_match_and_tagged_if(&ts, &base, &tok).await;
    verify_empty_range_depth_and_wiki_copy(&ts, &wiki.id, &base, &tok, &note).await;
    verify_trip_section_change_and_put_alias_href(&ts, &base, &tok).await;
    ts.teardown().await;
}

async fn verify_if_match_and_tagged_if(ts: &TestServer, base: &str, tok: &str) -> String {
    let note = format!("{base}/ProtoWiki/Alpha.md");
    let r1 = send(ts, "PUT", &note, tok, b"v1\n").await;
    assert_eq!(r1.status, StatusCode::CREATED, "initial PUT creates note");
    let etag1 = r1.header("etag").expect("etag1").to_owned();
    let r2 = send(ts, "PUT", &note, tok, b"v2\n").await;
    assert_eq!(r2.status, StatusCode::NO_CONTENT, "second PUT updates note");
    let etag2 = r2.header("etag").expect("etag2").to_owned();
    assert_ne!(etag1, etag2, "ETag must change after note edit");

    check_hdr(
        ts,
        "PUT",
        &note,
        tok,
        &[("if-match", &etag1)],
        b"stale",
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    check_hdr(
        ts,
        "DELETE",
        &note,
        tok,
        &[("if-match", &etag1)],
        &[],
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    let dst = format!("{base}/ProtoWiki/Moved.md");
    check_hdr(
        ts,
        "MOVE",
        &note,
        tok,
        &[("destination", &dst), ("if-match", &etag1)],
        &[],
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    let tagged_stale = format!("<{note}> ([{etag1}])");
    check_hdr(
        ts,
        "PUT",
        &note,
        tok,
        &[("if", &tagged_stale)],
        b"tagged-stale",
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    let tagged_fresh = format!("<{note}> ([{etag2}])");
    check_hdr(
        ts,
        "PUT",
        &note,
        tok,
        &[("if", &tagged_fresh)],
        b"v3\n",
        StatusCode::NO_CONTENT,
    )
    .await;
    note
}

async fn verify_empty_range_depth_and_wiki_copy(
    ts: &TestServer,
    wiki_id: &str,
    base: &str,
    tok: &str,
    note: &str,
) {
    let empty_att = format!("{base}/ProtoWiki/attachments/empty.bin");
    check(ts, "PUT", &empty_att, tok, &[], StatusCode::CREATED).await;
    let range_resp = send_hdr(ts, "GET", &empty_att, tok, &[("range", "bytes=0-0")], &[]).await;
    assert_eq!(
        range_resp.status,
        StatusCode::RANGE_NOT_SATISFIABLE,
        "Range on 0-byte attachment must return 416"
    );
    assert_eq!(
        range_resp.header("content-range"),
        Some("bytes */0"),
        "416 must include Content-Range: bytes */0"
    );

    let md_folder = format!("{base}/ProtoWiki/Dir.md");
    check(ts, "MKCOL", &md_folder, tok, &[], StatusCode::CREATED).await;
    let dst = format!("{base}/ProtoWiki/MovedDir");
    check_hdr(
        ts,
        "MOVE",
        &md_folder,
        tok,
        &[("destination", &dst), ("depth", "0")],
        &[],
        StatusCode::BAD_REQUEST,
    )
    .await;
    check_hdr(
        ts,
        "MOVE",
        note,
        tok,
        &[("destination", &md_folder), ("overwrite", "T")],
        &[],
        StatusCode::METHOD_NOT_ALLOWED,
    )
    .await;

    let parent_dir = format!("{base}/ProtoWiki/Parent");
    check(ts, "MKCOL", &parent_dir, tok, &[], StatusCode::CREATED).await;
    check(
        ts,
        "PUT",
        &format!("{parent_dir}/Child.md"),
        tok,
        b"child body\n",
        StatusCode::CREATED,
    )
    .await;
    let copy_dst = format!("{base}/ProtoWiki/ParentCopy.md");
    check_hdr(
        ts,
        "COPY",
        &format!("{base}/ProtoWiki/Parent.md"),
        tok,
        &[("destination", &copy_dst)],
        &[],
        StatusCode::CREATED,
    )
    .await;
    let pages: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{wiki_id}/pages"))
        .await
        .ok_json();
    let copy_node = pages
        .iter()
        .find(|p| p.title == "ParentCopy")
        .expect("ParentCopy page");
    assert!(
        !pages.iter().any(|p| p.parent_id == copy_node.id),
        "single Wiki .md COPY must not duplicate descendant subpages"
    );
}

async fn verify_trip_section_change_and_put_alias_href(ts: &TestServer, base: &str, tok: &str) {
    let trip: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/trips"),
            &json!({"title": "Kyoto", "visibility": "private"}),
        )
        .await
        .created_json();
    let path = format!("{base}/Kyoto/2026-12-20-Day1.md");
    let day_md = b"---\ntitle: \"Day 1\"\nsection: day\ndayDate: 2026-12-20\n---\nWalk.\n";
    check(ts, "PUT", &path, tok, day_md, StatusCode::CREATED).await;
    // Depth: 0 PROPFIND on PUT-aliased path emits the requested path in <D:href>.
    let pf0 = propfind(ts, &path, tok, "0").await;
    assert_eq!(pf0.status, StatusCode::MULTI_STATUS, "Depth 0 PROPFIND");
    let entries = parse_propfind_entries(&pf0.text());
    assert_eq!(entries.len(), 1, "Depth 0 returns one entry");
    assert_eq!(entries[0].href, path, "Depth: 0 PUT alias href");

    // Changing section: day -> overview without dayDate clears dayDate cleanly.
    let overview_md = b"---\ntitle: \"Overview\"\nsection: overview\n---\nSummary.\n";
    check(ts, "PUT", &path, tok, overview_md, StatusCode::NO_CONTENT).await;
    let snap: TripSnapshot = ts
        .client
        .get(&format!("{TEST_WS}/trips/{}", trip.id))
        .await
        .ok_json();
    let updated = snap.notes.first().expect("trip note");
    assert_eq!(updated.day_date, None, "dayDate cleared on overview change");
}

#[tokio::test]
async fn dav_vault_lossless_roundtrip_cross_container_rbac_and_proppatch() {
    let ts = Setup::native().start().await.init_basic().await;
    let bob_id = user_id_of(&ts.client2).await;
    let src_wiki: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "SrcWiki", "visibility": "private"}),
        )
        .await
        .created_json();
    let dst_wiki: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "DstWiki", "visibility": "private"}),
        )
        .await
        .created_json();
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "RefBoard", "visibility": "private"}),
        )
        .await
        .created_json();
    set_member_role(&ts, &src_wiki.id, &bob_id, "viewer").await;
    set_member_role(&ts, &dst_wiki.id, &bob_id, "editor").await;

    let pinned = json!({"name": "Roundtrip", "workspaceId": TEST_WORKSPACE_ID});
    let alice = issue_dav_token(&ts.client, pinned.clone()).await.token;
    let bob = issue_dav_token(&ts.client2, pinned).await.token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");

    verify_lossless_board_roundtrip(&ts, &board.id, &bob_id, &base, &alice).await;
    verify_cross_container_rbac_and_proppatch(&ts, &dst_wiki.id, &base, &alice, &bob).await;
    verify_cross_container_complex_block_guard(&ts, &src_wiki.id, &base, &alice).await;
    ts.teardown().await;
}

async fn verify_lossless_board_roundtrip(
    ts: &TestServer,
    board_id: &str,
    bob_id: &str,
    base: &str,
    alice: &str,
) {
    let target_card: Card = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({"title": "Target Card"}),
        )
        .await
        .created_json();
    let rich_card: Card = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{board_id}/cards"),
            &json!({
                "title": "Rich Card",
                "body": {"type": "doc", "content": [
                    {"type": "paragraph", "content": [
                        {"type": "text", "text": "See "},
                        {"type": "reference", "attrs": {"id": target_card.id}},
                        {"type": "text", "text": " with "},
                        {"type": "mention", "attrs": {"userId": bob_id}}
                    ]},
                    {"type": "transclusion", "attrs": {"id": target_card.id, "heading": "Plan"}}
                ]}
            }),
        )
        .await
        .created_json();

    let card_path = format!(
        "{base}/RefBoard/{}.md",
        enc(&format!("{}-Rich Card", rich_card.number.unwrap_or(2)))
    );
    let got_md = send(ts, "GET", &card_path, alice, &[]).await;
    assert_eq!(got_md.status, StatusCode::OK, "GET rich card succeeds");
    let md_text = got_md.text();
    assert!(
        md_text.contains(&format!("[[{}]]", target_card.id)),
        "{md_text}"
    );
    assert!(
        md_text.contains(&format!("fvoci-user://{bob_id})")),
        "{md_text}"
    );
    assert!(
        md_text.contains(&format!("![[{}#Plan]]", target_card.id)),
        "{md_text}"
    );

    let edited = format!("{md_text}\nAppended line.\n");
    check(
        ts,
        "PUT",
        &card_path,
        alice,
        edited.as_bytes(),
        StatusCode::NO_CONTENT,
    )
    .await;
    let reloaded: Card = ts
        .client
        .get(&format!("{TEST_WS}/cards/{}", rich_card.id))
        .await
        .ok_json();
    let body_json = serde_json::to_string(&reloaded.body).expect("body json");
    assert!(
        body_json.contains("\"type\":\"transclusion\""),
        "{body_json}"
    );
    assert!(body_json.contains("\"heading\":\"Plan\""), "{body_json}");
    assert!(body_json.contains("\"type\":\"mention\""), "{body_json}");
    assert!(body_json.contains(bob_id), "{body_json}");
    assert!(body_json.contains("\"type\":\"reference\""), "{body_json}");
    assert!(body_json.contains(&target_card.id), "{body_json}");
}

async fn verify_cross_container_rbac_and_proppatch(
    ts: &TestServer,
    dst_wiki_id: &str,
    base: &str,
    alice: &str,
    bob: &str,
) {
    let src_note = format!("{base}/SrcWiki/Source.md");
    check(
        ts,
        "PUT",
        &src_note,
        alice,
        b"Protected note.\n",
        StatusCode::CREATED,
    )
    .await;

    let dst_note = format!("{base}/DstWiki/Stolen.md");
    check_hdr(
        ts,
        "MOVE",
        &src_note,
        bob,
        &[("destination", &dst_note)],
        &[],
        StatusCode::FORBIDDEN,
    )
    .await;
    let dst_pages: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{dst_wiki_id}/pages"))
        .await
        .ok_json();
    assert!(
        dst_pages.is_empty(),
        "DstWiki must have zero mutation on 403 MOVE"
    );

    check(
        ts,
        "PROPPATCH",
        &src_note,
        bob,
        PROPPATCH_XML,
        StatusCode::FORBIDDEN,
    )
    .await;
    check(
        ts,
        "PROPPATCH",
        &format!("{base}/SrcWiki/Missing.md"),
        alice,
        PROPPATCH_XML,
        StatusCode::NOT_FOUND,
    )
    .await;
    check(
        ts,
        "PROPPATCH",
        &src_note,
        alice,
        PROPPATCH_XML,
        StatusCode::MULTI_STATUS,
    )
    .await;
}

async fn verify_cross_container_complex_block_guard(
    ts: &TestServer,
    src_wiki_id: &str,
    base: &str,
    alice: &str,
) {
    let src_note = format!("{base}/SrcWiki/Source.md");
    let dst_note = format!("{base}/DstWiki/Stolen.md");
    let src_pages: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{src_wiki_id}/pages"))
        .await
        .ok_json();
    let src_id = &src_pages[0].id;
    let synced: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/synced-blocks"),
            &json!({
                "sourceContainerId": src_wiki_id,
                "bodyJson": {"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "S"}]}]}
            }),
        )
        .await
        .value();
    let synced_id = synced["id"].as_str().expect("synced id");
    let page_now: Page = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{src_wiki_id}/pages/{src_id}"))
        .await
        .ok_json();
    ts.client
        .patch(
            &format!("{TEST_WS}/wikis/{src_wiki_id}/pages/{src_id}"),
            &json!({
                "readAt": page_now.updated_at,
                "body": {"type": "doc", "content": [{"type": "syncedBlock", "attrs": {"id": synced_id}}]}
            }),
        )
        .await
        .check_ok();
    check_hdr(
        ts,
        "MOVE",
        &src_note,
        alice,
        &[("destination", &dst_note)],
        &[],
        StatusCode::CONFLICT,
    )
    .await;
    check(ts, "GET", &src_note, alice, &[], StatusCode::OK).await;
}
