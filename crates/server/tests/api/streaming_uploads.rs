//! Wave 24B streaming-upload, R2 10 MiB guard, blob dedup, TUS v1.0.0, and O(1) RSS proofs.

mod spooled;

use std::sync::Arc;
use std::time::{Duration, Instant};

use ContainerVisibility::Open;
use bytes::Bytes;
use futures_util::stream;
use fvoci_model::{BLOB_PART_BYTES, ContainerVisibility};
use fvoci_server::storage::{S3Files, StorageError, validate_r2_part_sizes};
use reqwest::{Body, Method, StatusCode};
use sha2::{Digest as _, Sha256};
use tokio::sync::{Barrier, Notify, mpsc};

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::fake_s3::FakeS3;
use crate::uploads::{
    configure_s3, decode_file_name, tus_checksum, tus_create_file, tus_head, tus_patch,
    tus_upload_file,
};

const MIB: usize = 1024 * 1024;
const MIB_U64: u64 = 1024 * 1024;
const MIB_I64: i64 = 1024 * 1024;
const BLOB_PART_U64: u64 = 10 * MIB_U64;
const BOUNDARY: &str = "----fvociStreamTestBoundary24B";

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyFraming {
    FixedLength,
    Chunked,
}

/// What feeds the body of a request that is streamed.
type Feed = mpsc::Sender<Result<Bytes, std::io::Error>>;

fn pattern(size: usize, seed: u8) -> Vec<u8> {
    let byte = |i: usize| (i.wrapping_mul(31) + usize::from(seed) + (i >> 12)) % 251;
    (0..size)
        .map(|i| u8::try_from(byte(i)).expect("byte"))
        .collect()
}

fn multipart_prefix(filename: &str) -> Vec<u8> {
    let prefix = format!(
        "--{BOUNDARY}\r\n\
         Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n"
    );
    prefix.into_bytes()
}

/// A request that sends a file to the board, whose body is of this module's boundary.
fn multipart_request(client: &Client, board_id: &str) -> reqwest::RequestBuilder {
    let files = format!("{TEST_WS}/containers/{board_id}/files");
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    let request = client.request(Method::POST, &files);
    request.header("Content-Type", content_type)
}

/// Feeds the body of a streamed request its next bytes.
async fn feed(tx: &Feed, bytes: Vec<u8>) {
    let fed = tx.send(Ok(Bytes::from(bytes))).await;
    fed.expect("the body is still read");
}

/// Opens an upload of a file of the board in parts, of `size` bytes, as the first user:
/// the upload's identifier.
async fn opened(ts: &TestServer, board_id: &str, name: &str, size: usize) -> String {
    let created = tus_create_file(&ts.client, TEST_WORKSPACE_ID, board_id, name, size).await;
    created.check_created();
    created.header("fvoci-upload-id")
}

/// Sends the upload the bytes at the offset, with no checksum, as the first user.
async fn patch(ts: &TestServer, uid: &str, offset: usize, slice: &[u8]) -> ApiResponse {
    tus_patch(&ts.client, TEST_WORKSPACE_ID, uid, offset, slice, None).await
}

/// The offset the server says the upload is at.
async fn offset_of(ts: &TestServer, uid: &str) -> String {
    let head = tus_head(&ts.client, TEST_WORKSPACE_ID, uid).await;
    head.header("upload-offset")
}

/// Uploads a file to the board in parts, as the first user: the file's identifier.
async fn tus_file(ts: &TestServer, board_id: &str, name: &str, data: &[u8]) -> String {
    let uploaded = tus_upload_file(&ts.client, TEST_WORKSPACE_ID, board_id, name, data);
    uploaded.await.0
}

/// What the first user downloads as the file of the board.
async fn downloaded(ts: &TestServer, board_id: &str, file_id: &str) -> ApiResponse {
    let path = format!("{TEST_WS}/containers/{board_id}/files/{file_id}");
    ts.client.get(&path).await
}

fn multipart_suffix() -> Vec<u8> {
    format!("\r\n--{BOUNDARY}--\r\n").into_bytes()
}

/// Streams a single-request `POST /containers/{board}/files` with exact `Content-Length`
/// or chunked encoding, generating payload bytes on the fly.
fn generated_multipart_request(
    client: &Client,
    board_id: &str,
    filename: &str,
    payload_bytes: u64,
    seed: u8,
    framing: BodyFraming,
) -> reqwest::RequestBuilder {
    let prefix = Bytes::from(multipart_prefix(filename));
    let suffix = Bytes::from(multipart_suffix());
    let total_len = u64::try_from(prefix.len()).expect("prefix len")
        + payload_bytes
        + u64::try_from(suffix.len()).expect("suffix len");

    // Fixed 1 MiB chunk template reused across the whole stream (O(1) client RAM too).
    let chunk_template = Bytes::from(pattern(MIB, seed));
    let body_stream = stream::unfold(
        (Some(prefix), payload_bytes, Some(suffix), chunk_template),
        |(mut pre, mut rem, mut suf, tmpl)| async move {
            if let Some(p) = pre.take() {
                return Some((Ok::<Bytes, std::io::Error>(p), (None, rem, suf, tmpl)));
            }
            if rem > 0 {
                let cap = u64::try_from(tmpl.len()).expect("template len");
                let take = usize::try_from(rem.min(cap)).expect("take len");
                rem -= u64::try_from(take).expect("take u64");
                return Some((Ok(tmpl.slice(..take)), (None, rem, suf, tmpl)));
            }
            if let Some(s) = suf.take() {
                return Some((Ok(s), (None, 0, None, tmpl)));
            }
            None
        },
    );

    let mut req = multipart_request(client, board_id);
    if framing == BodyFraming::FixedLength {
        req = req.header("Content-Length", total_len.to_string());
    }
    req.timeout(Duration::from_secs(600))
        .body(Body::wrap_stream(body_stream))
}

async fn org_store(ts: &TestServer) -> fvoci_store::Store {
    let org_id = crate::oidc::org_of(ts).await;
    ts.app.store().for_org(&org_id).expect("org store")
}

async fn org_counters(ts: &TestServer) -> fvoci_store::OrgStorageCounters {
    let store = org_store(ts).await;
    store.org_storage_counters().await.expect("counters")
}

/// The bytes the organization holds back for uploads that are not done.
async fn reserved(ts: &TestServer) -> i64 {
    org_counters(ts).await.reserved_bytes
}

async fn aborted_metric(ts: &TestServer, reason: &str) -> f64 {
    let scraped = crate::metrics::scrape(ts).await;
    let labels = [("reason", reason)];
    let aborted = crate::metrics::sample(&scraped, "fvoci_uploads_aborted_total", &labels);
    aborted.unwrap_or(0.0)
}

async fn delete_and_purge(ts: &TestServer, board_id: &str) {
    let board = format!("{TEST_WS}/containers/{board_id}");
    ts.client.delete(&board).await.check_no_content();
    let purged = ts.app.store().purge_trash(i64::MAX).await;
    purged.expect("purge trash");
    let removed = ts.app.remove_doomed_objects(i64::MAX).await;
    removed.expect("remove doomed");
}

async fn post_multipart_bytes(
    client: &Client,
    board_id: &str,
    name: &str,
    data: Vec<u8>,
) -> ApiResponse {
    let mut body = multipart_prefix(name);
    body.extend_from_slice(&data);
    body.extend_from_slice(&multipart_suffix());
    Client::send(multipart_request(client, board_id).body(body)).await
}

fn spawn_stream_upload(
    client: &Client,
    board_id: &str,
) -> (Feed, tokio::task::JoinHandle<ApiResponse>) {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    let body = Body::wrap_stream(stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }));
    let req = multipart_request(client, board_id).body(body);
    (tx, tokio::spawn(async move { Client::send(req).await }))
}

async fn wait_until(mut cond: impl AsyncFnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if cond().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn r2_equal_part_guard_rejects_unequal_non_trailing_parts_on_fake_s3_and_s3_files() {
    // 1. Pure guard unit checks.
    assert!(validate_r2_part_sizes(&[10 * MIB_U64, 10 * MIB_U64, 1]).is_ok());
    assert!(validate_r2_part_sizes(&[10 * MIB_U64, 10 * MIB_U64]).is_ok());
    let unequal = validate_r2_part_sizes(&[6 * MIB_U64, 7 * MIB_U64, 1]);
    assert!(matches!(unequal, Err(StorageError::InvalidPart(_))));
    let small = validate_r2_part_sizes(&[4 * MIB_U64, 1024]);
    assert!(matches!(small, Err(StorageError::InvalidPart(_))));

    // 2. Direct negative test against S3Files AND FakeS3 HTTP harness.
    let s3 = FakeS3::start().await;
    let client = S3Files::new(&s3.config()).expect("S3Files");
    let key = "blobs/r2-negative-guard";
    let mp_id = client.create_multipart(key).await;
    let mp_id = mp_id.expect("create multipart");
    let part = |fill: u8, size: usize| vec![Bytes::from(vec![fill; size])];
    let e1 = client.put_part(key, &mp_id, 0, part(b'1', 6 * MIB)).await;
    let e1 = e1.expect("p1");
    let e2 = client.put_part(key, &mp_id, 1, part(b'2', 7 * MIB)).await;
    let e2 = e2.expect("p2");
    let e3 = client.put_part(key, &mp_id, 2, part(b'3', MIB)).await;
    let e3 = e3.expect("p3");

    let (parts, sizes) = (
        vec![e1.clone(), e2.clone(), e3.clone()],
        [6 * MIB_U64, 7 * MIB_U64, MIB_U64],
    );
    let done = client.complete_multipart_with_sizes(key, &mp_id, parts, Some(&sizes));
    let err = done
        .await
        .expect_err("S3Files must reject unequal non-trailing parts");
    assert!(matches!(err, StorageError::InvalidPart(_)), "got {err:?}");

    let xml = format!(
        "<CompleteMultipartUpload><Part><PartNumber>1</PartNumber><ETag>{e1}</ETag></Part>\
         <Part><PartNumber>2</PartNumber><ETag>{e2}</ETag></Part>\
         <Part><PartNumber>3</PartNumber><ETag>{e3}</ETag></Part></CompleteMultipartUpload>"
    );
    let complete = format!(
        "http://{}/fvoci-fake-bucket/{key}?uploadId={mp_id}",
        s3.endpoint()
    );
    let raw = reqwest::Client::new().post(complete).body(xml).send().await;
    let raw = raw.expect("raw complete request");
    // FakeS3 must enforce R2's 400 `InvalidPart`.
    assert_eq!(raw.status(), StatusCode::BAD_REQUEST, "FakeS3's 400");
    assert!(raw.text().await.unwrap().contains("InvalidPart"));

    let aborted = client.abort_multipart(key, &mp_id).await;
    aborted.expect("cleanup abort");
    assert_eq!(s3.open_multipart_count(), 0);
}

async fn s3_server() -> (FakeS3, TestServer, fvoci_model::Container) {
    let s3 = FakeS3::start().await;
    let setup = Setup::native().s3(s3.config());
    let ts = setup.start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    (s3, ts, board)
}

fn tus_tail_lens(ts: &TestServer, uid: &str) -> Vec<u64> {
    let prefix = format!("{uid}.");
    let tails = std::fs::read_dir(ts.app.config().tmp_dir().join("tus-tails"));
    let tails = tails.ok().into_iter().flatten().filter_map(Result::ok);
    let tails = tails.filter(|e| e.file_name().to_string_lossy().starts_with(&prefix));
    tails
        .map(|e| e.metadata().expect("tail meta").len())
        .collect()
}

async fn patch_checked(client: &Client, uid: &str, offset: usize, slice: &[u8]) -> ApiResponse {
    let cs = tus_checksum(slice);
    let resp = tus_patch(client, TEST_WORKSPACE_ID, uid, offset, slice, Some(&cs)).await;
    resp.check_no_content();
    resp
}

#[tokio::test]
async fn blob_dedup_hit_and_miss_both_sides_of_10mib_and_zero_put_on_short_hit() {
    let (s3, ts, board) = s3_server().await;
    let store = org_store(&ts).await;

    // Short (<= 10 MiB): miss uses 1 PutObject; hit via TUS uses 0 PutObject and 0 GET.
    let short_data = pattern(512 * 1024, 1);
    let c0 = s3.counts();
    let r1 = crate::files::upload(&ts.client, &board.id, "short1.bin", &short_data).await;
    r1.check_created();
    let f1 = crate::files::uploaded_id(&r1);
    let c1 = s3.counts();
    assert_eq!(c1.puts - c0.puts, 1);
    let others = c1.multipart_creates - c0.multipart_creates + c1.gets - c0.gets;
    assert_eq!(others, 0);
    let f2 = tus_file(&ts, &board.id, "short2.bin", &short_data).await;
    let c2 = s3.counts();
    let creates = c2.multipart_creates - c1.multipart_creates;
    assert_eq!(c2.puts - c1.puts + creates + c2.gets - c1.gets, 0);
    let rec1 = store.get_file_record(&board.id, &f1).await.unwrap();
    let rec2 = store.get_file_record(&board.id, &f2).await.unwrap();
    assert_eq!((&rec1.blob_id, &rec1.path), (&rec2.blob_id, &rec2.path));
    assert!(rec1.path.starts_with("blobs/"));
    let both_short = i64::try_from(short_data.len() * 2).unwrap();
    assert_eq!(org_counters(&ts).await.used_bytes, both_short);

    // Long (> 10 MiB): miss flushes [10 MiB, 2 MiB]; hit deduplicates and removes duplicate object.
    let b1 = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let b2 = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let long_data = pattern(12 * MIB, 2);
    let l1 = tus_file(&ts, &b1.id, "long1.bin", &long_data).await;
    let c3 = s3.counts();
    let creates = c3.multipart_creates - c2.multipart_creates;
    assert_eq!((creates, c3.gets - c2.gets), (1, 0));
    let lrec1 = store.get_file_record(&b1.id, &l1).await.unwrap();
    let parts = s3.recorded_part_sizes(&lrec1.path);
    assert_eq!(parts, Some(vec![BLOB_PART_BYTES, 2 * MIB]));

    let r_l2 = crate::files::upload(&ts.client, &b2.id, "long2.bin", &long_data).await;
    r_l2.check_created();
    let l2 = crate::files::uploaded_id(&r_l2);
    assert!(s3.counts().deletes > c3.deletes);
    let lrec2 = store.get_file_record(&b2.id, &l2).await.unwrap();
    assert_eq!(lrec1.blob_id, lrec2.blob_id);
    let expected_all = i64::try_from(short_data.len() * 2 + long_data.len() * 2).unwrap();
    assert_eq!(org_counters(&ts).await.used_bytes, expected_all);

    // ref_count 2 -> 1 keeps canonical object; 1 -> 0 deletes it and reclaims used_bytes.
    let del_before = s3.counts().deletes;
    delete_and_purge(&ts, &b1.id).await;
    assert_eq!(s3.counts().deletes, del_before);
    let dl = downloaded(&ts, &b2.id, &l2).await;
    dl.check_ok();
    assert_eq!(Sha256::digest(&dl.body), Sha256::digest(&long_data));
    delete_and_purge(&ts, &b2.id).await;
    assert_eq!(s3.counts().deletes, del_before + 1);
    assert_eq!(org_counters(&ts).await.used_bytes, both_short);
    ts.teardown().await;
}

#[tokio::test]
async fn tus_aligned_and_unaligned_patches_flush_strict_10mib_r2_parts() {
    let (s3, ts, board) = s3_server().await;
    let store = org_store(&ts).await;

    // 1. Aligned 10 MiB + 10 MiB = 20 MiB.
    let aligned = pattern(20 * MIB, 3);
    let aid = tus_file(&ts, &board.id, "aligned.bin", &aligned).await;
    let arec = store.get_file_record(&board.id, &aid).await.unwrap();
    let parts = s3.recorded_part_sizes(&arec.path);
    assert_eq!(parts, Some(vec![BLOB_PART_BYTES, BLOB_PART_BYTES]));

    // 2. Unaligned 7 + 7 + 3 MiB = 17 MiB -> strictly [10 MiB, 7 MiB].
    let unaligned = pattern(17 * MIB, 4);
    let uid = opened(&ts, &board.id, "unaligned.bin", unaligned.len()).await;

    let p0 = s3.counts().multipart_parts;
    patch_checked(&ts.client, &uid, 0, &unaligned[..7 * MIB]).await;
    assert_eq!(s3.counts().multipart_parts, p0);
    assert_eq!(tus_tail_lens(&ts, &uid), vec![7 * MIB_U64]);

    patch_checked(&ts.client, &uid, 7 * MIB, &unaligned[7 * MIB..14 * MIB]).await;
    assert_eq!(s3.counts().multipart_parts, p0 + 1);
    assert_eq!(tus_tail_lens(&ts, &uid), vec![4 * MIB_U64]);

    let done = patch_checked(&ts.client, &uid, 14 * MIB, &unaligned[14 * MIB..]).await;
    let file_id = done.header("fvoci-file-id");
    assert_eq!(decode_file_name(&done), "unaligned.bin");
    let tails = tus_tail_lens(&ts, &uid);
    assert!(tails.is_empty(), "residual tail removed on completion");

    let urec = store.get_file_record(&board.id, &file_id).await.unwrap();
    let parts = s3.recorded_part_sizes(&urec.path);
    assert_eq!(parts, Some(vec![BLOB_PART_BYTES, 7 * MIB]));
    let dl = downloaded(&ts, &board.id, &file_id).await;
    dl.check_ok();
    assert_eq!(Sha256::digest(&dl.body), Sha256::digest(&unaligned));
    ts.teardown().await;
}

#[tokio::test]
async fn tus_concurrent_patch_409_and_460_before_flush_and_racing_identical_uploads() {
    let (s3, ts, board) = s3_server().await;

    // 1. 460 Checksum Mismatch on a full 10 MiB slice BEFORE flushing any S3 part.
    let uid = opened(&ts, &board.id, "cs.bin", 12 * MIB).await;
    let p_before = s3.counts().multipart_parts;
    let (full, wrong) = (vec![b'x'; BLOB_PART_BYTES], tus_checksum(b"wrong-digest"));
    let bad = tus_patch(&ts.client, TEST_WORKSPACE_ID, &uid, 0, &full, Some(&wrong)).await;
    bad.check_status(StatusCode::from_u16(460).unwrap());
    let flushed = s3.counts().multipart_parts;
    assert_eq!(flushed, p_before, "460 must abort before flushing S3 part");
    assert_eq!(offset_of(&ts, &uid).await, "0");

    // 2. Concurrent PATCH -> second caller gets 409 Conflict while first holds the PG lease.
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(2);
    let first_started = Arc::new(Notify::new());
    let first_started_tx = Arc::clone(&first_started);
    let first_body = Body::wrap_stream(stream::unfold(
        (rx, Some(first_started_tx)),
        |(mut rx, started)| async move {
            if let Some(n) = started {
                n.notify_one();
            }
            rx.recv().await.map(|item| (item, (rx, None)))
        },
    ));
    let first_req = ts
        .client
        .request(Method::PATCH, &format!("{TEST_WS}/uploads/{uid}"));
    let first_req = first_req
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Offset", "0")
        .header("Content-Type", "application/offset+octet-stream")
        .body(first_body);
    let first_task = tokio::spawn(async move { Client::send(first_req).await });
    first_started.notified().await;
    tx.send(Ok(Bytes::from_static(b"hello"))).await.unwrap();
    // Wait briefly until first PATCH has acquired the DB lease.
    tokio::time::sleep(Duration::from_millis(80)).await;
    let second = patch(&ts, &uid, 0, b"world").await;
    second.check_status(StatusCode::CONFLICT);
    drop(tx);
    first_task.await.unwrap().check_no_content();
    assert_eq!(offset_of(&ts, &uid).await, "5");

    // 3. Racing identical single-request uploads share one canonical blob.
    let payload = Arc::new(pattern(256 * 1024, 9));
    let barrier = Arc::new(Barrier::new(2));
    let mut racers = Vec::new();
    for name in ["race-a.bin", "race-b.bin"] {
        let c = ts.client.clone();
        let bid = board.id.clone();
        let data = Arc::clone(&payload);
        let b = Arc::clone(&barrier);
        racers.push(tokio::spawn(async move {
            b.wait().await;
            let resp = crate::files::upload(&c, &bid, name, &data).await;
            resp.check_created();
            crate::files::uploaded_id(&resp)
        }));
    }
    let id_a = racers.remove(0).await.unwrap();
    let id_b = racers.remove(0).await.unwrap();
    let store = org_store(&ts).await;
    let rec_a = store.get_file_record(&board.id, &id_a).await.unwrap();
    let rec_b = store.get_file_record(&board.id, &id_b).await.unwrap();
    // Racing identical uploads share one blob.
    assert_eq!(rec_a.blob_id, rec_b.blob_id, "one blob for both");
    ts.teardown().await;
}

#[tokio::test]
async fn per_file_413_declared_and_undeclared_aborts_multipart_and_cleans_up() {
    let s3 = FakeS3::start().await;
    let setup = Setup::native().metrics_at("127.0.0.1:0").s3(s3.config());
    let setup = setup.configure(|c| {
        c.max_file_bytes = 12 * MIB_I64;
        c.max_org_storage_bytes = 256 * MIB_U64;
    });
    let ts = setup.start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Open).await;

    // 1. Declared Content-Length over ceiling -> 413 before creating any S3 multipart.
    let c0 = s3.counts();
    let declared =
        post_multipart_bytes(&ts.client, &board.id, "decl.bin", vec![b'd'; 13 * MIB]).await;
    declared.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(declared.error_reason(), "file_too_large");
    assert_eq!(s3.counts().multipart_creates, c0.multipart_creates);
    assert_eq!(reserved(&ts).await, 0);

    // 2. Undeclared chunked stream crosses 10 MiB (flushes S3 Part 1!) then hits 12 MiB ceiling -> 413 + abort.
    let aborts_before = s3.counts().multipart_aborts;
    let (name, size, chunked) = ("undecl.bin", 13 * MIB_U64, BodyFraming::Chunked);
    let undeclared = generated_multipart_request(&ts.client, &board.id, name, size, 6, chunked);
    let undeclared = Client::send(undeclared).await;
    undeclared.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(undeclared.error_reason(), "file_too_large");
    // A 413 in the middle of the stream must abort the S3 multipart.
    assert_eq!(s3.open_multipart_count(), 0, "the multipart is aborted");
    let aborts = s3.counts().multipart_aborts;
    assert!(aborts > aborts_before, "AbortMultipartUpload called");
    assert_eq!(reserved(&ts).await, 0, "reservation released on 413");
    assert!(aborted_metric(&ts, "payload_too_large").await >= 1.0);

    // 3. TUS PATCH overflow past declared Upload-Length after flushing 10 MiB Part 1 -> 413 + abort + tail removed.
    let uid = opened(&ts, &board.id, "over.bin", 11 * MIB).await;
    let first = patch(&ts, &uid, 0, &vec![b'a'; BLOB_PART_BYTES]).await;
    first.check_no_content();
    assert_eq!(s3.open_multipart_count(), 1);
    let over = patch(&ts, &uid, BLOB_PART_BYTES, &vec![b'b'; 2 * MIB]).await;
    over.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        s3.open_multipart_count(),
        0,
        "TUS 413 must abort S3 multipart"
    );
    assert_eq!(reserved(&ts).await, 0, "TUS 413 must release reservation");
    let tails = tus_tail_lens(&ts, &uid);
    assert!(tails.is_empty(), "TUS 413 must delete staged tails");
    ts.teardown().await;
}

#[tokio::test]
async fn kill_client_mid_part_releases_reservation_aborts_multipart_and_counts_metric() {
    let s3 = FakeS3::start().await;
    let setup = Setup::native().metrics_at("127.0.0.1:0").s3(s3.config());
    let ts = setup.start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let (tx, client_task) = spawn_stream_upload(&ts.client, &board.id);

    // Push prefix + 10 MiB + 64 KiB so the server opens an S3 multipart upload, flushes Part 1,
    // and holds a storage reservation, then keep the channel open.
    feed(&tx, multipart_prefix("killed.bin")).await;
    feed(&tx, vec![b'k'; BLOB_PART_BYTES]).await;
    feed(&tx, vec![b'k'; 64 * 1024]).await;

    wait_until(async || s3.open_multipart_count() == 1 && reserved(&ts).await > 0).await;
    // The multipart must be open before the client is killed.
    assert_eq!(s3.open_multipart_count(), 1, "the multipart is open");
    assert!(reserved(&ts).await > 0, "reservation must be held");

    // Kill the client mid-part!
    client_task.abort();
    drop(tx);

    wait_until(async || s3.open_multipart_count() == 0 && reserved(&ts).await == 0).await;
    // The multipart is aborted immediately on disconnect.
    assert_eq!(s3.open_multipart_count(), 0, "the multipart is aborted");
    assert_eq!(reserved(&ts).await, 0, "reservation released on disconnect");
    assert!(s3.counts().multipart_aborts >= 1);
    let counted = aborted_metric(&ts, "client_disconnect").await;
    assert!(counted >= 1.0, "client_disconnect abort metric incremented");
    ts.teardown().await;
}

#[tokio::test]
async fn planted_stale_multipart_is_aborted_by_sweep_and_counted_by_metric() {
    let s3 = FakeS3::start().await;
    let setup = Setup::native().metrics_at("127.0.0.1:0").s3(s3.config());
    let ts = setup.start().await.init_basic().await;
    s3.plant_multipart("blobs/stale-orphan-uuid", "stale-mp-id-42");
    assert_eq!(s3.open_multipart_count(), 1);
    let now = fvoci_server::auth::now_millis();
    ts.app.clean_up_uploads(now).await.expect("cleanup");
    // The sweep aborted the stale multipart that was planted.
    assert_eq!(s3.open_multipart_count(), 0, "the planted one is aborted");
    let counts = s3.counts();
    assert!(
        counts.list_multiparts >= 1,
        "sweep called ListMultipartUploads"
    );
    assert!(
        counts.multipart_aborts >= 1,
        "sweep called AbortMultipartUpload"
    );
    let counted = aborted_metric(&ts, "orphan_multipart").await;
    assert!(counted >= 1.0, "orphan_multipart abort metric incremented");
    ts.teardown().await;
}

#[tokio::test]
async fn concurrent_large_uploads_over_cap_return_429_with_retry_after() {
    let s3 = FakeS3::start().await;
    let setup = Setup::native().s3(s3.config()).configure(|c| {
        c.uploads.max_concurrent_large_uploads = 2;
        c.uploads.max_concurrent_large_uploads_per_org = 1;
    });
    let ts = setup.start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Open).await;
    let (tx, holder) = spawn_stream_upload(&ts.client, &board.id);
    feed(&tx, multipart_prefix("holder.bin")).await;
    feed(&tx, vec![b'h'; BLOB_PART_BYTES]).await;
    feed(&tx, vec![b'h'; 4096]).await;

    wait_until(async || s3.open_multipart_count() > 0).await;
    // The holder must acquire the slot of a large upload.
    assert_eq!(s3.open_multipart_count(), 1, "the holder has the slot");
    let retry_after = |busy: &ApiResponse| {
        let after = busy.header("retry-after").parse::<u64>();
        after.expect("Retry-After")
    };

    // Second concurrent large upload via TUS PATCH (> 10 MiB) -> 429 with Retry-After.
    let tus_id = opened(&ts, &board.id, "second.bin", 11 * MIB).await;
    let busy_tus = patch(&ts, &tus_id, 0, b"probe").await;
    busy_tus.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(busy_tus.error_reason(), "uploads_busy");
    assert!(retry_after(&busy_tus) >= 1);

    // Second concurrent large upload via declared-Content-Length uploadFile -> 429 with Retry-After.
    let (name, large) = ("second-single.bin", vec![b's'; 11 * MIB]);
    let busy_single = post_multipart_bytes(&ts.client, &board.id, name, large).await;
    busy_single.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(busy_single.error_reason(), "uploads_busy");
    assert!(retry_after(&busy_single) >= 1);

    // Finish first upload and verify slot is freed.
    feed(&tx, multipart_suffix()).await;
    drop(tx);
    holder.await.unwrap().check_created();
    patch(&ts, &tus_id, 0, b"after").await.check_no_content();
    let ended = crate::uploads::tus_terminate(&ts.client, TEST_WORKSPACE_ID, &tus_id).await;
    ended.check_no_content();
    ts.teardown().await;
}

fn vm_hwm_mib() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("/proc/self/status");
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            let kib: f64 = rest
                .split_whitespace()
                .next()
                .expect("VmHWM number")
                .parse()
                .expect("numeric VmHWM");
            return kib / 1024.0;
        }
    }
    panic!("VmHWM not found in /proc/self/status");
}

/// Streams generated 100 MiB, 1 GiB, and 5 GiB bodies on the fly through BOTH single-request
/// `uploadFile` and TUS v1.0.0 into real S3, verifying O(1) peak RSS (`VmHWM`).
#[tokio::test]
#[ignore = "needs an S3-compatible server: set FVOCI_S3_TEST_ENDPOINT and FVOCI_S3_TEST_BUCKET"]
async fn o1_memory_proof_100mb_1gb_5gb_single_and_tus() {
    let ts = Setup::native()
        .configure(|c| {
            let bucket = std::env::var("FVOCI_S3_TEST_BUCKET").expect("FVOCI_S3_TEST_BUCKET");
            configure_s3(c, &bucket);
            c.file_storage_s3.timeout_ms = 120_000;
            c.max_file_bytes = 6 * 1024 * MIB_I64;
            c.max_org_storage_bytes = 30 * 1024 * MIB_U64;
            c.max_pending_upload_bytes = 12 * 1024 * MIB_U64;
            c.uploads.max_in_flight_s3_parts = 4;
        })
        .start()
        .await
        .init_basic()
        .await;
    let sizes: [(&str, u64); 3] = [
        ("100MiB", 100 * MIB_U64),
        ("1GiB", 1024 * MIB_U64),
        ("5GiB", 5 * 1024 * MIB_U64),
    ];

    let mut single_hwms = Vec::new();
    let mut tus_hwms = Vec::new();
    let reusable_10m = pattern(BLOB_PART_BYTES, 11);
    let reusable_10m_cs = tus_checksum(&reusable_10m);

    for (idx, (label, bytes)) in sizes.iter().enumerate() {
        let single_board = ts
            .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
            .await;
        // 1. Single-request uploadFile streaming.
        let t0 = Instant::now();
        let resp = Client::send(generated_multipart_request(
            &ts.client,
            &single_board.id,
            &format!("single-{label}.bin"),
            *bytes,
            u8::try_from(idx + 1).unwrap(),
            BodyFraming::FixedLength,
        ))
        .await;
        resp.check_created();
        let elapsed = t0.elapsed().as_secs_f64();
        let hwm = vm_hwm_mib();
        let size_mib = f64::from(u32::try_from(*bytes / MIB_U64).unwrap_or(u32::MAX));
        let mib_s = size_mib / elapsed.max(0.001);
        eprintln!("[O1-PROOF] single {label}: {elapsed:.2}s ({mib_s:.1} MiB/s) VmHWM={hwm:.2} MiB");
        single_hwms.push(hwm);
        delete_and_purge(&ts, &single_board.id).await;

        // 2. TUS v1.0.0 streaming in 10 MiB PATCH slices.
        let tus_board = ts
            .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
            .await;
        let t1 = Instant::now();
        let created = tus_create_file(
            &ts.client,
            TEST_WORKSPACE_ID,
            &tus_board.id,
            &format!("tus-{label}.bin"),
            usize::try_from(*bytes).unwrap(),
        )
        .await;
        created.check_created();
        let uid = created.header("fvoci-upload-id");
        let mut offset = 0_u64;
        while offset < *bytes {
            let take = usize::try_from((*bytes - offset).min(BLOB_PART_U64)).unwrap();
            let (slice, cs) = if take == BLOB_PART_BYTES {
                (reusable_10m.as_slice(), reusable_10m_cs.clone())
            } else {
                (&reusable_10m[..take], tus_checksum(&reusable_10m[..take]))
            };
            tus_patch(
                &ts.client,
                TEST_WORKSPACE_ID,
                &uid,
                usize::try_from(offset).unwrap(),
                slice,
                Some(&cs),
            )
            .await
            .check_no_content();
            offset += u64::try_from(take).unwrap();
        }
        let tus_elapsed = t1.elapsed().as_secs_f64();
        let tus_hwm = vm_hwm_mib();
        let tus_mib_s = size_mib / tus_elapsed.max(0.001);
        eprintln!(
            "[O1-PROOF] tus    {label}: {tus_elapsed:.2}s ({tus_mib_s:.1} MiB/s) VmHWM={tus_hwm:.2} MiB"
        );
        tus_hwms.push(tus_hwm);
        delete_and_purge(&ts, &tus_board.id).await;
    }

    assert!(
        single_hwms[2] <= single_hwms[0] + 96.0,
        "single-request VmHWM must not grow with file size: {single_hwms:?}"
    );
    assert!(
        tus_hwms[2] <= tus_hwms[0] + 96.0,
        "TUS VmHWM must not grow with file size: {tus_hwms:?}"
    );
    ts.teardown().await;
}
