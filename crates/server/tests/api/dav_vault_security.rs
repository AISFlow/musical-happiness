//! Security regression tests for `/dav/vault/**`:
//! 1. Principal-private scratch isolation, container scratch RBAC, CSP sandbox &
//!    `application/octet-stream` + `Content-Disposition: attachment`, Diary scratch 404.
//! 2. `LOCK` RBAC (Viewer 403, missing/Diary 404, shared workspace root 403, collection
//!    lockroot trailing `/`) and exclusive lock owner verification (User B cannot bypass
//!    User A's lock using User A's `PROPFIND` lock token -> `423`).
//! 3. `DELETE attachments/<file>` returns `409` when referenced by a Trashed note or
//!    kept version history (`in_block = false`), and `204` only when truly unreferenced.

use fvoci_model::{Container, OrgKind, Page, PageNode, UserWorkspace};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{check, check_hdr, enc, propfind, send, send_hdr};

const LOCK_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<D:lockinfo xmlns:D="DAV:">
  <D:lockscope><D:exclusive/></D:lockscope>
  <D:locktype><D:write/></D:locktype>
  <D:owner><D:href>mailto:alice@fvoci.test</D:href></D:owner>
</D:lockinfo>"#;

const PROPPATCH_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<D:propertyupdate xmlns:D="DAV:">
  <D:set><D:prop><Z:custom xmlns:Z="http://example.test/ns">v</Z:custom></D:prop></D:set>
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

async fn create_private_wiki(ts: &TestServer, title: &str) -> Container {
    ts.client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": title, "visibility": "private"}),
        )
        .await
        .created_json()
}

fn extract_first_lock_token_uri(xml: &str) -> String {
    let start = xml.find("urn:uuid:").expect("urn:uuid: in PROPFIND XML");
    let rest = &xml[start..];
    let end = rest.find('<').expect("closing tag after locktoken");
    rest[..end].to_owned()
}

#[tokio::test]
async fn dav_vault_scratch_privacy_rbac_csp_and_diary_isolation() {
    let ts = Setup::native().start().await.init_basic().await;
    let bob_id = user_id_of(&ts.client2).await;
    let shared = create_private_wiki(&ts, "SharedWiki").await;
    let readonly = create_private_wiki(&ts, "ViewerWiki").await;
    set_member_role(&ts, &shared.id, &bob_id, "editor").await;
    set_member_role(&ts, &readonly.id, &bob_id, "viewer").await;

    let pinned = json!({"name": "Vault", "workspaceId": TEST_WORKSPACE_ID});
    let alice = issue_dav_token(&ts.client, pinned.clone()).await.token;
    let bob = issue_dav_token(&ts.client2, pinned).await.token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");

    verify_scratch_csp_and_isolation(&ts, &base, &alice, &bob).await;
    verify_viewer_scratch_and_empty_dir_rbac(&ts, &base, &alice, &bob).await;
    verify_diary_scratch_404(&ts).await;
    ts.teardown().await;
}

async fn verify_scratch_csp_and_isolation(ts: &TestServer, base: &str, alice: &str, bob: &str) {
    let tmp = format!("{base}/SharedWiki/.secret.md.tmp");
    let put_tmp = send_hdr(
        ts,
        "PUT",
        &tmp,
        alice,
        &[("content-type", "text/html; charset=utf-8")],
        b"<script>alert(1)</script>",
    )
    .await;
    assert_eq!(put_tmp.status, StatusCode::CREATED, "scratch PUT creates");

    let get_tmp = send(ts, "GET", &tmp, alice, &[]).await;
    assert_eq!(get_tmp.status, StatusCode::OK, "owner GET scratch succeeds");
    assert_eq!(
        get_tmp.header("content-type"),
        Some("application/octet-stream"),
        "scratch must never echo client Content-Type"
    );
    assert!(
        get_tmp
            .header("content-disposition")
            .is_some_and(|v| v.starts_with("attachment")),
        "scratch must force attachment disposition: {:?}",
        get_tmp.header("content-disposition")
    );
    assert_eq!(
        get_tmp.header("content-security-policy"),
        Some("sandbox; frame-ancestors 'none'"),
        "scratch must emit CSP sandbox"
    );

    let note = format!("{base}/SharedWiki/Note.md");
    check(ts, "PUT", &note, alice, b"Hello\n", StatusCode::CREATED).await;
    let get_note = send(ts, "GET", &note, alice, &[]).await;
    assert_eq!(get_note.status, StatusCode::OK, "note GET succeeds");
    assert_eq!(
        get_note.header("content-type"),
        Some("text/markdown; charset=utf-8"),
        "note must keep text/markdown Content-Type"
    );
    assert_eq!(
        get_note.header("content-security-policy"),
        Some("sandbox; frame-ancestors 'none'"),
        "rendered notes must emit CSP sandbox"
    );

    check(ts, "GET", &tmp, bob, &[], StatusCode::NOT_FOUND).await;
    check(ts, "DELETE", &tmp, bob, &[], StatusCode::NOT_FOUND).await;
    let bob_pf = propfind(ts, &format!("{base}/SharedWiki/"), bob, "1").await;
    assert_eq!(
        bob_pf.status,
        StatusCode::MULTI_STATUS,
        "Bob PROPFIND succeeds"
    );
    assert!(
        !bob_pf.text().contains(".secret.md.tmp"),
        "User B must not list User A's scratch: {}",
        bob_pf.text()
    );
    check(ts, "PUT", &tmp, bob, b"bob-only", StatusCode::CREATED).await;
    assert_eq!(
        send(ts, "GET", &tmp, alice, &[]).await.body,
        b"<script>alert(1)</script>",
        "User A's scratch buffer must remain intact"
    );
}

async fn verify_viewer_scratch_and_empty_dir_rbac(
    ts: &TestServer,
    base: &str,
    alice: &str,
    bob: &str,
) {
    check(
        ts,
        "MKCOL",
        &format!("{base}/ViewerWiki/EmptyDir"),
        alice,
        &[],
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "PUT",
        &format!("{base}/ViewerWiki/.draft.tmp"),
        bob,
        b"nope",
        StatusCode::FORBIDDEN,
    )
    .await;
    check(
        ts,
        "MKCOL",
        &format!("{base}/ViewerWiki/.obsidian"),
        bob,
        &[],
        StatusCode::FORBIDDEN,
    )
    .await;
    check(
        ts,
        "DELETE",
        &format!("{base}/ViewerWiki/EmptyDir"),
        bob,
        &[],
        StatusCode::FORBIDDEN,
    )
    .await;
}

async fn verify_diary_scratch_404(ts: &TestServer) {
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let own = workspaces
        .into_iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("personal workspace");
    ts.client
        .post(
            &format!("/w/{}/diaries", own.id),
            &json!({"title": "Hidden Diary"}),
        )
        .await
        .check_created();
    let personal_tok = issue_dav_token(&ts.client, json!({"name": "Personal"}))
        .await
        .token;
    let diary_tmp = format!("/dav/vault/personal/{}/.entry.tmp", enc("Hidden Diary"));
    check(
        ts,
        "PUT",
        &diary_tmp,
        &personal_tok,
        b"x",
        StatusCode::NOT_FOUND,
    )
    .await;
    check(
        ts,
        "GET",
        &diary_tmp,
        &personal_tok,
        &[],
        StatusCode::NOT_FOUND,
    )
    .await;
    check(
        ts,
        "DELETE",
        &diary_tmp,
        &personal_tok,
        &[],
        StatusCode::NOT_FOUND,
    )
    .await;
    check(
        ts,
        "LOCK",
        &diary_tmp,
        &personal_tok,
        LOCK_XML,
        StatusCode::NOT_FOUND,
    )
    .await;
    check(
        ts,
        "PROPPATCH",
        &diary_tmp,
        &personal_tok,
        PROPPATCH_XML,
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(
        propfind(ts, &diary_tmp, &personal_tok, "0").await.status,
        StatusCode::NOT_FOUND,
        "Diary scratch PROPFIND must 404"
    );
}

#[tokio::test]
async fn dav_vault_lock_rbac_shared_root_and_exclusive_owner_check() {
    let ts = Setup::native().start().await.init_basic().await;
    let bob_id = user_id_of(&ts.client2).await;
    let shared = create_private_wiki(&ts, "LockWiki").await;
    let viewer_wiki = create_private_wiki(&ts, "RoLockWiki").await;
    set_member_role(&ts, &shared.id, &bob_id, "editor").await;
    set_member_role(&ts, &viewer_wiki.id, &bob_id, "viewer").await;

    let pinned = json!({"name": "Locks", "workspaceId": TEST_WORKSPACE_ID});
    let alice = issue_dav_token(&ts.client, pinned.clone()).await.token;
    let bob = issue_dav_token(&ts.client2, pinned).await.token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");

    // Shared workspace root LOCK -> 403; missing -> 404; Viewer -> 403.
    check(
        &ts,
        "LOCK",
        &format!("{base}/"),
        &alice,
        LOCK_XML,
        StatusCode::FORBIDDEN,
    )
    .await;
    check(
        &ts,
        "LOCK",
        &format!("{base}/NoSuchWiki/Note.md"),
        &alice,
        LOCK_XML,
        StatusCode::NOT_FOUND,
    )
    .await;
    check(
        &ts,
        "LOCK",
        &format!("{base}/RoLockWiki/Note.md"),
        &bob,
        LOCK_XML,
        StatusCode::FORBIDDEN,
    )
    .await;

    // Collection lock root emits trailing `/` in <D:lockroot><D:href>.
    let sub = format!("{base}/LockWiki/Sub");
    check(&ts, "MKCOL", &sub, &alice, &[], StatusCode::CREATED).await;
    let col_lock = send(&ts, "LOCK", &sub, &alice, LOCK_XML).await;
    assert_eq!(col_lock.status, StatusCode::OK);
    let col_xml = col_lock.text();
    assert!(
        col_xml.contains(&format!("<D:lockroot><D:href>{sub}/</D:href></D:lockroot>")),
        "collection lockroot must end with '/': {col_xml}"
    );
    let col_tok = col_lock.header("lock-token").expect("col token").to_owned();
    check_hdr(
        &ts,
        "UNLOCK",
        &sub,
        &alice,
        &[("lock-token", &col_tok)],
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;

    verify_exclusive_lock_owner_enforcement(&ts, &base, &alice, &bob).await;
    ts.teardown().await;
}

async fn verify_exclusive_lock_owner_enforcement(
    ts: &TestServer,
    base: &str,
    alice: &str,
    bob: &str,
) {
    let doc = format!("{base}/LockWiki/Doc.md");
    check(ts, "PUT", &doc, alice, b"v1\n", StatusCode::CREATED).await;
    let locked = send(ts, "LOCK", &doc, alice, LOCK_XML).await;
    assert_eq!(locked.status, StatusCode::OK, "Alice LOCK succeeds");

    let pf = propfind(ts, &doc, bob, "0").await;
    assert_eq!(pf.status, StatusCode::MULTI_STATUS, "Bob PROPFIND succeeds");
    let leaked_uri = extract_first_lock_token_uri(&pf.text());
    let if_stolen = format!("(<{leaked_uri}>)");
    let coded_stolen = format!("<{leaked_uri}>");

    check_hdr(
        ts,
        "PUT",
        &doc,
        bob,
        &[("if", &if_stolen)],
        b"hijacked\n",
        StatusCode::LOCKED,
    )
    .await;
    check_hdr(
        ts,
        "LOCK",
        &doc,
        bob,
        &[("if", &if_stolen)],
        &[],
        StatusCode::FORBIDDEN,
    )
    .await;
    check_hdr(
        ts,
        "UNLOCK",
        &doc,
        bob,
        &[("lock-token", &coded_stolen)],
        &[],
        StatusCode::FORBIDDEN,
    )
    .await;
    check_hdr(
        ts,
        "PUT",
        &doc,
        alice,
        &[("if", &if_stolen)],
        b"alice-v2\n",
        StatusCode::NO_CONTENT,
    )
    .await;
    check_hdr(
        ts,
        "UNLOCK",
        &doc,
        alice,
        &[("lock-token", &coded_stolen)],
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
}

#[tokio::test]
async fn dav_vault_attachment_delete_protects_trash_and_version_history() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "AttGuard", "workspaceId": TEST_WORKSPACE_ID}),
    )
    .await
    .token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");
    let wiki = create_private_wiki(&ts, "AttWiki").await;

    let trash_att = format!("{base}/AttWiki/attachments/trashed.png");
    let hist_att = format!("{base}/AttWiki/attachments/history.png");
    let free_att = format!("{base}/AttWiki/attachments/orphan.png");
    check(&ts, "PUT", &trash_att, &tok, b"png-t", StatusCode::CREATED).await;
    check(&ts, "PUT", &hist_att, &tok, b"png-h", StatusCode::CREATED).await;
    check(&ts, "PUT", &free_att, &tok, b"png-o", StatusCode::CREATED).await;

    // 1) Trash-only reference must return 409 Conflict.
    let trash_note = format!("{base}/AttWiki/TrashNote.md");
    check(
        &ts,
        "PUT",
        &trash_note,
        &tok,
        b"![t](attachments/trashed.png)\n",
        StatusCode::CREATED,
    )
    .await;
    check(
        &ts,
        "DELETE",
        &trash_note,
        &tok,
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
    check(&ts, "DELETE", &trash_att, &tok, &[], StatusCode::CONFLICT).await;

    // 2) Version-history-only reference (in_block = false) must return 409 Conflict.
    let hist_note = format!("{base}/AttWiki/HistNote.md");
    check(
        &ts,
        "PUT",
        &hist_note,
        &tok,
        b"![h](attachments/history.png)\n",
        StatusCode::CREATED,
    )
    .await;
    let pages: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{}/pages", wiki.id))
        .await
        .ok_json();
    let hist_page_id = &pages
        .iter()
        .find(|p| p.title == "HistNote")
        .expect("HistNote")
        .id;
    let page: Page = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{}/pages/{hist_page_id}", wiki.id))
        .await
        .ok_json();
    // Overwrite body without history.png (keeping v1 in body_versions).
    ts.client
        .patch(
            &format!("{TEST_WS}/wikis/{}/pages/{hist_page_id}", wiki.id),
            &json!({
                "readAt": page.updated_at,
                "body": {"type": "doc", "content": [
                    {"type": "paragraph", "content": [{"type": "text", "text": "Removed image"}]}
                ]}
            }),
        )
        .await
        .check_ok();
    check(&ts, "DELETE", &hist_att, &tok, &[], StatusCode::CONFLICT).await;

    // 3) Truly unreferenced attachment deletes cleanly (204) and then returns 404.
    check(&ts, "DELETE", &free_att, &tok, &[], StatusCode::NO_CONTENT).await;
    check(&ts, "GET", &free_att, &tok, &[], StatusCode::NOT_FOUND).await;
    ts.teardown().await;
}
