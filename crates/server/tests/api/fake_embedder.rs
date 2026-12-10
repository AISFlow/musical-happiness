//! A fake of the platform's embedding service, the OpenAI-compatible
//! `POST /v1/embeddings` of `llama-server`, for the tests: never a real provider, never a
//! real key. It keeps every text it was sent, and answers each with a vector of its own
//! words: a word of its small lexicon, in Korean or in English, lands on the dimension of
//! its meaning, any other on a dimension of its spelling, so that "환불" and "refund" are
//! near and the rest are far. A text that says [`NO_DIRECTION`] is answered with a vector
//! of zeros, which has no direction to compare; a call of a text that says
//! [`REFUSED_TEXT`] is refused with a 400, as `llama-server` refuses an input longer than
//! its batch; and the test may make it fail every call with a status, or hold its next
//! call until the test lets it go.
#![allow(dead_code, reason = "each test of the embeddings uses a part of it")]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_server::config::search::SearchSettings;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// The key the fake takes, as a bearer token.
pub(crate) const KEY: &str = "fake-embed-key-0123456789";
/// What a text says to be answered with a vector of zeros.
pub(crate) const NO_DIRECTION: &str = "fake-no-direction";
/// What a text says for a call of it to be refused with a 400.
pub(crate) const REFUSED_TEXT: &str = "fake-refused-text";
/// The dimensions of a vector.
const DIMENSIONS: usize = 1024;

/// The words of the lexicon by meaning: each pair lands on the dimension of its index.
const LEXICON: [(&str, &str); 16] = [
    ("refund", "환불"),
    ("contract", "계약"),
    ("neural", "신경망"),
    ("network", "네트워크"),
    ("protein", "단백질"),
    ("folding", "접힘"),
    ("climate", "기후"),
    ("policy", "정책"),
    ("graph", "그래프"),
    ("learning", "학습"),
    ("language", "언어"),
    ("model", "모델"),
    ("quantum", "양자"),
    ("error", "오류"),
    ("correction", "정정"),
    ("translation", "번역"),
];

#[derive(Debug, Default)]
struct Kept {
    heard: Vec<String>,
    failing: Option<u16>,
    held: Option<Arc<Held>>,
}

/// A call held: it says it came, and answers once let go.
#[derive(Debug, Default)]
pub(crate) struct Held {
    came: Notify,
    gone: Notify,
}

impl Held {
    /// Waits until the call held came.
    pub(crate) async fn came(&self) {
        self.came.notified().await;
    }

    /// Lets the call held answer.
    pub(crate) fn let_go(&self) {
        self.gone.notify_one();
    }
}

/// The fake: where it listens and what it heard.
#[derive(Debug)]
pub(crate) struct FakeEmbedder {
    address: SocketAddr,
    kept: Arc<Mutex<Kept>>,
    task: JoinHandle<()>,
}

impl Drop for FakeEmbedder {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeEmbedder {
    /// Starts one on a loopback port.
    pub(crate) async fn start() -> Self {
        let kept: Arc<Mutex<Kept>> = Arc::default();
        let router = Router::new()
            .route("/v1/embeddings", axum::routing::post(embeddings))
            .with_state(Arc::clone(&kept));
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let address = listener.local_addr().expect("an address");
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .await
                .expect("the fake serves");
        });
        Self {
            address,
            kept,
            task,
        }
    }

    /// The settings of a search whose platform's service is this fake, both lanes.
    pub(crate) fn settings(&self) -> SearchSettings {
        SearchSettings {
            embed_url: format!("http://{}", self.address),
            embed_api_key: KEY.to_owned(),
            ..SearchSettings::default()
        }
    }

    /// Every text it was sent, in order.
    pub(crate) fn heard(&self) -> Vec<String> {
        self.kept.lock().expect("the fake").heard.clone()
    }

    /// Holds its next call, heard, until the test lets it go.
    pub(crate) fn hold_next(&self) -> Arc<Held> {
        let held = Arc::new(Held::default());
        self.kept.lock().expect("the fake").held = Some(Arc::clone(&held));
        held
    }

    /// Fails every call with `status` from now on; `None` to answer again.
    pub(crate) fn fail_with(&self, status: Option<u16>) {
        self.kept.lock().expect("the fake").failing = status;
    }
}

/// The vector of `text`, as the module says.
pub(crate) fn vector_of(text: &str) -> Vec<f32> {
    let mut components = vec![0.0_f32; DIMENSIONS];
    for word in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        let meaning = LEXICON
            .iter()
            .position(|(en, ko)| word == *en || word.starts_with(ko));
        let at = meaning.unwrap_or_else(|| {
            let spelled = word.bytes().fold(0_usize, |hash, byte| {
                hash.wrapping_mul(31).wrapping_add(usize::from(byte))
            });
            LEXICON.len() + spelled % (DIMENSIONS - LEXICON.len())
        });
        components[at] += 1.0;
    }
    if text.contains(NO_DIRECTION) {
        return vec![0.0; DIMENSIONS];
    }
    if components.iter().all(|component| *component == 0.0) {
        components[DIMENSIONS - 1] = 1.0;
    }
    components
}

async fn embeddings(
    State(kept): State<Arc<Mutex<Kept>>>,
    headers: HeaderMap,
    Json(asked): Json<Value>,
) -> Response {
    let authorized = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(format!("Bearer {KEY}").as_str());
    if !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let inputs: Vec<String> = asked["input"].as_array().map_or_default(|inputs| {
        inputs
            .iter()
            .filter_map(|input| input.as_str().map(str::to_owned))
            .collect()
    });
    let (failing, held) = {
        let mut kept = kept.lock().expect("the fake");
        kept.heard.extend(inputs.iter().cloned());
        (kept.failing, kept.held.take())
    };
    if let Some(held) = held {
        held.came.notify_one();
        held.gone.notified().await;
    }
    if inputs.iter().any(|input| input.contains(REFUSED_TEXT)) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some(status) = failing {
        return StatusCode::from_u16(status)
            .expect("a status")
            .into_response();
    }
    let data: Vec<Value> = inputs
        .iter()
        .enumerate()
        .map(|(index, text)| {
            json!({"object": "embedding", "index": index, "embedding": vector_of(text)})
        })
        .collect();
    Json(json!({"object": "list", "model": asked["model"], "data": data})).into_response()
}
