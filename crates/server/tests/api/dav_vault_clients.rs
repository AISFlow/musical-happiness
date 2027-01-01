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
use crate::dav_vault_helpers::{LOCK_XML, Mount, enc, parse_propfind_entries, private};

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
    let personal = Mount::new(&ts, &personal_tok);

    // 1) OPTIONS /dav/vault -> 200 OK with DAV: 1, 2 and Allow.
    let opts = personal.send("OPTIONS", "/dav/vault", &[]).await;
    assert_eq!(opts.status, StatusCode::OK);
    assert_eq!(opts.header("dav"), Some("1, 2"));
    let allow = opts.header("allow").expect("Allow header");
    assert!(allow.contains("PROPFIND") && allow.contains("LOCK") && allow.contains("UNLOCK"));

    // 2) PROPFIND Depth: infinity -> 403 Forbidden.
    let inf = personal.propfind("/dav/vault/personal/", "infinity").await;
    assert_eq!(inf.status, StatusCode::FORBIDDEN);

    // 3) PROPFIND /dav/vault/personal/ lists Personal Notes and ZERO trace of Diary!
    let pf = personal.propfind("/dav/vault/personal/", "1").await;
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
    personal
        .check("GET", &diary_dir, &[], StatusCode::NOT_FOUND)
        .await;
    personal
        .check("GET", &diary_file, &[], StatusCode::NOT_FOUND)
        .await;
    personal
        .check("DELETE", &diary_dir, &[], StatusCode::NOT_FOUND)
        .await;
    let put_diary = personal.send("PUT", &diary_file, b"sneaky").await;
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
    let ws = Mount::new(&ts, &ws_tok);
    assert_eq!(
        ws.propfind("/dav/vault/personal/", "0").await.status,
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
    let (dav, ro) = (Mount::new(&ts, &tok), Mount::new(&ts, &ro_tok));
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");

    let wiki = private(&ts, "wikis", "ClientWiki").await;
    let board = private(&ts, "boards", "ClientBoard").await;

    verify_finder_and_obsidian_flows(&ts, &wiki.id, &board.id, &base, dav).await;
    let (note_path, orig_id, orig_etag) =
        verify_atomic_save_preserves_id(&ts, &wiki.id, &base, dav).await;
    verify_preconditions_and_complex_block(
        &ts,
        &wiki.id,
        dav,
        ro,
        (&note_path, &orig_id, &orig_etag),
    )
    .await;
    verify_copy_move_and_trash(&ts, &wiki.id, &base, dav, &note_path).await;
    ts.teardown().await;
}

async fn verify_finder_and_obsidian_flows(
    ts: &TestServer,
    wiki_id: &str,
    board_id: &str,
    base: &str,
    dav: Mount<'_>,
) {
    // 1) Finder (.DS_Store, ._photo.jpg) + Obsidian (.obsidian/workspace.json) quarantined cleanly.
    dav.check(
        "PUT",
        &format!("{base}/.DS_Store"),
        b"\x00\x01DS",
        StatusCode::CREATED,
    )
    .await;
    dav.check(
        "PUT",
        &format!("{base}/ClientWiki/._photo.jpg"),
        b"appledouble",
        StatusCode::CREATED,
    )
    .await;
    dav.check(
        "MKCOL",
        &format!("{base}/.obsidian"),
        &[],
        StatusCode::CREATED,
    )
    .await;
    let obs_path = format!("{base}/.obsidian/workspace.json");
    dav.check("PUT", &obs_path, br#"{"main":{}}"#, StatusCode::CREATED)
        .await;
    let obs_get = dav.send("GET", &obs_path, &[]).await;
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
    dav.check("PUT", &finder_card, &[], StatusCode::CREATED)
        .await;
    let lock = dav.send("LOCK", &finder_card, LOCK_XML).await;
    assert_eq!(lock.status, StatusCode::OK, "LOCK FinderNote.md");
    let lock_tok = lock.header("lock-token").expect("Lock-Token").to_owned();
    dav.check("PUT", &finder_card, b"blocked", StatusCode::LOCKED)
        .await;
    let if_hdr = format!("({lock_tok})");
    dav.check_hdr(
        "PUT",
        &finder_card,
        &[("if", &if_hdr)],
        b"Final Finder body.\n",
        StatusCode::NO_CONTENT,
    )
    .await;
    dav.check_hdr(
        "UNLOCK",
        &finder_card,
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
    dav: Mount<'_>,
) -> (String, String, String) {
    // 3) Atomic save: PUT .Note.md.tmp -> MOVE onto existing Note.md preserves block id & clears temp.
    let note_path = format!("{base}/ClientWiki/Note.md");
    let r1 = dav.send("PUT", &note_path, b"Version one.\n").await;
    assert_eq!(r1.status, StatusCode::CREATED, "initial Note.md PUT");
    let orig_etag = r1.header("etag").expect("etag").to_owned();
    let pages1: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{wiki_id}/pages"))
        .await
        .ok_json();
    let orig_id = pages1[0].id.clone();

    let tmp_path = format!("{base}/ClientWiki/.Note.md.tmp");
    dav.check("PUT", &tmp_path, b"Atomic v2 body.\n", StatusCode::CREATED)
        .await;
    dav.check_hdr(
        "MOVE",
        &tmp_path,
        &[("destination", &note_path), ("overwrite", "T")],
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
    dav.check("GET", &tmp_path, &[], StatusCode::NOT_FOUND)
        .await;
    let after_atomic = dav.send("GET", &note_path, &[]).await;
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
    dav: Mount<'_>,
    ro: Mount<'_>,
    (note_path, orig_id, orig_etag): (&str, &str, &str),
) {
    // 4) Stale If-Match -> 412; Read-only token -> 200 on read, 403 on write.
    dav.check_hdr(
        "PUT",
        note_path,
        &[("if-match", orig_etag)],
        b"stale overwrite",
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    ro.check("GET", note_path, &[], StatusCode::OK).await;
    ro.check("PUT", note_path, b"ro", StatusCode::FORBIDDEN)
        .await;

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
    dav.check("PUT", note_path, b"wipe rich", StatusCode::CONFLICT)
        .await;
}

async fn verify_copy_move_and_trash(
    ts: &TestServer,
    wiki_id: &str,
    base: &str,
    dav: Mount<'_>,
    note_path: &str,
) {
    // 6) COPY + MOVE rename + DELETE -> FVOCI Trash.
    let copy_path = format!("{base}/ClientWiki/Copied.md");
    dav.check_hdr(
        "COPY",
        note_path,
        &[("destination", &copy_path)],
        &[],
        StatusCode::CREATED,
    )
    .await;
    let renamed_path = format!("{base}/ClientWiki/Renamed.md");
    dav.check_hdr(
        "MOVE",
        &copy_path,
        &[("destination", &renamed_path)],
        &[],
        StatusCode::CREATED,
    )
    .await;
    let pf = dav.propfind(&format!("{base}/ClientWiki/"), "1").await;
    assert!(
        parse_propfind_entries(&pf.text())
            .iter()
            .any(|e| e.href.rsplit('/').next() == Some("Renamed.md")),
        "Renamed.md listed in ClientWiki PROPFIND"
    );
    dav.check("DELETE", &renamed_path, &[], StatusCode::NO_CONTENT)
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
