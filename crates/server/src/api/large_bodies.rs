//! A bound on the large JSON bodies in flight: how many bodies over 64 KiB
//! ([`UNAUTHENTICATED_BODY_LIMIT`](super::limits::UNAUTHENTICATED_BODY_LIMIT)) the routes
//! that take JSON read and decode at once.
//!
//! One body is bounded by `max_request_bytes` (12 MiB unless set), but decoding it costs
//! a multiple of that: about 16 times its length into a [`serde_json::Value`], as a
//! document and a message to the MCP endpoint are decoded. Nothing else bounds how many
//! are decoded together. So a large body takes a [`Permit`] of its account's first:
//! before any of it is read where it declares its length, else as soon as what was read
//! passes 64 KiB. It holds the permit until its handler has answered, and must arrive
//! whole within [`LARGE_BODY_READ_TIMEOUT`] of taking it.
//!
//! One account holds at most `max_concurrent_large_bodies_per_account` permits, so that
//! it cannot take the whole server's `max_concurrent_large_bodies`. A body that finds
//! none free is refused with 429 (`large_bodies_busy`) and `Retry-After`. A smaller body
//! never takes a permit.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use crate::config::large_bodies::LargeBodySettings;
use crate::error::AppError;

/// How long a body that holds a permit may take to arrive whole, from when it took the
/// permit: a client that stops sending gives the permit back then, and is answered 400.
/// 12 MiB arrive in that time at 1.7 Mbit/s.
pub(crate) const LARGE_BODY_READ_TIMEOUT: Duration = Duration::from_mins(1);

/// The `Retry-After` of a refusal, in seconds: a body is decoded in well under one.
const RETRY_AFTER_SECONDS: u64 = 1;

/// Why no code that holds the lock of [`LargeBodies`] panics, so that it is never poisoned.
const NEVER_POISONED: &str = "the counts of the permits are changed without a panic";

/// The permits for large bodies: how many the server and each account hold.
#[derive(Debug)]
pub(crate) struct LargeBodies {
    /// How many one account may hold at once.
    per_account: usize,
    /// How many the server gives out at once.
    server: usize,
    held: Mutex<Held>,
}

/// The permits given out.
#[derive(Debug, Default)]
struct Held {
    /// By every account.
    total: usize,
    /// By each account that holds any, by its user's identifier.
    by_account: HashMap<String, usize>,
}

impl LargeBodies {
    /// The permits of a server configured with `settings`.
    pub(crate) fn new(settings: LargeBodySettings) -> Self {
        let count = |setting: u32| usize::try_from(setting).unwrap_or(usize::MAX).max(1);
        Self {
            per_account: count(settings.max_concurrent_large_bodies_per_account),
            server: count(settings.max_concurrent_large_bodies),
            held: Mutex::default(),
        }
    }

    /// Takes a permit for a body of `account`, the identifier of the user who sends it.
    ///
    /// # Errors
    ///
    /// Returns 429 (`large_bodies_busy`, with `Retry-After`) where the account or the
    /// server holds as many permits as it may.
    pub(crate) fn take(self: &Arc<Self>, account: &str) -> Result<Permit, AppError> {
        let mut held = self.held.lock().expect(NEVER_POISONED);
        let of_account = held.by_account.get(account).copied().unwrap_or(0);
        if held.total >= self.server || of_account >= self.per_account {
            return Err(AppError::large_bodies_busy(RETRY_AFTER_SECONDS));
        }
        held.total += 1;
        *held.by_account.entry(account.to_owned()).or_default() += 1;
        Ok(Permit {
            bodies: Arc::clone(self),
            account: account.to_owned(),
        })
    }

    /// How many permits are held, by every account.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.held.lock().expect(NEVER_POISONED).total
    }
}

/// A permit to read and decode one large body, given back when it is dropped.
#[derive(Debug)]
#[must_use = "the permit is given back as soon as it is dropped"]
pub(crate) struct Permit {
    bodies: Arc<LargeBodies>,
    account: String,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut held = self.bodies.held.lock().expect(NEVER_POISONED);
        held.total = held.total.saturating_sub(1);
        if let Some(count) = held.by_account.get_mut(&self.account) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                held.by_account.remove(&self.account);
            }
        }
    }
}

/// The large body of one request whose account may send one: the permit it took once it
/// needed one, and when it must have arrived whole.
#[derive(Debug)]
pub(crate) struct AccountBody {
    bodies: Arc<LargeBodies>,
    account: String,
    permit: Option<(Permit, Instant)>,
}

impl AccountBody {
    /// The body of a request of `account`'s, which has taken no permit yet.
    pub(crate) fn new(bodies: Arc<LargeBodies>, account: String) -> Self {
        Self {
            bodies,
            account,
            permit: None,
        }
    }

    /// Takes the permit, unless the body took it already.
    ///
    /// # Errors
    ///
    /// As [`LargeBodies::take`].
    pub(crate) fn take(&mut self) -> Result<(), AppError> {
        if self.permit.is_none() {
            let permit = self.bodies.take(&self.account)?;
            self.permit = Some((permit, Instant::now() + LARGE_BODY_READ_TIMEOUT));
        }
        Ok(())
    }

    /// When the body must have arrived whole: never, before it takes a permit.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.permit.as_ref().map(|(_, deadline)| *deadline)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::body::{Body, Bytes};
    use axum::extract::{Request, State};
    use axum::http::header::{CONTENT_LENGTH, RETRY_AFTER};
    use axum::http::{HeaderMap, StatusCode};
    use axum::middleware::{self, Next};
    use axum::response::Response;
    use axum::routing::post;
    use futures_util::stream;
    use tokio::sync::{Semaphore, mpsc};
    use tokio::task::JoinHandle;
    use tower::ServiceExt as _;

    use super::*;
    use crate::api::limits::{BodyLimit, limit_account_body};

    /// The largest body a route of the tests reads.
    const LIMIT: u64 = 1024 * 1024;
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

    /// A body that holds a permit and stops coming is answered 400 once it had
    /// [`LARGE_BODY_READ_TIMEOUT`], and gives its permit back.
    #[tokio::test(start_paused = true)]
    async fn a_body_that_stops_coming_gives_its_permit_back() {
        let scene = Scene::new(8, 2);
        let (chunks, receiver) = mpsc::channel(1);
        let mut stalled = streamed("a", receiver);
        stalled
            .headers_mut()
            .insert(CONTENT_LENGTH, (4 * SMALL).into());
        let stalled = scene.spawn(stalled);
        scene.until_held(1).await;
        let asked = Instant::now();
        let (status, _, body) = stalled.await.expect("the request ends");
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(
            asked.elapsed() >= LARGE_BODY_READ_TIMEOUT,
            "it had its time"
        );
        assert_eq!(scene.bodies.held(), 0);
        drop(chunks);
    }
}
