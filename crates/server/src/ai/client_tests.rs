//! Provider-neutral contract tests running against both the native Anthropic client and
//! the `OpenAI` Chat Completions client over raw loopback TCP sockets (keeping HTTP
//! framework types out of the logic layer).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fvoci_model::AiTestOutcome;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::prompt::Prompt;
use super::stream::{
    CUT_SHORT, Endpoint, Failure, MAX_ANSWER_BYTES, Piece, TOO_LARGE, Target, TokenLimitField,
};
use super::{Assistant, Finished};
use crate::config::ai::{AiSettings, ApiKey};
use crate::egress::Addresses;

/// Wire dialect spoken by the mock server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dialect {
    Anthropic,
    OpenAi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MockMode {
    Normal,
    Truncated,
    Refused,
    CutShortEof,
    CutShortNoReason,
    StreamError,
    Malformed,
    Status(u16, Option<u64>),
    Redirect,
    /// Valid text pieces whose total passes the cap of one answer.
    Flood,
}

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    auth: Option<String>,
    x_api_key: Option<String>,
    body: Value,
}

struct MockState {
    dialect: Dialect,
    mode: Mutex<MockMode>,
    seen: Mutex<Vec<Seen>>,
    io_errors: Mutex<Vec<String>>,
}

struct MockProvider {
    url: String,
    state: Arc<MockState>,
    handle: JoinHandle<()>,
}

impl MockProvider {
    async fn start(dialect: Dialect) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let state = Arc::new(MockState {
            dialect,
            mode: Mutex::new(MockMode::Normal),
            seen: Mutex::new(Vec::new()),
            io_errors: Mutex::new(Vec::new()),
        });
        let serving = Arc::clone(&state);
        let handle = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let st = Arc::clone(&serving);
                tokio::spawn(async move {
                    if let Err(err) = serve_one(&mut socket, &st).await {
                        st.io_errors.lock().expect("lock").push(err.to_string());
                    }
                });
            }
        });
        Self {
            url: format!("http://{addr}"),
            state,
            handle,
        }
    }

    fn set_mode(&self, mode: MockMode) {
        *self.state.mode.lock().expect("lock") = mode;
    }
    fn seen(&self) -> Vec<Seen> {
        self.state.seen.lock().expect("lock").clone()
    }
    fn clear_seen(&self) {
        self.state.seen.lock().expect("lock").clear();
    }

    fn stop(self) {
        self.handle.abort();
        let errors = self.state.io_errors.lock().expect("lock").clone();
        assert!(errors.is_empty(), "mock provider I/O errors: {errors:?}");
    }
}

pub(super) fn find_header(head: &str, wanted: &str) -> Option<String> {
    head.lines().skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case(wanted)
            .then(|| value.trim().to_owned())
    })
}

pub(super) async fn read_request(
    socket: &mut tokio::net::TcpStream,
) -> std::io::Result<Option<(String, Vec<u8>)>> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let body_at = loop {
        let n = socket.read(&mut buf).await?;
        if n == 0 {
            return Ok(None);
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&raw[..body_at]).into_owned();
    let content_len = find_header(&head, "content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    while raw.len() < body_at + content_len {
        let n = socket.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    Ok(Some((
        head,
        raw[body_at..raw.len().min(body_at + content_len)].to_vec(),
    )))
}

async fn serve_one(socket: &mut tokio::net::TcpStream, state: &MockState) -> std::io::Result<()> {
    let Some((head, body)) = read_request(socket).await? else {
        return Ok(());
    };
    let mut first = head.lines().next().unwrap_or_default().split_whitespace();
    let method = first.next().unwrap_or_default().to_owned();
    let path = first.next().unwrap_or_default().to_owned();
    let parsed_body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    state.seen.lock().expect("lock").push(Seen {
        method: method.clone(),
        path,
        auth: find_header(&head, "authorization"),
        x_api_key: find_header(&head, "x-api-key"),
        body: parsed_body.clone(),
    });
    let mode = *state.mode.lock().expect("lock");
    let response = build_http_response(state.dialect, &method, &parsed_body, mode);
    write_response(socket, &response).await
}

/// Writes `response`; a client that closed the connection before reading all of it is
/// what a test of an answer cut off by the client expects, not a failure of the mock.
pub(super) async fn write_response(
    socket: &mut tokio::net::TcpStream,
    response: &str,
) -> std::io::Result<()> {
    let written = async {
        socket.write_all(response.as_bytes()).await?;
        socket.flush().await
    };
    match written.await {
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            ) =>
        {
            Ok(())
        }
        other => other,
    }
}

pub(super) fn http_json(status: &str, extra_headers: &str, payload: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{extra_headers}\
         content-length: {}\r\nconnection: close\r\n\r\n{payload}",
        payload.len()
    )
}

fn build_http_response(dialect: Dialect, method: &str, body: &Value, mode: MockMode) -> String {
    if let MockMode::Status(status, retry_after) = mode {
        let retry = retry_after.map_or_else(String::new, |s| format!("retry-after: {s}\r\n"));
        return http_json(
            &format!("{status} ERR"),
            &retry,
            r#"{"error":{"message":"secret provider error details"}}"#,
        );
    }
    if mode == MockMode::Redirect {
        return "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://127.0.0.1:1/secret\r\n\
                content-length: 0\r\nconnection: close\r\n\r\n"
            .to_owned();
    }
    if dialect == Dialect::Anthropic && method == "GET" {
        return http_json("200 OK", "", r#"{"id":"claude-opus-5-5"}"#);
    }
    if dialect == Dialect::OpenAi && body.get("stream") == Some(&Value::Bool(false)) {
        return http_json(
            "200 OK",
            "",
            r#"{"id":"chatcmpl-check","choices":[{"index":0,"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}]}"#,
        );
    }
    let chunks = match dialect {
        Dialect::Anthropic => anthropic_chunks(mode),
        Dialect::OpenAi => openai_chunks(mode),
    };
    let sse_body = chunks.concat();
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{sse_body}"
    )
}

fn anthropic_chunks(mode: MockMode) -> Vec<String> {
    let start = format!(
        "event: message_start\ndata: {}\n\n",
        json!({"type": "message_start", "message": {"model": "answered-model", "usage": {"input_tokens": 11}}})
    );
    let delta1 = format!(
        "event: content_block_delta\ndata: {}\n\n",
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "hello "}})
    );
    let delta2 = format!(
        "event: content_block_delta\ndata: {}\n\n",
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "world"}})
    );
    let stop = |reason: &str| {
        vec![
            format!(
                "event: message_delta\ndata: {}\n\n",
                json!({"type": "message_delta", "delta": {"stop_reason": reason}, "usage": {"output_tokens": 5}})
            ),
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_owned(),
        ]
    };
    match mode {
        MockMode::Normal => [vec![start, delta1, delta2], stop("end_turn")].concat(),
        MockMode::Truncated => [vec![start, delta1], stop("max_tokens")].concat(),
        MockMode::Refused => [vec![start, delta1], stop("refusal")].concat(),
        MockMode::CutShortEof => vec![start, delta1],
        MockMode::CutShortNoReason => vec![
            start,
            delta1,
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_owned(),
        ],
        MockMode::StreamError => vec![
            start,
            delta1,
            format!(
                "event: error\ndata: {}\n\n",
                json!({"type": "error", "error": {"type": "overloaded_error", "message": "raw internal details"}})
            ),
        ],
        MockMode::Malformed => vec!["data: not-valid-json\n\n".to_owned()],
        MockMode::Flood => {
            let piece = format!(
                "event: content_block_delta\ndata: {}\n\n",
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": flood_piece()}})
            );
            [vec![start], vec![piece; FLOOD_PIECES], stop("end_turn")].concat()
        }
        MockMode::Status(..) | MockMode::Redirect => Vec::new(),
    }
}

/// How many [`flood_piece`]s a flooding mock sends: together past the cap of one answer,
/// each far below the cap of one event.
const FLOOD_PIECES: usize = MAX_ANSWER_BYTES / (16 * 1024) + 8;

fn flood_piece() -> String {
    "x".repeat(16 * 1024)
}

fn openai_chunks(mode: MockMode) -> Vec<String> {
    let chunk1 = format!(
        "data: {}\n\n",
        json!({"id": "c1", "model": "answered-model", "choices": [{"index": 0, "delta": {"role": "assistant", "content": "hello "}, "finish_reason": null}]})
    );
    let chunk2 = format!(
        "data: {}\n\n",
        json!({"id": "c1", "model": "answered-model", "choices": [{"index": 0, "delta": {"content": "world"}, "finish_reason": null}]})
    );
    let finish = |reason: &str| {
        vec![
            format!(
                "data: {}\n\n",
                json!({"id": "c1", "model": "answered-model", "choices": [{"index": 0, "delta": {}, "finish_reason": reason}]})
            ),
            format!(
                "data: {}\n\n",
                json!({"id": "c1", "model": "answered-model", "choices": [], "usage": {"prompt_tokens": 11, "completion_tokens": 5}})
            ),
            "data: [DONE]\n\n".to_owned(),
        ]
    };
    match mode {
        MockMode::Normal => [vec![chunk1, chunk2], finish("stop")].concat(),
        MockMode::Truncated => [vec![chunk1], finish("length")].concat(),
        MockMode::Refused => [vec![chunk1], finish("content_filter")].concat(),
        MockMode::CutShortEof => vec![chunk1],
        MockMode::CutShortNoReason => vec![chunk1, "data: [DONE]\n\n".to_owned()],
        MockMode::StreamError => vec![
            chunk1,
            format!(
                "data: {}\n\n",
                json!({"error": {"type": "overloaded_error", "message": "raw internal details"}})
            ),
        ],
        MockMode::Malformed => vec!["data: not-valid-json\n\n".to_owned()],
        MockMode::Flood => {
            let piece = format!(
                "data: {}\n\n",
                json!({"id": "c1", "model": "answered-model", "choices": [{"index": 0, "delta": {"content": flood_piece()}, "finish_reason": null}]})
            );
            [vec![piece; FLOOD_PIECES], finish("stop")].concat()
        }
        MockMode::Status(..) | MockMode::Redirect => Vec::new(),
    }
}

pub(super) fn test_key() -> ApiKey {
    ApiKey::new("sk-test-key-0123456789abcdef").expect("key")
}

pub(super) fn test_prompt() -> Prompt {
    Prompt {
        system: "Be concise.".to_owned(),
        user: "Greet me.".to_owned(),
    }
}

async fn assert_streaming_and_request(
    dialect: Dialect,
    assistant: &Assistant,
    mock: &MockProvider,
    target: &Target,
    model: &str,
) {
    let mut answering = assistant
        .ask(target, &test_key(), model, &test_prompt(), 128)
        .await
        .expect("ask starts");
    let mut pieces = Vec::new();
    let mut done: Option<Finished> = None;
    while let Some(piece) = answering.next().await.expect("piece") {
        match piece {
            Piece::Text(t) => pieces.push(t),
            Piece::Ping => {}
            Piece::Done(f) => done = Some(f),
        }
    }
    assert_eq!(pieces, ["hello ", "world"], "{dialect:?}");
    assert_eq!(
        done,
        Some(Finished {
            model: Some("answered-model".to_owned()),
            input_tokens: Some(11),
            output_tokens: Some(5),
            truncated: false,
        }),
        "{dialect:?}"
    );
    let sent = mock.seen().pop().expect("recorded");
    assert_eq!(sent.method, "POST", "{dialect:?}");
    match dialect {
        Dialect::Anthropic => {
            assert_eq!(sent.path, "/v1/messages");
            assert_eq!(sent.x_api_key.as_deref(), Some(test_key().expose()));
        }
        Dialect::OpenAi => {
            assert_eq!(sent.path, "/v1/chat/completions");
            assert_eq!(
                sent.auth.as_deref(),
                Some(format!("Bearer {}", test_key().expose()).as_str())
            );
            assert_eq!(sent.body["model"], model);
            assert_eq!(sent.body["stream"], true);
            assert_eq!(sent.body["stream_options"]["include_usage"], true);
        }
    }
}

async fn assert_stream_edge_cases(
    dialect: Dialect,
    assistant: &Assistant,
    mock: &MockProvider,
    target: &Target,
    model: &str,
) {
    mock.set_mode(MockMode::Truncated);
    let mut ans = assistant
        .ask(target, &test_key(), model, &test_prompt(), 128)
        .await
        .expect("start");
    let mut truncated = false;
    while let Some(piece) = ans.next().await.expect("piece") {
        if let Piece::Done(f) = piece {
            truncated = f.truncated;
        }
    }
    assert!(truncated, "{dialect:?} must report truncated=true");

    for (mode, expected) in [
        (MockMode::Refused, Failure::Refused),
        (MockMode::CutShortEof, Failure::Broken(CUT_SHORT.to_owned())),
        (
            MockMode::CutShortNoReason,
            Failure::Broken(CUT_SHORT.to_owned()),
        ),
        (
            MockMode::StreamError,
            Failure::Broken("overloaded_error".to_owned()),
        ),
        (
            MockMode::Malformed,
            Failure::Broken("stream_malformed".to_owned()),
        ),
        (MockMode::Flood, Failure::Broken(TOO_LARGE.to_owned())),
    ] {
        mock.set_mode(mode);
        let mut ans = assistant
            .ask(target, &test_key(), model, &test_prompt(), 128)
            .await
            .expect("start");
        let err = loop {
            match ans.next().await {
                Ok(Some(_)) => {}
                Ok(None) => panic!("{dialect:?} {mode:?} should fail"),
                Err(e) => break e,
            }
        };
        assert_eq!(err, expected, "{dialect:?} {mode:?}");
    }
}

async fn assert_status_and_check_mapping(
    dialect: Dialect,
    assistant: &Assistant,
    mock: &MockProvider,
    target: &Target,
    model: &str,
) {
    for (mode, expected) in [
        (MockMode::Status(401, None), Failure::KeyRejected),
        (MockMode::Status(403, None), Failure::KeyRejected),
        (MockMode::Status(404, None), Failure::ModelNotFound),
        (
            MockMode::Status(429, Some(17)),
            Failure::RateLimited(Some(Duration::from_secs(17))),
        ),
        (MockMode::Status(500, None), Failure::Unreachable),
        (MockMode::Status(503, None), Failure::Unreachable),
        (MockMode::Redirect, Failure::Broken("status_307".to_owned())),
    ] {
        mock.set_mode(mode);
        let err = assistant
            .ask(target, &test_key(), model, &test_prompt(), 128)
            .await
            .expect_err("must fail");
        assert_eq!(err, expected, "{dialect:?} {mode:?}");
    }

    mock.set_mode(MockMode::Normal);
    assert_eq!(
        assistant.check(target, &test_key(), model).await,
        AiTestOutcome::Ok
    );
    for (status, expected) in [
        (401, AiTestOutcome::KeyRejected),
        (403, AiTestOutcome::KeyRejected),
        (404, AiTestOutcome::ModelNotFound),
        (429, AiTestOutcome::RateLimited),
        (500, AiTestOutcome::Unreachable),
    ] {
        mock.set_mode(MockMode::Status(status, None));
        let got = assistant.check(target, &test_key(), model).await;
        assert_eq!(got, expected, "{dialect:?} check status {status}");
    }

    mock.clear_seen();
    let invalid = assistant.check(target, &test_key(), "bad model!").await;
    assert_eq!(invalid, AiTestOutcome::ModelNotFound);
    assert!(
        mock.seen().is_empty(),
        "{dialect:?} sent no request for invalid model"
    );
}

async fn run_neutral_contract(dialect: Dialect) {
    let mock = MockProvider::start(dialect).await;
    let service = AiSettings {
        anthropic_api_url: mock.url.clone(),
        ..AiSettings::default()
    }
    .service()
    .expect("service");
    let assistant = Assistant::new(service).expect("assistant");
    let (target, model) = match dialect {
        Dialect::Anthropic => (Target::Anthropic, "claude-opus-5-5"),
        Dialect::OpenAi => (
            Target::OpenAiCompatible(Endpoint {
                base_url: format!("{}/v1", mock.url),
                addresses: Addresses::Any,
                token_limit: TokenLimitField::MaxTokens,
                opencode_session: None,
            }),
            "openai/gpt-4o",
        ),
    };
    assert_streaming_and_request(dialect, &assistant, &mock, &target, model).await;
    assert_stream_edge_cases(dialect, &assistant, &mock, &target, model).await;
    assert_status_and_check_mapping(dialect, &assistant, &mock, &target, model).await;
    mock.stop();
}

#[tokio::test]
async fn anthropic_client_satisfies_provider_neutral_contract() {
    run_neutral_contract(Dialect::Anthropic).await;
}

#[tokio::test]
async fn openai_compatible_client_satisfies_provider_neutral_contract() {
    run_neutral_contract(Dialect::OpenAi).await;
}
