//! The tests of the limits on the size of request bodies.

use axum::Router;
use axum::body::Bytes;
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::post;
use tower::ServiceExt as _;

use super::*;

/// A route that answers with the length of the body it was given.
fn limited(limit: u64) -> Router {
    Router::new()
        .route(
            "/",
            post(|body: Bytes| async move { body.len().to_string() }),
        )
        .layer(middleware::from_fn_with_state(
            BodyLimit(limit),
            limit_request_body,
        ))
}

async fn answer(router: Router, request: Request) -> (StatusCode, String) {
    let response = router.oneshot(request).await.expect("the router answers");
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("the body is read");
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn a_body_up_to_the_limit_reaches_the_handler_whole() {
    for length in [0, 1, 15, 16] {
        let request = Request::post("/")
            .body(Body::from(vec![b'x'; length]))
            .expect("a valid request");
        let (status, body) = answer(limited(16), request).await;
        assert_eq!(status, StatusCode::OK, "{length} bytes: {body}");
        assert_eq!(body, length.to_string(), "the handler got every byte");
    }
}

#[tokio::test]
async fn a_body_that_declares_more_than_the_limit_is_refused_without_being_kept() {
    let request = Request::post("/")
        .header(CONTENT_LENGTH, "17")
        .body(Body::from(vec![b'x'; 17]))
        .expect("a valid request");
    let (status, body) = answer(limited(16), request).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    let error: fvoci_model::Problem = serde_json::from_str(&body).expect("an error body");
    assert_eq!(error.problem_type, "/problems/request-too-large");
    assert_eq!(error.reason.as_deref(), Some("request_too_large"));
    assert_eq!(error.limit, Some(16), "the answer names the limit");
}

/// A client that asked first, with `Expect: 100-continue`, is answered without its
/// body being read: reading would tell it to send what is then thrown away.
#[tokio::test]
async fn a_client_that_waits_for_continue_is_refused_without_being_read() {
    let polled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = std::sync::Arc::clone(&polled);
    let chunks = futures_util::stream::poll_fn(move |_| {
        seen.store(true, std::sync::atomic::Ordering::SeqCst);
        std::task::Poll::Ready(None::<Result<Bytes, std::io::Error>>)
    });
    let request = Request::post("/")
        .header(CONTENT_LENGTH, "1000")
        .header(EXPECT, "100-continue")
        .header("Authorization", "Bearer a-token")
        .body(Body::from_stream(chunks))
        .expect("a valid request");
    let (status, body) = answer(limited(16), request).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert!(
        !polled.load(std::sync::atomic::Ordering::SeqCst),
        "the body was not asked for"
    );
}

#[tokio::test]
async fn a_body_longer_than_what_is_thrown_away_is_refused_all_the_same() {
    // Twice the amount that is discarded, in pieces, without a declared length.
    let pieces = usize::try_from(2 * DISCARD_LIMIT / 65_536).expect("a small number");
    let chunks = futures_util::stream::iter(
        (0..pieces).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; 65_536]))),
    );
    let request = Request::post("/")
        .body(Body::from_stream(chunks))
        .expect("a valid request");
    let (status, body) = answer(limited(16), request).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
}

#[tokio::test]
async fn a_body_that_declares_no_length_is_refused_once_it_passes_the_limit() {
    // A stream has no length to declare.
    let chunks = futures_util::stream::iter(
        (0..4).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; 8]))),
    );
    let request = Request::post("/")
        .body(Body::from_stream(chunks))
        .expect("a valid request");
    let (status, body) = answer(limited(16), request).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    let error: fvoci_model::Problem = serde_json::from_str(&body).expect("an error body");
    assert_eq!(error.limit, Some(16), "the answer names the limit");
}
