//! No signed URL, signature, access key or secret reaches a line of the log on any path
//! that signs: the bucket's signed uploads (`SigV4` presigned `PUT`s of one part and of
//! many, and their completion), the server's own requests to the bucket, the reads of
//! the file the upload made, and mail through Amazon SES.
//!
//! A binary of its own: one global `TRACE` subscriber, without `main.rs`'s filter,
//! hears every thread of the process, the blocking ones included, which a subscriber of
//! one thread would miss.

#[path = "api/common.rs"]
mod common;
#[path = "api/fake_provider.rs"]
mod fake_provider;
#[path = "api/fake_s3.rs"]
mod fake_s3;

use std::sync::{Arc, Mutex};

use fvoci_model::{BLOB_PART_BYTES, ContainerVisibility};
use serde_json::{Value, json};

use common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS};
use fake_provider::{FakeProvider, Provider, SES_ACCESS_KEY, SES_SECRET};
use fake_s3::{FakeS3, put_signed};

/// What the subscriber writes.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("lock poisoned")).into_owned()
    }
}

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("lock poisoned")
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The `X-Amz-Signature` of a presigned URL.
fn signature_of(url: &str) -> String {
    let (_, query) = url.split_once('?').expect("a signed query");
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("X-Amz-Signature="))
        .expect("a signature in the URL")
        .to_owned()
}

/// Opens a signed upload of `size` bytes named `name` on `board`.
async fn open(client: &Client, board: &str, name: &str, size: usize) -> Value {
    client
        .post(
            &format!("{TEST_WS}/signed-uploads"),
            &json!({"containerId": board, "name": name, "size": size, "contentType": "text/plain"}),
        )
        .await
        .created_json()
}

/// Commits the signed upload `id` with `etags` and returns its file.
async fn commit(client: &Client, id: &str, etags: &[String]) -> String {
    let made: Value = client
        .post(
            &format!("{TEST_WS}/signed-uploads/{id}/commit"),
            &json!({"etags": etags}),
        )
        .await
        .ok_json();
    made["fileId"].as_str().expect("a file").to_owned()
}

/// Sends a file of one part and one of two through signed uploads, reads both back, and
/// returns the signatures of every URL the server signed.
async fn upload_signed(client: &Client, board: &str) -> Vec<String> {
    let mut signatures = Vec::new();
    let one = open(client, board, "one.txt", 5).await;
    signatures.push(signature_of(one["put"]["url"].as_str().expect("a URL")));
    let (status, _) = put_signed(&one["put"], b"hello".to_vec()).await;
    assert!(status.is_success(), "the part is sent: {status}");
    let one_file = commit(client, one["id"].as_str().expect("an id"), &[]).await;

    let mut bytes = vec![b'a'; BLOB_PART_BYTES];
    bytes.extend_from_slice(b"tail");
    let two = open(client, board, "two.txt", bytes.len()).await;
    let id = two["id"].as_str().expect("an id");
    let signed: Value = client
        .post(
            &format!("{TEST_WS}/signed-uploads/{id}/urls"),
            &json!({"parts": [1, 2]}),
        )
        .await
        .ok_json();
    let mut etags = Vec::new();
    let requests = signed["requests"].as_array().expect("requests");
    for (request, part) in requests.iter().zip(bytes.chunks(BLOB_PART_BYTES)) {
        signatures.push(signature_of(request["url"].as_str().expect("a URL")));
        let (status, etag) = put_signed(request, part.to_vec()).await;
        assert!(status.is_success(), "a part is sent: {status}");
        etags.push(etag);
    }
    let two_file = commit(client, id, &etags).await;

    for (file, expected) in [(one_file, b"hello".as_slice()), (two_file, &bytes)] {
        let got = client
            .get(&format!("{TEST_WS}/containers/{board}/files/{file}"))
            .await;
        got.check_ok();
        assert_eq!(got.body, expected, "the file reads back");
    }
    signatures
}

#[tokio::test]
async fn no_path_that_signs_logs_a_signature_a_key_or_a_secret() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("the only subscriber");

    let s3 = FakeS3::start().await;
    let mut bucket = s3.config();
    bucket.public_url = format!("http://{}/{}", s3.endpoint(), bucket.bucket);
    let mut forbidden = vec![
        bucket.access_key_id.clone(),
        bucket.secret_access_key.clone(),
        SES_ACCESS_KEY.to_owned(),
        SES_SECRET.to_owned(),
        "X-Amz-Signature".to_owned(),
        "Signature=".to_owned(),
    ];
    let mail = FakeProvider::start().await;
    let ts = Setup::native()
        .s3(bucket)
        .mail(mail.settings(Provider::Ses))
        .start()
        .await
        .init_basic()
        .await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    forbidden.extend(upload_signed(&ts.client, &board.id).await);
    ts.anonymous()
        .post(
            "/password-reset/request",
            &json!({"email": "user1@sample.com"}),
        )
        .await
        .check_no_content();
    let sent = mail.taken(1).await;
    assert!(sent[0].signed, "SES took a signed request");
    ts.teardown().await;
    mail.stop();

    let log = captured.text();
    assert!(
        log.contains("signed-uploads") && log.contains("password-reset"),
        "the requests are in the log that was caught"
    );
    for secret in &forbidden {
        let line = log.lines().find(|line| line.contains(secret.as_str()));
        assert!(line.is_none(), "{secret:?} is in the log: {line:?}");
    }
}
