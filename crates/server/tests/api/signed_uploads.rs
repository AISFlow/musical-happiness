//! Signed uploads (`/w/{workspaceId}/signed-uploads`) on the fake bucket, which checks
//! no signature and answers as R2 was measured to: the server's side of them. The
//! bucket's own rules (a signed `PUT` of another length, type or time, a second `PUT`)
//! are asked of real buckets in `tests/r2_conformance.rs`, and the tests here whose
//! names begin `on_the_real_bucket` ask the server on the bucket that file's variables
//! name (ignored unless asked for: `-- --ignored on_the_real_bucket`).

use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures_util::future::join_all;
use futures_util::{FutureExt as _, TryStreamExt as _};
use fvoci_model::{
    BLOB_PART_BYTES, Container, ContainerMember, ContainerRole, ContainerVisibility, SignedUpload,
    Workspace, new_id,
};
use fvoci_server::auth::now_millis;
use fvoci_server::config::S3Config;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use crate::common::{
    ApiResponse, Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
};
use crate::dav_client::{dav_send, issue_dav_token};
use crate::fake_s3::{FailedPut, FakeS3, key_of, key_of_url, put_signed, send};
use crate::loose_objects::{all_listed, remove_doomed};
use crate::uploads::{tus_checksum, tus_create_file, tus_metadata, tus_patch, tus_upload_file};

/// Two hours, in milliseconds: past an upload's hour, its commit's window and what is
/// kept for a `PUT` that lands late.
const TWO_HOURS: i64 = 2 * 3_600_000;

/// The server on the fake bucket, with signed uploads on, and an open board.
async fn signed_server(
    configure: impl FnOnce(&mut fvoci_server::config::Configuration) + 'static,
) -> (FakeS3, TestServer, String) {
    let s3 = FakeS3::start().await;
    let mut config = s3.config();
    config.public_url = format!("http://{}/{}", s3.endpoint(), config.bucket);
    let ts = Setup::native()
        .s3(config)
        .configure(configure)
        .start()
        .await
        .init_basic()
        .await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    (s3, ts, board.id)
}

async fn open(client: &Client, board: &str, name: &str, size: u64) -> ApiResponse {
    client
        .post(
            &format!("{TEST_WS}/signed-uploads"),
            &json!({"containerId": board, "name": name, "size": size, "contentType": "text/plain"}),
        )
        .await
}

async fn commit(client: &Client, upload_id: &str) -> ApiResponse {
    client
        .post(
            &format!("{TEST_WS}/signed-uploads/{upload_id}/commit"),
            &json!({"etags": []}),
        )
        .await
}

/// An upload of two parts whose parts the bucket holds.
struct InParts {
    id: String,
    /// The bucket's key of the object the parts make.
    key: String,
    /// The `ETag`s the bucket answered the parts with, in order.
    etags: Vec<String>,
    bytes: Vec<u8>,
}

/// Opens an upload of a part of `a`s and `tail`, and sends both parts to the bucket.
async fn sent_in_parts(client: &Client, board: &str, name: &str, tail: &[u8]) -> InParts {
    let mut bytes = vec![b'a'; BLOB_PART_BYTES];
    bytes.extend_from_slice(tail);
    let size = u64::try_from(bytes.len()).expect("a length");
    let opened: Value = open(client, board, name, size).await.created_json();
    assert_eq!(opened["partCount"], json!(2), "a part and a tail");
    let id = opened["id"].as_str().expect("an id").to_owned();
    let signed: Value = client
        .post(
            &format!("{TEST_WS}/signed-uploads/{id}/urls"),
            &json!({"parts": [1, 2]}),
        )
        .await
        .ok_json();
    let (mut key, mut etags) = (String::new(), Vec::new());
    let requests = signed["requests"].as_array().expect("requests");
    for (request, part) in requests.iter().zip(bytes.chunks(BLOB_PART_BYTES)) {
        let (status, etag) = put_signed(request, part.to_vec()).await;
        assert!(status.is_success(), "a part is sent: {status}");
        etags.push(etag);
        key = key_of_url(request["url"].as_str().expect("a URL"));
    }
    InParts {
        id,
        key,
        etags,
        bytes,
    }
}

/// Sends the commit of `upload_id` with `etags` in a task of its own.
fn committing(client: &Client, upload_id: &str, etags: &[String]) -> JoinHandle<ApiResponse> {
    let request = client
        .request(
            Method::POST,
            &format!("{TEST_WS}/signed-uploads/{upload_id}/commit"),
        )
        .json(&json!({"etags": etags}));
    tokio::spawn(Client::send(request))
}

/// Waits until `met` answers true, asking every 50 ms for at most `seconds`.
async fn until(seconds: u64, what: &str, mut met: impl AsyncFnMut() -> bool) {
    let waited = tokio::time::timeout(Duration::from_secs(seconds), async {
        while !met().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "{what} within {seconds} s");
}

/// The row of the signed upload `upload_id` of the first user.
async fn row_of(ts: &TestServer, upload_id: &str) -> SignedUpload {
    let me = ts.client.me().await;
    row_of_user(ts, upload_id, &me.id).await
}

/// The row of the signed upload `upload_id` of `user_id`.
async fn row_of_user(ts: &TestServer, upload_id: &str, user_id: &str) -> SignedUpload {
    ts.app
        .store()
        .signed_upload(upload_id, user_id)
        .await
        .expect("the upload is read")
        .expect("the upload")
}

/// The bytes of the board's file `file_id`, as the first user reads them.
async fn file_bytes(ts: &TestServer, board: &str, file_id: &str) -> Vec<u8> {
    let got = ts
        .client
        .get(&format!("{TEST_WS}/containers/{board}/files/{file_id}"))
        .await;
    got.check_ok();
    got.body
}

#[tokio::test]
async fn signed_upload_makes_the_file_the_bucket_was_sent_and_the_config_says_it_is_on() {
    let (_s3, ts, board) = signed_server(|_| {}).await;
    let config: Value = ts.client.get("/client-config").await.json();
    assert_eq!(config["signedUploads"], json!(true));

    let opened = open(&ts.client, &board, "notes.txt", 5).await;
    opened.check_created();
    let opened: Value = opened.json();
    assert_eq!(opened["partCount"], json!(1));
    assert!(send(&opened, b"hello").await.is_success());
    let id = opened["id"].as_str().expect("an id");
    let made: Value = commit(&ts.client, id).await.ok_json();
    let file_id = made["fileId"].as_str().expect("a file");
    assert_eq!(file_bytes(&ts, &board, file_id).await, b"hello");
    // Sent again after an answer that was lost: the same file.
    let again: Value = commit(&ts.client, id).await.json();
    assert_eq!(again["fileId"], made["fileId"]);
    ts.teardown().await;
}

#[tokio::test]
async fn signed_upload_commit_refuses_another_length_and_an_object_never_uploaded() {
    let (_s3, ts, board) = signed_server(|_| {}).await;
    let longer: Value = open(&ts.client, &board, "a.txt", 5).await.json();
    assert!(
        send(&longer, b"hello!").await.is_success(),
        "the fake bucket takes it"
    );
    let id = longer["id"].as_str().expect("an id");
    commit(&ts.client, id)
        .await
        .check_status(StatusCode::CONFLICT);
    commit(&ts.client, id)
        .await
        .check_status(StatusCode::NOT_FOUND);

    let never: Value = open(&ts.client, &board, "b.txt", 5).await.json();
    let id = never["id"].as_str().expect("an id");
    commit(&ts.client, id)
        .await
        .check_status(StatusCode::CONFLICT);
    ts.teardown().await;
}

#[tokio::test]
async fn signed_upload_gives_no_url_to_a_member_who_may_not_write() {
    let (_s3, ts, board) = signed_server(|_| {}).await;
    let private = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let reader = ts.client2.me().await;
    let as_viewer = ContainerMember::new(&private.id, &reader.id, ContainerRole::Viewer);
    ts.client.add_member(&as_viewer).await.check_ok();
    let asked = open(&ts.client2, &private.id, "r.txt", 5).await;
    asked.check_forbidden();
    assert!(!asked.text().contains("X-Amz-Signature"), "no URL is given");

    // Another user's upload is not theirs.
    let opened: Value = open(&ts.client, &board, "w.txt", 5).await.json();
    let id = opened["id"].as_str().expect("an id");
    let sign = async |client: &Client, id: &str| {
        let path = format!("{TEST_WS}/signed-uploads/{id}/urls");
        client.post(&path, &json!({"parts": []})).await
    };
    sign(&ts.client2, id).await.check_not_found();

    // Nor are URLs or a commit given for an upload of their own once they may no longer
    // change its board: the board is asked again, whatever it said when they opened it.
    let role = format!("{TEST_WS}/containers/{}/members/{}", private.id, reader.id);
    let made = async |role_now: &str| ts.client.put(&role, &json!({"role": role_now})).await;
    made("editor").await.check_ok();
    let theirs: Value = open(&ts.client2, &private.id, "mine.txt", 5)
        .await
        .created_json();
    assert!(send(&theirs, b"hello").await.is_success());
    let id = theirs["id"].as_str().expect("an id");
    sign(&ts.client2, id).await.check_ok();
    made("viewer").await.check_ok();
    let urls = sign(&ts.client2, id).await;
    urls.check_forbidden();
    assert!(!urls.text().contains("X-Amz-Signature"), "no URL is given");
    commit(&ts.client2, id).await.check_forbidden();
    assert!(row_of_user(&ts, id, &reader.id).await.closed_at.is_none());
    ts.teardown().await;
}

#[tokio::test]
async fn signed_upload_holds_the_storage_allowance_at_its_bound() {
    let (_s3, ts, board) = signed_server(|config| {
        config.max_file_bytes = 500;
        config.max_org_storage_bytes = 800;
    })
    .await;
    open(&ts.client, &board, "big.bin", 501)
        .await
        .check_status(StatusCode::PAYLOAD_TOO_LARGE);
    let first: Value = open(&ts.client, &board, "a.bin", 500).await.json();
    open(&ts.client, &board, "b.bin", 300).await.check_created();
    let full = open(&ts.client, &board, "c.bin", 1).await;
    full.check_status(StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(full.error_reason(), "storage_full");
    // Given up, the first upload no longer holds its 500 bytes.
    let id = first["id"].as_str().expect("an id");
    ts.client
        .delete(&format!("{TEST_WS}/signed-uploads/{id}"))
        .await
        .check_no_content();
    open(&ts.client, &board, "c.bin", 500).await.check_created();
    ts.teardown().await;
}

#[tokio::test]
async fn signed_upload_of_another_organization_is_not_found() {
    let (_s3, ts, _board) = signed_server(|_| {}).await;
    let me = ts.client.me().await;
    let other_ws = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let other_org = ts
        .app
        .store()
        .create_organization("other-signed-org", &other_ws)
        .await
        .expect("another organization");
    let theirs = ts.app.store().for_org(&other_org).expect("its store");
    let mut board = Container {
        id: new_id(),
        workspace_id: other_ws.id.clone(),
        visibility: ContainerVisibility::Open,
        title: "theirs".to_owned(),
        ..Container::default()
    };
    theirs
        .insert_container(&mut board, &me.id)
        .await
        .expect("a board of theirs");
    let now = now_millis();
    let upload = SignedUpload {
        id: new_id(),
        user_id: me.id.clone(),
        container_id: board.id.clone(),
        workspace_id: other_ws.id.clone(),
        name: "theirs.txt".to_owned(),
        size: 5,
        content_type: "text/plain".to_owned(),
        blob_id: new_id(),
        path: format!("blobs/{}", new_id()),
        created_at: now,
        expires_at: now + 3_600_000,
        signed_until: now,
        sweep_after: now + 3_600_000,
        ..SignedUpload::default()
    };
    theirs
        .open_signed_upload(&upload, 1 << 30, now + 7_200_000)
        .await
        .expect("an upload of the other organization");
    commit(&ts.client, &upload.id)
        .await
        .check_status(StatusCode::NOT_FOUND);
    ts.client
        .post(
            &format!("{TEST_WS}/signed-uploads/{}/urls", upload.id),
            &json!({"parts": []}),
        )
        .await
        .check_status(StatusCode::NOT_FOUND);
    ts.teardown().await;
}

#[tokio::test]
async fn signed_upload_sweep_removes_what_was_never_committed_and_keeps_what_was() {
    let (s3, ts, board) = signed_server(|_| {}).await;
    let kept: Value = open(&ts.client, &board, "kept.txt", 4).await.json();
    assert!(send(&kept, b"kept").await.is_success());
    let made: Value = commit(&ts.client, kept["id"].as_str().expect("an id"))
        .await
        .json();
    let left: Value = open(&ts.client, &board, "left.txt", 4).await.json();
    assert!(send(&left, b"left").await.is_success());
    let left_key = key_of(&left);
    assert!(s3.has_object(&left_key), "sent, never committed");

    // Two hours on: past the upload's hour, its commit's window and the last URL.
    ts.app
        .clean_up_uploads(now_millis() + TWO_HOURS)
        .await
        .expect("swept");
    // A `PUT` that began while its URL was good may land after the sweep: the object
    // goes an hour on, with what landed late, not at once and then never.
    s3.put_object(&left_key, b"late".to_vec());
    remove_doomed(&ts, now_millis() + TWO_HOURS).await;
    assert!(
        !s3.has_object(&left_key),
        "what was never committed is removed, also what landed late"
    );
    let file_id = made["fileId"].as_str().expect("a file");
    assert_eq!(file_bytes(&ts, &board, file_id).await, b"kept");
    commit(&ts.client, left["id"].as_str().expect("an id"))
        .await
        .check_status(StatusCode::NOT_FOUND);
    ts.teardown().await;
}

/// Completes the parts of `sent` in the store and lets the upload go, as a commit does
/// that completed them and did not live to record the file.
async fn completed_and_let_go(ts: &TestServer, sent: &InParts) {
    let me = ts.client.me().await;
    let store = ts.app.store();
    let (lease, now) = (new_id(), now_millis());
    let window = (now, now - 300_000, now - 900_000);
    let taken = store
        .begin_signed_commit(&sent.id, &me.id, (&lease, Some(&sent.etags)), window)
        .await
        .expect("the commit begins")
        .expect("the upload");
    let part = u64::try_from(BLOB_PART_BYTES).expect("a length");
    let tail = u64::try_from(sent.bytes.len()).expect("a length") - part;
    let bucket = ts.app.files().multipart().expect("a bucket");
    bucket
        .complete_multipart_with_sizes(
            &taken.path,
            &taken.multipart_id,
            sent.etags.clone(),
            Some(&[part, tail]),
        )
        .await
        .expect("the store completes the upload");
    let let_go = store.release_signed_commit(&sent.id, &lease).await;
    assert!(let_go.expect("let go"), "the commit held the upload");
}

/// The parts the first commit names are the upload's. A commit that completed them in
/// the store and did not live to record the file is followed by one that finds the
/// upload gone: it takes the object by the `ETag` those parts make, and a commit that
/// names other parts is refused and changes nothing.
#[tokio::test]
async fn signed_upload_in_parts_becomes_the_object_its_first_commit_named() {
    let (_s3, ts, board) = signed_server(|_| {}).await;
    let sent = sent_in_parts(&ts.client, &board, "long.txt", b"tail").await;
    completed_and_let_go(&ts, &sent).await;

    let others: Vec<String> = sent.etags.iter().rev().cloned().collect();
    let refused = committing(&ts.client, &sent.id, &others)
        .await
        .expect("answered");
    refused.check_status(StatusCode::CONFLICT);
    assert!(
        row_of(&ts, &sent.id).await.closed_at.is_none(),
        "open still"
    );

    let made = committing(&ts.client, &sent.id, &sent.etags)
        .await
        .expect("answered");
    made.check_ok();
    let made: Value = made.json();
    let file_id = made["fileId"].as_str().expect("a file");
    assert!(file_bytes(&ts, &board, file_id).await == sent.bytes);
    ts.teardown().await;
}

/// An object of the length asked for that the upload's parts did not make is no file
/// of it, wherever it came from: the completion is refused for it, and so is the commit.
#[tokio::test]
async fn signed_upload_in_parts_takes_no_object_its_parts_did_not_make() {
    let (s3, ts, board) = signed_server(|_| {}).await;
    let sent = sent_in_parts(&ts.client, &board, "long.txt", b"tail").await;
    s3.put_object(&sent.key, vec![b'z'; sent.bytes.len()]);
    let refused = committing(&ts.client, &sent.id, &sent.etags)
        .await
        .expect("answered");
    refused.check_status(StatusCode::CONFLICT);
    let closed = row_of(&ts, &sent.id).await;
    assert!(closed.closed_at.is_some() && closed.completed_file_id.is_empty());
    committing(&ts.client, &sent.id, &sent.etags)
        .await
        .expect("answered")
        .check_not_found();
    ts.teardown().await;
}

/// A commit sent while another holds the upload is told to come back (429
/// `uploads_busy`), as the contract says, and the commit that holds it says it is at
/// work while the store keeps it waiting, so that nothing takes the upload for one
/// whose commit stopped.
#[tokio::test]
async fn signed_upload_commit_holds_its_upload_while_the_store_keeps_it_waiting() {
    let (s3, ts, board) = signed_server(|_| {}).await;
    let sent = sent_in_parts(&ts.client, &board, "slow.txt", b"tail").await;
    s3.stall_requests();
    let first = committing(&ts.client, &sent.id, &sent.etags);
    until(10, "the commit takes the upload", async || {
        row_of(&ts, &sent.id).await.commit_lease.is_some()
    })
    .await;
    let began = row_of(&ts, &sent.id).await.committing_since;

    let second = committing(&ts.client, &sent.id, &sent.etags)
        .await
        .expect("answered");
    second.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(second.error_reason(), "uploads_busy");
    assert_ne!(second.header("retry-after"), "");
    let contract: Value = serde_json::from_str(include_str!("../../../../contracts/openapi.json"))
        .expect("the contract");
    let commits = "/api/v1/w/{workspaceId}/signed-uploads/{uploadId}/commit";
    let answers = &contract["paths"][commits]["post"]["responses"];
    assert!(answers["429"].is_object(), "the contract lists 429");
    let conflict = answers["409"]["description"].as_str().expect("409");
    assert!(
        !conflict.contains("holds"),
        "409 is no held upload: {conflict}"
    );

    until(25, "the commit says it is at work", async || {
        row_of(&ts, &sent.id).await.committing_since > began
    })
    .await;
    s3.recover_requests();
    first.await.expect("answered").check_ok();
    ts.teardown().await;
}

/// As many commits as the server lets in read or wait; one more is told at once to come
/// back, and waits nowhere.
#[tokio::test]
async fn signed_upload_commits_beyond_the_room_are_told_to_come_back() {
    let (s3, ts, board) = signed_server(|_| {}).await;
    let mut ids = Vec::new();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        let opened: Value = open(&ts.client, &board, name, 5).await.created_json();
        assert!(send(&opened, b"hello").await.is_success());
        ids.push(opened["id"].as_str().expect("an id").to_owned());
    }
    s3.stall_requests();
    let mut reading = Vec::new();
    for id in &ids {
        reading.push(committing(&ts.client, id, &[]));
    }
    for id in &ids {
        until(10, "a commit takes its upload", async || {
            row_of(&ts, id).await.commit_lease.is_some()
        })
        .await;
    }
    // Four read; twelve more may wait; of sixteen sent now, four find no room.
    let mut late = Vec::new();
    for id in ids.iter().cycle().take(16) {
        late.push(committing(&ts.client, id, &[]));
    }
    until(
        10,
        "four are answered while the store answers nothing",
        async || late.iter().filter(|commit| commit.is_finished()).count() >= 4,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (told, waiting): (Vec<_>, Vec<_>) = late.into_iter().partition(JoinHandle::is_finished);
    assert_eq!((told.len(), waiting.len()), (4, 12));
    for commit in told {
        let answer = commit.await.expect("answered");
        answer.check_status(StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(answer.error_reason(), "uploads_busy");
        assert_eq!(answer.header("retry-after"), "5");
    }
    s3.recover_requests();
    for commit in reading {
        commit.await.expect("answered").check_ok();
    }
    for commit in waiting {
        let answer = commit.await.expect("answered");
        let again = answer.status == StatusCode::TOO_MANY_REQUESTS;
        assert!(
            again || answer.status == StatusCode::OK,
            "{}",
            answer.text()
        );
    }
    ts.teardown().await;
}

/// An upload is given up under the workspace it was opened in, by a caller that reaches
/// that workspace, whatever became of its board; and 204 says it is closed.
#[tokio::test]
async fn signed_upload_cancel_is_of_its_own_workspace_and_says_what_it_did() {
    let (_s3, ts, _board) = signed_server(|_| {}).await;
    let elsewhere = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let opened = ts
        .client
        .post(
            &format!("{ROOT_WS}/signed-uploads"),
            &json!({"containerId": elsewhere.id, "name": "theirs.txt", "size": 5}),
        )
        .await;
    let opened: Value = opened.created_json();
    let id = opened["id"].as_str().expect("an id");
    let token: Value = ts
        .client
        .post(
            "/users/me/api-tokens",
            &json!({"name": "agent", "scope": "write", "workspaceIds": [TEST_WORKSPACE_ID]}),
        )
        .await
        .created_json();
    let agent = ts.client_with_token(token["token"].as_str().expect("a token"));
    // Under another workspace of the organization, by the token that reaches only that
    // one or by the session; and under its own by a token that does not reach it.
    for (client, workspace) in [(&agent, TEST_WS), (&ts.client, TEST_WS), (&agent, ROOT_WS)] {
        client
            .delete(&format!("{workspace}/signed-uploads/{id}"))
            .await
            .check_not_found();
        assert!(row_of(&ts, id).await.closed_at.is_none(), "open still");
    }

    // Its board in the trash, the upload is still its owner's to give up. A cancel that
    // could not close it does not say it did, and leaves it to be sent again.
    ts.client
        .delete(&format!("{ROOT_WS}/containers/{}", elsewhere.id))
        .await
        .check_no_content();
    ts.execute_as_administrator(
        "CREATE FUNCTION closes_nothing() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'closing is refused'; END $$",
    )
    .await;
    ts.execute_as_administrator(
        "CREATE TRIGGER closes_nothing BEFORE UPDATE OF closed_at ON signed_uploads \
         FOR EACH ROW WHEN (NEW.closed_at IS NOT NULL) EXECUTE FUNCTION closes_nothing()",
    )
    .await;
    let cancel = format!("{ROOT_WS}/signed-uploads/{id}");
    ts.client.delete(&cancel).await.check_internal_error();
    assert!(row_of(&ts, id).await.closed_at.is_none(), "open still");
    ts.execute_as_administrator("DROP TRIGGER closes_nothing ON signed_uploads")
        .await;
    ts.client.delete(&cancel).await.check_no_content();
    assert!(row_of(&ts, id).await.closed_at.is_some());
    ts.teardown().await;
}

/// An ask that is refused costs the bucket nothing, and one whose upload in parts the
/// bucket would not open keeps no room.
#[tokio::test]
async fn signed_upload_asks_the_bucket_for_parts_only_once_it_has_room() {
    let part = u64::try_from(BLOB_PART_BYTES).expect("a length");
    let (s3, ts, board) = signed_server(move |config| {
        config.max_file_bytes = i64::try_from(2 * part).expect("a length");
        config.max_org_storage_bytes = 2 * part + part / 2;
    })
    .await;
    let first: Value = open(&ts.client, &board, "a.bin", part + 1)
        .await
        .created_json();
    open(&ts.client, &board, "b.bin", part + 1)
        .await
        .check_created();
    assert_eq!(s3.counts().multipart_creates, 2);
    let full = open(&ts.client, &board, "c.bin", part + 1).await;
    full.check_status(StatusCode::INSUFFICIENT_STORAGE);
    let counts = s3.counts();
    assert_eq!((counts.multipart_creates, counts.multipart_aborts), (2, 0));

    let id = first["id"].as_str().expect("an id");
    ts.client
        .delete(&format!("{TEST_WS}/signed-uploads/{id}"))
        .await
        .check_no_content();
    s3.fail_requests();
    let failed = open(&ts.client, &board, "c.bin", part + 1).await;
    assert!(failed.status.is_server_error(), "{}", failed.text());
    s3.recover_requests();
    // The room of the upload the bucket would not open is free again.
    open(&ts.client, &board, "c.bin", part + 1)
        .await
        .check_created();
    ts.teardown().await;
}

/// Content the organization holds already is stored once: the second object goes, but
/// not while a `PUT` on its URL would put an object back at a key nothing lists.
#[tokio::test]
async fn signed_upload_of_content_already_held_keeps_its_object_while_its_url_is_good() {
    let (s3, ts, board) = signed_server(|_| {}).await;
    let mut made = Vec::new();
    for name in ["first.txt", "second.txt"] {
        let opened: Value = open(&ts.client, &board, name, 5).await.created_json();
        assert!(send(&opened, b"hello").await.is_success());
        let file: Value = commit(&ts.client, opened["id"].as_str().expect("an id"))
            .await
            .ok_json();
        let file_id = file["fileId"].as_str().expect("a file").to_owned();
        made.push((key_of(&opened), file_id));
    }
    let [(first_key, first_file), (second_key, second_file)] = &made[..] else {
        panic!("two files");
    };
    assert_ne!(first_file, second_file);
    remove_doomed(&ts, now_millis() + 60_000).await;
    assert!(s3.has_object(second_key), "its URL is good for minutes yet");
    remove_doomed(&ts, now_millis() + TWO_HOURS).await;
    assert!(!s3.has_object(second_key) && s3.has_object(first_key));
    for file in [first_file, second_file] {
        assert_eq!(file_bytes(&ts, &board, file).await, b"hello");
    }
    ts.teardown().await;
}

/// The bucket lists an open upload under another identifier than the one it gave, a new
/// one each time: the sweep knows an upload for a row's by its key, ends the one no row
/// names with the identifier listed, and ends a row's own with the one the row holds.
#[tokio::test]
async fn signed_upload_sweep_knows_open_parts_by_their_key() {
    let (s3, ts, board) = signed_server(|_| {}).await;
    let sent = sent_in_parts(&ts.client, &board, "open.txt", b"tail").await;
    s3.plant_multipart(&format!("blobs/{}", new_id()), "of-no-row");
    s3.age_multiparts(48 * 3_600_000);
    let cleaned = ts.app.clean_up_uploads(now_millis()).await.expect("swept");
    assert_eq!(cleaned.orphan_multiparts_aborted, 1, "the one no row names");
    assert_eq!(s3.open_multipart_count(), 1, "the row's own is open still");

    let left = sent_in_parts(&ts.client, &board, "left.txt", b"left").await;
    committing(&ts.client, &sent.id, &sent.etags)
        .await
        .expect("answered")
        .check_ok();
    let aborts = s3.counts().multipart_aborts;
    ts.app
        .clean_up_uploads(now_millis() + TWO_HOURS)
        .await
        .expect("swept");
    assert_eq!(s3.open_multipart_count(), 0, "nobody committed it");
    assert_eq!(s3.counts().multipart_aborts, aborts + 1);
    assert!(s3.has_object(&sent.key) && !s3.has_object(&left.key));
    ts.teardown().await;
}

/// The sweep takes a batch that came back full again at once, ten at most, and moves a
/// row it fails on behind the others, so that one row holds back no other.
#[tokio::test]
async fn signed_upload_sweep_takes_ten_batches_at_once_and_moves_on_what_fails() {
    let (_s3, ts, board) = signed_server(|_| {}).await;
    let me = ts.client.me().await;
    let now = now_millis();
    let due = |name: &str, since: i64| SignedUpload {
        id: new_id(),
        user_id: me.id.clone(),
        container_id: board.clone(),
        workspace_id: TEST_WORKSPACE_ID.to_owned(),
        name: name.to_owned(),
        size: 1,
        content_type: "text/plain".to_owned(),
        blob_id: new_id(),
        path: format!("blobs/{}", new_id()),
        created_at: since - TWO_HOURS,
        expires_at: since,
        signed_until: since,
        sweep_after: since,
        ..SignedUpload::default()
    };
    let store = ts.app.store();
    let stuck = due("stuck.txt", now - TWO_HOURS);
    let mut rows = vec![stuck.clone()];
    rows.extend((0..1001).map(|_| due("due.txt", now - 3_600_000)));
    for batch in rows.chunks(50) {
        let opened = batch
            .iter()
            .map(|row| store.open_signed_upload(row, 1 << 30, now + TWO_HOURS));
        for row in futures_util::future::join_all(opened).await {
            row.expect("a row that is due");
        }
    }
    ts.execute_as_administrator(
        "CREATE FUNCTION stuck() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'this row is stuck'; END $$",
    )
    .await;
    ts.execute_as_administrator(
        "CREATE TRIGGER stuck BEFORE DELETE ON signed_uploads \
         FOR EACH ROW WHEN (OLD.name = 'stuck.txt') EXECUTE FUNCTION stuck()",
    )
    .await;

    // The longest waiting fails first and is moved on: ten batches read a thousand.
    let first = ts.app.clean_up_uploads(now).await.expect("swept");
    assert_eq!((first.removed, first.left), (999, 1));
    assert_eq!(row_of(&ts, &stuck.id).await.sweep_after, now + 900_000);
    let second = ts.app.clean_up_uploads(now).await.expect("swept");
    assert_eq!((second.removed, second.left), (2, 0));
    ts.execute_as_administrator("DROP TRIGGER stuck ON signed_uploads")
        .await;
    let third = ts.app.clean_up_uploads(now + 900_000).await.expect("swept");
    assert_eq!((third.removed, third.left), (1, 0));
    ts.teardown().await;
}

/// The bucket took the object of a short file and its answer was lost: the request sent
/// again is refused for that object, which is the write done, and the last `PATCH` of
/// the TUS upload completes as it did before the store's writes were conditional.
#[tokio::test]
async fn tus_last_patch_completes_when_the_answer_to_its_put_was_lost() {
    let (s3, ts, board) = signed_server(|_| {}).await;
    let (puts, ws, body) = (s3.counts().puts, TEST_WORKSPACE_ID, b"the answer was lost");
    s3.lose_put_answers(1);
    let (file_id, _) = tus_upload_file(&ts.client, ws, &board, "lost.txt", body).await;
    assert_eq!(s3.counts().puts, puts + 2, "sent, and sent again");
    remove_doomed(&ts, now_millis() + TWO_HOURS).await;
    assert_eq!(file_bytes(&ts, &board, &file_id).await, body);
    ts.teardown().await;
}

/// The bucket refused the object of a TUS upload's last `PATCH`, or took it and gave no
/// answer: the write failed, and its place is marked for an hour, for what may land
/// yet. The `PATCH` sent again takes that mark over and completes, by the object the
/// first one made where there is one. The housekeeping, whether it runs between the two
/// or after them, removes nothing of the file. So it is for the upload a WebDAV client
/// sends by TUS, which another path completes.
#[tokio::test]
async fn tus_last_patch_sent_again_completes_over_the_mark_of_its_failed_write() {
    let (s3, ts, board) = signed_server(|_| {}).await;
    let (ws, refused, taken) = (TEST_WORKSPACE_ID, FailedPut::Refused, FailedPut::Taken);
    for (put, swept_between) in [(refused, false), (taken, false), (taken, true)] {
        let name = format!("{put:?}-{swept_between}.txt");
        let body = format!("{name} was sent twice").into_bytes();
        let created = tus_create_file(&ts.client, ws, &board, &name, body.len()).await;
        let (id, sum) = (created.header("fvoci-upload-id"), tus_checksum(&body));
        let patch = async || tus_patch(&ts.client, ws, &id, 0, &body, Some(&sum)).await;
        s3.fail_a_put(put);
        assert!(patch().await.status.is_server_error(), "{name}");
        s3.recover_requests();
        assert_eq!(all_listed(&ts).await.len(), 1, "{name}: marked");
        if swept_between {
            remove_doomed(&ts, now_millis() + TWO_HOURS).await;
        }
        let done = patch().await;
        assert_eq!(done.status, StatusCode::NO_CONTENT, "{name}");
        assert!(all_listed(&ts).await.is_empty(), "{name}: recorded");
        remove_doomed(&ts, now_millis() + TWO_HOURS).await;
        let file_id = done.header("fvoci-file-id");
        assert_eq!(file_bytes(&ts, &board, &file_id).await, body, "{name}");
    }

    let issued = issue_dav_token(&ts.client, json!({"name": "a client"})).await;
    let (at, auth) = (ts.base_url.as_str(), Some(issued.token.as_str()));
    let dav = async |method, path: &str, headers: &[(&str, &str)], body: &[u8]| {
        dav_send(at, method, path, auth, headers, body.to_vec()).await
    };
    let body = b"sent twice by WebDAV";
    let meta = tus_metadata(&[("filename", "twice.txt")]);
    let tus = ("tus-resumable", "1.0.0");
    let opening = [tus, ("upload-length", "20"), ("upload-metadata", &*meta)];
    let created = dav("POST", "/dav/personal/", &opening, b"").await;
    let place = created.header("location").expect("a place")[at.len()..].to_owned();
    let kind = ("content-type", "application/offset+octet-stream");
    let sending = [tus, kind, ("upload-offset", "0")];
    s3.fail_a_put(taken);
    let failed = dav("PATCH", &place, &sending, body).await;
    assert!(failed.status.is_server_error(), "{}", failed.status);
    s3.recover_requests();
    let done = dav("PATCH", &place, &sending, body).await;
    assert_eq!(done.status, StatusCode::NO_CONTENT, "{}", done.text());
    remove_doomed(&ts, now_millis() + TWO_HOURS).await;
    let read = dav("GET", "/dav/personal/twice.txt", &[], b"").await;
    assert_eq!(read.body, body);
    ts.teardown().await;
}

/// The server on the bucket the `FVOCI_R2_CONFORMANCE_*` variables name, under a prefix
/// of its own, and an open board.
async fn real_bucket_server() -> (TestServer, String) {
    let var = |name: &str| {
        let name = format!("FVOCI_R2_CONFORMANCE_{name}");
        std::env::var(&name).unwrap_or_else(|_| panic!("{name} is not set"))
    };
    let (endpoint, bucket) = (var("ENDPOINT"), var("BUCKET"));
    let endpoint = endpoint.trim_end_matches('/');
    let (scheme, host) = endpoint.split_once("://").expect("a URL");
    let config = S3Config {
        access_key_id: var("ACCESS_KEY_ID"),
        secret_access_key: var("SECRET_ACCESS_KEY"),
        public_url: format!("{endpoint}/{bucket}"),
        bucket,
        key_prefix: format!("conformance-{}", new_id()),
        region: "auto".to_owned(),
        endpoint: host.to_owned(),
        https: scheme == "https",
        ..S3Config::default()
    };
    let ts = Setup::native().s3(config).start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    (ts, board.id)
}

/// The paths of the objects (`blobs/…`) and of the uploads in parts left open under the
/// server's prefix of the bucket, each sorted.
async fn in_the_bucket(ts: &TestServer) -> (Vec<String>, Vec<String>) {
    let listed: Vec<_> = ts.app.files().list().try_collect().await.expect("listed");
    let mut objects: Vec<String> = listed.into_iter().map(|object| object.path).collect();
    objects.retain(|path| path.starts_with("blobs/"));
    objects.sort_unstable();
    let bucket = ts.app.files().multipart().expect("a bucket");
    let open = bucket.list_multipart_uploads().await.expect("listed");
    let mut parts: Vec<String> = open.into_iter().map(|upload| upload.path).collect();
    parts.sort_unstable();
    (objects, parts)
}

/// Runs `test` on the server, then removes what is left under its prefix of the
/// bucket, whether the test passed or not.
async fn then_leave_the_bucket(ts: &TestServer, test: impl Future<Output = ()>) {
    let outcome = AssertUnwindSafe(test).catch_unwind().await;
    let bucket = ts.app.files().multipart().expect("a bucket");
    for upload in bucket.list_multipart_uploads().await.unwrap_or_default() {
        let _ = bucket
            .abort_multipart(&upload.path, &upload.upload_id)
            .await;
    }
    let files = ts.app.files();
    let left: Vec<_> = files.list().try_collect().await.unwrap_or_default();
    for object in left {
        let _ = files.delete(&object.path).await;
    }
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

/// Commits `upload_id` eight times at once, and once more: every answer is the one
/// file, or the word to come back of a commit that met another at work.
async fn one_file_of(ts: &TestServer, upload_id: &str, etags: &[String]) -> String {
    let commits = (0..8).map(|_| committing(&ts.client, upload_id, etags));
    let mut files = Vec::new();
    for commit in join_all(commits).await {
        let answer = commit.expect("answered");
        if answer.status != StatusCode::TOO_MANY_REQUESTS {
            let made: Value = answer.ok_json();
            files.push(made["fileId"].as_str().expect("a file").to_owned());
        }
    }
    let after = committing(&ts.client, upload_id, etags).await;
    let after: Value = after.expect("answered").ok_json();
    files.push(after["fileId"].as_str().expect("a file").to_owned());
    files.dedup();
    assert_eq!(files.len(), 1, "one file: {files:?}");
    files.remove(0)
}

/// One upload sent to the bucket many times at once, and committed many times at once,
/// is one object and one file: of one `PUT`, and in parts.
#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see tests/r2_conformance.rs)"]
async fn on_the_real_bucket_an_upload_sent_and_committed_many_times_at_once_is_one_file() {
    let (ts, board) = real_bucket_server().await;
    let test = async {
        let opened: Value = open(&ts.client, &board, "once.txt", 14)
            .await
            .created_json();
        let puts = (0..8).map(|number| {
            let signed = opened["put"].clone();
            tokio::spawn(async move {
                let body = format!("signed body {number:02}");
                (put_signed(&signed, body.clone().into_bytes()).await.0, body)
            })
        });
        let mut taken = Vec::new();
        for put in join_all(puts).await {
            match put.expect("a PUT") {
                (status, body) if status.is_success() => taken.push(body),
                (status, _) => assert_eq!(status, StatusCode::PRECONDITION_FAILED),
            }
        }
        assert_eq!(taken.len(), 1, "the bucket takes one PUT: {taken:?}");
        let once = one_file_of(&ts, opened["id"].as_str().expect("an id"), &[]).await;
        assert_eq!(file_bytes(&ts, &board, &once).await, taken[0].as_bytes());

        // In parts, completed by a commit that did not live to record the file: the
        // commits after it know the object by the `ETag` its parts make.
        let sent = sent_in_parts(&ts.client, &board, "parts.bin", b"tail").await;
        completed_and_let_go(&ts, &sent).await;
        let parts = one_file_of(&ts, &sent.id, &sent.etags).await;
        assert!(file_bytes(&ts, &board, &parts).await == sent.bytes);
        let (objects, open) = in_the_bucket(&ts).await;
        assert_eq!((objects.len(), open.len()), (2, 0), "an object a file");
    };
    then_leave_the_bucket(&ts, test).await;
    ts.teardown().await;
}

/// The sweep on the bucket, from end to end: what was committed is kept; what nobody
/// committed goes, its parts by the identifier its row holds; and an upload in parts
/// that no row names is known by its key, left while it is young, and ended a day on
/// by the identifier the bucket lists it under.
#[tokio::test]
#[ignore = "needs an R2 bucket: FVOCI_R2_CONFORMANCE_* (see tests/r2_conformance.rs)"]
async fn on_the_real_bucket_the_sweep_ends_what_nobody_committed() {
    let (ts, board) = real_bucket_server().await;
    let test = async {
        let kept: Value = open(&ts.client, &board, "kept.txt", 4).await.created_json();
        assert!(send(&kept, b"kept").await.is_success());
        let kept_id = kept["id"].as_str().expect("an id");
        let kept_path = row_of(&ts, kept_id).await.path;
        let made: Value = commit(&ts.client, kept_id).await.ok_json();
        let left: Value = open(&ts.client, &board, "left.txt", 4).await.created_json();
        assert!(send(&left, b"left").await.is_success());
        let parts = sent_in_parts(&ts.client, &board, "left.bin", b"tail").await;
        let orphan = format!("blobs/{}", new_id());
        let bucket = ts.app.files().multipart().expect("a bucket");
        bucket.create_multipart(&orphan).await.expect("opened");
        let mut open_parts = vec![orphan.clone(), row_of(&ts, &parts.id).await.path];
        open_parts.sort_unstable();

        let now = now_millis();
        let early = ts.app.clean_up_uploads(now).await.expect("swept");
        assert_eq!((early.orphan_multiparts_aborted, early.left), (0, 0));
        assert_eq!(in_the_bucket(&ts).await.1, open_parts, "their hour runs");

        let swept = ts.app.clean_up_uploads(now + TWO_HOURS).await;
        let swept = swept.expect("swept");
        assert_eq!((swept.orphan_multiparts_aborted, swept.left), (0, 0));
        remove_doomed(&ts, now + 2 * TWO_HOURS).await;
        assert_eq!(in_the_bucket(&ts).await, (vec![kept_path], vec![orphan]));

        let a_day_on = ts.app.clean_up_uploads(now + 25 * 3_600_000).await;
        let a_day_on = a_day_on.expect("swept");
        assert_eq!((a_day_on.orphan_multiparts_aborted, a_day_on.left), (1, 0));
        assert_eq!(in_the_bucket(&ts).await.1, Vec::<String>::new());
        let file = made["fileId"].as_str().expect("a file");
        assert_eq!(file_bytes(&ts, &board, file).await, b"kept");
    };
    then_leave_the_bucket(&ts, test).await;
    ts.teardown().await;
}
