//! The bound on the large JSON bodies in flight: a body over 64 KiB takes a permit of its
//! account's before it is read, at most two of one account at once and
//! `max_concurrent_large_bodies` of the server. One more is refused with 429,
//! `Retry-After` and the reason `large_bodies_busy`, and a permit is given back however
//! its request ends.

use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::mcp::agent_of;

/// The largest body that takes no permit: that of the routes that need no session.
const SMALL: usize = 64 * 1024;

/// The route the bodies are sent to: one that takes JSON (`createBoard`).
fn boards() -> String {
    format!("{TEST_WS}/boards")
}

/// A board to make, padded to `length` bytes with a member the route does not read.
fn board_of_length(length: usize) -> String {
    let frame = r#"{"title":"padded","pad":""}"#.len();
    format!(
        r#"{{"title":"padded","pad":"{}"}}"#,
        "x".repeat(length - frame)
    )
}

/// A request of `token`'s held open after it took its permit. It declares a large body
/// and asks to be told to send it (`Expect: 100-continue`); the server says so once it
/// reads the body, which it does only once the permit is taken. The body never comes.
struct Held {
    /// The request's connection, open while the request is held.
    _connection: TcpStream,
}

impl Held {
    async fn open(th: &TestServer, token: &str, path: &str) -> Self {
        let address = th.base_url.trim_start_matches("http://");
        let (host, base) = match address.split_once('/') {
            Some((host, base)) => (host, format!("/{base}")),
            None => (address, String::new()),
        };
        let mut socket = TcpStream::connect(host).await.expect("the server is there");
        let head = format!(
            "POST {base}/api/v1{path} HTTP/1.1\r\nHost: {host}\r\n\
             Authorization: Bearer {token}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nExpect: 100-continue\r\n\r\n",
            4 * SMALL
        );
        socket
            .write_all(head.as_bytes())
            .await
            .expect("the head is sent");
        let mut answer = Vec::new();
        let mut buffer = [0u8; 1024];
        while !answer.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = socket.read(&mut buffer).await.expect("the server answers");
            assert!(
                read > 0,
                "the server closed: {}",
                String::from_utf8_lossy(&answer)
            );
            answer.extend_from_slice(&buffer[..read]);
        }
        assert!(
            answer.starts_with(b"HTTP/1.1 100"),
            "the body is asked for once the permit is taken: {}",
            String::from_utf8_lossy(&answer)
        );
        Self {
            _connection: socket,
        }
    }
}

/// Checks the refusal of a body over the bound.
#[track_caller]
fn check_busy(response: &ApiResponse) {
    response.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        response.error_reason(),
        "large_bodies_busy",
        "{}",
        response.text()
    );
    assert_eq!(
        response.value()["type"],
        json!("/problems/large-bodies-busy"),
        "the problem of its reason"
    );
    let retry = response.header("retry-after");
    assert!(
        retry.parse::<u64>().is_ok_and(|seconds| seconds >= 1),
        "it says when to try again: {retry:?}"
    );
}

/// Checks that a body was read past the bound and reached its route, whatever the route
/// made of it: it was refused neither for the bodies in flight nor for its size.
#[track_caller]
fn check_read(response: &ApiResponse) {
    assert!(
        ![StatusCode::TOO_MANY_REQUESTS, StatusCode::PAYLOAD_TOO_LARGE].contains(&response.status),
        "{} {}",
        response.status,
        response.text()
    );
}

/// Sends a large body as `client` until it is read, as it is once the permits held
/// before were given back: by a request that ended, however it ended.
async fn read_once_given_back(client: &Client, path: &str) {
    let body = board_of_length(2 * SMALL);
    for _ in 0..200 {
        let response = client.send_raw_body(Method::POST, path, &body).await;
        if response.status != StatusCode::TOO_MANY_REQUESTS {
            check_read(&response);
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the permits were not given back");
}

/// Two large bodies of one account are read at once; a third waits. Another account's
/// is read meanwhile, as is a small one of the first account's, and the permits come
/// back when the two requests are dropped.
#[tokio::test]
async fn one_account_sends_two_large_bodies_at_once() {
    let th = Setup::native().start().await.init_basic().await;
    let other = th.add_user("other").await;
    let token = th.client.token.clone();

    let first = Held::open(&th, &token, &boards()).await;
    let second = Held::open(&th, &token, &boards()).await;

    let third = th
        .client
        .send_raw_body(Method::POST, &boards(), &board_of_length(SMALL + 1))
        .await;
    check_busy(&third);

    let small = th
        .client
        .send_raw_body(Method::POST, &boards(), &board_of_length(SMALL))
        .await;
    check_read(&small);
    let theirs = other
        .send_raw_body(Method::POST, &boards(), &board_of_length(2 * SMALL))
        .await;
    check_read(&theirs);

    drop((first, second));
    read_once_given_back(&th.client, &boards()).await;
    th.teardown().await;
}

/// The server reads no more large bodies at once than `max_concurrent_large_bodies`,
/// whoever sends them.
#[tokio::test]
async fn the_server_reads_as_many_large_bodies_at_once_as_configured() {
    let th = Setup::native()
        .configure(|config| config.large_bodies.max_concurrent_large_bodies = 2)
        .start()
        .await
        .init_basic()
        .await;
    let other = th.add_user("other").await;
    let token = th.client.token.clone();
    let held = [
        Held::open(&th, &token, &boards()).await,
        Held::open(&th, &token, &boards()).await,
    ];

    let theirs = other
        .send_raw_body(Method::POST, &boards(), &board_of_length(2 * SMALL))
        .await;
    check_busy(&theirs);
    let small = other
        .send_raw_body(Method::POST, &boards(), &board_of_length(SMALL))
        .await;
    check_read(&small);

    drop(held);
    read_once_given_back(&other, &boards()).await;
    th.teardown().await;
}

/// A personal API token's bodies to the MCP endpoint take the permits of the token's
/// user: the same as the user's session.
#[tokio::test]
async fn the_mcp_endpoint_takes_the_permits_of_the_token_s_user() {
    let th = Setup::native().start().await.init_basic().await;
    let agent = agent_of(&th, &th.client, "write", &[TEST_WORKSPACE_ID]).await;
    let held = [
        Held::open(&th, &agent.token, "/mcp").await,
        Held::open(&th, &agent.token, "/mcp").await,
    ];
    let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list",
                         "params": {"pad": "x".repeat(2 * SMALL)}})
    .to_string();
    check_busy(&agent.send_raw_body(Method::POST, "/mcp", &message).await);
    check_busy(
        &th.client
            .send_raw_body(Method::POST, &boards(), &board_of_length(2 * SMALL))
            .await,
    );

    drop(held);
    read_once_given_back(&th.client, &boards()).await;
    th.teardown().await;
}

/// A request that is refused gives its permit back: more failing large bodies in a row
/// than the account may send at once are each read and refused for what they say.
#[tokio::test]
async fn a_refused_large_body_gives_its_permit_back() {
    let th = Setup::native().start().await.init_basic().await;
    let not_a_board = format!(r#"{{"title":7,"pad":"{}"}}"#, "x".repeat(2 * SMALL));
    for _ in 0..5 {
        let response = th
            .client
            .send_raw_body(Method::POST, &boards(), &not_a_board)
            .await;
        response.check_status(StatusCode::BAD_REQUEST);
    }
    th.teardown().await;
}
