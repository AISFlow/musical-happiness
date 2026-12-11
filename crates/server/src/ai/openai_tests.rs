//! Tests of the `OpenAI` Chat Completions dialect beyond the provider-neutral contract:
//! the token-limit field of the `OpenAI` preset, what a key check takes for an answer,
//! and the HTTP-date form of `Retry-After`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use fvoci_model::{AiProvider, AiTestOutcome};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::client_tests::{test_key, test_prompt};
use super::loopback_http::{http_json, read_request, write_response};
use super::stream::{Endpoint, Piece, TokenLimitField, parse_retry_after_value};
use super::{Assistant, Target};
use crate::config::ai::AiSettings;
use crate::egress::Addresses;

type Respond = dyn Fn(&Value) -> String + Send + Sync;

/// A provider that answers each request with what `respond` makes of its JSON body, and
/// keeps the bodies and its own I/O failures for the test to read.
struct RawMock {
    url: String,
    bodies: Arc<Mutex<Vec<Value>>>,
    failures: Arc<Mutex<Vec<String>>>,
    handle: JoinHandle<()>,
}

impl RawMock {
    async fn start(respond: impl Fn(&Value) -> String + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let failures = Arc::new(Mutex::new(Vec::new()));
        let respond: Arc<Respond> = Arc::new(respond);
        let (kept, failed) = (Arc::clone(&bodies), Arc::clone(&failures));
        let handle = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (kept, failed) = (Arc::clone(&kept), Arc::clone(&failed));
                let respond = Arc::clone(&respond);
                tokio::spawn(async move {
                    let served = async {
                        let Some((_, raw)) = read_request(&mut socket).await? else {
                            return Ok(());
                        };
                        let body: Value = serde_json::from_slice(&raw)
                            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                        kept.lock().expect("lock").push(body.clone());
                        write_response(&mut socket, &respond(&body)).await
                    };
                    if let Err(err) = served.await {
                        failed.lock().expect("lock").push(err.to_string());
                    }
                });
            }
        });
        Self {
            url: format!("http://{addr}"),
            bodies,
            failures,
            handle,
        }
    }

    fn bodies(&self) -> Vec<Value> {
        self.bodies.lock().expect("lock").clone()
    }

    fn stop(self) {
        self.handle.abort();
        let failures = self.failures.lock().expect("lock").clone();
        assert!(
            failures.is_empty(),
            "mock provider I/O errors: {failures:?}"
        );
    }
}

/// A non-streaming completion that says OK.
const COMPLETION: &str = r#"{"id":"chatcmpl-1","choices":[{"index":0,"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}]}"#;

fn sse(body: &str) -> String {
    format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{body}")
}

fn test_assistant(preset_origin: Option<String>) -> Assistant {
    let settings = AiSettings {
        allow_private_org_urls: true,
        preset_origin,
        timeout: Duration::from_secs(5),
        idle_timeout: Duration::from_secs(5),
        ..AiSettings::default()
    };
    Assistant::new(settings.service().expect("service")).expect("assistant")
}

#[tokio::test]
async fn openai_preset_uses_max_completion_tokens_for_o3_while_compatible_keeps_max_tokens() {
    // OpenAI refuses `max_tokens` for its reasoning models and takes `max_completion_tokens`.
    let mock = RawMock::start(|body| {
        if body["model"] == "o3"
            && (body.get("max_tokens").is_some() || body.get("max_completion_tokens").is_none())
        {
            return http_json(
                "400 Bad Request",
                "",
                r#"{"error":{"message":"Unsupported parameter: 'max_tokens'"}}"#,
            );
        }
        if body["stream"] == false {
            return http_json("200 OK", "", COMPLETION);
        }
        sse(concat!(
            "data: {\"model\":\"o3\",\"choices\":[{\"delta\":{\"content\":\"done\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        ))
    })
    .await;

    let assistant = test_assistant(Some(mock.url.clone()));
    let openai = assistant
        .org_target(AiProvider::Openai, None, None, None)
        .expect("openai preset target");
    assert_eq!(
        assistant.check(&openai, &test_key(), "o3").await,
        AiTestOutcome::Ok
    );
    let mut answering = assistant
        .ask(&openai, &test_key(), "o3", &test_prompt(), 256)
        .await
        .expect("o3 answers a request with max_completion_tokens");
    let mut text = String::new();
    while let Some(piece) = answering.next().await.expect("piece") {
        if let Piece::Text(t) = piece {
            text.push_str(&t);
        }
    }
    assert_eq!(text, "done");

    let compatible = assistant
        .org_target(
            AiProvider::OpenaiCompatible,
            Some(&format!("{}/v1", mock.url)),
            None,
            None,
        )
        .expect("compatible target");
    assert_eq!(
        assistant
            .check(&compatible, &test_key(), "custom-model")
            .await,
        AiTestOutcome::Ok
    );
    let bodies = mock.bodies();
    let limits: Vec<_> = bodies
        .iter()
        .map(|b| (b.get("max_completion_tokens"), b.get("max_tokens")))
        .collect();
    assert_eq!(
        limits,
        [
            (Some(&Value::from(16)), None),
            (Some(&Value::from(256)), None),
            (None, Some(&Value::from(16))),
        ],
        "{bodies:?}"
    );
    mock.stop();
}

#[tokio::test]
async fn openai_check_takes_only_a_chat_completion_for_ok() {
    let replies = Arc::new(Mutex::new(vec![
        // A mistyped base path behind a proxy: a page, with 200.
        "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 19\r\n\
         connection: close\r\n\r\n<html>hello!</html>"
            .to_owned(),
        "HTTP/1.1 204 No Content\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_owned(),
        http_json("200 OK", "", r#"{"ok":true}"#),
        http_json("200 OK", "", COMPLETION),
    ]));
    let next = Arc::clone(&replies);
    let mock = RawMock::start(move |_| next.lock().expect("lock").remove(0)).await;
    let assistant = test_assistant(None);
    let target = Target::OpenAiCompatible(Endpoint {
        base_url: format!("{}/v1", mock.url),
        addresses: Addresses::Any,
        token_limit: TokenLimitField::MaxTokens,
        opencode_session: None,
    });

    let mut outcomes = Vec::new();
    for _ in 0..4 {
        outcomes.push(assistant.check(&target, &test_key(), "gpt-4o").await);
    }
    assert_eq!(
        outcomes,
        [
            AiTestOutcome::Unreachable,
            AiTestOutcome::Unreachable,
            AiTestOutcome::Unreachable,
            AiTestOutcome::Ok,
        ],
        "a page, an empty 204 and JSON without choices are not a provider's answer"
    );
    mock.stop();
}

#[test]
fn retry_after_takes_an_http_date_as_well_as_seconds() {
    // Fri, 15 Jan 2027 08:00:00 GMT.
    let now = UNIX_EPOCH + Duration::from_hours(500_000);
    let wait = |raw: &str| parse_retry_after_value(raw, now);
    assert_eq!(
        wait("Fri, 15 Jan 2027 08:00:45 GMT"),
        Some(Duration::from_secs(45))
    );
    assert_eq!(
        wait("Sat, 16 Jan 2027 08:00:00 GMT"),
        Some(Duration::from_secs(3600)),
        "clamped to an hour"
    );
    assert_eq!(wait("Fri, 15 Jan 2027 07:59:55 GMT"), None, "in the past");
    assert_eq!(
        wait("Friday, 15-Jan-27 08:00:45 GMT"),
        None,
        "RFC 850, obsolete"
    );
    assert_eq!(wait("17"), Some(Duration::from_secs(17)));
    assert_eq!(wait("0"), None);
    assert_eq!(wait("soon"), None);
}
