//! Provider-neutral contract tests running against both the native Anthropic client and
//! the `OpenAI` Chat Completions client, plus SSRF / public-address guard tests for
//! organization-supplied `openai_compatible` URLs.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::openai::{OpenAiCompatible, UrlRefusal};
use super::prompt::Prompt;
use super::stream::{CUT_SHORT, Failure, Piece, Target};
use super::{Assistant, Finished};
use crate::config::ai::{AiSettings, ApiKey};
use crate::egress::{Addresses, CheckedResolver};
use fvoci_model::AiTestOutcome;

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
        });
        let router = Router::new()
            .fallback(handle_mock)
            .with_state(Arc::clone(&state));
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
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
    }
}

fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

async fn handle_mock(
    State(state): State<Arc<MockState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let parsed_body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    state.seen.lock().expect("lock").push(Seen {
        method: method.to_string(),
        path: uri.path().to_owned(),
        auth: header_str(&headers, "authorization"),
        x_api_key: header_str(&headers, "x-api-key"),
        body: parsed_body.clone(),
    });

    let mode = *state.mode.lock().expect("lock");
    if let MockMode::Status(status, retry_after) = mode {
        let mut resp = (
            StatusCode::from_u16(status).expect("status"),
            axum::Json(json!({"error": {"message": "secret provider error details"}})),
        )
            .into_response();
        if let Some(secs) = retry_after {
            resp.headers_mut().insert(
                "retry-after",
                axum::http::HeaderValue::from_str(&secs.to_string()).expect("header"),
            );
        }
        return resp;
    }
    if mode == MockMode::Redirect {
        return (
            StatusCode::TEMPORARY_REDIRECT,
            [("location", "http://127.0.0.1:1/secret")],
        )
            .into_response();
    }

    // Key check endpoints
    if state.dialect == Dialect::Anthropic && method == Method::GET {
        return (StatusCode::OK, axum::Json(json!({"id": "claude-opus-5-5"}))).into_response();
    }
    if state.dialect == Dialect::OpenAi && parsed_body.get("stream") == Some(&Value::Bool(false)) {
        return (
            StatusCode::OK,
            axum::Json(json!({
                "id": "chatcmpl-check",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "OK"}, "finish_reason": "stop"}]
            })),
        )
            .into_response();
    }

    let chunks = match state.dialect {
        Dialect::Anthropic => anthropic_chunks(mode),
        Dialect::OpenAi => openai_chunks(mode),
    };
    let stream = futures_util::stream::iter(
        chunks
            .into_iter()
            .map(|c| Ok::<_, std::convert::Infallible>(Bytes::from(c))),
    );
    (
        [("content-type", "text/event-stream")],
        Body::from_stream(stream),
    )
        .into_response()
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
        MockMode::Status(..) | MockMode::Redirect => Vec::new(),
    }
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
        MockMode::Status(..) | MockMode::Redirect => Vec::new(),
    }
}

fn test_key() -> ApiKey {
    ApiKey::new("sk-test-key-0123456789abcdef").expect("key")
}

fn test_prompt() -> Prompt {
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
        assert_eq!(
            assistant.check(target, &test_key(), model).await,
            expected,
            "{dialect:?} check status {status}"
        );
    }

    mock.clear_seen();
    assert_eq!(
        assistant.check(target, &test_key(), "bad model!").await,
        AiTestOutcome::ModelNotFound
    );
    assert!(
        mock.seen().is_empty(),
        "{dialect:?} sent no request for invalid model"
    );
}

/// Runs the full provider-neutral contract against one wire client and its mock server.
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
            Target::OpenAiCompatible {
                base_url: format!("{}/v1", mock.url),
                addresses: Addresses::Any,
                opencode_session: None,
            },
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

fn public_client_with(resolver: CheckedResolver) -> OpenAiCompatible {
    OpenAiCompatible::with_resolver(
        resolver,
        Addresses::PublicOnly,
        Duration::from_secs(5),
        Duration::from_secs(5),
        Duration::from_secs(5),
    )
    .expect("client")
}

#[tokio::test]
async fn public_address_guard_refuses_non_https_credentials_opencode_and_private_ranges() {
    let client = public_client_with(CheckedResolver::new(Addresses::PublicOnly));

    assert_eq!(
        client.check_org_base_url("http://api.example.com/v1").await,
        Err(UrlRefusal::NotHttps)
    );
    assert_eq!(
        client
            .check_org_base_url("https://user:pass@api.example.com/v1")
            .await,
        Err(UrlRefusal::Credentials)
    );
    assert_eq!(
        client
            .check_org_base_url("https://api.example.com/v1#frag")
            .await,
        Err(UrlRefusal::InvalidUrl)
    );
    assert_eq!(
        client
            .check_org_base_url("https://api.example.com/v1?a=1")
            .await,
        Err(UrlRefusal::InvalidUrl)
    );
    for opencode in [
        "https://opencode.ai/inference/openai/v1",
        "https://sub.opencode.ai/v1",
    ] {
        assert_eq!(
            client.check_org_base_url(opencode).await,
            Err(UrlRefusal::OpencodeHost),
            "{opencode}"
        );
    }

    for private_literal in [
        "https://127.0.0.1/v1",
        "https://127.0.0.1:8080/v1",
        "https://10.0.0.1/v1",
        "https://172.16.0.1/v1",
        "https://192.168.1.1/v1",
        "https://169.254.169.254/v1",
        "https://100.64.0.1/v1",
        "https://224.0.0.1/v1",
        "https://[::1]/v1",
        "https://[fc00::1]/v1",
        "https://[fd12:3456::1]/v1",
        "https://[fe80::1]/v1",
        "https://[ff02::1]/v1",
        "https://[::ffff:127.0.0.1]/v1",
        "https://[::ffff:10.0.0.1]/v1",
        "https://[::ffff:169.254.169.254]/v1",
    ] {
        assert_eq!(
            client.check_org_base_url(private_literal).await,
            Err(UrlRefusal::NotPublic),
            "{private_literal}"
        );
    }
}

#[tokio::test]
async fn public_address_guard_refuses_dns_names_resolving_to_private_addresses() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let guarded = public_client_with(CheckedResolver::answering(Addresses::PublicOnly, |_| {
        vec!["127.0.0.1".parse::<IpAddr>().expect("ip")]
    }));

    let url = format!("https://sneaky.example.test:{port}/v1");
    assert_eq!(
        guarded.check_org_base_url(&url).await,
        Err(UrlRefusal::NotPublic)
    );
    assert_eq!(
        guarded
            .ask(&url, &test_key(), "gpt-4o", &test_prompt(), 64, None)
            .await
            .expect_err("connect-time DNS check refuses loopback"),
        Failure::Unreachable
    );
    assert_eq!(
        guarded.check(&url, &test_key(), "gpt-4o", None).await,
        AiTestOutcome::Unreachable
    );

    let mixed = public_client_with(CheckedResolver::answering(Addresses::PublicOnly, |_| {
        vec![
            "93.184.216.34".parse::<IpAddr>().expect("public"),
            "10.0.0.5".parse::<IpAddr>().expect("private"),
        ]
    }));
    assert_eq!(
        mixed
            .check_org_base_url("https://mixed.example.test/v1")
            .await,
        Err(UrlRefusal::NotPublic)
    );

    let public_client =
        public_client_with(CheckedResolver::answering(Addresses::PublicOnly, |_| {
            vec!["93.184.216.34".parse::<IpAddr>().expect("public")]
        }));
    assert_eq!(
        public_client
            .check_org_base_url("https://llm.example.test/v1/")
            .await,
        Ok("https://llm.example.test/v1".to_owned())
    );
}
