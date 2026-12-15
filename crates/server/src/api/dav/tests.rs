//! Regression tests for WebDAV `PUT` and XML body idle timeouts (A2-2).

use std::time::Duration;

use axum::body::Body;
use axum::http::StatusCode;
use bytes::Bytes;
use futures_util::StreamExt as _;
use futures_util::stream;
use fvoci_model::BLOB_PART_BYTES;

use super::read_bounded_xml_with_timeout;
use super::read_write::write_body_into_sink;
use crate::app::{App, BlobCapture, StreamingBlobSink};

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
