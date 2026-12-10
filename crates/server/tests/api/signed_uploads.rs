//! Signed uploads (`/w/{workspaceId}/signed-uploads`) on the fake bucket, which checks
//! no signature: the server's side of them. The bucket's own rules (a signed `PUT` of
//! another length, type or time, a second `PUT`) are asked of real buckets in
//! `tests/r2_conformance.rs`.

use fvoci_model::{
    Container, ContainerMember, ContainerVisibility, SignedUpload, Workspace, new_id,
};
use fvoci_server::auth::now_millis;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::fake_s3::FakeS3;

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

/// Sends `body` to the bucket on the `PUT` the server signed, as a browser would.
async fn send(opened: &Value, body: &'static [u8]) -> StatusCode {
    let put = &opened["put"];
    let mut request = reqwest::Client::new()
        .put(put["url"].as_str().expect("a URL"))
        .body(body);
    for (name, value) in put["headers"].as_object().expect("headers") {
        request = request.header(name, value.as_str().expect("a value"));
    }
    request.send().await.expect("the bucket").status()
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
    let made = commit(&ts.client, id).await;
    made.check_ok();
    let made: Value = made.json();
    let file_id = made["fileId"].as_str().expect("a file");
    let got = ts
        .client
        .get(&format!("{TEST_WS}/containers/{board}/files/{file_id}"))
        .await;
    got.check_ok();
    assert_eq!(got.body, b"hello");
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
    ts.client
        .add_member(&ContainerMember {
            container_id: private.id.clone(),
            user_id: reader.id.clone(),
            role: fvoci_model::ContainerRole::Viewer,
            synthetic: false,
            inherited_role: None,
        })
        .await
        .check_ok();
    let refused = open(&ts.client2, &private.id, "r.txt", 5).await;
    refused.check_forbidden();
    assert!(
        !refused.text().contains("X-Amz-Signature"),
        "no URL is given"
    );

    // Nor are URLs or a commit given for an upload whose board they may no longer change.
    let opened: Value = open(&ts.client, &board, "w.txt", 5).await.json();
    let id = opened["id"].as_str().expect("an id");
    let urls = ts
        .client2
        .post(
            &format!("{TEST_WS}/signed-uploads/{id}/urls"),
            &json!({"parts": []}),
        )
        .await;
    assert_eq!(
        urls.status,
        StatusCode::NOT_FOUND,
        "another user's upload is not theirs"
    );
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
        .clean_up_uploads(now_millis() + 2 * 3_600_000)
        .await
        .expect("swept");
    assert!(
        !s3.has_object(&left_key),
        "what was never committed is removed"
    );
    let file_id = made["fileId"].as_str().expect("a file");
    let got = ts
        .client
        .get(&format!("{TEST_WS}/containers/{board}/files/{file_id}"))
        .await;
    got.check_ok();
    assert_eq!(got.body, b"kept");
    commit(&ts.client, left["id"].as_str().expect("an id"))
        .await
        .check_status(StatusCode::NOT_FOUND);
    ts.teardown().await;
}

/// The bucket's key of the object an opened upload's `PUT` sends.
fn key_of(opened: &Value) -> String {
    let url = opened["put"]["url"].as_str().expect("a URL");
    let path = url.split('?').next().expect("a path");
    let after_bucket = path.splitn(5, '/').nth(4).expect("a key after the bucket");
    after_bucket.to_owned()
}
