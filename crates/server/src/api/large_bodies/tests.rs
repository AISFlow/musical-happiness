//! The tests of the permits for large bodies: who takes one, when, and when it comes back.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::header::{CONNECTION, CONTENT_LENGTH, RETRY_AFTER};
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
use crate::api::limits::{BodyLimit, DISCARD_TIMEOUT, limit_account_body};

/// The largest body a route of the tests reads.
const LIMIT: u64 = 8 * 1024 * 1024;
/// The largest body that takes no permit.
const SMALL: usize = 64 * 1024;
/// What the 64 KiB a body sends before the line buy at [`LARGE_BODY_RATE`]: a second.
const LINE: Duration = Duration::from_secs(1);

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
fn check_busy(answer: &(StatusCode, HeaderMap, String)) {
    let (status, _, body) = answer;
    assert_eq!(*status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    let problem: fvoci_model::Problem = serde_json::from_str(body).expect("a problem");
    assert_eq!(problem.reason.as_deref(), Some("large_bodies_busy"));
    assert_eq!(problem.problem_type, "/problems/large-bodies-busy");
    assert!(retry_after_of(answer) >= 1, "it says when to try again");
}

/// The seconds the `Retry-After` of an answer asks the client to wait.
#[track_caller]
fn retry_after_of((_, headers, body): &(StatusCode, HeaderMap, String)) -> u64 {
    headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("no Retry-After in seconds: {headers:?} {body}"))
}

/// Whether an answer closes its connection after it (`Connection: close`).
fn closes((_, headers, _): &(StatusCode, HeaderMap, String)) -> bool {
    headers
        .get(CONNECTION)
        .is_some_and(|value| value == "close")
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

/// A request of `account`'s that declares a large body, sends 64 KiB and a byte of it at
/// once, and then a byte a second for as long as the route reads them: it holds its
/// permit for as long as its pace allows.
async fn dripping(scene: &Scene, account: &str) -> JoinHandle<(StatusCode, HeaderMap, String)> {
    let (chunks, receiver) = mpsc::channel(1);
    let request = scene.spawn(declared(account, receiver));
    chunks
        .send(Bytes::from(vec![b'x'; SMALL + 1]))
        .await
        .expect("taken");
    drip(chunks);
    request
}

/// Lets time pass, a hundredth of a second at a time, until `count` permits are held, and
/// says how long it has been since `since`.
async fn held_after(scene: &Scene, count: usize, since: Instant) -> Duration {
    while scene.bodies.held() != count {
        assert!(
            since.elapsed() < Duration::from_secs(600),
            "{} permits held, not {count}",
            scene.bodies.held()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    since.elapsed()
}

/// Checks that `took` is `expected`, to the hundredths of a second the tests wait in.
#[track_caller]
fn check_about(took: Duration, expected: Duration) {
    assert!(
        took >= expected && took <= expected + Duration::from_millis(30),
        "it took {took:?}, not {expected:?}"
    );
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
/// for [`LARGE_BODY_IDLE`], and is answered 408 (`request_too_slow`) then, what is left of
/// it read behind the answer: eight stalled bodies of four accounts hold the server's
/// permits for no longer than that.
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
    let taken = Instant::now();
    check_busy(&scene.send(request("e", 2 * SMALL, &[])).await);
    check_about(held_after(&scene, 0, taken).await, LARGE_BODY_IDLE);
    for request in stalled {
        check_too_slow(&request.await.expect("the request ends"));
    }
    check_about(taken.elapsed(), LARGE_BODY_IDLE);
    let (status, _, _) = scene.send(request("e", 2 * SMALL, &[])).await;
    assert_eq!(status, StatusCode::OK, "the permits were given back");
    drop(senders);
}

/// A large body that keeps coming slower than [`LARGE_BODY_RATE`] gives its permit back
/// once it has fallen behind the floor by more than its account's grace: a byte a second
/// holds it for [`LARGE_BODY_GRACE`] and the second its first 64 KiB buy, no longer.
#[tokio::test(start_paused = true)]
async fn a_large_body_that_drips_gives_its_permit_back_at_its_floor() {
    let scene = Scene::new(8, 2);
    let dripping = dripping(&scene, "a").await;
    scene.until_held(1).await;
    let taken = Instant::now();
    check_about(held_after(&scene, 0, taken).await, LARGE_BODY_GRACE + LINE);
    check_too_slow(&dripping.await.expect("the request ends"));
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

/// An account lends its grace to one of its bodies at a time: of two that drip, one holds
/// its permit through the grace, and the other for the second its first 64 KiB buy.
#[tokio::test(start_paused = true)]
async fn an_account_lends_its_grace_to_one_body_at_a_time() {
    let scene = Scene::new(8, 2);
    let first = dripping(&scene, "a").await;
    let second = dripping(&scene, "a").await;
    scene.until_held(2).await;
    let taken = Instant::now();
    check_about(held_after(&scene, 1, taken).await, LINE);
    check_about(held_after(&scene, 0, taken).await, LARGE_BODY_GRACE + LINE);
    for request in [first, second] {
        check_too_slow(&request.await.expect("the request ends"));
    }
}

/// However many accounts send them, at most half the server's permits are lent a grace at
/// once: of eight bodies of eight accounts that drip, four hold their permits through it
/// and four for the second their first 64 KiB buy.
#[tokio::test(start_paused = true)]
async fn at_most_half_the_permits_are_lent_a_grace() {
    let scene = Scene::new(8, 2);
    let mut requests = Vec::new();
    for account in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        requests.push(dripping(&scene, account).await);
    }
    scene.until_held(8).await;
    let taken = Instant::now();
    check_about(held_after(&scene, 4, taken).await, LINE);
    check_about(held_after(&scene, 0, taken).await, LARGE_BODY_GRACE + LINE);
    for request in requests {
        check_too_slow(&request.await.expect("the request ends"));
    }
}

/// An account whose body needed its grace has none for [`LARGE_BODY_GRACE_COOLDOWN`]: its
/// next large body keeps the floor from the second its first 64 KiB buy, while another
/// account's still has a grace; once that time has passed, it has its grace again.
#[tokio::test(start_paused = true)]
async fn an_account_whose_body_needed_its_grace_has_none_for_a_while() {
    let scene = Scene::new(8, 2);
    let first = dripping(&scene, "a").await;
    scene.until_held(1).await;
    let taken = Instant::now();
    check_about(held_after(&scene, 0, taken).await, LARGE_BODY_GRACE + LINE);
    let spent = Instant::now();
    check_too_slow(&first.await.expect("the request ends"));

    let again = dripping(&scene, "a").await;
    let theirs = dripping(&scene, "b").await;
    scene.until_held(2).await;
    let taken = Instant::now();
    check_about(held_after(&scene, 1, taken).await, LINE);
    check_about(held_after(&scene, 0, taken).await, LARGE_BODY_GRACE + LINE);
    for request in [again, theirs] {
        check_too_slow(&request.await.expect("the request ends"));
    }

    tokio::time::sleep_until(spent + LARGE_BODY_GRACE_COOLDOWN - 2 * LINE).await;
    let still = dripping(&scene, "a").await;
    scene.until_held(1).await;
    let taken = Instant::now();
    check_about(held_after(&scene, 0, taken).await, LINE);
    check_too_slow(&still.await.expect("the request ends"));
    tokio::time::sleep_until(spent + LARGE_BODY_GRACE_COOLDOWN).await;
    let back = dripping(&scene, "a").await;
    scene.until_held(1).await;
    let taken = Instant::now();
    check_about(held_after(&scene, 0, taken).await, LARGE_BODY_GRACE + LINE);
    check_too_slow(&back.await.expect("the request ends"));
}

/// A body that falls behind its floor on its account's grace and then comes whole has
/// needed the grace as much as one cut off: the account's next large body keeps the floor.
#[tokio::test(start_paused = true)]
async fn a_body_that_comes_whole_behind_its_floor_spends_its_account_s_grace() {
    let scene = Scene::new(8, 2);
    let (chunks, receiver) = mpsc::channel(1);
    let late = scene.spawn(declared("a", receiver));
    chunks
        .send(Bytes::from(vec![b'x'; SMALL + 1]))
        .await
        .expect("taken");
    for _ in 0..9 {
        tokio::time::sleep(LINE).await;
        chunks.send(Bytes::from_static(b"x")).await.expect("taken");
    }
    chunks
        .send(Bytes::from(vec![b'x'; 3 * SMALL - 10]))
        .await
        .expect("taken");
    drop(chunks);
    let (status, _, body) = late.await.expect("the request ends");
    assert_eq!((status, body), (StatusCode::OK, (4 * SMALL).to_string()));

    let next = dripping(&scene, "a").await;
    scene.until_held(1).await;
    let taken = Instant::now();
    check_about(held_after(&scene, 0, taken).await, LINE);
    check_too_slow(&next.await.expect("the request ends"));
}

/// An account whose bodies keep the floor keeps its grace however many it sends: five
/// large bodies back to back, and one that comes at the floor, leave it whole, and a body
/// of the account's that then drips holds its permit through it.
#[tokio::test(start_paused = true)]
async fn an_account_whose_bodies_keep_the_floor_keeps_its_grace() {
    let scene = Scene::new(8, 2);
    for _ in 0..5 {
        let (status, _, _) = scene.send(request("a", 4 * SMALL, &[])).await;
        assert_eq!(status, StatusCode::OK);
    }
    let piece = usize::try_from(LARGE_BODY_RATE).expect("a small number");
    let (chunks, receiver) = mpsc::channel(1);
    let steady = scene.spawn(declared("a", receiver));
    for _ in 0..4 {
        chunks
            .send(Bytes::from(vec![b'x'; piece]))
            .await
            .expect("taken");
        tokio::time::sleep(LINE).await;
    }
    drop(chunks);
    let (status, _, _) = steady.await.expect("the request ends");
    assert_eq!(status, StatusCode::OK, "a body at the floor is read");

    let late = dripping(&scene, "a").await;
    scene.until_held(1).await;
    let taken = Instant::now();
    check_about(held_after(&scene, 0, taken).await, LARGE_BODY_GRACE + LINE);
    check_too_slow(&late.await.expect("the request ends"));
}

/// The review's attack: four accounts send two large bodies each, 64 KiB and a byte and
/// then a byte a second, and another a second after one is answered. A fifth account's
/// large body is read within a second or two whenever it is sent, from the first round of
/// eight to well past the first graces. A permit costs 64 KiB a second however its
/// requests are sent, and this attack pays half that: one that sent its next request as
/// soon as one is answered would pay it, and keep the permits, as the bound allows.
#[tokio::test(start_paused = true)]
async fn four_accounts_that_drip_request_after_request_leave_room_for_a_fifth() {
    let scene = Scene::new(8, 2);
    let mut slots = Vec::new();
    for account in ["a", "b", "c", "d"] {
        for _ in 0..2 {
            let scene = scene.clone();
            slots.push(tokio::spawn(async move {
                loop {
                    let request = dripping(&scene, account).await;
                    request.await.expect("the request ends");
                    tokio::time::sleep(LINE).await;
                }
            }));
        }
    }
    scene.until_held(8).await;
    let attack = Instant::now();
    while attack.elapsed() < 4 * LARGE_BODY_GRACE {
        let asked = Instant::now();
        loop {
            let answer = scene.send(request("e", 2 * SMALL, &[])).await;
            if answer.0 == StatusCode::OK {
                break;
            }
            check_busy(&answer);
            assert!(
                asked.elapsed() <= 2 * LINE,
                "the fifth account waited {:?}, {:?} into the attack",
                asked.elapsed(),
                attack.elapsed()
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(3 * LINE).await;
    }
    for slot in slots {
        slot.abort();
    }
}

/// A body parked at the line, 64 KiB sent and not a byte more, takes no permit and may not
/// wait there: it is cut off (408) once it has sent nothing for [`LARGE_BODY_IDLE`], and
/// answered once what is left of it has been waited for.
#[tokio::test(start_paused = true)]
async fn a_body_parked_at_the_line_is_cut_off() {
    let scene = Scene::new(8, 2);
    let (chunks, receiver) = mpsc::channel(1);
    let parked = scene.spawn(declared("a", receiver));
    chunks
        .send(Bytes::from(vec![b'x'; SMALL]))
        .await
        .expect("taken");
    until_read(&chunks).await;
    let sent = Instant::now();
    let answer = tokio::time::timeout(Duration::from_secs(60), parked)
        .await
        .expect("the parked body is cut off")
        .expect("the request ends");
    check_too_slow(&answer);
    check_about(sent.elapsed(), LARGE_BODY_IDLE);
    assert_eq!(scene.bodies.held(), 0, "it held no permit");
    drop(chunks);
}

/// A body below the line keeps a pace of its own too: one that says no length and drips
/// from its first byte must have passed the line within the grace and the second its 64
/// KiB buy at the floor, and is cut off there.
#[tokio::test(start_paused = true)]
async fn a_body_below_the_line_must_reach_it_in_time() {
    let scene = Scene::new(8, 2);
    let (chunks, receiver) = mpsc::channel(1);
    let below = scene.spawn(streamed("a", receiver));
    let started = Instant::now();
    drip(chunks);
    let answer = tokio::time::timeout(Duration::from_secs(60), below)
        .await
        .expect("the body below the line is cut off")
        .expect("the request ends");
    check_too_slow(&answer);
    check_about(started.elapsed(), LARGE_BODY_GRACE + LINE);
}

/// A body cut off for its pace gives its permit back and is answered at once, with the
/// connection closed after the answer, while what is left of it is read and thrown away
/// behind the answer, for no longer than a refused body is: a client still sending reads
/// the answer, and not a reset of a connection closed with its body unread.
#[tokio::test(start_paused = true)]
async fn a_body_cut_off_for_its_pace_is_answered_at_once_and_the_rest_read_behind() {
    let scene = Scene::new(8, 2);
    let (chunks, receiver) = mpsc::channel(1);
    let slow = scene.spawn(declared("a", receiver));
    chunks
        .send(Bytes::from(vec![b'x'; SMALL + 1]))
        .await
        .expect("taken");
    scene.until_held(1).await;
    let taken = Instant::now();
    let answer = slow.await.expect("the request ends");
    check_too_slow(&answer);
    check_about(taken.elapsed(), LARGE_BODY_IDLE);
    assert!(closes(&answer), "the connection closes after it");
    assert_eq!(scene.bodies.held(), 0, "the permit is given back");
    let answered = Instant::now();
    for _ in 0..3 {
        chunks
            .send(Bytes::from(vec![b'x'; SMALL]))
            .await
            .expect("the rest is read behind the answer");
        until_read(&chunks).await;
    }
    chunks.closed().await;
    // What is left is read for no longer than a refused body's.
    check_about(answered.elapsed(), DISCARD_TIMEOUT);
}

/// A body refused for a permit as it passes the line is answered at once, while its client
/// still sends the rest, which is read and thrown away behind the answer: the connection
/// closes after the answer, not before the client has read it.
#[tokio::test(start_paused = true)]
async fn a_body_refused_for_a_permit_is_answered_while_the_rest_still_comes() {
    let scene = Scene::new(1, 1);
    let holding = scene.spawn(request("a", 2 * SMALL, &["x-hold"]));
    scene.until_held(1).await;
    let (chunks, receiver) = mpsc::channel(1);
    let refused = scene.spawn(declared("b", receiver));
    let sent = Instant::now();
    chunks
        .send(Bytes::from(vec![b'x'; SMALL + 1]))
        .await
        .expect("taken");
    let answer = refused.await.expect("the request ends");
    check_busy(&answer);
    assert_eq!(
        sent.elapsed(),
        Duration::ZERO,
        "answered before the rest came"
    );
    assert!(closes(&answer), "the connection closes after it");
    chunks
        .send(Bytes::from(vec![b'x'; SMALL]))
        .await
        .expect("the rest is read behind the answer");
    until_read(&chunks).await;
    scene.go.add_permits(1);
    let (status, headers, body) = holding.await.expect("the request ends");
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        headers.get(CONNECTION).is_none(),
        "a body read whole keeps its connection"
    );
}

/// A refusal asks the client to wait about as long as permits are held, from a second to
/// a minute: the longer of how long the permits given back were held lately and how long
/// the youngest of those in the way has been held so far. A permit is held while its body
/// comes, minutes at the floor, and a client told to come back in a second would spend its
/// try where it is refused again.
#[tokio::test(start_paused = true)]
async fn a_refusal_asks_to_wait_about_as_long_as_permits_are_held() {
    let scene = Scene::new(1, 1);
    let mut asked = Vec::new();
    for held in [20, 600] {
        let holding = scene.spawn(request("a", 2 * SMALL, &["x-hold"]));
        scene.until_held(1).await;
        asked.push(retry_after_of(
            &scene.send(request("b", 2 * SMALL, &[])).await,
        ));
        tokio::time::sleep(Duration::from_secs(held)).await;
        asked.push(retry_after_of(
            &scene.send(request("b", 2 * SMALL, &[])).await,
        ));
        scene.go.add_permits(1);
        let (status, _, body) = holding.await.expect("the request ends");
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let holding = scene.spawn(request("a", 2 * SMALL, &["x-hold"]));
    scene.until_held(1).await;
    asked.push(retry_after_of(
        &scene.send(request("b", 2 * SMALL, &[])).await,
    ));
    scene.go.add_permits(1);
    holding.await.expect("the request ends");
    assert_eq!(
        asked,
        [1, 20, 10, 60, 60],
        "none held before, then the one in the way for 20 s; a hold of 20 s halfway from \
         none; the most, a minute, for one in the way for 600 s and after it"
    );
}

/// A body refused for its account's permits is asked to wait for those, not for the
/// server's: another account's permit taken a moment ago does not shorten the wait.
#[tokio::test(start_paused = true)]
async fn a_refusal_for_an_account_s_permits_asks_to_wait_for_its_own() {
    let scene = Scene::new(8, 1);
    let own = scene.spawn(request("a", 2 * SMALL, &["x-hold"]));
    scene.until_held(1).await;
    tokio::time::sleep(Duration::from_secs(30)).await;
    let theirs = scene.spawn(request("b", 2 * SMALL, &["x-hold"]));
    scene.until_held(2).await;
    let refused = scene.send(request("a", 2 * SMALL, &[])).await;
    check_busy(&refused);
    assert_eq!(
        retry_after_of(&refused),
        30,
        "the account's own permit, held for 30 s"
    );
    scene.go.add_permits(2);
    for request in [own, theirs] {
        let (status, _, body) = request.await.expect("the request ends");
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}

/// The contract and the pages of the bound's two problems say the pace and the grace in
/// the bound's own numbers: the pause, the time a body has to reach the line, the grace,
/// to whom it is lent and how long an account goes without it, and the waits a refusal
/// asks for.
#[test]
fn the_contract_and_the_problem_pages_say_the_bound_in_its_numbers() {
    let seconds = |duration: Duration| format!("{} seconds", duration.as_secs());
    let document = crate::api::contract::document().expect("the contract");
    let document: serde_json::Value = serde_json::from_str(&document).expect("JSON");
    let contract = document["info"]["description"].as_str().expect("its text");
    let page = |name: &str| crate::problems::find(name).expect("a kind").description;
    let paced = [
        seconds(LARGE_BODY_IDLE),
        seconds(LARGE_BODY_GRACE + at_the_floor(UNAUTHENTICATED_BODY_LIMIT.0)),
        seconds(LARGE_BODY_GRACE),
        seconds(LARGE_BODY_GRACE_COOLDOWN),
        "one of its bodies at a time".to_owned(),
        "half the server's permits".to_owned(),
    ];
    for text in [contract, page("request-too-slow")] {
        for said in &paced {
            assert!(text.contains(said.as_str()), "{said:?} is said in: {text}");
        }
    }
    let waits = format!("1 to {}", seconds(MOST_RETRY_AFTER));
    for text in [contract, page("large-bodies-busy")] {
        assert!(text.contains(&waits), "{waits:?} is said in: {text}");
    }
}
