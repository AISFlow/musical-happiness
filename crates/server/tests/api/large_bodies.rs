//! The bound on the large JSON bodies in flight: a body takes a permit of its account's as
//! what it sent passes 64 KiB, at most two of one account at once and
//! `max_concurrent_large_bodies` of the server. One more is refused with 429,
//! `Retry-After` and the reason `large_bodies_busy`; a body that stops coming, below the
//! line or past it, is answered 408 (`request_too_slow`); an account's grace is lent to
//! one of its bodies at a time and spent by one that needs it; a permit is given back
//! however its request ends; and no operation that takes JSON reads past 64 KiB of it
//! without a permit. A write sent again names the user it was first sent as, and is
//! refused under another user's session.

use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;

use crate::accounting_data::enabled_with;
use crate::common::{
    ApiResponse, Client, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
    UNKNOWN_ID,
};
use crate::dav_basic::issue_dav_token;
use crate::fake_accounting::FakeAccounting;
use crate::library_sync::sync_req;
use crate::mcp::agent_of;
use crate::websocket::read_contract;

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

/// The length a held request declares: as much as the server reads, so that its body
/// does not end while a test runs.
const DECLARED: usize = 12 * 1024 * 1024;

/// A connection to the server at `base` with the head of a request of `token`'s sent: a
/// JSON body of `length` bytes to `path`, sent once the server asks for it
/// (`Expect: 100-continue`).
async fn head(base: &str, token: &str, path: &str, length: usize) -> TcpStream {
    let address = base.trim_start_matches("http://");
    let (host, base) = match address.split_once('/') {
        Some((host, base)) => (host, format!("/{base}")),
        None => (address, String::new()),
    };
    let mut socket = TcpStream::connect(host).await.expect("the server is there");
    let head = format!(
        "POST {base}/api/v1{path} HTTP/1.1\r\nHost: {host}\r\n\
         Authorization: Bearer {token}\r\nContent-Type: application/json\r\n\
         Content-Length: {length}\r\nExpect: 100-continue\r\n\r\n"
    );
    socket
        .write_all(head.as_bytes())
        .await
        .expect("the head is sent");
    socket
}

/// What the server answers on `socket`, as text: an interim answer once its head has
/// come, another once all of it has, or what came before the server closed.
async fn answer_on(socket: &mut (impl AsyncRead + Unpin)) -> String {
    let mut answer = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let read = match socket.read(&mut buffer).await {
            Ok(read) => read,
            // A connection the server reset ends the answer as one it closed does.
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => 0,
            Err(error) => panic!("the answer cannot be read: {error}"),
        };
        answer.extend_from_slice(&buffer[..read]);
        let text = String::from_utf8_lossy(&answer);
        let whole = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
            head.starts_with("HTTP/1.1 1")
                || head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .and_then(|length| length.trim().parse::<usize>().ok())
                    .is_some_and(|length| body.len() >= length)
        });
        if read == 0 || whole {
            return text.into_owned();
        }
    }
}

/// A request that says it will send a large body and sends none of it: it declares a
/// large body, is told to send it (`100 Continue`, once the server reads it), and then
/// sends nothing, or a byte a second.
enum Said {
    Silent { _connection: TcpStream },
    Dripping { _dripping: AbortOnDrop },
}

impl Said {
    /// The connection of a request of `token`'s that was told to send its large body.
    async fn asked(th: &TestServer, token: &str) -> TcpStream {
        let mut socket = head(&th.base_url, token, &boards(), DECLARED).await;
        let answer = answer_on(&mut socket).await;
        assert!(
            answer.starts_with("HTTP/1.1 100"),
            "the body is asked for: {answer}"
        );
        socket
    }

    async fn silent(th: &TestServer, token: &str) -> Self {
        Self::Silent {
            _connection: Self::asked(th, token).await,
        }
    }

    async fn dripping(th: &TestServer, token: &str) -> Self {
        let mut socket = Self::asked(th, token).await;
        let dripping = tokio::spawn(async move {
            while socket.write_all(b" ").await.is_ok() {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
        Self::Dripping {
            _dripping: AbortOnDrop(dripping),
        }
    }
}

/// A connection with a request of `token`'s to `path` on the server at `base` that
/// declared a body of `length` bytes and has sent more than 64 KiB of it, which the
/// server read: it is told to send it (`100 Continue`) once the server reads it, and the
/// server takes what came at once. The requests a test then sends to see the permit
/// taken come after.
async fn past_the_line(base: &str, token: &str, path: &str, length: usize) -> TcpStream {
    let mut socket = head(base, token, path, length).await;
    let answer = answer_on(&mut socket).await;
    assert!(
        answer.starts_with("HTTP/1.1 100"),
        "the body is asked for: {answer}"
    );
    socket
        .write_all(&vec![b' '; SMALL + 1024])
        .await
        .expect("the body's start is sent");
    tokio::time::sleep(Duration::from_millis(200)).await;
    socket
}

/// A request of `token`'s that holds a permit: it sends more than 64 KiB of a large body,
/// and then keeps sending it well over the slowest a large body may come, until it is
/// dropped.
struct Held {
    _feeding: AbortOnDrop,
}

impl Held {
    async fn open(th: &TestServer, token: &str, path: &str) -> Self {
        let mut socket = past_the_line(&th.base_url, token, path, DECLARED).await;
        let feeding = tokio::spawn(async move {
            let piece = vec![b' '; 16 * 1024];
            while socket.write_all(&piece).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        Self {
            _feeding: AbortOnDrop(feeding),
        }
    }
}

/// A task that ends when this is dropped, and its connection with it.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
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
/// made of it: it was refused neither for the bodies in flight nor for its size, nor cut
/// off for its pace.
#[track_caller]
fn check_read(response: &ApiResponse) {
    let refused = [
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::PAYLOAD_TOO_LARGE,
        StatusCode::REQUEST_TIMEOUT,
    ];
    assert!(
        !refused.contains(&response.status),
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

/// Sends a large body as `client` until it is refused for the permits, as it is once the
/// requests that hold them have sent past 64 KiB.
async fn until_busy(client: &Client, path: &str, body: &str) -> ApiResponse {
    for _ in 0..400 {
        let response = client.send_raw_body(Method::POST, path, body).await;
        if response.status == StatusCode::TOO_MANY_REQUESTS {
            return response;
        }
        check_read(&response);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the held requests took no permit");
}

/// A write the page sends again names, in `X-Fvoci-Account`, the user it was first sent
/// as: under another user's session it is refused 412 (`another_account`) and does
/// nothing; under that user's own it is read as any.
#[tokio::test]
async fn a_write_sent_again_as_another_user_is_refused_and_does_nothing() {
    let th = Setup::native().start().await.init_basic().await;
    let mine = th.client.me().await.id;
    let theirs = th.client2.me().await.id;

    let refused = Client::send(
        th.client
            .request(Method::POST, &boards())
            .header("X-Fvoci-Account", &theirs)
            .json(&json!({"title": "sent as another", "visibility": "private"})),
    )
    .await;
    refused.check_status(StatusCode::PRECONDITION_FAILED);
    assert_eq!(
        refused.error_reason(),
        "another_account",
        "{}",
        refused.text()
    );
    assert_eq!(refused.value()["type"], json!("/problems/another-account"));
    let titles = th.client.get(&boards()).await.text();
    assert!(!titles.contains("sent as another"), "{titles}");

    let sent = Client::send(
        th.client
            .request(Method::POST, &boards())
            .header("X-Fvoci-Account", &mine)
            .json(&json!({"title": "sent as mine", "visibility": "private"})),
    )
    .await;
    sent.check_status(StatusCode::CREATED);
    let titles = th.client.get(&boards()).await.text();
    assert!(titles.contains("sent as mine"), "{titles}");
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

    check_busy(&until_busy(&th.client, &boards(), &board_of_length(SMALL + 1)).await);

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

    check_busy(&until_busy(&other, &boards(), &board_of_length(2 * SMALL)).await);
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
    check_busy(&until_busy(&agent, "/mcp", &message).await);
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

/// A body is large for what it sends, not for what it says: four accounts that each
/// declare two large bodies and send nothing, or a byte a second, hold none of the
/// server's eight permits, and a fifth account's large body is read.
#[tokio::test]
async fn a_body_that_only_says_it_is_large_holds_no_permit() {
    let th = Setup::native().start().await.init_basic().await;
    let mut said = Vec::new();
    for name in ["first", "second", "third", "fourth"] {
        let account = th.add_user(name).await;
        said.push(Said::silent(&th, &account.token).await);
        said.push(Said::dripping(&th, &account.token).await);
    }
    let fifth = th.add_user("fifth").await;
    for _ in 0..3 {
        let theirs = fifth
            .send_raw_body(Method::POST, &boards(), &board_of_length(2 * SMALL))
            .await;
        check_read(&theirs);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    drop(said);
    th.teardown().await;
}

/// A large body that stops coming gives its permit back within seconds, and is answered
/// 408 with the reason `request_too_slow`.
#[tokio::test]
async fn a_large_body_that_stops_coming_gives_its_permit_back_in_seconds() {
    let th = Setup::native()
        .configure(|config| config.large_bodies.max_concurrent_large_bodies = 1)
        .start()
        .await
        .init_basic()
        .await;
    let other = th.add_user("other").await;
    let token = th.client.token.clone();
    let mut stalled = past_the_line(&th.base_url, &token, &boards(), 4 * SMALL).await;
    check_busy(&until_busy(&other, &boards(), &board_of_length(2 * SMALL)).await);
    let stopped = Instant::now();
    let answer = tokio::time::timeout(Duration::from_secs(30), answer_on(&mut stalled))
        .await
        .expect("the stalled request is answered");
    assert!(answer.starts_with("HTTP/1.1 408"), "{answer}");
    assert!(answer.contains("request_too_slow"), "{answer}");
    let took = stopped.elapsed();
    assert!(took < Duration::from_secs(20), "answered after {took:?}");
    read_once_given_back(&other, &boards()).await;
    th.teardown().await;
}

/// A body refused for a permit at 64 KiB is answered at once, while its client still sends
/// the rest, and the connection closes after the answer: what the client sends meanwhile
/// is read behind the answer, so the client reads a whole 429 on HTTP/1.1, and not a
/// reset of a connection closed with its body unread.
#[tokio::test]
async fn a_body_refused_as_it_comes_is_answered_while_it_still_comes() {
    let th = Setup::native()
        .configure(|config| config.large_bodies.max_concurrent_large_bodies = 1)
        .start()
        .await
        .init_basic()
        .await;
    let other = th.add_user("other").await;
    let token = th.client.token.clone();
    let _held = Held::open(&th, &token, &boards()).await;
    check_busy(&until_busy(&other, &boards(), &board_of_length(2 * SMALL)).await);
    let sent = Instant::now();
    let socket = past_the_line(&th.base_url, &other.token, &boards(), DECLARED).await;
    let (mut reading, mut writing) = socket.into_split();
    let _feeding = AbortOnDrop(tokio::spawn(async move {
        let piece = vec![b' '; 16 * 1024];
        while writing.write_all(&piece).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }));
    let answer = tokio::time::timeout(Duration::from_secs(30), answer_on(&mut reading))
        .await
        .expect("the refused request is answered");
    let took = sent.elapsed();
    assert!(answer.starts_with("HTTP/1.1 429"), "{answer}");
    assert!(answer.contains("large_bodies_busy"), "{answer}");
    assert!(
        answer
            .lines()
            .any(|line| line.eq_ignore_ascii_case("connection: close")),
        "the connection closes after the answer: {answer}"
    );
    let mut more = [0u8; 1];
    let open = tokio::time::timeout(Duration::from_secs(1), reading.read(&mut more)).await;
    assert!(
        open.is_err(),
        "what is sent is still read a second after the answer: {open:?}"
    );
    assert!(
        took < Duration::from_secs(3),
        "answered after {took:?}, not while the body still came"
    );
    let closed = tokio::time::timeout(Duration::from_secs(15), reading.read(&mut more)).await;
    assert!(
        closed.is_ok(),
        "the connection closes once the rest has been read for as long as it may be"
    );
    th.teardown().await;
}

/// A large body whose client leaves gives its permit back at once, well before the pause
/// it may take.
#[tokio::test]
async fn a_large_body_whose_client_leaves_gives_its_permit_back_at_once() {
    let th = Setup::native()
        .configure(|config| config.large_bodies.max_concurrent_large_bodies = 1)
        .start()
        .await
        .init_basic()
        .await;
    let other = th.add_user("other").await;
    let token = th.client.token.clone();
    let leaving = past_the_line(&th.base_url, &token, &boards(), 4 * SMALL).await;
    check_busy(&until_busy(&other, &boards(), &board_of_length(2 * SMALL)).await);
    drop(leaving);
    let left = Instant::now();
    let body = board_of_length(2 * SMALL);
    loop {
        let response = other.send_raw_body(Method::POST, &boards(), &body).await;
        if response.status != StatusCode::TOO_MANY_REQUESTS {
            check_read(&response);
            break;
        }
        assert!(
            left.elapsed() < Duration::from_secs(3),
            "the permit was not given back when the client left"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    th.teardown().await;
}

/// Drips a byte a second on `socket` until the server answers, and says what it answered.
async fn drip_until_answered(mut socket: TcpStream) -> String {
    let (mut reading, mut writing) = socket.split();
    let dripping = async {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if writing.write_all(b" ").await.is_err() {
                return std::future::pending::<()>().await;
            }
        }
    };
    tokio::select! {
        answer = answer_on(&mut reading) => answer,
        () = dripping => unreachable!("the drip never ends by itself"),
    }
}

/// The requests of `token`'s one after another, as the review's attack sends them, from
/// the one on `socket` on: each declares a large body, sends more than 64 KiB of it, and
/// then a byte a second until it is answered, and the next follows a second after. The
/// requests pay less than the 64 KiB a second a permit costs: had the next followed at
/// once, they would pay it, and keep the permit, as the bound allows.
async fn request_after_request(base: String, token: String, mut socket: TcpStream) {
    loop {
        drip_until_answered(socket).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        socket = past_the_line(&base, &token, &boards(), DECLARED).await;
    }
}

/// Sends a large body as `client` until it is read, which it must be within `limit` of
/// the first try; `since` is when what keeps the permits began.
async fn read_within(client: &Client, limit: Duration, since: Instant) {
    let body = board_of_length(2 * SMALL);
    let asked = Instant::now();
    loop {
        let response = client.send_raw_body(Method::POST, &boards(), &body).await;
        if response.status != StatusCode::TOO_MANY_REQUESTS {
            check_read(&response);
            return;
        }
        check_busy(&response);
        assert!(
            asked.elapsed() < limit,
            "a large body waited {:?}, {:?} after the permits were taken",
            asked.elapsed(),
            since.elapsed()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The review's attack: four accounts send two large bodies each, more than 64 KiB and
/// then a byte a second, one request after another. An account lends its grace to one
/// of its bodies at a time and has none once one needed it, so a fifth account's large
/// body is read within seconds whenever it is sent, from the first eight on.
#[tokio::test]
async fn four_accounts_that_drip_request_after_request_leave_room_for_a_fifth() {
    let th = Setup::native().start().await.init_basic().await;
    let mut attack = Vec::new();
    for name in ["first", "second", "third", "fourth"] {
        let account = th.add_user(name).await;
        for _ in 0..2 {
            let socket = past_the_line(&th.base_url, &account.token, &boards(), DECLARED).await;
            let requests =
                request_after_request(th.base_url.clone(), account.token.clone(), socket);
            attack.push(AbortOnDrop(tokio::spawn(requests)));
        }
    }
    let fifth = th.add_user("fifth").await;
    let taken = Instant::now();
    while taken.elapsed() < Duration::from_secs(25) {
        read_within(&fifth, Duration::from_secs(5), taken).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    drop(attack);
    th.teardown().await;
}

/// An account whose large body needed its grace has none for its next: with one permit on
/// the server, the account's first body that drips holds it through the grace, and its
/// next for about a second, so another account's body is read within seconds.
#[tokio::test]
async fn an_account_whose_body_needed_its_grace_keeps_the_floor_next_time() {
    let th = Setup::native()
        .configure(|config| config.large_bodies.max_concurrent_large_bodies = 1)
        .start()
        .await
        .init_basic()
        .await;
    let other = th.add_user("other").await;
    let token = th.client.token.clone();
    let first = past_the_line(&th.base_url, &token, &boards(), DECLARED).await;
    let answer = drip_until_answered(first).await;
    assert!(answer.starts_with("HTTP/1.1 408"), "{answer}");
    assert!(answer.contains("request_too_slow"), "{answer}");

    let next = past_the_line(&th.base_url, &token, &boards(), DECLARED).await;
    let crossed = Instant::now();
    let _dripping = AbortOnDrop(tokio::spawn(async move {
        drip_until_answered(next).await;
    }));
    read_within(&other, Duration::from_secs(4), crossed).await;
    th.teardown().await;
}

/// A body parked at the line, 64 KiB sent and not a byte more, holds no permit and may not
/// wait there: it is cut off with 408 once it has sent nothing for a few seconds.
#[tokio::test]
async fn a_body_parked_at_64_kib_is_cut_off() {
    let th = Setup::native().start().await.init_basic().await;
    let mut socket = head(&th.base_url, &th.client.token, &boards(), DECLARED).await;
    let asked = answer_on(&mut socket).await;
    assert!(asked.starts_with("HTTP/1.1 100"), "{asked}");
    socket
        .write_all(&vec![b' '; SMALL])
        .await
        .expect("64 KiB are sent");
    let parked = Instant::now();
    let answer = tokio::time::timeout(Duration::from_secs(30), answer_on(&mut socket))
        .await
        .expect("the parked body is cut off");
    assert!(answer.starts_with("HTTP/1.1 408"), "{answer}");
    assert!(answer.contains("request_too_slow"), "{answer}");
    let took = parked.elapsed();
    assert!(took < Duration::from_secs(15), "cut off after {took:?}");
    th.teardown().await;
}

/// The largest body of the mail providers' signed webhook, which takes no session.
const MAIL_EVENT_LIMIT: usize = 256 * 1024;

/// Every operation of the contract that takes JSON: its id, method and path under the
/// API's prefix.
fn json_operations() -> Vec<(String, Method, String)> {
    let contract = read_contract("openapi.json");
    let mut operations = Vec::new();
    for (path, item) in contract["paths"].as_object().expect("paths") {
        for (method, operation) in item.as_object().expect("an item of paths") {
            if operation["requestBody"]["content"]
                .get("application/json")
                .is_some()
            {
                let method =
                    Method::from_bytes(method.to_uppercase().as_bytes()).expect("a method");
                let id = operation["operationId"].as_str().expect("an id").to_owned();
                let path = path.strip_prefix("/api/v1").expect("a path of the API");
                operations.push((id, method, path.to_owned()));
            }
        }
    }
    operations
}

/// `path` with the root workspace for its workspace, which has the accounting data module
/// on, and an identifier of nothing for every other parameter: the bound answers before
/// anything is looked up.
fn filled(path: &str) -> String {
    let mut filled = String::new();
    let mut rest = path;
    while let Some((before, after)) = rest.split_once('{') {
        let (name, after) = after.split_once('}').expect("a closed parameter");
        filled.push_str(before);
        filled.push_str(if name == "workspaceId" {
            ROOT_WORKSPACE_ID
        } else {
            UNKNOWN_ID
        });
        rest = after;
    }
    filled.push_str(rest);
    filled
}

/// No operation that takes JSON reads more than 64 KiB of it without a permit of its
/// account's. With both of the account's permits held, 64 KiB and a byte are refused
/// before the operation's handler runs: 429 (`large_bodies_busy`) where reading more
/// takes a permit, 413 (`request_too_large`) where the operation reads no more. The mail
/// providers' signed webhook, which takes no session and up to 256 KiB, is sent a byte
/// more than that. An operation added outside the bound, in any group, is read and fails
/// this.
#[tokio::test]
async fn every_json_operation_reads_past_64_kib_only_with_a_permit() {
    let bridge = FakeAccounting::start().await;
    let (th, op, _) = enabled_with(&bridge).await;
    let held = [
        Held::open(&th, &op.token, &boards()).await,
        Held::open(&th, &op.token, &boards()).await,
    ];
    check_busy(&until_busy(&op, &boards(), &board_of_length(SMALL + 1)).await);

    let operations = json_operations();
    assert!(operations.len() > 200, "{} operations", operations.len());
    let mut webhooks = 0;
    let mut read = Vec::new();
    for (id, method, path) in &operations {
        let length = if path.starts_with("/mail-events/") {
            webhooks += 1;
            MAIL_EVENT_LIMIT + 1
        } else {
            SMALL + 1
        };
        let response = op
            .send_raw_body(method.clone(), &filled(path), &board_of_length(length))
            .await;
        let bound = match response.status {
            StatusCode::TOO_MANY_REQUESTS => "large_bodies_busy",
            StatusCode::PAYLOAD_TOO_LARGE => "request_too_large",
            _ => "",
        };
        if bound.is_empty() || response.error_reason() != bound {
            read.push(format!(
                "{id} ({method} {path}): {} {}",
                response.status,
                response.text()
            ));
        }
    }
    assert_eq!(webhooks, 1, "the signed mail webhook is the one sent more");
    assert!(
        read.is_empty(),
        "read past 64 KiB without a permit:\n{}",
        read.join("\n")
    );
    drop(held);
    th.teardown().await;
}

/// The largest batch the Zotero plugin sends: no more than 3.5 MiB
/// (`MAX_BATCH_BYTES` in `tools/zotero-plugin/modules/syncPlan.mjs`).
const PLUGIN_BATCH_BYTES: usize = 3584 * 1024;

/// A batch as large as the plugin sends one: 100 papers and 500 highlights, five to a
/// paper, whose text takes it near [`PLUGIN_BATCH_BYTES`].
fn largest_batch() -> serde_json::Value {
    let items: Vec<_> = (0..100)
        .map(|i| json!({"itemKey": format!("ITEM{i:04}"), "itemVersion": 1, "title": format!("Paper {i}")}))
        .collect();
    let annotations: Vec<_> = (0..500)
        .map(|i| {
            json!({
                "itemKey": format!("ITEM{:04}", i / 5),
                "annotationKey": format!("ANN{i:05}"),
                "annotationType": "highlight",
                "text": "x".repeat(7000),
                "position": {"pageIndex": 0},
                "itemVersion": 1
            })
        })
        .collect();
    json!({"libraryId": "users/1", "cursorVersion": 1, "items": items, "annotations": annotations})
}

/// The Zotero plugin's batch sync reads past 64 KiB only with a permit of the device
/// token's user: its largest batch is refused while the user's two permits are held,
/// and synced whole once they are given back.
#[tokio::test]
async fn the_zotero_plugin_s_largest_batch_takes_a_permit_and_is_synced() {
    let th = Setup::native().start().await.init_basic().await;
    let device = issue_dav_token(
        &th.client,
        json!({"name": "Zotero Desktop", "scopes": ["library_sync"]}),
    )
    .await;
    let batch = largest_batch();
    let length = batch.to_string().len();
    assert!(
        (PLUGIN_BATCH_BYTES - 256 * 1024..=PLUGIN_BATCH_BYTES).contains(&length),
        "{length} bytes"
    );
    let token = th.client.token.clone();
    let held = [
        Held::open(&th, &token, &boards()).await,
        Held::open(&th, &token, &boards()).await,
    ];
    check_busy(&until_busy(&th.client, &boards(), &board_of_length(SMALL + 1)).await);
    let sync = || {
        sync_req(
            &th.base_url,
            Method::POST,
            "/library/sync",
            &device.token,
            Some(&batch),
        )
    };

    let (status, answer) = sync().await;
    let answer = String::from_utf8_lossy(&answer).into_owned();
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{answer}");
    assert!(answer.contains("large_bodies_busy"), "{answer}");

    drop(held);
    for _ in 0..200 {
        let (status, answer) = sync().await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        }
        let answer = String::from_utf8_lossy(&answer).into_owned();
        assert_eq!(status, StatusCode::OK, "{answer}");
        let synced: serde_json::Value = serde_json::from_str(&answer).expect("a result");
        assert_eq!(
            (&synced["upsertedItems"], &synced["upsertedAnnotations"]),
            (&json!(100), &json!(500)),
            "{answer}"
        );
        th.teardown().await;
        return;
    }
    panic!("the permits were not given back");
}
