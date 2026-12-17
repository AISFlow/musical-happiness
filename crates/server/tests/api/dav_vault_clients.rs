//! Negative isolation and real-client protocol tests for `/dav/vault/**`:
//! - 5-layer Diary isolation (`0%` in `PROPFIND`, `404` on direct access)
//! - `/dav/vault` `OPTIONS` (`DAV: 1, 2`), `PROPFIND Depth: infinity -> 403`, token scoping
//! - macOS Finder (`.DS_Store`, `._*`, `0`-byte `PUT` -> `LOCK` -> `PUT` -> `UNLOCK`)
//! - Obsidian (`.obsidian/workspace.json`), atomic save (`PUT .draft.md.tmp` -> `MOVE`)
//! - Stale `If-Match -> 412`, lock conflict `-> 423`, complex-block `409`, read-only `403`,
//!   `MOVE`/`COPY`, and `DELETE -> FVOCI Trash`.

use fvoci_model::{Container, DeletedPage, OrgKind, Page, PageNode, UserWorkspace};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{check, check_hdr, enc, parse_propfind_entries, propfind, send};

const LOCK_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<D:lockinfo xmlns:D="DAV:">
  <D:lockscope><D:exclusive/></D:lockscope>
  <D:locktype><D:write/></D:locktype>
  <D:owner><D:href>mailto:tester@fvoci.test</D:href></D:owner>
</D:lockinfo>"#;

async fn setup_personal_diary_and_wiki(ts: &TestServer) -> String {
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let own = workspaces
        .into_iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("personal workspace");
    let own_ws = format!("/w/{}", own.id);
    let diary_resp = ts
        .client
        .post(
            &format!("{own_ws}/diaries"),
            &json!({"title": "Secret Diary"}),
        )
        .await;
    diary_resp.check_created();
    let diary_id = diary_resp.value()["id"]
        .as_str()
        .expect("diary id")
        .to_owned();
    ts.client
        .post(
            &format!("{own_ws}/diaries/{diary_id}/entries"),
            &json!({"date": "2026-01-15", "place": "Home"}),
        )
        .await
        .check_created();
    let _: Container = ts
        .client
        .post(
            &format!("{own_ws}/wikis"),
            &json!({"title": "Personal Notes", "visibility": "private"}),
        )
        .await
        .created_json();
    diary_id
}

#[tokio::test]
async fn vault_diary_five_layer_isolation_and_discovery() {
    let ts = Setup::native().start().await.init_basic().await;
    let diary_id = setup_personal_diary_and_wiki(&ts).await;
    let personal_tok = issue_dav_token(&ts.client, json!({"name": "Personal Vault"}))
        .await
        .token;

    // 1) OPTIONS /dav/vault -> 200 OK with DAV: 1, 2 and Allow.
    let opts = send(&ts, "OPTIONS", "/dav/vault", &personal_tok, &[]).await;
    assert_eq!(opts.status, StatusCode::OK);
    assert_eq!(opts.header("dav"), Some("1, 2"));
    let allow = opts.header("allow").expect("Allow header");
    assert!(allow.contains("PROPFIND") && allow.contains("LOCK") && allow.contains("UNLOCK"));

    // 2) PROPFIND Depth: infinity -> 403 Forbidden.
    let inf = propfind(&ts, "/dav/vault/personal/", &personal_tok, "infinity").await;
    assert_eq!(inf.status, StatusCode::FORBIDDEN);

    // 3) PROPFIND /dav/vault/personal/ lists Personal Notes and ZERO trace of Diary!
    let pf = propfind(&ts, "/dav/vault/personal/", &personal_tok, "1").await;
    assert_eq!(pf.status, StatusCode::MULTI_STATUS);
    let body = pf.text();
    assert!(
        body.contains(&enc("Personal Notes")),
        "wiki visible: {body}"
    );
    assert!(!body.contains("Secret"), "diary title leaked: {body}");
    assert!(!body.contains(&diary_id), "diary id leaked: {body}");

    // 4) Direct GET / PUT / DELETE guessing the Diary folder or entry -> 404 / 409.
    let diary_dir = format!("/dav/vault/personal/{}/", enc("Secret Diary"));
    let diary_file = format!("/dav/vault/personal/{}/2026-01-15.md", enc("Secret Diary"));
    check(
        &ts,
        "GET",
        &diary_dir,
        &personal_tok,
        &[],
        StatusCode::NOT_FOUND,
    )
    .await;
    check(
        &ts,
        "GET",
        &diary_file,
        &personal_tok,
        &[],
        StatusCode::NOT_FOUND,
    )
    .await;
    check(
        &ts,
        "DELETE",
        &diary_dir,
        &personal_tok,
        &[],
        StatusCode::NOT_FOUND,
    )
    .await;
    let put_diary = send(&ts, "PUT", &diary_file, &personal_tok, b"sneaky").await;
    assert!(
        matches!(
            put_diary.status,
            StatusCode::NOT_FOUND | StatusCode::CONFLICT
        ),
        "PUT into Diary must fail, got {}",
        put_diary.status
    );

    // 5) Shared-workspace pinned token cannot open /dav/vault/personal/ (403).
    let ws_tok = issue_dav_token(
        &ts.client,
        json!({"name": "Pinned WS", "workspaceId": TEST_WORKSPACE_ID}),
    )
    .await
    .token;
    assert_eq!(
        propfind(&ts, "/dav/vault/personal/", &ws_tok, "0")
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    ts.teardown().await;
}

#[tokio::test]
async fn vault_real_clients_finder_obsidian_atomic_save_locks_and_trash() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Client Flows", "workspaceId": TEST_WORKSPACE_ID}),
    )
    .await
    .token;
    let ro_tok = issue_dav_token(
        &ts.client,
        json!({"name": "RO Vault", "workspaceId": TEST_WORKSPACE_ID, "access": "read_only"}),
    )
    .await
    .token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");

    let wiki: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "ClientWiki", "visibility": "private"}),
        )
        .await
        .created_json();
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"title": "ClientBoard", "visibility": "private"}),
        )
        .await
        .created_json();

    verify_finder_and_obsidian_flows(&ts, &wiki.id, &board.id, &base, &tok).await;
    let (note_path, orig_id, orig_etag) =
        verify_atomic_save_preserves_id(&ts, &wiki.id, &base, &tok).await;
    verify_preconditions_and_complex_block(
        &ts,
        &wiki.id,
        &tok,
        &ro_tok,
        (&note_path, &orig_id, &orig_etag),
    )
    .await;
    verify_copy_move_and_trash(&ts, &wiki.id, &base, &tok, &note_path).await;
    ts.teardown().await;
}

async fn verify_finder_and_obsidian_flows(
    ts: &TestServer,
    wiki_id: &str,
    board_id: &str,
    base: &str,
    tok: &str,
) {
    // 1) Finder (.DS_Store, ._photo.jpg) + Obsidian (.obsidian/workspace.json) quarantined cleanly.
    check(
        ts,
        "PUT",
        &format!("{base}/.DS_Store"),
        tok,
        b"\x00\x01DS",
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "PUT",
        &format!("{base}/ClientWiki/._photo.jpg"),
        tok,
        b"appledouble",
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "MKCOL",
        &format!("{base}/.obsidian"),
        tok,
        &[],
        StatusCode::CREATED,
    )
    .await;
    let obs_path = format!("{base}/.obsidian/workspace.json");
    check(
        ts,
        "PUT",
        &obs_path,
        tok,
        br#"{"main":{}}"#,
        StatusCode::CREATED,
    )
    .await;
    let obs_get = send(ts, "GET", &obs_path, tok, &[]).await;
    assert_eq!(obs_get.status, StatusCode::OK, "read quarantined obsidian");
    assert_eq!(obs_get.body, br#"{"main":{}}"#, "quarantined body match");
    let pages: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{wiki_id}/pages"))
        .await
        .ok_json();
    assert!(
        pages.is_empty(),
        "metadata files must never create wiki pages"
    );

    // 2) Finder 0-byte PUT -> LOCK -> PUT (with If token) -> UNLOCK on Board (no duplicate cards!).
    let finder_card = format!("{base}/ClientBoard/FinderNote.md");
    check(ts, "PUT", &finder_card, tok, &[], StatusCode::CREATED).await;
    let lock = send(ts, "LOCK", &finder_card, tok, LOCK_XML).await;
    assert_eq!(lock.status, StatusCode::OK, "LOCK FinderNote.md");
    let lock_tok = lock.header("lock-token").expect("Lock-Token").to_owned();
    check(ts, "PUT", &finder_card, tok, b"blocked", StatusCode::LOCKED).await;
    let if_hdr = format!("({lock_tok})");
    check_hdr(
        ts,
        "PUT",
        &finder_card,
        tok,
        &[("if", &if_hdr)],
        b"Final Finder body.\n",
        StatusCode::NO_CONTENT,
    )
    .await;
    check_hdr(
        ts,
        "UNLOCK",
        &finder_card,
        tok,
        &[("lock-token", &lock_tok)],
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
    let cards: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/boards/{board_id}/cards"))
        .await
        .ok_json();
    assert_eq!(
        cards.len(),
        1,
        "Finder 0-byte PUT -> LOCK -> PUT must create 1 card"
    );
}

async fn verify_atomic_save_preserves_id(
    ts: &TestServer,
    wiki_id: &str,
    base: &str,
    tok: &str,
) -> (String, String, String) {
    // 3) Atomic save: PUT .Note.md.tmp -> MOVE onto existing Note.md preserves block id & clears temp.
    let note_path = format!("{base}/ClientWiki/Note.md");
    let r1 = send(ts, "PUT", &note_path, tok, b"Version one.\n").await;
    assert_eq!(r1.status, StatusCode::CREATED, "initial Note.md PUT");
    let orig_etag = r1.header("etag").expect("etag").to_owned();
    let pages1: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{wiki_id}/pages"))
        .await
        .ok_json();
    let orig_id = pages1[0].id.clone();

    let tmp_path = format!("{base}/ClientWiki/.Note.md.tmp");
    check(
        ts,
        "PUT",
        &tmp_path,
        tok,
        b"Atomic v2 body.\n",
        StatusCode::CREATED,
    )
    .await;
    check_hdr(
        ts,
        "MOVE",
        &tmp_path,
        tok,
        &[("destination", &note_path), ("overwrite", "T")],
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
    check(ts, "GET", &tmp_path, tok, &[], StatusCode::NOT_FOUND).await;
    let after_atomic = send(ts, "GET", &note_path, tok, &[]).await;
    assert!(
        after_atomic.text().contains(&orig_id),
        "atomic MOVE must preserve block id"
    );
    assert!(
        after_atomic.text().contains("Atomic v2 body."),
        "atomic MOVE updated body"
    );
    (note_path, orig_id, orig_etag)
}

async fn verify_preconditions_and_complex_block(
    ts: &TestServer,
    wiki_id: &str,
    tok: &str,
    ro_tok: &str,
    (note_path, orig_id, orig_etag): (&str, &str, &str),
) {
    // 4) Stale If-Match -> 412; Read-only token -> 200 on read, 403 on write.
    check_hdr(
        ts,
        "PUT",
        note_path,
        tok,
        &[("if-match", orig_etag)],
        b"stale overwrite",
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    check(ts, "GET", note_path, ro_tok, &[], StatusCode::OK).await;
    check(ts, "PUT", note_path, ro_tok, b"ro", StatusCode::FORBIDDEN).await;

    // 5) Complex-block protection: syncedBlock node -> PUT returns 409 Conflict.
    let synced: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/synced-blocks"),
            &json!({
                "sourceContainerId": wiki_id,
                "bodyJson": {"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Shared"}]}]}
            }),
        )
        .await
        .value();
    let synced_id = synced["id"].as_str().expect("synced block id");
    let page_now: Page = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{wiki_id}/pages/{orig_id}"))
        .await
        .ok_json();
    ts.client
        .patch(
            &format!("{TEST_WS}/wikis/{wiki_id}/pages/{orig_id}"),
            &json!({
                "readAt": page_now.updated_at,
                "body": {"type": "doc", "content": [{"type": "syncedBlock", "attrs": {"id": synced_id}}]}
            }),
        )
        .await
        .check_ok();
    check(
        ts,
        "PUT",
        note_path,
        tok,
        b"wipe rich",
        StatusCode::CONFLICT,
    )
    .await;
}

async fn verify_copy_move_and_trash(
    ts: &TestServer,
    wiki_id: &str,
    base: &str,
    tok: &str,
    note_path: &str,
) {
    // 6) COPY + MOVE rename + DELETE -> FVOCI Trash.
    let copy_path = format!("{base}/ClientWiki/Copied.md");
    check_hdr(
        ts,
        "COPY",
        note_path,
        tok,
        &[("destination", &copy_path)],
        &[],
        StatusCode::CREATED,
    )
    .await;
    let renamed_path = format!("{base}/ClientWiki/Renamed.md");
    check_hdr(
        ts,
        "MOVE",
        &copy_path,
        tok,
        &[("destination", &renamed_path)],
        &[],
        StatusCode::CREATED,
    )
    .await;
    let pf = propfind(ts, &format!("{base}/ClientWiki/"), tok, "1").await;
    assert!(
        parse_propfind_entries(&pf.text())
            .iter()
            .any(|e| e.href.rsplit('/').next() == Some("Renamed.md")),
        "Renamed.md listed in ClientWiki PROPFIND"
    );
    check(
        ts,
        "DELETE",
        &renamed_path,
        tok,
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
    let trash: Vec<DeletedPage> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{wiki_id}/trash/pages"))
        .await
        .ok_json();
    assert!(
        trash.iter().any(|p| p.title == "Renamed"),
        "DELETE must move item into FVOCI Trash"
    );
}
