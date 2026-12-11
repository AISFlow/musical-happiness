//! Fake `OpenAI` Chat Completions server for API integration tests: records every
//! request (method, path, Authorization and `x-opencode-session` headers, JSON body),
//! streams `data: {...}` chunks ending in `data: [DONE]` with usage, and supports test
//! controls for status codes (with `Retry-After`), truncation, refusal, forbidden models,
//! and stream errors.

use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State as Shared;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

pub(crate) const OPENAI_OPERATOR_KEY: &str = "sk-openai-operator-0123456789abcdef";
pub(crate) const OPENAI_ORG_KEY: &str = "sk-openai-org-fedcba9876543210wxyz";
#[allow(
    dead_code,
    reason = "used by api integration tests, shared with ai_secret_log"
)]
pub(crate) const OPENAI_DELTAS: [&str; 2] = ["요약: ", "완료"];

#[allow(
    dead_code,
    reason = "each integration test crate uses a subset of modes"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum OpenAiMode {
    #[default]
    Answer,
    Truncated,
    Refused,
    StreamError,
    Status(u16, Option<u64>),
}

#[allow(
    dead_code,
    reason = "fields inspected by api integration tests, shared with ai_secret_log"
)]
#[derive(Debug, Clone)]
pub(crate) struct RecordedOpenAi {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) authorization: Option<String>,
    pub(crate) opencode_session: Option<String>,
    pub(crate) body: Value,
}

#[derive(Default)]
struct State {
    recorded: Mutex<Vec<RecordedOpenAi>>,
    mode: Mutex<OpenAiMode>,
    rejected_keys: Mutex<Vec<String>>,
    forbidden_models: Mutex<Vec<String>>,
    unknown_models: Mutex<Vec<String>>,
    serve_error: Mutex<Option<String>>,
    holding: AtomicBool,
    released: Notify,
}

pub(crate) struct FakeOpenAi {
    pub(crate) url: String,
    state: Arc<State>,
    serving: JoinHandle<()>,
}

impl FakeOpenAi {
    pub(crate) async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("a local port is free");
        let address = listener.local_addr().expect("listener addr");
        let state = Arc::new(State::default());
        let router = Router::new()
            .fallback(answer)
            .with_state(Arc::clone(&state));
        let err_state = Arc::clone(&state);
        let serving = tokio::spawn(async move {
            if let Err(err) = axum::serve(listener, router).await {
                *err_state.serve_error.lock().expect("lock") = Some(err.to_string());
            }
        });
        Self {
            url: format!("http://{address}"),
            state,
            serving,
        }
    }

    #[allow(
        dead_code,
        reason = "used by api integration tests, shared with ai_secret_log"
    )]
    pub(crate) fn requests(&self) -> Vec<RecordedOpenAi> {
        self.state.recorded.lock().expect("lock").clone()
    }

    #[allow(
        dead_code,
        reason = "used by api integration tests, shared with ai_secret_log"
    )]
    pub(crate) fn count(&self) -> usize {
        self.state.recorded.lock().expect("lock").len()
    }

    #[allow(
        dead_code,
        reason = "used by api integration tests, shared with ai_secret_log"
    )]
    pub(crate) fn last(&self) -> RecordedOpenAi {
        self.requests().pop().expect("a request was recorded")
    }

    #[allow(
        dead_code,
        reason = "used by api integration tests, shared with ai_secret_log"
    )]
    pub(crate) fn clear(&self) {
        self.state.recorded.lock().expect("lock").clear();
    }

    #[allow(
        dead_code,
        reason = "used by api integration tests, shared with ai_secret_log"
    )]
    pub(crate) fn set_mode(&self, mode: OpenAiMode) {
        *self.state.mode.lock().expect("lock") = mode;
    }

    pub(crate) fn reject_key(&self, key: &str) {
        self.state
            .rejected_keys
            .lock()
            .expect("lock")
            .push(key.to_owned());
    }

    /// Keeps every request that arrives from now on unanswered, once recorded, until
    /// [`FakeOpenAi::release`].
    #[allow(
        dead_code,
        reason = "used by api integration tests, shared with ai_secret_log"
    )]
    pub(crate) fn hold(&self) {
        self.state.holding.store(true, Ordering::SeqCst);
    }

    /// Answers the requests [`FakeOpenAi::hold`] kept, and those after.
    #[allow(
        dead_code,
        reason = "used by api integration tests, shared with ai_secret_log"
    )]
    pub(crate) fn release(&self) {
        self.state.holding.store(false, Ordering::SeqCst);
        self.state.released.notify_waiters();
    }

    #[allow(
        dead_code,
        reason = "used by api integration tests, shared with ai_secret_log"
    )]
    pub(crate) fn forbid_model(&self, model: &str) {
        self.state
            .forbidden_models
            .lock()
            .expect("lock")
            .push(model.to_owned());
    }

    #[allow(
        dead_code,
        reason = "used by api integration tests, shared with ai_secret_log"
    )]
    pub(crate) fn unknown_model(&self, model: &str) {
        self.state
            .unknown_models
            .lock()
            .expect("lock")
            .push(model.to_owned());
    }

    pub(crate) fn stop(self) {
        self.serving.abort();
        let err = self.state.serve_error.lock().expect("lock").clone();
        assert!(err.is_none(), "fake OpenAI server failed: {err:?}");
    }
}

fn header(headers: &HeaderMap, name: &str) -> Result<Option<String>, StatusCode> {
    match headers.get(name) {
        None => Ok(None),
        Some(value) => value
            .to_str()
            .map(|s| Some(s.to_owned()))
            .map_err(|_| StatusCode::BAD_REQUEST),
    }
}

async fn answer(
    Shared(state): Shared<Arc<State>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (Ok(auth), Ok(opencode_session)) = (
        header(&headers, "authorization"),
        header(&headers, "x-opencode-session"),
    ) else {
        return error_response(400, None);
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&body) else {
        return error_response(400, None);
    };
    let bearer = auth
        .as_deref()
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_owned);
    let recorded = RecordedOpenAi {
        method: method.to_string(),
        path: uri.path().to_owned(),
        authorization: auth,
        opencode_session,
        body: parsed.clone(),
    };
    state.recorded.lock().expect("lock").push(recorded);
    // Made before the check, so a release between the two still wakes it.
    let released = state.released.notified();
    if state.holding.load(Ordering::SeqCst) {
        released.await;
    }

    if bearer
        .as_ref()
        .is_none_or(|k| state.rejected_keys.lock().expect("lock").contains(k))
    {
        return error_response(401, None);
    }

    let model = parsed
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("unknown-model")
        .to_owned();
    if state
        .forbidden_models
        .lock()
        .expect("lock")
        .contains(&model)
    {
        return error_response(403, None);
    }
    if state.unknown_models.lock().expect("lock").contains(&model) {
        return error_response(404, None);
    }

    let mode = *state.mode.lock().expect("lock");
    if let OpenAiMode::Status(status, retry_after) = mode {
        return error_response(status, retry_after);
    }

    if parsed.get("stream") == Some(&Value::Bool(false)) {
        return (
            StatusCode::OK,
            axum::Json(json!({
                "id": "chatcmpl-check",
                "model": model,
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "OK"}, "finish_reason": "stop"}]
            })),
        )
            .into_response();
    }

    let chunks = match mode {
        OpenAiMode::Answer => stream_chunks(&model, "stop"),
        OpenAiMode::Truncated => stream_chunks(&model, "length"),
        OpenAiMode::Refused => stream_chunks(&model, "content_filter"),
        OpenAiMode::StreamError => vec![
            sse(
                &json!({"id": "c1", "model": model, "choices": [{"index": 0, "delta": {"content": OPENAI_DELTAS[0]}, "finish_reason": null}]}),
            ),
            sse(&json!({"error": {"type": "server_error", "message": "what the fake says"}})),
        ],
        OpenAiMode::Status(..) => Vec::new(),
    };
    let stream = futures_util::stream::iter(chunks.into_iter().map(Ok::<_, Infallible>));
    (
        [("content-type", "text/event-stream")],
        Body::from_stream(stream),
    )
        .into_response()
}

fn error_response(status: u16, retry_after: Option<u64>) -> Response {
    let body = json!({"error": {"type": "api_error", "message": "what the fake says"}});
    let mut resp = (
        StatusCode::from_u16(status).expect("status"),
        axum::Json(body),
    )
        .into_response();
    if let Some(secs) = retry_after {
        resp.headers_mut().insert(
            "retry-after",
            HeaderValue::from_str(&secs.to_string()).expect("header"),
        );
    }
    resp
}

fn sse(data: &Value) -> Bytes {
    Bytes::from(format!("data: {data}\n\n"))
}

fn stream_chunks(model: &str, finish_reason: &str) -> Vec<Bytes> {
    vec![
        sse(
            &json!({"id": "c1", "model": model, "choices": [{"index": 0, "delta": {"role": "assistant", "content": OPENAI_DELTAS[0]}, "finish_reason": null}]}),
        ),
        sse(
            &json!({"id": "c1", "model": model, "choices": [{"index": 0, "delta": {"content": OPENAI_DELTAS[1]}, "finish_reason": null}]}),
        ),
        sse(
            &json!({"id": "c1", "model": model, "choices": [{"index": 0, "delta": {}, "finish_reason": finish_reason}]}),
        ),
        sse(
            &json!({"id": "c1", "model": model, "choices": [], "usage": {"prompt_tokens": 33, "completion_tokens": 9}}),
        ),
        Bytes::from_static(b"data: [DONE]\n\n"),
    ]
}
