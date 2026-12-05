//! The request log and the containment of handler panics.

use std::net::SocketAddr;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{CONTENT_ENCODING, CONTENT_LENGTH};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use futures_util::FutureExt as _;
use percent_encoding::percent_decode_str;
use tracing::Instrument as _;
use uuid::Uuid;

use crate::app::App;
use crate::client_address::{self, ClientAddress};
use crate::config::TrustedProxies;
use crate::connection::Connection;
use crate::error::{AppError, PROBLEMS_PATH};
use crate::error_response::ReportedError;

/// The response header that carries the identifier of the request.
const X_REQUEST_ID: &str = "x-request-id";

/// Where a connection comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    /// A TCP connection from this address.
    Tcp(SocketAddr),
    /// A connection through the administration socket.
    Unix,
}

impl Peer {
    /// Where the connection of a request comes from, if the server said
    /// ([`Connection`]).
    pub(crate) fn of(request: &Request) -> Option<Self> {
        request
            .extensions()
            .get::<ConnectInfo<Connection>>()
            .map(|ConnectInfo(connection)| connection.peer)
    }
}

/// What the request log knows of how the server is served.
#[derive(Debug, Default)]
pub(crate) struct Served {
    /// The reverse proxies whose word about the client's address is taken.
    pub(crate) proxies: TrustedProxies,
    /// The path everything is served under; empty at the root of the host.
    pub(crate) base_path: String,
}

/// Returns the client of a request: its address, also behind the reverse proxies the
/// configuration trusts, and how the log shows it.
fn client_of(
    proxies: &TrustedProxies,
    headers: &HeaderMap,
    peer: Option<Peer>,
) -> (ClientAddress, String) {
    match peer {
        Some(Peer::Tcp(peer)) => {
            let address = client_address::client_of(proxies, peer.ip(), headers);
            (ClientAddress(Some(address)), address.to_string())
        }
        Some(Peer::Unix) => (ClientAddress(None), "unix socket".to_owned()),
        None => (ClientAddress(None), "unknown".to_owned()),
    }
}

/// The paths of the probes a deployment sends every few seconds, under the base path:
/// their request lines are `DEBUG` while they answer below 400.
const PROBE_PATHS: [&str; 1] = ["/api/v1/ready"];

/// Logs every request: method, path, status, duration, client address and the
/// identifier it gave the request, inside the span `request` that every log line of the
/// request carries: its `request_id`, and its `org_id` once [`note_organization`] knows.
///
/// The identifier is a random one of this server's making. It goes into the span,
/// into the `x-request-id` response header and into the body of an error answer (its
/// `requestId`, and its `instance` as a URN), so that what a user reports can be found
/// in the log. The `type` of an error answer gets the path the server is served under
/// before it, so that it is the address of the page about it. An identifier the client
/// sends is not taken over: it would let a client write into the log.
///
/// The query string is left out because it can carry the read token of a shared board,
/// and no header is logged, so neither are the session token and the cookies. A probe
/// that is answered ([`PROBE_PATHS`]) is logged at `DEBUG`; one refused stays `INFO`
/// and one that fails is a `WARN`, so that an outage the probe sees is seen.
pub(crate) async fn log_request(
    State(served): State<Arc<Served>>,
    mut request: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let request_id = Uuid::now_v7();
    let span = tracing::info_span!("request", %request_id, org_id = tracing::field::Empty);
    let method = request.method().clone();
    let probe = method == Method::GET
        && request
            .uri()
            .path()
            .strip_prefix(served.base_path.as_str())
            .is_some_and(|path| PROBE_PATHS.contains(&path));
    let path = logged_path(request.uri().path());
    let peer = Peer::of(&request);
    let (address, client) = client_of(&served.proxies, request.headers(), peer);
    // For the handlers that count by where a request comes from: the same address the
    // log shows.
    request.extensions_mut().insert(address);

    let response = next.run(request).instrument(span.clone()).await;
    let response = identify(response, &request_id.to_string(), &served.base_path);

    // Whole microseconds, shown as milliseconds.
    let duration_ms = (started.elapsed().as_secs_f64() * 1_000_000.0).round() / 1000.0;
    let status = response.status().as_u16();
    macro_rules! line {
        ($level:ident) => {
            tracing::$level!(%method, path, status, duration_ms, client, "request")
        };
    }
    span.in_scope(|| match (probe, status) {
        (true, ..400) => line!(debug),
        (true, 500..) => line!(warn),
        _ => line!(info),
    });
    response
}

/// Names the organization `app` reaches on the span of the request being served
/// ([`log_request`]), so that its lines from here on carry it: called where a request
/// enters its organization.
pub(crate) fn note_organization(app: &App) {
    if let Some(org_id) = app.store().tenant().org_id() {
        tracing::Span::current().record("org_id", tracing::field::display(org_id));
    }
}

/// Puts the identifier of the request on its response: into the header, and into the
/// body if the response is an error of this server's own format, whose `type` is made
/// the address of its page under `base_path`.
fn identify(mut response: Response, request_id: &str, base_path: &str) -> Response {
    if let Some(ReportedError(mut body)) = response.extensions_mut().remove::<ReportedError>() {
        if body.problem_type.starts_with(PROBLEMS_PATH) {
            body.problem_type.insert_str(0, base_path);
        }
        body.instance = Some(format!("urn:uuid:{request_id}"));
        body.request_id = Some(request_id.to_owned());
        // An error body is a handful of strings; serializing it cannot fail.
        if let Ok(bytes) = serde_json::to_vec(&body) {
            let (mut parts, _) = response.into_parts();
            parts.headers.remove(CONTENT_LENGTH);
            // The body is written anew, as it is: an encoding of the one before is gone.
            parts.headers.remove(CONTENT_ENCODING);
            response = Response::from_parts(parts, Body::from(bytes));
        }
        // Kept, as sent, for the measurement of the requests, which counts problems.
        response.extensions_mut().insert(ReportedError(body));
    }
    if let Ok(value) = HeaderValue::from_str(request_id) {
        response.headers_mut().insert(X_REQUEST_ID, value);
    }
    response
}

/// The parts of an address followed by a path-embedded secret token, under whatever base
/// path the server is served at: `invite` for invitations, `calendar` for live `.ics`
/// subscription feeds, `forms` for the public intake forms (`/forms/<token>`,
/// `/api/v1/forms/<token>/submit`). What follows any of them is a credential and is
/// left out of request logs; an organization's own form addresses
/// (`…/boards/<id>/forms/<id>`) lose their form's identifier with it.
const SECRET_PATH_SEGMENTS: [&[u8]; 3] = [b"invite", b"calendar", b"forms"];

/// The path of a request as the log has it: addresses whose next segment carries a
/// credential (`/invite/<token>`, `/api/v1/calendar/<token>.ics`) have what follows left
/// out of the log.
///
/// Each segment is read once its percent-escapes are undone (`/%69nvite/…` is `/invite/…`),
/// in any letter case: an address redacted once too often loses what follows in the log,
/// and no more.
fn logged_path(path: &str) -> String {
    let mut start = 0;
    for part in path.split('/') {
        let end = start + part.len();
        if end < path.len() {
            let decoded: Vec<u8> = percent_decode_str(part).collect();
            if SECRET_PATH_SEGMENTS
                .iter()
                .any(|segment| decoded.eq_ignore_ascii_case(segment))
            {
                let page = path.get(..end).unwrap_or(path);
                return format!("{page}/<token>");
            }
        }
        start = end + 1;
    }
    path.to_owned()
}

/// Answers with the standard 500 when a handler panics, instead of dropping the
/// connection.
pub(crate) async fn contain_panics(request: Request, next: Next) -> Response {
    let path = logged_path(request.uri().path());
    match AssertUnwindSafe(next.run(request)).catch_unwind().await {
        Ok(response) => response,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("a panic without a message");
            tracing::error!(panic = message, path, "http handler panic");
            AppError::internal("http handler panic").into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::body::Body;
    use axum::http::StatusCode;
    use axum::middleware;
    use axum::routing::get;
    use tower::ServiceExt as _;

    use super::*;

    const X_FORWARDED_FOR: &str = "x-forwarded-for";

    /// The peer the connections of these tests come from.
    fn socket_peer() -> Peer {
        Peer::Tcp("192.0.2.1:5000".parse().expect("a socket address"))
    }

    async fn boom() -> &'static str {
        panic!("boom");
    }

    /// A handler whose store failed: the 500 that `AppError::log` writes an `ERROR` of.
    async fn fails() -> AppError {
        AppError::internal("the store is gone")
    }

    /// The readiness probe: 503 when the request says `x-unready`.
    async fn ready(headers: HeaderMap) -> StatusCode {
        if headers.contains_key("x-unready") {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::OK
        }
    }

    /// A handler that enters an organization and then logs.
    async fn in_org() -> &'static str {
        let org_id = "0193a1b2-0000-7000-8000-000000000001";
        tracing::Span::current().record("org_id", tracing::field::display(org_id));
        tracing::info!("handled in the organization");
        "fine"
    }

    fn forwarded(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            X_FORWARDED_FOR,
            value.parse().expect("a valid header value"),
        );
        headers
    }

    fn proxies(ranges: &[&str]) -> TrustedProxies {
        let ranges: Vec<String> = ranges.iter().map(|range| (*range).to_owned()).collect();
        TrustedProxies::parse(&ranges).expect("valid ranges")
    }

    #[test]
    fn the_token_of_an_invitation_is_not_in_a_logged_path() {
        for (path, logged) in [
            ("/invite/secret-token", "/invite/<token>"),
            ("/base/invite/secret-token", "/base/invite/<token>"),
            ("/invite/secret/more", "/invite/<token>"),
            ("/invite/", "/invite/<token>"),
            ("/invite", "/invite"),
            // As the app reads the address: with its escapes undone.
            ("/%69nvite/secret-token", "/%69nvite/<token>"),
            ("/base/inv%69te/secret-token", "/base/inv%69te/<token>"),
            ("/INVITE/secret-token", "/INVITE/<token>"),
            ("/invite//secret-token", "/invite/<token>"),
            ("/%invite/not-a-token", "/%invite/not-a-token"),
            ("/inv%2Fite/not-a-token", "/inv%2Fite/not-a-token"),
            ("/invited/people", "/invited/people"),
            ("/api/v1/invitations/accept", "/api/v1/invitations/accept"),
            ("/w/1/boards/2", "/w/1/boards/2"),
        ] {
            assert_eq!(logged_path(path), logged, "{path}");
        }
    }

    #[test]
    fn client_is_the_socket_peer_unless_the_peer_is_a_trusted_proxy() {
        let headers = forwarded("203.0.113.7");
        let nobody = proxies(&[]);
        let peer_address = "192.0.2.1".parse().expect("an address");
        assert_eq!(
            client_of(&nobody, &headers, Some(socket_peer())),
            (ClientAddress(Some(peer_address)), "192.0.2.1".to_owned()),
            "the header is not believed unless it comes from a trusted proxy"
        );
        assert_eq!(
            client_of(&nobody, &headers, Some(Peer::Unix)),
            (ClientAddress(None), "unix socket".to_owned())
        );
        assert_eq!(
            client_of(&nobody, &headers, None),
            (ClientAddress(None), "unknown".to_owned())
        );

        let trusting = proxies(&["192.0.2.0/24"]);
        let (address, shown) = client_of(
            &trusting,
            &forwarded("1.2.3.4, 2001:db8::7"),
            Some(socket_peer()),
        );
        assert_eq!(
            shown, "2001:db8::7",
            "what the proxy added, not the left end"
        );
        assert_eq!(
            address,
            ClientAddress(Some("2001:db8::7".parse().expect("an address")))
        );
        for junk in ["", "unknown", "203.0.113.7:port", "evil\tclient=10.0.0.1"] {
            assert_eq!(
                client_of(&trusting, &forwarded(junk), Some(socket_peer())).1,
                "192.0.2.1",
                "{junk:?} is not an address and is not copied into the log"
            );
        }
        // An address with a port is the address: what is logged is what was read, not
        // the text that was sent.
        assert_eq!(
            client_of(
                &trusting,
                &forwarded("203.0.113.7:1234"),
                Some(socket_peer())
            )
            .1,
            "203.0.113.7"
        );
    }

    /// A log output that tests can read back.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .expect("lock poisoned")
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Captured {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().expect("lock poisoned")).into_owned()
        }
    }

    /// Sends one request through both layers and returns the status, the body and
    /// what was logged.
    async fn logged(proxies: TrustedProxies, request: Request) -> (StatusCode, String, String) {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        let router = Router::new()
            .route("/api/v1/boards/{board_id}", get(|| async { "fine" }))
            .route("/api/v1/boom", get(boom))
            .route("/api/v1/fails", get(fails))
            .route("/base/api/v1/ready", get(ready))
            .route("/api/v1/in-org", get(in_org))
            .layer(middleware::from_fn(contain_panics))
            .layer(middleware::from_fn_with_state(
                Arc::new(Served {
                    proxies,
                    base_path: "/base".to_owned(),
                }),
                log_request,
            ));
        let response = router
            .oneshot(request)
            .await
            .expect("the router does not fail");
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("the body is read");
        (
            status,
            String::from_utf8_lossy(&body).into_owned(),
            captured.text(),
        )
    }

    /// The time `log_request` adds to a request, with a subscriber that writes each
    /// line (at `INFO`) to nowhere: the median of [`OVERHEAD_ROUNDS`] rounds of
    /// [`OVERHEAD_REQUESTS`] requests each, through the same router with and without it.
    #[tokio::test]
    #[ignore = "a measurement: run alone with --ignored --nocapture"]
    async fn the_request_log_costs_little_per_request() {
        const OVERHEAD_REQUESTS: u32 = 20_000;
        const OVERHEAD_ROUNDS: usize = 9;
        async fn round(router: &Router) -> f64 {
            let started = Instant::now();
            for _ in 0..OVERHEAD_REQUESTS {
                let mut request = Request::get("/api/v1/boards/b1")
                    .body(Body::empty())
                    .expect("a valid request");
                request.extensions_mut().insert(ConnectInfo(Connection {
                    peer: socket_peer(),
                    breaker: None,
                }));
                let response = router.clone().oneshot(request).await.expect("answered");
                assert_eq!(response.status(), StatusCode::OK);
            }
            started.elapsed().as_secs_f64() * 1e9 / f64::from(OVERHEAD_REQUESTS)
        }
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .with_writer(io::sink)
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let bare = Router::new()
            .route("/api/v1/boards/{board_id}", get(|| async { "fine" }))
            .layer(middleware::from_fn(contain_panics));
        let logged = bare.clone().layer(middleware::from_fn_with_state(
            Arc::new(Served {
                proxies: proxies(&[]),
                base_path: String::new(),
            }),
            log_request,
        ));
        let mut added = Vec::with_capacity(OVERHEAD_ROUNDS);
        for _ in 0..OVERHEAD_ROUNDS {
            let without = round(&bare).await;
            let with = round(&logged).await;
            added.push(with - without);
        }
        added.sort_by(f64::total_cmp);
        println!(
            "REQUEST_LOG_OVERHEAD median {:.0} ns a request over {OVERHEAD_ROUNDS} rounds of \
             {OVERHEAD_REQUESTS}",
            added[OVERHEAD_ROUNDS / 2]
        );
    }

    #[tokio::test]
    async fn request_log_has_no_query_string_and_no_credentials() {
        let mut request =
            Request::get("/api/v1/boards/b1?readToken=SECRET-READ&other=SECRET-OTHER")
                .header("Authorization", "Bearer SECRET-BEARER")
                .header("Cookie", "fvoci_session=SECRET-COOKIE")
                .header(X_FORWARDED_FOR, "203.0.113.7")
                .body(Body::empty())
                .expect("a valid request");
        request.extensions_mut().insert(ConnectInfo(Connection {
            peer: socket_peer(),
            breaker: None,
        }));

        let (status, body, log) = logged(proxies(&[]), request).await;

        assert_eq!(status, StatusCode::OK, "{body}");
        for expected in [
            "request",
            "method=GET",
            "path=\"/api/v1/boards/b1\"",
            "status=200",
            "duration_ms=",
            "client=\"192.0.2.1\"",
        ] {
            assert!(log.contains(expected), "{expected:?} is logged: {log}");
        }
        for secret in ["SECRET", "readToken", "203.0.113.7"] {
            assert!(!log.contains(secret), "{secret:?} is not logged: {log}");
        }
    }

    #[tokio::test]
    async fn request_log_names_the_forwarded_client_behind_trusted_proxies() {
        let mut request = Request::get("/api/v1/boards/b1")
            .header(X_FORWARDED_FOR, "203.0.113.7, 10.0.0.1")
            .body(Body::empty())
            .expect("a valid request");
        request.extensions_mut().insert(ConnectInfo(Connection {
            peer: socket_peer(),
            breaker: None,
        }));

        let (_, _, log) = logged(proxies(&["192.0.2.1", "10.0.0.0/8"]), request).await;

        assert!(log.contains("client=\"203.0.113.7\""), "{log}");
    }

    /// A handler panic becomes the standard 500 response, and the request is still logged.
    #[tokio::test]
    async fn handler_panic_becomes_the_internal_server_error_response() {
        let request = Request::get("/api/v1/boom?readToken=SECRET-READ")
            .body(Body::empty())
            .expect("a valid request");

        let (status, body, log) = logged(proxies(&[]), request).await;

        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        let error: fvoci_model::Problem =
            serde_json::from_str(&body).expect("the standard error body");
        assert_eq!(
            error.problem_type, "/base/problems/internal",
            "the type is under the path the server is served at: {body}"
        );
        assert_eq!(error.status, 500, "{body}");
        assert_eq!(error.detail, "internal server error", "{body}");
        let request_id = error.request_id.expect("the identifier of the request");
        assert_eq!(request_id.len(), 36, "a random identifier: {request_id}");
        assert_eq!(
            error.instance,
            Some(format!("urn:uuid:{request_id}")),
            "the instance is the request: {body}"
        );
        assert!(
            log.contains(&format!("request{{request_id={request_id}")),
            "the log lines of the request carry the identifier of the answer: {log}"
        );
        assert!(log.contains("http handler panic"), "{log}");
        assert!(log.contains("panic=\"boom\""), "{log}");
        assert!(log.contains("status=500"), "{log}");
        assert!(!log.contains("SECRET"), "the query is not logged: {log}");
    }

    #[test]
    fn the_token_of_an_intake_form_is_not_in_a_logged_path() {
        for (path, logged) in [
            ("/forms/secret-token", "/forms/<token>"),
            ("/base/forms/secret-token", "/base/forms/<token>"),
            ("/api/v1/forms/secret-token", "/api/v1/forms/<token>"),
            ("/api/v1/forms/secret-token/submit", "/api/v1/forms/<token>"),
            (
                "/api/v1/%66orms/secret-token/submit",
                "/api/v1/%66orms/<token>",
            ),
            ("/api/v1/w/1/boards/2/forms", "/api/v1/w/1/boards/2/forms"),
        ] {
            assert_eq!(logged_path(path), logged, "{path}");
        }
    }

    /// Every route of the contract whose path holds a secret token has the segment
    /// before it in [`SECRET_PATH_SEGMENTS`], so that a route added later cannot write
    /// its token into the log. A parameter is a token when its name is `token` or ends
    /// in `Token`; one ending in `Id` (`{tokenId}`) names an API token by its
    /// identifier, which is no credential, and is not.
    #[test]
    fn every_token_in_a_path_of_the_contract_follows_a_secret_segment() {
        let contract: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../contracts/openapi.json"
        )))
        .expect("the contract is JSON");
        let paths = contract["paths"]
            .as_object()
            .expect("the contract has paths");
        let mut secret = Vec::new();
        for path in paths.keys() {
            let segments: Vec<&str> = path.split('/').collect();
            for (at, segment) in segments.iter().enumerate() {
                let names = segment
                    .split('{')
                    .skip(1)
                    .filter_map(|rest| rest.split_once('}'));
                if !names
                    .map(|(name, _)| name)
                    .any(|name| name == "token" || name.ends_with("Token"))
                {
                    continue;
                }
                secret.push(path.clone());
                let before = at.checked_sub(1).and_then(|before| segments.get(before));
                assert!(
                    before.is_some_and(|before| SECRET_PATH_SEGMENTS
                        .iter()
                        .any(|kept| before.as_bytes().eq_ignore_ascii_case(kept))),
                    "{path}: the segment before its token is not in SECRET_PATH_SEGMENTS"
                );
                let filled = path.replace(segment, "SECRET");
                assert!(!logged_path(&filled).contains("SECRET"), "{filled}");
            }
        }
        assert!(
            secret.len() >= 3,
            "the contract has its token routes: {secret:?}"
        );
    }

    #[tokio::test]
    async fn the_error_line_of_a_failed_request_carries_its_identifier() {
        let request = Request::get("/api/v1/fails")
            .body(Body::empty())
            .expect("a valid request");

        let (status, body, log) = logged(proxies(&[]), request).await;

        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        let error: fvoci_model::Problem =
            serde_json::from_str(&body).expect("the standard error body");
        let request_id = error.request_id.expect("the identifier of the request");
        let error_line = log
            .lines()
            .find(|line| line.contains("ERROR") && line.contains("API error"))
            .unwrap_or_else(|| panic!("an ERROR line: {log}"));
        assert!(
            error_line.contains(&format!("request_id={request_id}")),
            "the error carries the identifier the answer tells: {error_line}"
        );
    }

    #[tokio::test]
    async fn a_probe_is_logged_at_debug_unless_it_fails() {
        for (unready, level, status) in [(false, "DEBUG", 200), (true, "WARN", 503)] {
            let mut request = Request::get("/base/api/v1/ready");
            if unready {
                request = request.header("x-unready", "1");
            }
            let request = request.body(Body::empty()).expect("a valid request");
            let (_, _, log) = logged(proxies(&[]), request).await;
            let line = log
                .lines()
                .find(|line| line.contains("path=\"/base/api/v1/ready\""))
                .unwrap_or_else(|| panic!("a request line: {log}"));
            assert!(line.contains(level), "{status} is {level}: {line}");
            assert!(line.contains(&format!("status={status}")), "{line}");
        }
        let request = Request::get("/api/v1/boards/b1")
            .body(Body::empty())
            .expect("a valid request");
        let (_, _, log) = logged(proxies(&[]), request).await;
        assert!(log.contains(" INFO "), "another route stays INFO: {log}");
    }

    #[tokio::test]
    async fn the_lines_after_a_request_enters_its_organization_carry_it() {
        let request = Request::get("/api/v1/in-org")
            .body(Body::empty())
            .expect("a valid request");

        let (_, _, log) = logged(proxies(&[]), request).await;

        let org = "org_id=0193a1b2-0000-7000-8000-000000000001";
        for message in ["handled in the organization", "status=200"] {
            let line = log
                .lines()
                .find(|line| line.contains(message))
                .unwrap_or_else(|| panic!("{message}: {log}"));
            assert!(line.contains(org) && line.contains("request_id="), "{line}");
        }
    }

    #[test]
    fn calendar_feed_secret_is_redacted_in_logged_path() {
        assert_eq!(
            logged_path("/api/v1/calendar/super-secret-feed-token.ics"),
            "/api/v1/calendar/<token>"
        );
        assert_eq!(
            logged_path("/base/api/v1/%63alendar/super-secret-feed-token.ics"),
            "/base/api/v1/%63alendar/<token>"
        );
        assert_eq!(
            logged_path("/api/v1/users/me/calendar-feed"),
            "/api/v1/users/me/calendar-feed"
        );
    }
}
