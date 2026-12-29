//! RFC 4918 Class 2 `LOCK` / `UNLOCK`, `If` header (`412` before `423`), shared lock
//! ceiling, `Depth: infinity` collection locks + indirect refresh, unmapped URL locks
//! (`201 Created`), and macOS Finder 0-byte -> `LOCK` -> full `PUT` replay.

use reqwest::StatusCode;
use serde_json::json;

use crate::common::{Setup, TEST_WORKSPACE_ID, TestServer};
use crate::dav_basic::{issue_dav_token, sent};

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
    let doc = format!("/dav/w/{TEST_WORKSPACE_ID}/shared.txt");
    let put = sent((&ts, &alice.token), "PUT", &doc, &[], b"alice");
    assert_eq!(put.await.status, StatusCode::CREATED);
    let hold = [("depth", "0"), ("timeout", "Second-600")];
    let lock = sent((&ts, &alice.token), "LOCK", &doc, &hold, EXCL_LOCK_BODY);
    let lock = lock.await;
    assert_eq!(lock.status, StatusCode::OK);
    let token_uri = extract_lock_token(lock.header("lock-token"));
    let (tagged, coded) = (format!("(<{token_uri}>)"), format!("<{token_uri}>"));
    let through = [("if", tagged.as_str())];
    let refresh = [("if", tagged.as_str()), ("timeout", "Second-600")];
    let end = [("lock-token", coded.as_str())];

    let put = sent((&ts, &bob.token), "PUT", &doc, &through, b"bob");
    assert_eq!(
        put.await.status,
        StatusCode::LOCKED,
        "alice's token is not bob's"
    );
    let renewed = sent((&ts, &bob.token), "LOCK", &doc, &refresh, b"");
    assert_eq!(
        renewed.await.status,
        StatusCode::FORBIDDEN,
        "bob refreshes no lock of hers"
    );
    let ended = sent((&ts, &bob.token), "UNLOCK", &doc, &end, b"");
    assert_eq!(
        ended.await.status,
        StatusCode::FORBIDDEN,
        "bob ends no lock of hers"
    );
    let read = sent((&ts, &alice.token), "GET", &doc, &[], b"").await;
    assert_eq!(read.text(), "alice");

    let put = sent((&ts, &alice.token), "PUT", &doc, &through, b"again");
    assert_eq!(put.await.status, StatusCode::NO_CONTENT, "its owner writes");
    let ended = sent((&ts, &alice.token), "UNLOCK", &doc, &end, b"");
    assert_eq!(ended.await.status, StatusCode::NO_CONTENT, "and ends it");
    ts.teardown().await;
}

#[tokio::test]
async fn dav_exclusive_lock_if_precedence_and_unlock() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "Locks Client"})).await;
    let dav = (&ts, tok.token.as_str());

    let p = sent(dav, "PUT", "/dav/personal/doc.txt", &[], b"v1").await;
    assert_eq!(p.status, StatusCode::CREATED, "seed doc.txt");

    let with = [("depth", "0"), ("timeout", "Second-600")];
    let lock = sent(dav, "LOCK", "/dav/personal/doc.txt", &with, EXCL_LOCK_BODY).await;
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
    let with = [("lock-token", "<opaquelocktoken:bogus>")];
    let bad_unlock = sent(dav, "UNLOCK", "/dav/personal/doc.txt", &with, b"").await;
    assert_eq!(bad_unlock.status, StatusCode::CONFLICT, "bogus UNLOCK 409");
    assert!(
        bad_unlock.text().contains("lock-token-matches-request-uri"),
        "409 precondition"
    );

    let value = format!("<{token_uri}>");
    let with = [("lock-token", value.as_str())];
    let ok_unlock = sent(dav, "UNLOCK", "/dav/personal/doc.txt", &with, b"").await;
    assert_eq!(ok_unlock.status, StatusCode::NO_CONTENT, "UNLOCK 204");

    // Failing If on unlocked resource -> 412.
    let with = [("if", "(<DAV:no-lock>)")];
    let unlocked_if = sent(dav, "PUT", "/dav/personal/doc.txt", &with, b"v3").await;
    assert_eq!(
        unlocked_if.status,
        StatusCode::PRECONDITION_FAILED,
        "failing If on unlocked resource -> 412"
    );
    ts.teardown().await;
}

async fn verify_locked_refusals_and_if_precedence(ts: &TestServer, auth: &str, token_uri: &str) {
    let dav = (ts, auth);
    // Unsubmitted writes fail with 423 <D:lock-token-submitted>.
    let put_no_tok = sent(dav, "PUT", "/dav/personal/doc.txt", &[], b"denied").await;
    assert_eq!(put_no_tok.status, StatusCode::LOCKED, "PUT without tok 423");
    assert!(
        put_no_tok.text().contains("lock-token-submitted"),
        "423 lock-token-submitted"
    );

    let with = [("depth", "0")];
    let second_lock = sent(dav, "LOCK", "/dav/personal/doc.txt", &with, EXCL_LOCK_BODY).await;
    assert_eq!(second_lock.status, StatusCode::LOCKED, "conflict LOCK 423");
    assert!(
        second_lock.text().contains("no-conflicting-lock"),
        "423 no-conflicting-lock"
    );

    // COPY FROM locked source succeeds without token and does NOT copy locks.
    let with = [("destination", "/dav/personal/copy.txt")];
    let cp = sent(dav, "COPY", "/dav/personal/doc.txt", &with, b"").await;
    assert_eq!(cp.status, StatusCode::CREATED, "COPY from locked src 201");
    let del_copy = sent(dav, "DELETE", "/dav/personal/copy.txt", &[], b"").await;
    assert_eq!(del_copy.status, StatusCode::NO_CONTENT, "copy is unlocked");

    verify_if_precedence(ts, auth, token_uri).await;
}

async fn verify_if_precedence(ts: &TestServer, auth: &str, token_uri: &str) {
    let dav = (ts, auth);
    let head = sent(dav, "HEAD", "/dav/personal/doc.txt", &[], b"").await;
    let etag = head.header("etag").expect("etag").to_owned();

    // Failing If -> 412 BEFORE 423.
    let value = format!("(<DAV:no-lock> [{etag}])");
    let with = [("if", value.as_str())];
    let fail_if = sent(dav, "PUT", "/dav/personal/doc.txt", &with, b"nope").await;
    assert_eq!(
        fail_if.status,
        StatusCode::PRECONDITION_FAILED,
        "failing If -> 412 before 423"
    );

    // Passing If with corrupt token -> 423 (If holds, active lock token missing).
    let value = format!("(<{token_uri}x>) (Not <DAV:no-lock>)");
    let with = [("if", value.as_str())];
    let corrupt_if = sent(dav, "PUT", "/dav/personal/doc.txt", &with, b"nope").await;
    assert_eq!(
        corrupt_if.status,
        StatusCode::LOCKED,
        "satisfied If missing real token -> 423"
    );

    // Passing If with valid token + etag -> 204, and lock stays active afterwards.
    let value = format!("(<{token_uri}> [{etag}])");
    let with = [("if", value.as_str())];
    let ok_put = sent(dav, "PUT", "/dav/personal/doc.txt", &with, b"v2").await;
    assert_eq!(ok_put.status, StatusCode::NO_CONTENT, "locked PUT 204");
    let still_locked = sent(dav, "DELETE", "/dav/personal/doc.txt", &[], b"").await;
    assert_eq!(still_locked.status, StatusCode::LOCKED, "lock survives PUT");
}

#[tokio::test]
async fn dav_collection_infinity_lock_indirect_refresh_unmapped_and_finder_replay() {
    let ts = Setup::native().start().await.init_basic().await;
    let tok = issue_dav_token(&ts.client, json!({"name": "Finder Mac"})).await;
    let dav = (&ts, tok.token.as_str());

    assert_eq!(
        sent(dav, "MKCOL", "/dav/personal/proj", &[], b"")
            .await
            .status,
        StatusCode::CREATED
    );
    let with = [("depth", "infinity"), ("timeout", "Second-600")];
    let coll_lock = sent(dav, "LOCK", "/dav/personal/proj/", &with, EXCL_LOCK_BODY).await;
    assert_eq!(coll_lock.status, StatusCode::OK, "collection LOCK 200");
    let coll_tok = extract_lock_token(coll_lock.header("lock-token"));

    // Child PUT without token -> 423; with tagged If on collection -> 201.
    let denied = sent(dav, "PUT", "/dav/personal/proj/child.txt", &[], b"blocked").await;
    assert_eq!(denied.status, StatusCode::LOCKED, "inherited lock 423");

    let tagged_if = format!("<{}/dav/personal/proj/> (<{coll_tok}>)", ts.base_url);
    let created = sent(
        dav,
        "PUT",
        "/dav/personal/proj/child.txt",
        &[("if", &tagged_if)],
        b"inside",
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "tagged If PUT 201");

    // Indirect refresh via child URL returns 200 with collection lockroot.
    let refresh = sent(
        dav,
        "LOCK",
        "/dav/personal/proj/child.txt",
        &[
            ("if", &format!("(<{coll_tok}>)")),
            ("timeout", "Second-900"),
        ],
        b"",
    )
    .await;
    assert_eq!(refresh.status, StatusCode::OK, "indirect refresh 200");
    assert!(
        refresh.text().contains("/dav/personal/proj/"),
        "lockroot points to collection: {}",
        refresh.text()
    );
    assert_eq!(
        sent(
            dav,
            "UNLOCK",
            "/dav/personal/proj/",
            &[("lock-token", &format!("<{coll_tok}>"))],
            b""
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );

    verify_unmapped_shared_and_finder_replay(&ts, &tok.token).await;
    ts.teardown().await;
}

async fn verify_unmapped_shared_and_finder_replay(ts: &TestServer, auth: &str) {
    let dav = (ts, auth);
    // Unmapped URL LOCK (RFC 4918 §7.3) -> 201 Created + 0-byte resource; missing parent -> 409.
    let missing_parent = sent(
        dav,
        "LOCK",
        "/dav/personal/no-such-dir/file.txt",
        &[("depth", "0")],
        EXCL_LOCK_BODY,
    )
    .await;
    assert_eq!(
        missing_parent.status,
        StatusCode::CONFLICT,
        "missing parent LOCK 409"
    );

    let unmapped = sent(
        dav,
        "LOCK",
        "/dav/personal/unmapped.txt",
        &[("depth", "0")],
        EXCL_LOCK_BODY,
    )
    .await;
    assert_eq!(unmapped.status, StatusCode::CREATED, "unmapped LOCK 201");
    let unmapped_tok = extract_lock_token(unmapped.header("lock-token"));
    assert_eq!(
        sent(
            dav,
            "UNLOCK",
            "/dav/personal/unmapped.txt",
            &[("lock-token", &format!("<{unmapped_tok}>"))],
            b""
        )
        .await
        .status,
        StatusCode::NO_CONTENT,
        "unlock unmapped resource"
    );

    // Two shared locks coexist and either single shared token unlocks PUT.
    let s1 = sent(
        dav,
        "LOCK",
        "/dav/personal/unmapped.txt",
        &[("depth", "0")],
        SHARED_LOCK_BODY,
    )
    .await;
    let s2 = sent(
        dav,
        "LOCK",
        "/dav/personal/unmapped.txt",
        &[("depth", "0")],
        SHARED_LOCK_BODY,
    )
    .await;
    assert_eq!(s1.status, StatusCode::OK, "shared 1");
    assert_eq!(s2.status, StatusCode::OK, "shared 2");
    let s1_tok = extract_lock_token(s1.header("lock-token"));
    let put_shared = sent(
        dav,
        "PUT",
        "/dav/personal/unmapped.txt",
        &[("if", &format!("(<{s1_tok}>)"))],
        b"shared-ok",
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
    let dav = (ts, auth);
    // macOS Finder write sequence: 0-byte PUT -> LOCK -> full PUT -> UNLOCK -> GET.
    let with = [("content-length", "0")];
    let zero = sent(dav, "PUT", "/dav/personal/finder.pdf", &with, b"").await;
    assert_eq!(zero.status, StatusCode::CREATED, "Finder 0-byte PUT");
    let fl = sent(
        dav,
        "LOCK",
        "/dav/personal/finder.pdf",
        &[("depth", "0")],
        EXCL_LOCK_BODY,
    )
    .await;
    assert_eq!(fl.status, StatusCode::OK, "Finder LOCK");
    let f_tok = extract_lock_token(fl.header("lock-token"));
    let payload = b"%PDF-1.7 finder payload bytes";
    let value = format!("(<{f_tok}>)");
    let with = [("if", value.as_str())];
    let full = sent(dav, "PUT", "/dav/personal/finder.pdf", &with, payload).await;
    assert_eq!(full.status, StatusCode::NO_CONTENT, "Finder full PUT");
    assert_eq!(
        sent(
            dav,
            "UNLOCK",
            "/dav/personal/finder.pdf",
            &[("lock-token", &format!("<{f_tok}>"))],
            b""
        )
        .await
        .status,
        StatusCode::NO_CONTENT,
        "Finder UNLOCK"
    );
    let got = sent(dav, "GET", "/dav/personal/finder.pdf", &[], b"").await;
    assert_eq!(got.body, payload, "Finder readback exact");
}
