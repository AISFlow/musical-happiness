//! The tests of the Anthropic client, against an API served on the loopback interface.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::config::ai::AiSettings;

use super::*;

/// The API on the loopback interface: `after` is waited before the headers of the
/// answer, then its pieces come one by one, and the answer stays open.
async fn answering(after: Duration, body: Vec<String>) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("a free port");
    let address = listener.local_addr().expect("the address");
    let serving = tokio::spawn(async move {
        let Ok((mut socket, _)) = listener.accept().await else {
            return;
        };
        let mut request = Vec::new();
        let mut buffer = [0u8; 4096];
        // The request is read whole before the answer is made, as the API reads it.
        let body_at = loop {
            let Ok(read) = socket.read(&mut buffer).await else {
                return;
            };
            if read == 0 {
                return;
            }
            request.extend_from_slice(&buffer[..read]);
            if let Some(at) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                break at + 4;
            }
        };
        let length = content_length(&request[..body_at]);
        while request.len() < body_at + length {
            let Ok(read) = socket.read(&mut buffer).await else {
                return;
            };
            if read == 0 {
                return;
            }
            request.extend_from_slice(&buffer[..read]);
        }
        tokio::time::sleep(after).await;
        let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\
                    connection: close\r\n\r\n";
        if socket.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        for piece in &body {
            if socket.write_all(piece.as_bytes()).await.is_err() {
                return;
            }
        }
        let _ = socket.flush().await;
        // Held open past every piece, so that the answer ends as the reader waits.
        tokio::time::sleep(Duration::from_secs(600)).await;
    });
    (format!("http://{address}"), serving)
}

/// How long the body of the request in `head` is.
fn content_length(head: &[u8]) -> usize {
    String::from_utf8_lossy(head)
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if !name.eq_ignore_ascii_case("content-length") {
                return None;
            }
            value.trim().parse().ok()
        })
        .unwrap_or(0)
}

fn service(url: String, idle: Duration, whole: Duration) -> AiService {
    AiSettings {
        anthropic_api_url: url,
        anthropic_api_key: "sk-ant-test-0123456789abcdef".to_owned(),
        timeout: whole,
        idle_timeout: idle,
        ..AiSettings::default()
    }
    .service()
    .expect("a service")
}

fn key() -> ApiKey {
    ApiKey::new("sk-ant-test-0123456789abcdef").expect("a key")
}

fn question() -> Prompt {
    Prompt {
        system: String::new(),
        user: "Say something.".to_owned(),
    }
}

fn event(name: &str, data: &serde_json::Value) -> String {
    format!("event: {name}\ndata: {data}\n\n")
}

/// The answer `url` gives, read to its end.
async fn whole(url: String) -> Result<Finished, Failure> {
    let anthropic = Anthropic::new(&service(
        url,
        Duration::from_mins(1),
        Duration::from_mins(10),
    ))
    .expect("a client");
    let mut answering = anthropic
        .ask(&key(), "claude-opus-5-5", &question(), 64)
        .await?;
    loop {
        match answering.next().await? {
            Some(Piece::Done(finished)) => return Ok(finished),
            Some(_) => {}
            None => panic!("the answer ended without being whole"),
        }
    }
}

/// The events that begin every answer, and the text of one piece of it.
fn beginning() -> Vec<String> {
    vec![
        event(
            "message_start",
            &json!({"type": "message_start", "message": {"model": "claude-opus-5-5",
                    "usage": {"input_tokens": 42}}}),
        ),
        event(
            "content_block_start",
            &json!({"type": "content_block_start", "index": 0,
                    "content_block": {"type": "text", "text": ""}}),
        ),
        event(
            "content_block_delta",
            &json!({"type": "content_block_delta", "index": 0,
                    "delta": {"type": "text_delta", "text": "배포 "}}),
        ),
    ]
}

#[test]
fn a_status_says_what_failed() {
    assert_eq!(failure_of(401, None), Failure::KeyRejected);
    assert_eq!(failure_of(403, None), Failure::KeyRejected);
    assert_eq!(failure_of(404, None), Failure::ModelNotFound);
    assert_eq!(failure_of(429, None), Failure::RateLimited(None));
    assert_eq!(
        failure_of(429, Some(Duration::from_secs(12))),
        Failure::RateLimited(Some(Duration::from_secs(12)))
    );
    assert_eq!(failure_of(529, None), Failure::Unreachable);
    assert_eq!(
        failure_of(400, None),
        Failure::Broken("status_400".to_owned())
    );
    assert_eq!(
        Failure::Broken("overloaded_error".to_owned()).kind(),
        "overloaded_error"
    );
}

/// The headers of the answer come after three quarters of the idle time, and nothing
/// follows them: the wait for the first piece is the rest of the one idle time, not a
/// new one after the headers.
#[tokio::test]
async fn one_idle_time_bounds_the_headers_and_the_first_piece_together() {
    let idle = Duration::from_secs(2);
    let after = Duration::from_millis(1500);
    let (url, serving) = answering(after, Vec::new()).await;
    let anthropic = Anthropic::new(&service(url, idle, Duration::from_mins(10))).expect("a client");
    let asked = Instant::now();
    let mut answer = anthropic
        .ask(&key(), "claude-opus-5-5", &question(), 64)
        .await
        .expect("the answer begins");
    let failure = answer.next().await.expect_err("the answer never came");
    let took = asked.elapsed();
    assert_eq!(failure, Failure::Unreachable);
    assert!(took >= idle, "the silence is waited for: {took:?}");
    assert!(
        took < idle + after,
        "one idle time from the request's start, not a fresh idle after headers: {took:?}"
    );
    serving.abort();
}

/// Pins both halves of the idle deadline deterministically: the first deadline stays
/// anchored to the request's start even after slow headers, and reading a body chunk
/// renews the deadline for the next silence.
#[tokio::test]
async fn the_idle_deadline_spans_headers_and_renews_after_each_chunk() {
    let idle = Duration::from_secs(60);
    let after = Duration::from_secs(1);
    let (url, serving) = answering(after, beginning()).await;
    let anthropic = Anthropic::new(&service(url, idle, Duration::from_mins(10))).expect("a client");
    let asked = Instant::now();
    let mut answer = anthropic
        .ask(&key(), "claude-opus-5-5", &question(), 64)
        .await
        .expect("the answer begins");
    let first = answer.deadline;
    assert!(
        first < asked + idle + after / 2,
        "first deadline must be anchored to request start, not reset after headers: \
         delta {:?}",
        first.saturating_duration_since(asked + idle)
    );
    let piece = answer.next().await.expect("the first piece");
    assert_eq!(piece, Some(Piece::Text("배포 ".to_owned())));
    assert!(
        answer.deadline > first,
        "reading a body chunk must renew the idle deadline: {first:?} -> {:?}",
        answer.deadline
    );
    serving.abort();
}

#[tokio::test]
async fn a_stop_without_a_stop_reason_is_a_stream_cut_short() {
    // A response whose `message_stop` comes before any `message_delta` says nothing
    // of why it ended: what came of it is not whole.
    let mut cut = beginning();
    cut.push(event("message_stop", &json!({"type": "message_stop"})));
    let (url, serving) = answering(Duration::ZERO, cut).await;
    let anthropic = Anthropic::new(&service(
        url,
        Duration::from_mins(1),
        Duration::from_mins(10),
    ))
    .expect("a client");
    let mut answer = anthropic
        .ask(&key(), "claude-opus-5-5", &question(), 64)
        .await
        .expect("the answer begins");
    let failure = loop {
        match answer.next().await {
            Ok(Some(Piece::Text(text))) => assert_eq!(text, "배포 "),
            Ok(other) => panic!("the answer ended without being whole: {other:?}"),
            Err(failure) => break failure,
        }
    };
    assert_eq!(failure, Failure::Broken(CUT_SHORT.to_owned()));
    serving.abort();

    // A whole end_turn response is done, and not a truncation.
    let mut complete = beginning();
    complete.extend([
        event(
            "message_delta",
            &json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"},
                    "usage": {"output_tokens": 7}}),
        ),
        event("message_stop", &json!({"type": "message_stop"})),
    ]);
    let (url, serving) = answering(Duration::ZERO, complete).await;
    let finished = whole(url).await.expect("a whole answer");
    assert_eq!(finished.model.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(finished.output_tokens, Some(7));
    assert!(!finished.truncated, "end_turn is no truncation");
    serving.abort();
}

#[tokio::test]
async fn a_fallback_mid_stream_names_the_model_that_answered() {
    let mut body = beginning();
    body.push(event(
        "content_block_start",
        &json!({"type": "content_block_start", "index": 0,
                "content_block": {"type": "fallback",
                    "from": {"model": "claude-opus-5-5"},
                    "to": {"model": "claude-fable-5-1"}}}),
    ));
    body.extend([
        event(
            "message_delta",
            &json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"},
                    "usage": {"output_tokens": 7}}),
        ),
        event("message_stop", &json!({"type": "message_stop"})),
    ]);
    let (url, serving) = answering(Duration::ZERO, body).await;
    let finished = whole(url).await.expect("a whole answer");
    assert_eq!(
        finished.model.as_deref(),
        Some("claude-fable-5-1"),
        "the model that took over, not the one that declined"
    );
    serving.abort();
}

/// The API on the loopback interface that answers 200 to every request and keeps the
/// request line of each: what a model's name made of the path.
async fn recording() -> (String, Arc<Mutex<Vec<String>>>, JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("a free port");
    let address = listener.local_addr().expect("the address");
    let lines = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&lines);
    let serving = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buffer = [0u8; 4096];
            let Ok(read) = socket.read(&mut buffer).await else {
                continue;
            };
            let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
            let line = request.lines().next().unwrap_or_default().to_owned();
            seen.lock().expect("no test panicked holding it").push(line);
            let answer = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}";
            let _ = socket.write_all(answer.as_bytes()).await;
        }
    });
    (format!("http://{address}"), lines, serving)
}

/// A name that is no model's is not put into the path of a request: it could move the
/// path to another endpoint of the API, under the key being tried.
#[tokio::test]
async fn a_model_name_that_is_none_sends_no_request() {
    let (url, lines, serving) = recording().await;
    let anthropic = Anthropic::new(&service(
        url,
        Duration::from_mins(1),
        Duration::from_mins(10),
    ))
    .expect("a client");
    for name in [
        "x/../../v1/files",
        "../files",
        "claude?beta=1",
        "Claude-Opus",
        "",
    ] {
        let outcome = anthropic.check(&key(), name).await;
        assert_eq!(outcome, AiTestOutcome::ModelNotFound, "{name:?}");
    }
    assert_eq!(
        *lines.lock().expect("no test panicked holding it"),
        Vec::<String>::new(),
        "no request reached the API"
    );

    // A model's name is asked for, as one segment of the path.
    let outcome = anthropic.check(&key(), "claude-opus-5-5").await;
    assert_eq!(outcome, AiTestOutcome::Ok);
    assert_eq!(
        *lines.lock().expect("no test panicked holding it"),
        ["GET /v1/models/claude-opus-5-5 HTTP/1.1"],
    );
    serving.abort();
}
