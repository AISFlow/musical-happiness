//! RFC 4918 Class 2 `LOCK` / `UNLOCK`, `If` header (`412` before `423`), shared lock
//! ceiling, `Depth: infinity` collection locks + indirect refresh, unmapped URL locks
//! (`201 Created`), and macOS Finder 0-byte -> `LOCK` -> full `PUT` replay.

use reqwest::StatusCode;
use serde_json::json;

use crate::common::{Setup, TEST_WORKSPACE_ID, TestServer};
use crate::dav_basic::{dav_send, issue_dav_token};

const EXCL_LOCK_BODY: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<D:lockinfo xmlns:D="DAV:">
  <D:lockscope><D:exclusive/></D:lockscope>
  <D:locktype><D:write/></D:locktype>
  <D:owner><D:href>mailto:tester@example.com</D:href></D:owner>
</D:lockinfo>"#;

const SHARED_LOCK_BODY: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<D:lockinfo xmlns:D="DAV:">
  <D:lockscope><D:shared/></D:lockscope>
  <D:locktype><D:write/></D:locktype>
  <D:owner>shared-client</D:owner>
</D:lockinfo>"#;

fn extract_lock_token(hdr: Option<&str>) -> String {
    let raw = hdr.expect("Lock-Token header present").trim();
    raw.strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .expect("coded-url Lock-Token")
        .to_owned()
}

/// A lock's token counts for the account that took it alone (RFC 4918 §6.4): another
/// member, who reads it in `lockdiscovery`, writes nothing through it and neither
/// refreshes nor ends the lock, which its owner still writes through and ends.
#[tokio::test]
async fn another_members_lock_token_writes_nothing_and_ends_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let pinned = json!({"name": "team", "workspaceId": TEST_WORKSPACE_ID});
    let alice = issue_dav_token(&ts.client, pinned.clone()).await;
    let bob = issue_dav_token(&ts.client2, pinned).await;
    let (base, doc) = (
        &ts.base_url,
        format!("/dav/w/{TEST_WORKSPACE_ID}/shared.txt"),
    );
    let put = dav_send(
        base,
        "PUT",
        &doc,
        Some(&alice.token),
        &[],
        b"alice".to_vec(),
    );
    assert_eq!(put.await.status, StatusCode::CREATED);
    let hold = [("depth", "0"), ("timeout", "Second-600")];
    let lock = dav_send(
        base,
        "LOCK",
        &doc,
        Some(&alice.token),
        &hold,
        EXCL_LOCK_BODY.to_vec(),
    );
    let lock = lock.await;
    assert_eq!(lock.status, StatusCode::OK);
    let token_uri = extract_lock_token(lock.header("lock-token"));
    let (tagged, coded) = (format!("(<{token_uri}>)"), format!("<{token_uri}>"));
    let through = [("if", tagged.as_str())];
    let refresh = [("if", tagged.as_str()), ("timeout", "Second-600")];
    let end = [("lock-token", coded.as_str())];

    let put = dav_send(
        base,
        "PUT",
        &doc,
        Some(&bob.token),
        &through,
        b"bob".to_vec(),
    );
    assert_eq!(
        put.await.status,
        StatusCode::LOCKED,
        "alice's token is not bob's"
    );
    let renewed = dav_send(base, "LOCK", &doc, Some(&bob.token), &refresh, vec![]);
    assert_eq!(
        renewed.await.status,
        StatusCode::FORBIDDEN,
        "bob refreshes no lock of hers"
    );
    let ended = dav_send(base, "UNLOCK", &doc, Some(&bob.token), &end, vec![]);
    assert_eq!(
        ended.await.status,
        StatusCode::FORBIDDEN,
        "bob ends no lock of hers"
    );
    let read = dav_send(base, "GET", &doc, Some(&alice.token), &[], vec![]).await;
    assert_eq!(read.text(), "alice");

    let put = dav_send(
        base,
        "PUT",
        &doc,
        Some(&alice.token),
        &through,
        b"again".to_vec(),
    );
    assert_eq!(put.await.status, StatusCode::NO_CONTENT, "its owner writes");
    let ended = dav_send(base, "UNLOCK", &doc, Some(&alice.token), &end, vec![]);
    assert_eq!(ended.await.status, StatusCode::NO_CONTENT, "and ends it");
    ts.teardown().await;
}

#[tokio::test]
async fn dav_exclusive_lock_if_precedence_and_unlock() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "Locks Client"})).await;

    let p = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/doc.txt",
        Some(&tok.token),
        &[],
        b"v1".to_vec(),
    )
    .await;
    assert_eq!(p.status, StatusCode::CREATED, "seed doc.txt");

    let lock = dav_send(
        &ts.base_url,
        "LOCK",
        "/dav/personal/doc.txt",
        Some(&tok.token),
        &[("depth", "0"), ("timeout", "Second-600")],
        EXCL_LOCK_BODY.to_vec(),
    )
    .await;
    assert_eq!(lock.status, StatusCode::OK, "LOCK 200");
    let token_uri = extract_lock_token(lock.header("lock-token"));
    assert!(token_uri.starts_with("urn:uuid:"), "token: {token_uri}");
    assert!(lock.text().contains(&token_uri), "lockdiscovery has token");
    assert!(
        lock.text().contains("mailto:tester@example.com"),
        "lockdiscovery preserves owner"
    );

    verify_locked_refusals_and_if_precedence(&ts, &tok.token, &token_uri).await;

    // Bogus UNLOCK token -> 409 <D:lock-token-matches-request-uri/>; real token -> 204.
    let bad_unlock = dav_send(
        &ts.base_url,
        "UNLOCK",
        "/dav/personal/doc.txt",
        Some(&tok.token),
        &[("lock-token", "<opaquelocktoken:bogus>")],
        vec![],
    )
    .await;
    assert_eq!(bad_unlock.status, StatusCode::CONFLICT, "bogus UNLOCK 409");
    assert!(
        bad_unlock.text().contains("lock-token-matches-request-uri"),
        "409 precondition"
    );

    let ok_unlock = dav_send(
        &ts.base_url,
        "UNLOCK",
        "/dav/personal/doc.txt",
        Some(&tok.token),
        &[("lock-token", &format!("<{token_uri}>"))],
        vec![],
    )
    .await;
    assert_eq!(ok_unlock.status, StatusCode::NO_CONTENT, "UNLOCK 204");

    // Failing If on unlocked resource -> 412.
    let unlocked_if = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/doc.txt",
        Some(&tok.token),
        &[("if", "(<DAV:no-lock>)")],
        b"v3".to_vec(),
    )
    .await;
    assert_eq!(
        unlocked_if.status,
        StatusCode::PRECONDITION_FAILED,
        "failing If on unlocked resource -> 412"
    );
    ts.teardown().await;
}

async fn verify_locked_refusals_and_if_precedence(ts: &TestServer, auth: &str, token_uri: &str) {
    // Unsubmitted writes fail with 423 <D:lock-token-submitted>.
    let put_no_tok = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/doc.txt",
        Some(auth),
        &[],
        b"denied".to_vec(),
    )
    .await;
    assert_eq!(put_no_tok.status, StatusCode::LOCKED, "PUT without tok 423");
    assert!(
        put_no_tok.text().contains("lock-token-submitted"),
        "423 lock-token-submitted"
    );

    let second_lock = dav_send(
        &ts.base_url,
        "LOCK",
        "/dav/personal/doc.txt",
        Some(auth),
        &[("depth", "0")],
        EXCL_LOCK_BODY.to_vec(),
    )
    .await;
    assert_eq!(second_lock.status, StatusCode::LOCKED, "conflict LOCK 423");
    assert!(
        second_lock.text().contains("no-conflicting-lock"),
        "423 no-conflicting-lock"
    );

    // COPY FROM locked source succeeds without token and does NOT copy locks.
    let cp = dav_send(
        &ts.base_url,
        "COPY",
        "/dav/personal/doc.txt",
        Some(auth),
        &[("destination", "/dav/personal/copy.txt")],
        vec![],
    )
    .await;
    assert_eq!(cp.status, StatusCode::CREATED, "COPY from locked src 201");
    let del_copy = dav_send(
        &ts.base_url,
        "DELETE",
        "/dav/personal/copy.txt",
        Some(auth),
        &[],
        vec![],
    )
    .await;
    assert_eq!(del_copy.status, StatusCode::NO_CONTENT, "copy is unlocked");

    verify_if_precedence(ts, auth, token_uri).await;
}

async fn verify_if_precedence(ts: &TestServer, auth: &str, token_uri: &str) {
    let head = dav_send(
        &ts.base_url,
        "HEAD",
        "/dav/personal/doc.txt",
        Some(auth),
        &[],
        vec![],
    )
    .await;
    let etag = head.header("etag").expect("etag").to_owned();

    // Failing If -> 412 BEFORE 423.
    let fail_if = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/doc.txt",
        Some(auth),
        &[("if", &format!("(<DAV:no-lock> [{etag}])"))],
        b"nope".to_vec(),
    )
    .await;
    assert_eq!(
        fail_if.status,
        StatusCode::PRECONDITION_FAILED,
        "failing If -> 412 before 423"
    );

    // Passing If with corrupt token -> 423 (If holds, active lock token missing).
    let corrupt_if = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/doc.txt",
        Some(auth),
        &[("if", &format!("(<{token_uri}x>) (Not <DAV:no-lock>)"))],
        b"nope".to_vec(),
    )
    .await;
    assert_eq!(
        corrupt_if.status,
        StatusCode::LOCKED,
        "satisfied If missing real token -> 423"
    );

    // Passing If with valid token + etag -> 204, and lock stays active afterwards.
    let ok_put = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/doc.txt",
        Some(auth),
        &[("if", &format!("(<{token_uri}> [{etag}])"))],
        b"v2".to_vec(),
    )
    .await;
    assert_eq!(ok_put.status, StatusCode::NO_CONTENT, "locked PUT 204");
    let still_locked = dav_send(
        &ts.base_url,
        "DELETE",
        "/dav/personal/doc.txt",
        Some(auth),
        &[],
        vec![],
    )
    .await;
    assert_eq!(still_locked.status, StatusCode::LOCKED, "lock survives PUT");
}

#[tokio::test]
async fn dav_collection_infinity_lock_indirect_refresh_unmapped_and_finder_replay() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "Finder Mac"})).await;

    assert_eq!(
        dav_send(
            &ts.base_url,
            "MKCOL",
            "/dav/personal/proj",
            Some(&tok.token),
            &[],
            vec![]
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let coll_lock = dav_send(
        &ts.base_url,
        "LOCK",
        "/dav/personal/proj/",
        Some(&tok.token),
        &[("depth", "infinity"), ("timeout", "Second-600")],
        EXCL_LOCK_BODY.to_vec(),
    )
    .await;
    assert_eq!(coll_lock.status, StatusCode::OK, "collection LOCK 200");
    let coll_tok = extract_lock_token(coll_lock.header("lock-token"));

    // Child PUT without token -> 423; with tagged If on collection -> 201.
    let denied = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/proj/child.txt",
        Some(&tok.token),
        &[],
        b"blocked".to_vec(),
    )
    .await;
    assert_eq!(denied.status, StatusCode::LOCKED, "inherited lock 423");

    let tagged_if = format!("<{}/dav/personal/proj/> (<{coll_tok}>)", ts.base_url);
    let created = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/proj/child.txt",
        Some(&tok.token),
        &[("if", &tagged_if)],
        b"inside".to_vec(),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "tagged If PUT 201");

    // Indirect refresh via child URL returns 200 with collection lockroot.
    let refresh = dav_send(
        &ts.base_url,
        "LOCK",
        "/dav/personal/proj/child.txt",
        Some(&tok.token),
        &[
            ("if", &format!("(<{coll_tok}>)")),
            ("timeout", "Second-900"),
        ],
        vec![],
    )
    .await;
    assert_eq!(refresh.status, StatusCode::OK, "indirect refresh 200");
    assert!(
        refresh.text().contains("/dav/personal/proj/"),
        "lockroot points to collection: {}",
        refresh.text()
    );
    assert_eq!(
        dav_send(
            &ts.base_url,
            "UNLOCK",
            "/dav/personal/proj/",
            Some(&tok.token),
            &[("lock-token", &format!("<{coll_tok}>"))],
            vec![]
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );

    verify_unmapped_shared_and_finder_replay(&ts, &tok.token).await;
    ts.teardown().await;
}

async fn verify_unmapped_shared_and_finder_replay(ts: &TestServer, auth: &str) {
    // Unmapped URL LOCK (RFC 4918 §7.3) -> 201 Created + 0-byte resource; missing parent -> 409.
    let missing_parent = dav_send(
        &ts.base_url,
        "LOCK",
        "/dav/personal/no-such-dir/file.txt",
        Some(auth),
        &[("depth", "0")],
        EXCL_LOCK_BODY.to_vec(),
    )
    .await;
    assert_eq!(
        missing_parent.status,
        StatusCode::CONFLICT,
        "missing parent LOCK 409"
    );

    let unmapped = dav_send(
        &ts.base_url,
        "LOCK",
        "/dav/personal/unmapped.txt",
        Some(auth),
        &[("depth", "0")],
        EXCL_LOCK_BODY.to_vec(),
    )
    .await;
    assert_eq!(unmapped.status, StatusCode::CREATED, "unmapped LOCK 201");
    let unmapped_tok = extract_lock_token(unmapped.header("lock-token"));
    assert_eq!(
        dav_send(
            &ts.base_url,
            "UNLOCK",
            "/dav/personal/unmapped.txt",
            Some(auth),
            &[("lock-token", &format!("<{unmapped_tok}>"))],
            vec![]
        )
        .await
        .status,
        StatusCode::NO_CONTENT,
        "unlock unmapped resource"
    );

    // Two shared locks coexist and either single shared token unlocks PUT.
    let s1 = dav_send(
        &ts.base_url,
        "LOCK",
        "/dav/personal/unmapped.txt",
        Some(auth),
        &[("depth", "0")],
        SHARED_LOCK_BODY.to_vec(),
    )
    .await;
    let s2 = dav_send(
        &ts.base_url,
        "LOCK",
        "/dav/personal/unmapped.txt",
        Some(auth),
        &[("depth", "0")],
        SHARED_LOCK_BODY.to_vec(),
    )
    .await;
    assert_eq!(s1.status, StatusCode::OK, "shared 1");
    assert_eq!(s2.status, StatusCode::OK, "shared 2");
    let s1_tok = extract_lock_token(s1.header("lock-token"));
    let put_shared = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/unmapped.txt",
        Some(auth),
        &[("if", &format!("(<{s1_tok}>)"))],
        b"shared-ok".to_vec(),
    )
    .await;
    assert_eq!(
        put_shared.status,
        StatusCode::NO_CONTENT,
        "one shared token suffices"
    );

    verify_finder_replay(ts, auth).await;
}

async fn verify_finder_replay(ts: &TestServer, auth: &str) {
    // macOS Finder write sequence: 0-byte PUT -> LOCK -> full PUT -> UNLOCK -> GET.
    let zero = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/finder.pdf",
        Some(auth),
        &[("content-length", "0")],
        vec![],
    )
    .await;
    assert_eq!(zero.status, StatusCode::CREATED, "Finder 0-byte PUT");
    let fl = dav_send(
        &ts.base_url,
        "LOCK",
        "/dav/personal/finder.pdf",
        Some(auth),
        &[("depth", "0")],
        EXCL_LOCK_BODY.to_vec(),
    )
    .await;
    assert_eq!(fl.status, StatusCode::OK, "Finder LOCK");
    let f_tok = extract_lock_token(fl.header("lock-token"));
    let payload = b"%PDF-1.7 finder payload bytes";
    let full = dav_send(
        &ts.base_url,
        "PUT",
        "/dav/personal/finder.pdf",
        Some(auth),
        &[("if", &format!("(<{f_tok}>)"))],
        payload.to_vec(),
    )
    .await;
    assert_eq!(full.status, StatusCode::NO_CONTENT, "Finder full PUT");
    assert_eq!(
        dav_send(
            &ts.base_url,
            "UNLOCK",
            "/dav/personal/finder.pdf",
            Some(auth),
            &[("lock-token", &format!("<{f_tok}>"))],
            vec![]
        )
        .await
        .status,
        StatusCode::NO_CONTENT,
        "Finder UNLOCK"
    );
    let got = dav_send(
        &ts.base_url,
        "GET",
        "/dav/personal/finder.pdf",
        Some(auth),
        &[],
        vec![],
    )
    .await;
    assert_eq!(got.body, payload, "Finder readback exact");
}
