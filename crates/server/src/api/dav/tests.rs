//! Regression tests for WebDAV `PUT`, XML body idle timeouts (A2-2), and non-blocking
//! S3 `AbortMultipartUpload` release of `LargeUploadSlot` and org quota reservations.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::StatusCode;
use bytes::Bytes;
use futures_util::StreamExt as _;
use futures_util::stream;
use fvoci_model::BLOB_PART_BYTES;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use super::read_bounded_xml_with_timeout;
use super::read_write::write_body_into_sink;
use crate::app::{App, BlobCapture, StreamingBlobSink};
use crate::config::S3Config;

#[tokio::test]
async fn read_bounded_xml_times_out_on_stalled_stream_with_408() {
    let stalled = Body::from_stream(stream::pending::<Result<Bytes, std::io::Error>>());
    let err = read_bounded_xml_with_timeout(stalled, Duration::from_millis(40))
        .await
        .expect_err("stalled XML body must time out");
    assert_eq!(
        err.into_response().status(),
        StatusCode::REQUEST_TIMEOUT,
        "stalled XML stream must return 408 Request Timeout"
    );

    // Partial chunk followed by stall must also time out with 408.
    let partial_then_stall = Body::from_stream(
        stream::once(async { Ok::<Bytes, std::io::Error>(Bytes::from_static(b"<d:propfind>")) })
            .chain(stream::pending()),
    );
    let err = read_bounded_xml_with_timeout(partial_then_stall, Duration::from_millis(40))
        .await
        .expect_err("partially sent stalled XML body must time out");
    assert_eq!(err.into_response().status(), StatusCode::REQUEST_TIMEOUT);

    // Complete XML body under limit succeeds normally.
    let ok_body = Body::from_stream(stream::iter([Ok::<Bytes, std::io::Error>(
        Bytes::from_static(b"<d:propfind/>"),
    )]));
    let Ok(bytes) = read_bounded_xml_with_timeout(ok_body, Duration::from_secs(1)).await else {
        panic!("valid XML body must succeed");
    };
    assert_eq!(bytes, b"<d:propfind/>");
}

#[tokio::test]
#[ignore = "needs PostgreSQL: cargo xtask test runs it"]
async fn stalled_dav_put_times_out_with_408_and_releases_large_upload_slot_and_quota() {
    App::with_test_upload_org(1, |app| async move {
        let declared_len = u64::try_from(BLOB_PART_BYTES + 4096).expect("fits u64");
        let sink = StreamingBlobSink::begin_replacing(
            app.clone(),
            Some(declared_len),
            BlobCapture::Disabled,
            0,
        )
        .await
        .expect("large PUT sink begins and acquires sole LargeUploadSlot");

        // Confirm the sole LargeUploadSlot and org quota reservation are held.
        let busy = app
            .try_acquire_large_upload_slot()
            .expect_err("sole LargeUploadSlot must be held while PUT is active");
        assert_eq!(busy.status(), 429, "second large upload blocked with 429");
        assert_eq!(
            app.test_reserved_storage_bytes().await,
            i64::try_from(declared_len).expect("fits i64"),
            "org quota reservation must be held while PUT is active"
        );

        let stalled = Body::from_stream(
            stream::once(async { Ok::<Bytes, std::io::Error>(Bytes::from(vec![0x42_u8; 1024])) })
                .chain(stream::pending()),
        );
        let err = write_body_into_sink(sink, stalled, Duration::from_millis(50))
            .await
            .expect_err("stalled WebDAV PUT must time out");
        assert_eq!(
            err.into_response().status(),
            StatusCode::REQUEST_TIMEOUT,
            "stalled WebDAV PUT must return 408 Request Timeout"
        );

        // LargeUploadSlot and org quota reservation must be released immediately.
        let _reacquired = app
            .try_acquire_large_upload_slot()
            .expect("LargeUploadSlot must be released after WebDAV PUT idle timeout");
        assert_eq!(
            app.test_reserved_storage_bytes().await,
            0,
            "org storage reservation must be released after WebDAV PUT idle timeout"
        );
    })
    .await;
}

const DELAYED_UPLOAD_ID: &str = "mp-delayed-abort";

struct DelayedAbortState {
    abort_started: Mutex<Option<oneshot::Sender<()>>>,
    release_abort: Mutex<Option<oneshot::Receiver<()>>>,
    abort_finished: Mutex<Option<oneshot::Sender<()>>>,
}

async fn read_http_request(stream: &mut TcpStream) -> Option<(String, String)> {
    let mut read = Vec::new();
    let mut buf = [0_u8; 8192];
    let head_end = loop {
        let n = stream.read(&mut buf).await.ok().filter(|&n| n > 0)?;
        read.extend_from_slice(&buf[..n]);
        if let Some(pos) = read.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&read[..head_end]).into_owned();
    let content_len = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body_read = read.len().saturating_sub(head_end);
    while body_read < content_len {
        let n = stream.read(&mut buf).await.ok().filter(|&n| n > 0)?;
        body_read = body_read.saturating_add(n);
    }
    let mut parts = head.split_whitespace();
    Some((parts.next()?.to_owned(), parts.next()?.to_owned()))
}

async fn handle_delayed_s3_conn(state: Arc<DelayedAbortState>, mut stream: TcpStream) {
    let Some((method, target)) = read_http_request(&mut stream).await else {
        return;
    };
    if method == "POST" && target.contains("uploads") {
        let xml = format!(
            "<InitiateMultipartUploadResult><UploadId>{DELAYED_UPLOAD_ID}</UploadId></InitiateMultipartUploadResult>"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/xml\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{xml}",
            xml.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    } else if method == "PUT" && target.contains("uploadId=") {
        let resp = "HTTP/1.1 200 OK\r\netag: \"0cc175b9c0f1b6a831c399e269772661\"\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes()).await;
    } else if method == "DELETE" && target.contains("uploadId=") {
        if let Some(tx) = state
            .abort_started
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = tx.send(());
        }
        let release_rx = state
            .release_abort
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(rx) = release_rx {
            let _ = rx.await;
        }
        let resp = "HTTP/1.1 204 No Content\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes()).await;
        if let Some(tx) = state
            .abort_finished
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = tx.send(());
        }
    } else {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .await;
    }
    let _ = stream.shutdown().await;
}

async fn start_delayed_abort_s3() -> (
    S3Config,
    oneshot::Receiver<()>,
    oneshot::Sender<()>,
    oneshot::Receiver<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake S3 listener");
    let addr = listener.local_addr().expect("fake S3 addr");
    let (started_tx, started_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    let (finished_tx, finished_rx) = oneshot::channel();
    let state = Arc::new(DelayedAbortState {
        abort_started: Mutex::new(Some(started_tx)),
        release_abort: Mutex::new(Some(release_rx)),
        abort_finished: Mutex::new(Some(finished_tx)),
    });
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let st = Arc::clone(&state);
            tokio::spawn(handle_delayed_s3_conn(st, stream));
        }
    });
    let cfg = S3Config {
        endpoint: addr.to_string(),
        bucket: "bucket".to_owned(),
        access_key_id: "AKIDEXAMPLE".to_owned(),
        secret_access_key: "secret".to_owned(),
        region: "auto".to_owned(),
        ..S3Config::default()
    };
    (cfg, started_rx, release_tx, finished_rx)
}

#[tokio::test]
#[ignore = "needs PostgreSQL: cargo xtask test runs it"]
async fn stalled_dav_put_408_releases_slot_and_quota_before_slow_s3_abort_finishes() {
    let (s3_cfg, abort_started_rx, release_abort_tx, mut abort_finished_rx) =
        start_delayed_abort_s3().await;

    App::with_test_upload_org_s3(1, s3_cfg, |app| async move {
        let declared_len = u64::try_from(BLOB_PART_BYTES + 4096).expect("fits u64");
        let sink = StreamingBlobSink::begin_replacing(
            app.clone(),
            Some(declared_len),
            BlobCapture::Disabled,
            0,
        )
        .await
        .expect("large S3 PUT sink begins");

        // Stream > 10 MiB so the sink initiates S3 multipart and flushes Part 1, then stall.
        let part_plus = Bytes::from(vec![0x7A_u8; BLOB_PART_BYTES + 1024]);
        let stalled = Body::from_stream(
            stream::once(async move { Ok::<Bytes, std::io::Error>(part_plus) })
                .chain(stream::pending()),
        );

        // `write_body_into_sink` must return 408 promptly even though `AbortMultipartUpload`
        // is completely blocked on `release_abort_tx`.
        let err = tokio::time::timeout(
            Duration::from_secs(3),
            write_body_into_sink(sink, stalled, Duration::from_millis(50)),
        )
        .await
        .expect("408 must not wait for stalled S3 AbortMultipartUpload")
        .expect_err("stalled PUT must fail with 408");
        assert_eq!(err.into_response().status(), StatusCode::REQUEST_TIMEOUT);

        // Both LargeUploadSlot and logical org quota must ALREADY be released while S3
        // AbortMultipartUpload is still blocked.
        let _reacquired = app
            .try_acquire_large_upload_slot()
            .expect("LargeUploadSlot must be released before slow S3 abort finishes");
        assert_eq!(
            app.test_reserved_storage_bytes().await,
            0,
            "org storage reservation must be released before slow S3 abort finishes"
        );

        // Confirm the background S3 AbortMultipartUpload started and is still in flight.
        tokio::time::timeout(Duration::from_secs(3), abort_started_rx)
            .await
            .expect("background S3 abort must start")
            .expect("abort_started channel");
        assert!(
            matches!(
                abort_finished_rx.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            ),
            "S3 abort must still be stalled when slot, quota, and 408 were released"
        );
        assert!(
            app.upload_concurrency()
                .is_sink_multipart_active(DELAYED_UPLOAD_ID),
            "multipart stays registered until background S3 abort finishes"
        );

        // Unblock the slow S3 abort and verify tracked background completion cleans up.
        release_abort_tx.send(()).expect("release stalled S3 abort");
        tokio::time::timeout(Duration::from_secs(3), abort_finished_rx)
            .await
            .expect("S3 abort finishes after gate opens")
            .expect("abort_finished channel");
        assert!(
            app.finish_background(Duration::from_secs(3)).await,
            "tracked S3 abort task finishes cleanly"
        );
        assert!(
            !app.upload_concurrency()
                .is_sink_multipart_active(DELAYED_UPLOAD_ID),
            "multipart unregistered once background S3 abort completes"
        );
    })
    .await;
}
