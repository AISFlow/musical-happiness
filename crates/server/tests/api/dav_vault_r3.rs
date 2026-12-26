//! R3 surgical regression tests for `/dav/vault/**`:
//! - Per-`user_id` `PUT` creation alias isolation & `If-None-Match: *` alias bypass
//! - Canonical `c:<container_id>` lock keys across colliding per-user projected folder names
//! - Same-parent `MOVE` sibling order preservation for Wiki pages and Course units
//! - Real title preservation when moving disambiguated / sanitized filenames under same leaf
//! - Container rename `400`/`412`, same-container overwrite child protection (`409`),
//!   `MKCOL` on existing `.md` (`405`), resource `Depth: 0` on `MOVE`/`COPY`, and standalone
//!   vault attachment create + overwrite pinning.
//! - Attachments: the pin against the collection of unreferenced files, what a failed or
//!   abandoned pin leaves behind, and a stored object its record does not describe.
//! - `MOVE` between containers ([`moves`]), locks at the edges ([`locks`]), the two names of
//!   a Wiki page ([`pages`]), and names that differ in case or are aliases ([`names`]).

mod locks;
mod moves;
mod names;
mod pages;

use fvoci_model::{Card, Container, FileRecord, Page, PageNode, UnitNode};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{
    Held, LOCK_XML, TableGate, check, check_hdr, enc, propfind, send, set_member_role,
    upload_via_rest_multipart, user_id_of,
};

async fn new_container(ts: &TestServer, kind: &str, title: &str) -> Container {
    let body = json!({"title": title, "visibility": "private"});
    ts.client
        .post(&format!("{TEST_WS}/{kind}"), &body)
        .await
        .created_json()
}

async fn new_page(ts: &TestServer, wiki_id: &str, title: &str) -> Page {
    ts.client
        .post(
            &format!("{TEST_WS}/wikis/{wiki_id}/pages"),
            &json!({"title": title}),
        )
        .await
        .created_json()
}

async fn mv(ts: &TestServer, src: &str, dst: &str, tok: &str, want: StatusCode) {
    check_hdr(ts, "MOVE", src, tok, &[("destination", dst)], &[], want).await;
}

#[tokio::test]
async fn dav_vault_r3_aliases_canonical_locks_order_titles_and_minors() {
    let ts = Setup::native().start().await.init_basic().await;
    let bob_id = user_id_of(&ts.client2).await;
    let pinned = json!({"name": "R3Suite", "workspaceId": TEST_WORKSPACE_ID});
    let alice = issue_dav_token(&ts.client, pinned.clone()).await.token;
    let bob = issue_dav_token(&ts.client2, pinned).await.token;
    let base = format!("/dav/vault/w/{TEST_WORKSPACE_ID}");

    verify_put_alias_isolation_and_if_none_match(&ts, &bob_id, &base, &alice, &bob).await;
    verify_canonical_lock_keys_across_colliding_names(&ts, &bob_id, &base, &alice, &bob).await;
    verify_wiki_same_parent_move_order(&ts, &base, &alice).await;
    verify_course_same_parent_move_order(&ts, &base, &alice).await;
    verify_move_preserves_real_title_under_same_leaf(&ts, &base, &alice).await;
    verify_rename_and_child_overwrite_guards(&ts, &base, &alice).await;
    verify_mkcol_depth_and_attachment_pin_flow(&ts, &base, &alice).await;
    ts.teardown().await;
}

async fn verify_put_alias_isolation_and_if_none_match(
    ts: &TestServer,
    bob_id: &str,
    base: &str,
    alice: &str,
    bob: &str,
) {
    let board = new_container(ts, "boards", "AliasBoard").await;
    set_member_role(ts, &board.id, bob_id, "editor").await;
    let u = format!("{base}/AliasBoard/Untitled.md");

    // User A PUT Untitled.md creates #1; User B PUT Untitled.md creates separate #2.
    check(ts, "PUT", &u, alice, b"alice-card-1\n", StatusCode::CREATED).await;
    check(ts, "PUT", &u, bob, b"bob-card-2\n", StatusCode::CREATED).await;
    // User A PUT Untitled.md with If-None-Match: * bypasses User A's alias -> creates #3.
    let star = [("if-none-match", "*")];
    check_hdr(
        ts,
        "PUT",
        &u,
        alice,
        &star,
        b"alice-card-3\n",
        StatusCode::CREATED,
    )
    .await;

    let cards: Vec<Card> = ts
        .client
        .get(&format!("{TEST_WS}/boards/{}/cards", board.id))
        .await
        .ok_json();
    assert_eq!(cards.len(), 3, "expected 3 distinct cards: {cards:?}");
    let mut bodies = Vec::with_capacity(cards.len());
    for c in &cards {
        let full: Card = ts
            .client
            .get(&format!("{TEST_WS}/cards/{}", c.id))
            .await
            .ok_json();
        bodies.push(serde_json::to_string(&full.body).expect("body"));
    }
    for needle in ["alice-card-1", "bob-card-2", "alice-card-3"] {
        assert!(
            bodies.iter().any(|b| b.contains(needle)),
            "missing {needle}: {bodies:?}"
        );
    }
    // Canonical path with If-None-Match: * still returns 412.
    let n1 = cards.iter().filter_map(|c| c.number).min().expect("num");
    let canonical = format!("{base}/AliasBoard/{n1}-Untitled.md");
    check_hdr(
        ts,
        "PUT",
        &canonical,
        alice,
        &star,
        b"nope\n",
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
}

async fn verify_canonical_lock_keys_across_colliding_names(
    ts: &TestServer,
    bob_id: &str,
    base: &str,
    alice: &str,
    bob: &str,
) {
    // Alice sees "Projects" (private) & "Projects (2)" (shared); Bob sees "Projects" (shared).
    let _private = new_container(ts, "wikis", "Projects").await;
    let shared = new_container(ts, "wikis", "Projects").await;
    set_member_role(ts, &shared.id, bob_id, "editor").await;

    let alice_priv = format!("{base}/Projects/Plan.md");
    let alice_shared = format!("{base}/{}/Plan.md", enc("Projects (2)"));
    let bob_shared = format!("{base}/Projects/Plan.md");
    check(
        ts,
        "PUT",
        &alice_priv,
        alice,
        b"priv\n",
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "PUT",
        &bob_shared,
        bob,
        b"shared-v1\n",
        StatusCode::CREATED,
    )
    .await;

    // Bob locks /Projects/Plan.md -> blocks Alice's /Projects (2)/Plan.md (423).
    let locked = send(ts, "LOCK", &bob_shared, bob, LOCK_XML).await;
    assert_eq!(locked.status, StatusCode::OK, "Bob LOCK");
    let token = locked.header("lock-token").expect("lock-token").to_owned();

    let pf = propfind(ts, &alice_shared, alice, "0").await;
    assert_eq!(pf.status, StatusCode::MULTI_STATUS, "Alice PROPFIND shared");
    let pf_xml = pf.text();
    let want_root = format!("<D:lockroot><D:href>{alice_shared}</D:href></D:lockroot>");
    assert!(pf_xml.contains(&want_root), "projected lockroot: {pf_xml}");
    assert!(!pf_xml.contains("c:"), "no internal key leak: {pf_xml}");

    let err = send(ts, "PUT", &alice_shared, alice, b"conflict\n").await;
    assert_eq!(err.status, StatusCode::LOCKED, "Alice PUT shared -> 423");
    assert!(err.text().contains(&alice_shared), "423 href projected");

    // Alice's private /Projects/Plan.md is unaffected and shows no active lock.
    check(
        ts,
        "PUT",
        &alice_priv,
        alice,
        b"priv-v2\n",
        StatusCode::NO_CONTENT,
    )
    .await;
    let pf_priv = propfind(ts, &alice_priv, alice, "0").await;
    assert!(
        !pf_priv.text().contains("<D:activelock>"),
        "private unlocked"
    );

    let tok_hdr = [("lock-token", token.as_str())];
    check_hdr(
        ts,
        "UNLOCK",
        &bob_shared,
        bob,
        &tok_hdr,
        &[],
        StatusCode::NO_CONTENT,
    )
    .await;
    check(
        ts,
        "PUT",
        &alice_shared,
        alice,
        b"shared-v2\n",
        StatusCode::NO_CONTENT,
    )
    .await;
}

async fn verify_wiki_same_parent_move_order(ts: &TestServer, base: &str, tok: &str) {
    let wiki = new_container(ts, "wikis", "OrderWiki").await;
    for title in ["First", "Second", "Third"] {
        let _ = new_page(ts, &wiki.id, title).await;
    }
    let src = format!("{base}/OrderWiki/First.md");
    let dst = format!("{base}/OrderWiki/{}", enc("First Renamed.md"));
    mv(ts, &src, &dst, tok, StatusCode::CREATED).await;
    let pages: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{}/pages", wiki.id))
        .await
        .ok_json();
    let titles: Vec<&str> = pages.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(
        titles,
        vec!["First Renamed", "Second", "Third"],
        "wiki order"
    );
}

async fn verify_course_same_parent_move_order(ts: &TestServer, base: &str, tok: &str) {
    let course = new_container(ts, "courses", "OrderCourse").await;
    let url = format!("{TEST_WS}/courses/{}/units", course.id);
    let ch: UnitNode = ts
        .client
        .post(&url, &json!({"kind": "chapter", "title": "Module 1"}))
        .await
        .created_json();
    for title in ["Intro", "Lesson 1", "Lesson 2"] {
        let body = json!({"kind": "unit", "title": title, "parentId": ch.id});
        let _: Value = ts.client.post(&url, &body).await.created_json();
    }
    let m1 = enc("Module 1");
    let src = format!("{base}/OrderCourse/{m1}/Intro.md");
    let dst = format!("{base}/OrderCourse/{m1}/Introduction.md");
    mv(ts, &src, &dst, tok, StatusCode::CREATED).await;
    let units: Vec<UnitNode> = ts.client.get(&url).await.ok_json();
    let titles: Vec<&str> = units
        .iter()
        .filter(|u| u.parent_id == ch.id)
        .map(|u| u.title.as_str())
        .collect();
    assert_eq!(
        titles,
        vec!["Introduction", "Lesson 1", "Lesson 2"],
        "course order"
    );
}

async fn verify_move_preserves_real_title_under_same_leaf(ts: &TestServer, base: &str, tok: &str) {
    let wiki = new_container(ts, "wikis", "TitleWiki").await;
    let _p1 = new_page(ts, &wiki.id, "Plan").await;
    let p2 = new_page(ts, &wiki.id, "Plan").await;
    let budget = new_page(ts, &wiki.id, "Q3: Budget?").await;
    check(
        ts,
        "MKCOL",
        &format!("{base}/TitleWiki/Archive"),
        tok,
        &[],
        StatusCode::CREATED,
    )
    .await;

    let plan2 = enc("Plan (2).md");
    let budget_leaf = enc("Q3_ Budget_.md");
    mv(
        ts,
        &format!("{base}/TitleWiki/{plan2}"),
        &format!("{base}/TitleWiki/Archive/{plan2}"),
        tok,
        StatusCode::CREATED,
    )
    .await;
    mv(
        ts,
        &format!("{base}/TitleWiki/{budget_leaf}"),
        &format!("{base}/TitleWiki/Archive/{budget_leaf}"),
        tok,
        StatusCode::CREATED,
    )
    .await;
    let pages: Vec<PageNode> = ts
        .client
        .get(&format!("{TEST_WS}/wikis/{}/pages", wiki.id))
        .await
        .ok_json();
    let p2_after = pages.iter().find(|p| p.id == p2.id).expect("moved p2");
    let b_after = pages
        .iter()
        .find(|p| p.id == budget.id)
        .expect("moved budget");
    assert_eq!(
        p2_after.title, "Plan",
        "disambiguated leaf move keeps real title"
    );
    assert_eq!(
        b_after.title, "Q3: Budget?",
        "sanitized leaf move keeps real title"
    );
}

async fn verify_rename_and_child_overwrite_guards(ts: &TestServer, base: &str, tok: &str) {
    // Minor #2: rename_container rejects unsanitized chars (400) & case-insensitive clash (412).
    let src = format!("{base}/TitleWiki");
    let bad = format!("{base}/{}", enc("Bad#Name"));
    mv(ts, &src, &bad, tok, StatusCode::BAD_REQUEST).await;
    mv(
        ts,
        &src,
        &format!("{base}/orderwiki"),
        tok,
        StatusCode::PRECONDITION_FAILED,
    )
    .await;
    mv(
        ts,
        &src,
        &format!("{base}/RenamedTitleWiki"),
        tok,
        StatusCode::CREATED,
    )
    .await;

    // Minor #3: same-container MOVE overwrite refuses destination with child items (409).
    let rb = format!("{base}/RenamedTitleWiki");
    check(
        ts,
        "MKCOL",
        &format!("{rb}/Guide"),
        tok,
        &[],
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "PUT",
        &format!("{rb}/Guide/Sub.md"),
        tok,
        b"sub\n",
        StatusCode::CREATED,
    )
    .await;
    check(
        ts,
        "PUT",
        &format!("{rb}/Other.md"),
        tok,
        b"other\n",
        StatusCode::CREATED,
    )
    .await;
    let dst = format!("{rb}/Guide.md");
    let hdrs = [("destination", dst.as_str()), ("overwrite", "T")];
    check_hdr(
        ts,
        "MOVE",
        &format!("{rb}/Other.md"),
        tok,
        &hdrs,
        &[],
        StatusCode::CONFLICT,
    )
    .await;
    check(
        ts,
        "GET",
        &format!("{rb}/Guide/Sub.md"),
        tok,
        &[],
        StatusCode::OK,
    )
    .await;
}

async fn verify_mkcol_depth_and_attachment_pin_flow(ts: &TestServer, base: &str, tok: &str) {
    let rb = format!("{base}/RenamedTitleWiki");
    // Minor #4: MKCOL on existing .md note returns 405 Method Not Allowed.
    check(
        ts,
        "MKCOL",
        &format!("{rb}/Other.md"),
        tok,
        &[],
        StatusCode::METHOD_NOT_ALLOWED,
    )
    .await;

    // Minor #5: Resource Depth: 0 allowed on COPY & MOVE; collection MOVE Depth: 0 -> 400.
    let copy_dst = format!("{rb}/OtherCopy.md");
    let copy_h = [("destination", copy_dst.as_str()), ("depth", "0")];
    check_hdr(
        ts,
        "COPY",
        &format!("{rb}/Other.md"),
        tok,
        &copy_h,
        &[],
        StatusCode::CREATED,
    )
    .await;
    let mv_dst = format!("{rb}/OtherMoved.md");
    let mv_h = [("destination", mv_dst.as_str()), ("depth", "0")];
    check_hdr(ts, "MOVE", &copy_dst, tok, &mv_h, &[], StatusCode::CREATED).await;
    let col_dst = format!("{rb}/GuideRenamed");
    let col_h = [("destination", col_dst.as_str()), ("depth", "0")];
    check_hdr(
        ts,
        "MOVE",
        &format!("{rb}/Guide"),
        tok,
        &col_h,
        &[],
        StatusCode::BAD_REQUEST,
    )
    .await;

    // Critical smoke test: standalone vault attachment upload & in-place overwrite both succeed.
    let att = format!("{rb}/attachments/contract.pdf");
    check(ts, "PUT", &att, tok, b"%PDF-1.7 v1", StatusCode::CREATED).await;
    check(ts, "PUT", &att, tok, b"%PDF-1.7 v2", StatusCode::NO_CONTENT).await;
}

/// The wiki the attachment tests put their files into, and a token that writes there.
async fn attachment_wiki(ts: &TestServer) -> (Container, String, String) {
    let wiki = new_container(ts, "wikis", "Files").await;
    let tok = issue_dav_token(
        &ts.client,
        json!({"name": "Files", "workspaceId": TEST_WORKSPACE_ID}),
    )
    .await
    .token;
    let folder = format!("/dav/vault/w/{TEST_WORKSPACE_ID}/Files/attachments");
    (wiki, folder, tok)
}

async fn stored_files(ts: &TestServer, container_id: &str) -> Vec<FileRecord> {
    ts.app
        .store()
        .get_files_of_container(container_id)
        .await
        .expect("the files of the container")
}

async fn assert_bytes(ts: &TestServer, path: &str, tok: &str, want: &[u8]) {
    let got = send(ts, "GET", path, tok, &[]).await;
    assert_eq!(got.status, StatusCode::OK, "GET {path}");
    assert_eq!(got.body, want, "GET {path}");
}

/// A file only the vault shows is in no block, which is what the collector of unreferenced
/// files goes by: the pin of its `PUT` keeps it, and that of the `PUT` over it.
#[tokio::test]
async fn dav_vault_r3_attachments_survive_the_collection_of_unreferenced_files() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, folder, tok) = attachment_wiki(&ts).await;
    let (created, over) = (format!("{folder}/new.pdf"), format!("{folder}/over.pdf"));
    check(&ts, "PUT", &created, &tok, b"%PDF new", StatusCode::CREATED).await;
    // Uploaded in the app and shown by nothing: the `PUT` over it is what pins it.
    upload_via_rest_multipart(&ts, &wiki.id, "over.pdf", b"%PDF app").await;
    check(&ts, "PUT", &over, &tok, b"%PDF v2", StatusCode::NO_CONTENT).await;
    upload_via_rest_multipart(&ts, &wiki.id, "loose.pdf", b"%PDF loose").await;

    let collected: Vec<String> = ts
        .app
        .store()
        .collect_unreferenced_files(i64::MAX)
        .await
        .expect("collected")
        .into_iter()
        .map(|file| file.name)
        .collect();
    assert_eq!(collected, ["loose.pdf"], "only the file nothing keeps");
    assert_bytes(&ts, &created, &tok, b"%PDF new").await;
    assert_bytes(&ts, &over, &tok, b"%PDF v2").await;
    ts.teardown().await;
}

/// A `PUT` whose pin fails is answered as failed and leaves things as they were: no file
/// of its own, and the file it was to replace with the bytes it had.
#[tokio::test]
async fn dav_vault_r3_attachment_whose_pin_fails_leaves_nothing_behind() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, folder, tok) = attachment_wiki(&ts).await;
    let kept = format!("{folder}/kept.pdf");
    check(&ts, "PUT", &kept, &tok, b"%PDF v1", StatusCode::CREATED).await;
    let fresh = format!("{folder}/fresh.pdf");
    for (path, bytes) in [(&fresh, b"%PDF new"), (&kept, b"%PDF v2 ")] {
        // The pin is the first the `PUT` writes to this table.
        let gate = TableGate::hold(&ts, "file_refs", Held::ForWrites).await;
        let (answer, ()) = tokio::join!(send(&ts, "PUT", path, &tok, bytes), async {
            gate.fail_waiting().await;
            gate.open().await;
        });
        let failed = StatusCode::INTERNAL_SERVER_ERROR;
        assert_eq!(answer.status, failed, "PUT {path} without its pin");
    }
    check(&ts, "GET", &fresh, &tok, &[], StatusCode::NOT_FOUND).await;
    assert_bytes(&ts, &kept, &tok, b"%PDF v1").await;
    let files = stored_files(&ts, &wiki.id).await;
    assert_eq!(files.len(), 1, "no upload is left: {files:?}");
    assert_eq!(files[0].version, 1, "no version was written: {files:?}");

    check(&ts, "PUT", &kept, &tok, b"%PDF v2", StatusCode::NO_CONTENT).await;
    assert_bytes(&ts, &kept, &tok, b"%PDF v2").await;
    ts.teardown().await;
}

/// A client that goes away while its upload is being pinned leaves no file behind.
#[tokio::test]
async fn dav_vault_r3_attachment_given_up_while_it_is_pinned_is_removed() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, folder, tok) = attachment_wiki(&ts).await;
    let path = format!("{folder}/given-up.pdf");
    let gate = TableGate::hold(&ts, "file_refs", Held::ForWrites).await;
    tokio::select! {
        answer = send(&ts, "PUT", &path, &tok, b"%PDF") => {
            panic!("answered {} past a held table", answer.status)
        }
        () = gate.reached() => {}
    }
    assert_eq!(stored_files(&ts, &wiki.id).await.len(), 1, "uploaded");
    gate.open().await;
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while !stored_files(&ts, &wiki.id).await.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the upload is removed once its request is gone");
    ts.teardown().await;
}

/// An answer never promises a length its bytes do not have, and a record that names no
/// place of the storage is a file that is not there.
#[tokio::test]
async fn dav_vault_r3_attachment_get_refuses_what_its_record_does_not_describe() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki, folder, tok) = attachment_wiki(&ts).await;
    let path = format!("{folder}/report.pdf");
    let bytes = b"%PDF-1.7 whole";
    check(&ts, "PUT", &path, &tok, bytes, StatusCode::CREATED).await;
    let place = stored_files(&ts, &wiki.id).await.remove(0).path;
    let range = [("range", "bytes=0-3")];
    check_hdr(
        &ts,
        "GET",
        &path,
        &tok,
        &range,
        &[],
        StatusCode::PARTIAL_CONTENT,
    )
    .await;

    for stored in [&b"%PDF"[..], b"%PDF-1.7 whole and more"] {
        let files = ts.app.files();
        files.delete(&place).await.expect("the object is removed");
        files
            .put_bytes(&place, stored.to_vec().into())
            .await
            .expect("an object of another length");
        let failed = StatusCode::INTERNAL_SERVER_ERROR;
        check(&ts, "GET", &path, &tok, &[], failed).await;
        check_hdr(&ts, "GET", &path, &tok, &range, &[], failed).await;
    }

    // The schema refuses such a path as the storage does; a record that has one all the
    // same is answered by the storage's refusal.
    ts.execute_as_administrator("ALTER TABLE files DROP CONSTRAINT files_path_check")
        .await;
    ts.app
        .store()
        .execute_unchecked("UPDATE files SET path = '../outside.pdf'")
        .await
        .expect("the record names no place of the storage");
    check(&ts, "GET", &path, &tok, &[], StatusCode::NOT_FOUND).await;
    check_hdr(&ts, "GET", &path, &tok, &range, &[], StatusCode::NOT_FOUND).await;
    ts.teardown().await;
}
