//! The tests of the permits for large bodies: who takes one, when, and when it comes back.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::header::{CONTENT_LENGTH, RETRY_AFTER};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::post;
use futures_util::stream;
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;

use super::*;
use crate::api::ClientGone;
use crate::api::limits::{BodyLimit, limit_account_body};

/// The largest body a route of the tests reads.
const LIMIT: u64 = 8 * 1024 * 1024;
/// The largest body that takes no permit.
const SMALL: usize = 64 * 1024;

/// What the requests of a test share: the permits, and the turn a held request's
/// handler waits for.
#[derive(Clone)]
struct Scene {
    bodies: Arc<LargeBodies>,
    go: Arc<Semaphore>,
}

impl Scene {
    fn new(server: u32, per_account: u32) -> Self {
        let settings = LargeBodySettings {
            max_concurrent_large_bodies: server,
            max_concurrent_large_bodies_per_account: per_account,
        };
        Self {
            bodies: Arc::new(LargeBodies::new(settings)),
            go: Arc::new(Semaphore::new(0)),
        }
    }

    /// A route that reads a body as the routes that take a session do, for the
    /// account the header `x-account` names. Its handler waits for its turn where
    /// the request says `x-hold`, and fails where it says `x-fail`.
    fn route(&self) -> Router {
        let handler = |State(scene): State<Self>, headers: HeaderMap, body: Bytes| async move {
            if headers.contains_key("x-hold") {
                scene.go.acquire().await.expect("never closed").forget();
            }
            if headers.contains_key("x-fail") {
                return (StatusCode::INTERNAL_SERVER_ERROR, String::new());
            }
            (StatusCode::OK, body.len().to_string())
        };
        Router::new()
            .route("/", post(handler))
            .layer(middleware::from_fn_with_state(self.clone(), as_account))
            .layer(DefaultBodyLimit::disable())
            .with_state(self.clone())
    }

    /// Sends `request` and answers with its status and body.
    async fn send(&self, request: Request) -> (StatusCode, HeaderMap, String) {
        let response = self.route().oneshot(request).await.expect("an answer");
        let status = response.status();
        let headers = response.headers().clone();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("the body is read");
        (status, headers, String::from_utf8_lossy(&body).into_owned())
    }

    /// Sends `request` in a task of its own.
    fn spawn(&self, request: Request) -> JoinHandle<(StatusCode, HeaderMap, String)> {
        let scene = self.clone();
        tokio::spawn(async move { scene.send(request).await })
    }

    /// Waits until `count` permits are held.
    async fn until_held(&self, count: usize) {
        for _ in 0..10_000 {
            if self.bodies.held() == count {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("{} permits held, not {count}", self.bodies.held());
    }
}

async fn as_account(State(scene): State<Scene>, request: Request, next: Next) -> Response {
    let account = request.headers()["x-account"]
        .to_str()
        .expect("an account")
        .to_owned();
    let large = AccountBody::new(Arc::clone(&scene.bodies), account);
    limit_account_body(large, BodyLimit(LIMIT), request, next).await
}

/// A request of `account` with a body of `length` bytes that says its length, and
/// the headers `marks` with it.
fn request(account: &str, length: usize, marks: &[&'static str]) -> Request {
    let mut request = Request::post("/")
        .header("x-account", account)
        .header(CONTENT_LENGTH, length)
        .body(Body::from(vec![b'x'; length]))
        .expect("a request");
    for mark in marks {
        request
            .headers_mut()
            .insert(*mark, "1".parse().expect("a value"));
    }
    request
}

/// A request of `account` whose body comes as `chunks` and says no length.
fn streamed(account: &str, chunks: mpsc::Receiver<Bytes>) -> Request {
    let chunks = stream::unfold(chunks, |mut chunks| async move {
        chunks
            .recv()
            .await
            .map(|chunk| (Ok::<_, std::io::Error>(chunk), chunks))
    });
    Request::post("/")
        .header("x-account", account)
        .body(Body::from_stream(chunks))
        .expect("a request")
}

/// Waits until the route took every chunk sent: it read each before it waited for
/// the next.
async fn until_read(chunks: &mpsc::Sender<Bytes>) {
    for _ in 0..10_000 {
        if chunks.capacity() == chunks.max_capacity() {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("the route reads nothing");
}

/// Checks the refusal of a body for which no permit is free.
#[track_caller]
fn check_busy((status, headers, body): &(StatusCode, HeaderMap, String)) {
    assert_eq!(*status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    let problem: fvoci_model::Problem = serde_json::from_str(body).expect("a problem");
    assert_eq!(problem.reason.as_deref(), Some("large_bodies_busy"));
    assert_eq!(problem.problem_type, "/problems/large-bodies-busy");
    let retry = headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok());
    assert!(
        retry.and_then(|value| value.parse::<u64>().ok()) >= Some(1),
        "it says when to try again: {retry:?}"
    );
}

/// One account's two large bodies are read at once and a third is refused, while
/// another account's large body and the first account's small ones are read.
#[tokio::test]
async fn an_account_reads_two_large_bodies_at_once() {
    let scene = Scene::new(8, 2);
    let held = [
        scene.spawn(request("a", SMALL + 1, &["x-hold"])),
        scene.spawn(request("a", 4 * SMALL, &["x-hold"])),
    ];
    scene.until_held(2).await;

    check_busy(&scene.send(request("a", SMALL + 1, &[])).await);
    let (status, _, body) = scene.send(request("a", SMALL, &[])).await;
    assert_eq!((status, body), (StatusCode::OK, SMALL.to_string()));
    let (status, _, _) = scene.send(request("b", 4 * SMALL, &[])).await;
    assert_eq!(status, StatusCode::OK, "another account's body is read");
    assert_eq!(scene.bodies.held(), 2, "the small body took no permit");

    scene.go.add_permits(2);
    for request in held {
        let (status, _, _) = request.await.expect("the request ends");
        assert_eq!(status, StatusCode::OK);
    }
    assert_eq!(scene.bodies.held(), 0, "both permits came back");
    let (status, _, _) = scene.send(request("a", SMALL + 1, &[])).await;
    assert_eq!(status, StatusCode::OK);
}

/// The server gives out no more permits than it may, whatever the accounts.
#[tokio::test]
async fn the_server_gives_out_as_many_permits_as_configured() {
    let scene = Scene::new(3, 2);
    let held = [
        scene.spawn(request("a", 2 * SMALL, &["x-hold"])),
        scene.spawn(request("a", 2 * SMALL, &["x-hold"])),
        scene.spawn(request("b", 2 * SMALL, &["x-hold"])),
    ];
    scene.until_held(3).await;
    check_busy(&scene.send(request("b", 2 * SMALL, &[])).await);
    check_busy(&scene.send(request("c", 2 * SMALL, &[])).await);
    let (status, _, _) = scene.send(request("c", SMALL, &[])).await;
    assert_eq!(status, StatusCode::OK, "a small body needs no permit");

    scene.go.add_permits(3);
    for request in held {
        request.await.expect("the request ends");
    }
    assert_eq!(scene.bodies.held(), 0);
}

/// A body that says no length takes its permit once what was read passes 64 KiB,
/// and not before; a small one never does.
#[tokio::test]
async fn a_body_without_a_length_takes_a_permit_once_it_is_large() {
    let scene = Scene::new(8, 2);
    let (chunks, receiver) = mpsc::channel(1);
    let streaming = scene.spawn(streamed("a", receiver));
    chunks
        .send(Bytes::from(vec![b'x'; SMALL]))
        .await
        .expect("taken");
    until_read(&chunks).await;
    assert_eq!(scene.bodies.held(), 0, "64 KiB take no permit");
    chunks.send(Bytes::from_static(b"x")).await.expect("taken");
    scene.until_held(1).await;
    drop(chunks);
    let (status, _, body) = streaming.await.expect("the request ends");
    assert_eq!((status, body), (StatusCode::OK, (SMALL + 1).to_string()));
    assert_eq!(scene.bodies.held(), 0);

    let (chunks, receiver) = mpsc::channel(4);
    let small = scene.spawn(streamed("a", receiver));
    for _ in 0..4 {
        chunks
            .send(Bytes::from(vec![b'x'; SMALL / 4]))
            .await
            .expect("taken");
        until_read(&chunks).await;
        assert_eq!(scene.bodies.held(), 0, "a small body takes no permit");
    }
    drop(chunks);
    let (status, _, _) = small.await.expect("the request ends");
    assert_eq!(status, StatusCode::OK);
}

/// A permit comes back however its request ends: its handler failed, its body was
/// too large, or the request was dropped before its body came.
#[tokio::test]
async fn a_permit_comes_back_however_the_request_ends() {
    let scene = Scene::new(8, 2);
    for _ in 0..3 {
        let (status, _, _) = scene.send(request("a", 2 * SMALL, &["x-fail"])).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }
    assert_eq!(
        scene.bodies.held(),
        0,
        "a failed request gave its permit back"
    );

    let (chunks, receiver) = mpsc::channel(1);
    let too_large = scene.spawn(streamed("a", receiver));
    let chunk = Bytes::from(vec![b'x'; 2 * SMALL]);
    while chunks.send(chunk.clone()).await.is_ok() {}
    let (status, _, _) = too_large.await.expect("the request ends");
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        scene.bodies.held(),
        0,
        "a body too large gave its permit back"
    );

    let (chunks, receiver) = mpsc::channel(1);
    let dropped = [
        scene.spawn(streamed("a", receiver)),
        scene.spawn(request("a", 2 * SMALL, &["x-hold"])),
    ];
    chunks
        .send(Bytes::from(vec![b'x'; 2 * SMALL]))
        .await
        .expect("taken");
    scene.until_held(2).await;
    for request in dropped {
        request.abort();
        assert!(request.await.is_err(), "the request was dropped");
    }
    assert_eq!(
        scene.bodies.held(),
        0,
        "a dropped request gave its permit back"
    );
    drop(chunks);
}

/// A request of `account` that declares a body of four times [`SMALL`] and sends what
/// `chunks` carries of it.
fn declared(account: &str, chunks: mpsc::Receiver<Bytes>) -> Request {
    let mut request = streamed(account, chunks);
    request
        .headers_mut()
        .insert(CONTENT_LENGTH, (4 * SMALL).into());
    request
}

/// Sends a byte to `chunks` each second, until the route stops reading them.
fn drip(chunks: mpsc::Sender<Bytes>) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if chunks.send(Bytes::from_static(b"x")).await.is_err() {
                return;
            }
        }
    })
}

/// Checks the answer to a large body that did not keep coming.
#[track_caller]
fn check_too_slow((status, _, body): &(StatusCode, HeaderMap, String)) {
    assert_eq!(*status, StatusCode::REQUEST_TIMEOUT, "{body}");
    let problem: fvoci_model::Problem = serde_json::from_str(body).expect("a problem");
    assert_eq!(problem.reason.as_deref(), Some("request_too_slow"));
    assert_eq!(problem.problem_type, "/problems/request-too-slow");
}

/// A body is large once it has sent more than 64 KiB, not once it says it will: four
/// accounts that each declare two large bodies and send nothing, or a byte a second,
/// hold none of the server's eight permits, and a fifth account's large body is read.
#[tokio::test(start_paused = true)]
async fn a_body_that_only_says_it_is_large_holds_no_permit() {
    let scene = Scene::new(8, 2);
    let mut silent = Vec::new();
    let mut drips = Vec::new();
    let mut requests = Vec::new();
    for account in ["a", "b", "c", "d"] {
        let (chunks, receiver) = mpsc::channel(1);
        requests.push(scene.spawn(declared(account, receiver)));
        silent.push(chunks);
        let (chunks, receiver) = mpsc::channel(1);
        requests.push(scene.spawn(declared(account, receiver)));
        drips.push(drip(chunks));
    }
    for _ in 0..4 {
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(
            scene.bodies.held(),
            0,
            "a body that is not large holds no permit"
        );
        let (status, _, body) = scene.send(request("e", 4 * SMALL, &[])).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "a fifth account's large body: {body}"
        );
    }
    for task in drips {
        task.abort();
    }
    for request in requests {
        request.abort();
    }
    drop(silent);
}

/// A body that holds a permit and stops coming gives it back once it has sent nothing
/// for [`LARGE_BODY_IDLE`], and is answered 408 (`request_too_slow`): eight stalled
/// bodies of four accounts hold the server's permits for no longer than that.
#[tokio::test(start_paused = true)]
async fn a_large_body_that_stops_coming_gives_its_permit_back_at_once() {
    let scene = Scene::new(8, 2);
    let mut senders = Vec::new();
    let mut stalled = Vec::new();
    for account in ["a", "b", "c", "d"] {
        for _ in 0..2 {
            let (chunks, receiver) = mpsc::channel(1);
            stalled.push(scene.spawn(declared(account, receiver)));
            chunks
                .send(Bytes::from(vec![b'x'; SMALL + 1]))
                .await
                .expect("taken");
            senders.push(chunks);
        }
    }
    scene.until_held(8).await;
    let stopped = Instant::now();
    check_busy(&scene.send(request("e", 2 * SMALL, &[])).await);
    for request in stalled {
        check_too_slow(&request.await.expect("the request ends"));
    }
    assert_eq!(
        stopped.elapsed(),
        LARGE_BODY_IDLE,
        "a stalled body holds its permit while it may pause, and no longer"
    );
    assert_eq!(scene.bodies.held(), 0);
    let (status, _, _) = scene.send(request("e", 2 * SMALL, &[])).await;
    assert_eq!(status, StatusCode::OK, "the permits were given back");
    drop(senders);
}

/// A large body that keeps coming slower than [`LARGE_BODY_RATE`] gives its permit back
/// once its first [`LARGE_BODY_GRACE`] has passed: a byte a second holds it no longer.
#[tokio::test(start_paused = true)]
async fn a_large_body_that_drips_gives_its_permit_back_at_its_floor() {
    let scene = Scene::new(8, 2);
    let (chunks, receiver) = mpsc::channel(1);
    let dripping = scene.spawn(declared("a", receiver));
    chunks
        .send(Bytes::from(vec![b'x'; SMALL + 1]))
        .await
        .expect("taken");
    scene.until_held(1).await;
    let taken = Instant::now();
    let dripper = drip(chunks);
    check_too_slow(&dripping.await.expect("the request ends"));
    let held = taken.elapsed();
    assert!(
        held >= LARGE_BODY_GRACE && held <= LARGE_BODY_GRACE + Duration::from_secs(1),
        "a dripping body held its permit for {held:?}"
    );
    assert_eq!(scene.bodies.held(), 0);
    dripper.abort();
}

/// A large body that keeps coming at [`LARGE_BODY_RATE`] is read however long that
/// takes: five MiB take 80 seconds, and the time a body may take follows its length.
#[tokio::test(start_paused = true)]
async fn a_large_body_that_keeps_coming_is_read_however_long_it_takes() {
    let scene = Scene::new(8, 2);
    let piece = usize::try_from(LARGE_BODY_RATE).expect("a small number");
    let pieces = 80;
    let (chunks, receiver) = mpsc::channel(1);
    let mut steady = streamed("a", receiver);
    steady
        .headers_mut()
        .insert(CONTENT_LENGTH, (pieces * piece).into());
    let steady = scene.spawn(steady);
    let started = Instant::now();
    for _ in 0..pieces {
        chunks
            .send(Bytes::from(vec![b'x'; piece]))
            .await
            .expect("taken");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    drop(chunks);
    let (status, _, body) = steady.await.expect("the request ends");
    assert_eq!(
        (status, body),
        (StatusCode::OK, (pieces * piece).to_string())
    );
    assert!(started.elapsed() >= Duration::from_secs(80));
    assert_eq!(scene.bodies.held(), 0);
}

/// A large body whose client is gone gives its permit back at once, not after the pause
/// it may take.
#[tokio::test(start_paused = true)]
async fn a_large_body_whose_client_is_gone_gives_its_permit_back_at_once() {
    let scene = Scene::new(8, 2);
    let gone = CancellationToken::new();
    let (chunks, receiver) = mpsc::channel(1);
    let mut left = declared("a", receiver);
    left.extensions_mut().insert(ClientGone(gone.clone()));
    let left = scene.spawn(left);
    chunks
        .send(Bytes::from(vec![b'x'; SMALL + 1]))
        .await
        .expect("taken");
    scene.until_held(1).await;
    let went = Instant::now();
    gone.cancel();
    scene.until_held(0).await;
    assert_eq!(went.elapsed(), Duration::ZERO, "given back at once");
    let (status, _, _) = left.await.expect("the request ends");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    drop(chunks);
}
