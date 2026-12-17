//! R2 hardening regression tests (part 2) for `/dav/vault/**`:
//! - Literal plain text `[[Existing]]` survives GET -> PUT round-trip while real links &
//!   newly typed `[[Existing]]` work cleanly
//! - Truncated YAML front matter (`413`) and Wiki `Select`/`Url`/`publish`/`cssclasses` +
//!   colliding `id` custom property preservation on round-trip
//! - Trip filename `2026-12-18-Day-1.md` date & title inference without front matter
//! - Cross-container `MOVE` with children (`409`), cross-container `COPY`/`MOVE` with
//!   attachments (`409`), destination title preservation on `COPY`, Board sub-card rename
//!   `MOVE`, and atomic Wiki reparent+rename+overwrite.

use fvoci_model::{Card, Container, Page, PageNode, TripSnapshot};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{check, check_hdr, enc, send};

#[tokio::test]
async fn dav_vault_r2_wikilinks_frontmatter_trip_date_and_transfer_integrity() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "R2Part2", "workspaceId": TEST_WORKSPACE_ID}),
    )
    .await
    .token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");

    verify_literal_wikilink_and_frontmatter_preservation(&ts, &base, &tok).await;
    verify_trip_date_inference(&ts, &base, &tok).await;
    verify_board_subcard_rename_and_copy(&ts, &base, &tok).await;
    let (src_wiki_id, dst_wiki_id) = verify_cross_container_guards(&ts, &base, &tok).await;
    verify_cross_copy_title(&ts, &dst_wiki_id, &base, &tok).await;
    verify_atomic_wiki_move(&ts, &src_wiki_id, &base, &tok).await;
    ts.teardown().await;
}

async fn verify_literal_wikilink_and_frontmatter_preservation(
    ts: &TestServer,
    base: &str,
    tok: &str,
) {
    let wiki: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "FidelityWiki", "visibility": "private"}),
        )
        .await
        .created_json();
    let existing: Page = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis/{}/pages", wiki.id),
            &json!({"title": "Existing"}),
        )
        .await
        .created_json();
    let plain: Page = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis/{}/pages", wiki.id),
            &json!({"title": "Plain"}),
        )
        .await
        .created_json();
    // Seed Plain with literal text `[[Existing]]` AND a real reference to Existing + typed props.
    ts.client
        .patch(
            &format!("{TEST_WS}/wikis/{}/pages/{}", wiki.id, plain.id),
            &json!({
                "readAt": plain.updated_at,
                "body": {"type": "doc", "content": [
                    {"type": "paragraph", "content": [
                        {"type": "text", "text": "Literal [[Existing]] and real "},
                        {"type": "reference", "attrs": {"id": existing.id}}
                    ]}
                ]}
            }),
        )
        .await
        .check_ok();
    ts.client
        .put(
            &format!("{TEST_WS}/wikis/{}/pages/{}/properties", wiki.id, plain.id),
            &json!({
                "aliases": ["P"],
                "tags": ["r2"],
                "properties": [
                    {"key": "status", "type": "select", "value": "Open"},
                    {"key": "endpoint", "type": "url", "value": "https://example.test/a:"},
                    {"key": "publish", "type": "checkbox", "value": true},
                    {"key": "cssclasses", "type": "text", "value": "wide"},
                    {"key": "id", "type": "text", "value": "user-id-prop"}
                ]
            }),
        )
        .await
        .check_ok();

    assert_plain_roundtrip_and_properties(ts, &wiki.id, &plain.id, base, tok).await;
}

async fn assert_plain_roundtrip_and_properties(
    ts: &TestServer,
    wiki_id: &str,
    plain_id: &str,
    base: &str,
    tok: &str,
) {
    let plain_path = format!("{base}/FidelityWiki/Plain.md");
    let got = send(ts, "GET", &plain_path, tok, &[]).await;
    assert_eq!(got.status, StatusCode::OK, "GET Plain.md");
    let md = got.text();
    assert!(md.contains(r"\[\[Existing\]\]"), "literal escaped: {md}");
    assert!(md.contains("[[Existing]]"), "real link emitted: {md}");

    // Round-trip PUT with a small body append must keep literal text plain & preserve all props.
    let edited = format!("{md}\nExtra line.\n");
    check(
        ts,
        "PUT",
        &plain_path,
        tok,
        edited.as_bytes(),
        StatusCode::NO_CONTENT,
    )
    .await;
    let reloaded: Page = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{wiki_id}/pages/{plain_id}"))
        .await
        .ok_json();
    let body_json = serde_json::to_string(&reloaded.body).expect("body json");
    assert_eq!(
        body_json.matches("\"type\":\"reference\"").count(),
        1,
        "literal [[Existing]] must NOT turn into a second reference: {body_json}"
    );
    assert!(body_json.contains("Literal [[Existing]]"), "{body_json}");

    let props: Value = ts
        .client
        .get(&format!(
            "{TEST_WS}/wikis/{wiki_id}/pages/{plain_id}/properties"
        ))
        .await
        .ok_json();
    let arr = props["properties"].as_array().expect("properties array");
    let find_prop = |k: &str| arr.iter().find(|p| p["key"] == k).expect(k);
    assert_eq!(find_prop("status")["type"], "select", "Select kind kept");
    assert_eq!(find_prop("endpoint")["type"], "url", "Url kind kept");
    assert_eq!(find_prop("publish")["value"], true, "publish prop kept");
    assert_eq!(find_prop("cssclasses")["value"], "wide", "cssclasses kept");
    assert_eq!(
        find_prop("id")["value"],
        "user-id-prop",
        "colliding user id prop kept"
    );

    // Oversized truncated front matter (> 64 KiB) returns 413 Payload Too Large.
    let huge = format!(
        "---\ntitle: \"Big\"\np: \"{}\"\n---\nBody\n",
        "z".repeat(70 * 1024)
    );
    check(
        ts,
        "PUT",
        &format!("{base}/FidelityWiki/Huge.md"),
        tok,
        huge.as_bytes(),
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
}

async fn verify_trip_date_inference(ts: &TestServer, base: &str, tok: &str) {
    let trip: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/trips"),
            &json!({"title": "DateTrip", "visibility": "private"}),
        )
        .await
        .created_json();
    check(
        ts,
        "PUT",
        &format!("{base}/DateTrip/2026-12-18-Day-1.md"),
        tok,
        b"Shinkansen.\n",
        StatusCode::CREATED,
    )
    .await;
    let snap: TripSnapshot = ts
        .client
        .get(&format!("{TEST_WS}/trips/{}", trip.id))
        .await
        .ok_json();
    let note = snap
        .notes
        .iter()
        .find(|n| n.title == "Day-1")
        .expect("Day-1 trip note");
    assert_eq!(
        note.day_date.as_deref(),
        Some("2026-12-18"),
        "date inferred"
    );
}

async fn verify_board_subcard_rename_and_copy(ts: &TestServer, base: &str, tok: &str) {
    // Board sub-card rename MOVE succeeds while preserving parentId + COPY keeps destination title.
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "SubBoard", "visibility": "private"}),
        )
        .await
        .created_json();
    let parent: Card = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "ParentCard"}),
        )
        .await
        .created_json();
    let sub: Card = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/cards", board.id),
            &json!({"title": "OldSub", "parentId": parent.id}),
        )
        .await
        .created_json();
    let sub_num = sub.number.expect("sub number");
    let sub_src = format!("{base}/SubBoard/{sub_num}-OldSub.md");
    let sub_dst = format!("{base}/SubBoard/{sub_num}-NewSub.md");
    check_hdr(
        ts,
        "MOVE",
        &sub_src,
        tok,
        &[("destination", &sub_dst)],
        &[],
        StatusCode::CREATED,
    )
    .await;
    let reloaded_sub: Card = ts
        .client
        .get(&format!("{TEST_WS}/cards/{}", sub.id))
        .await
        .ok_json();
    assert_eq!(reloaded_sub.title, "NewSub", "sub-card renamed");
    assert_eq!(reloaded_sub.parent_id, parent.id, "sub-card parent kept");

    // Same-container Board COPY onto existing card keeps destination's title.
    let parent_num = parent.number.expect("parent number");
    let parent_path = format!("{base}/SubBoard/{parent_num}-ParentCard.md");
    check_hdr(
        ts,
        "COPY",
        &parent_path,
        tok,
        &[("destination", &sub_dst), ("overwrite", "T")],
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
    let after_copy: Card = ts
        .client
        .get(&format!("{TEST_WS}/cards/{}", sub.id))
        .await
        .ok_json();
    assert_eq!(
        after_copy.title, "NewSub",
        "COPY overwrite must preserve destination title instead of source frontmatter title"
    );

    // Cross-container MOVE of Board parent card with sub-card is refused (409).
    let board2: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "OtherBoard", "visibility": "private"}),
        )
        .await
        .created_json();
    let _ = board2;
    check_hdr(
        ts,
        "MOVE",
        &parent_path,
        tok,
        &[("destination", &format!("{base}/OtherBoard/MovedParent.md"))],
        &[],
        StatusCode::CONFLICT,
    )
    .await;
}

async fn verify_cross_container_guards(ts: &TestServer, base: &str, tok: &str) -> (String, String) {
    let src_wiki: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "MoveSrc", "visibility": "private"}),
        )
        .await
        .created_json();
    let dst_wiki: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "MoveDst", "visibility": "private"}),
        )
        .await
        .created_json();

    // 1) Cross-container MOVE of Wiki page with child subpage -> 409 Conflict.
    check(
        ts,
        "MKCOL",
        &format!("{base}/MoveSrc/Parent"),
        tok,
        &[],
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "PUT",
        &format!("{base}/MoveSrc/Parent/Child.md"),
        tok,
        b"child\n",
        StatusCode::CREATED,
    )
    .await;
    check_hdr(
        ts,
        "MOVE",
        &format!("{base}/MoveSrc/Parent.md"),
        tok,
        &[("destination", &format!("{base}/MoveDst/Parent.md"))],
        &[],
        StatusCode::CONFLICT,
    )
    .await;

    // 2) Cross-container COPY/MOVE of note with attachment -> 409 Conflict.
    check(
        ts,
        "PUT",
        &format!("{base}/MoveSrc/attachments/pic.png"),
        tok,
        b"png-bytes",
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "PUT",
        &format!("{base}/MoveSrc/WithPic.md"),
        tok,
        b"![p](attachments/pic.png)\n",
        StatusCode::CREATED,
    )
    .await;
    for method in ["COPY", "MOVE"] {
        check_hdr(
            ts,
            method,
            &format!("{base}/MoveSrc/WithPic.md"),
            tok,
            &[("destination", &format!("{base}/MoveDst/WithPic.md"))],
            &[],
            StatusCode::CONFLICT,
        )
        .await;
    }
    (src_wiki.id, dst_wiki.id)
}

async fn verify_cross_copy_title(ts: &TestServer, dst_wiki_id: &str, base: &str, tok: &str) {
    // 3) Cross-container COPY derives new note's title from destination filename.
    check(
        ts,
        "PUT",
        &format!("{base}/MoveSrc/SourceNote.md"),
        tok,
        b"---\ntitle: \"SourceNote\"\n---\nBody.\n",
        StatusCode::CREATED,
    )
    .await;
    check_hdr(
        ts,
        "COPY",
        &format!("{base}/MoveSrc/SourceNote.md"),
        tok,
        &[(
            "destination",
            &format!("{base}/MoveDst/{}", enc("Renamed Copy.md")),
        )],
        &[],
        StatusCode::CREATED,
    )
    .await;
    let dst_pages: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{dst_wiki_id}/pages"))
        .await
        .ok_json();
    assert!(
        dst_pages.iter().any(|p| p.title == "Renamed Copy"),
        "cross-container COPY must derive destination title: {dst_pages:?}"
    );
}

async fn verify_atomic_wiki_move(ts: &TestServer, src_wiki_id: &str, base: &str, tok: &str) {
    // 4) Same-container atomic Wiki reparent + rename + overwrite trash in one tx.
    check(
        ts,
        "MKCOL",
        &format!("{base}/MoveSrc/TargetDir"),
        tok,
        &[],
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "PUT",
        &format!("{base}/MoveSrc/TargetDir/Victim.md"),
        tok,
        b"old victim\n",
        StatusCode::CREATED,
    )
    .await;
    check_hdr(
        ts,
        "MOVE",
        &format!("{base}/MoveSrc/SourceNote.md"),
        tok,
        &[
            (
                "destination",
                &format!("{base}/MoveSrc/TargetDir/Victim.md"),
            ),
            ("overwrite", "T"),
        ],
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
    let src_pages: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{src_wiki_id}/pages"))
        .await
        .ok_json();
    let target_dir = src_pages
        .iter()
        .find(|p| p.title == "TargetDir")
        .expect("TargetDir");
    let moved = src_pages
        .iter()
        .find(|p| p.title == "Victim" && p.parent_id == target_dir.id)
        .expect("moved page under TargetDir with title Victim");
    assert_eq!(
        src_pages.iter().filter(|p| p.title == "SourceNote").count(),
        0,
        "original SourceNote title must no longer exist after atomic MOVE"
    );
    let moved_page: Page = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{src_wiki_id}/pages/{}", moved.id))
        .await
        .ok_json();
    assert!(
        serde_json::to_string(&moved_page.body)
            .expect("json")
            .contains("Body."),
        "moved page kept source body"
    );
}
