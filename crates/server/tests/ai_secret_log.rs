//! The API keys of the AI assistant, the operator's and an organization's, are in no
//! line of the log: not when the configuration is logged, not when a key is stored,
//! read or tried, not when a request is sent with one, streamed back, or refused.
//!
//! A binary of its own, as `oidc_secret_log` is: the log is caught by a subscriber of
//! this thread, and the interest of `tracing` in each place that logs is shared by the
//! whole process.

#[path = "api/fake_anthropic.rs"]
mod fake_anthropic;
#[path = "api/fake_openai.rs"]
mod fake_openai;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use fvoci_model::{UserWorkspace, new_id};
use fvoci_server::Server;
use fvoci_server::auth::sealed::SecretKey;
use fvoci_server::config::Configuration;
use fvoci_server::file_text::fixtures::build_simple_hwpx;
use fvoci_store::testing::TestDatabase;
use reqwest::StatusCode;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};

use fake_anthropic::{FakeAnthropic, OPERATOR_KEY};

/// The organization's own key.
const ORG_KEY: &str = "sk-ant-org-key-fedcba9876543210wxyz";
/// Confidential attachment filename canary that must never appear in server logs.
const ATTACHMENT_NAME_CANARY: &str = "confidential_attachment_canary_8822.hwpx";
/// Confidential extracted attachment text canary that must never appear in server logs.
const ATTACHMENT_TEXT_CANARY: &str = "ATTACHMENT_SEARCH_CANARY_9911";

/// What a subscriber of the log writes.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn len(&self) -> usize {
        self.0.lock().expect("lock poisoned").len()
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("lock poisoned")).into_owned()
    }

    fn text_from(&self, offset: usize) -> String {
        let guard = self.0.lock().expect("lock poisoned");
        String::from_utf8_lossy(&guard[offset.min(guard.len())..]).into_owned()
    }
}

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("lock poisoned")
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The value of the `name=` cookie a response sets.
fn cookie(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|cookie| cookie.split(';').next()?.strip_prefix(&format!("{name}=")))
        .map(str::to_owned)
}

/// A session of the server at `base`, and every answer it was given.
struct Session {
    http: reqwest::Client,
    base: String,
    token: String,
    answers: Vec<(StatusCode, String)>,
}

impl Session {
    /// Asks with the token and the header of the request-forgery check, for events or
    /// JSON, and keeps the answer.
    async fn ask(
        &mut self,
        method: reqwest::Method,
        path: &str,
        body: &Value,
    ) -> (StatusCode, String) {
        let response = self
            .http
            .request(method, format!("{}/api/v1{path}", self.base))
            .bearer_auth(&self.token)
            .header("X-Requested-With", "XMLHttpRequest")
            .header("accept", "text/event-stream, application/json")
            .json(body)
            .send()
            .await
            .expect("an answer");
        let answer = (response.status(), response.text().await.expect("a body"));
        self.answers.push(answer.clone());
        answer
    }
}

/// Registers the founder of an organization and signs them in: the session, the
/// organization and the path of its workspace.
async fn signed_in(base: &str) -> (Session, String, String) {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .expect("an HTTP client");
    let api = |path: &str| format!("{base}/api/v1{path}");
    http.post(api("/register"))
        .header("X-Requested-With", "XMLHttpRequest")
        .json(&json!({
            "username": "admin", "email": "admin@example.com", "password": "Pa$$word1",
            "organizationName": "The Firm",
        }))
        .send()
        .await
        .expect("registered");
    let login = http
        .post(api("/login"))
        .header("X-Requested-With", "XMLHttpRequest")
        .json(&json!({ "email": "admin@example.com", "password": "Pa$$word1" }))
        .send()
        .await
        .expect("signed in");
    let mut session = Session {
        token: cookie(&login, "fvoci_session").expect("a session"),
        http,
        base: base.to_owned(),
        answers: Vec::new(),
    };
    let (_, listed) = session
        .ask(reqwest::Method::GET, "/users/me/workspaces", &json!({}))
        .await;
    let workspaces: Vec<UserWorkspace> = serde_json::from_str(&listed).expect("workspaces");
    let workspace = workspaces.first().expect("a workspace");
    let (org_id, ws) = (workspace.org_id.clone(), format!("/w/{}", workspace.id));
    (session, org_id, ws)
}

/// The identifier of what an answer made.
fn id_in(made: &str) -> String {
    serde_json::from_str::<Value>(made).expect("JSON")["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

/// Uploads a `.hwpx` file carrying the secret-log canaries and creates a card referencing it.
async fn create_card_with_attachment(session: &mut Session, ws: &str, board_id: &str) -> String {
    let hwpx = build_simple_hwpx(&[ATTACHMENT_TEXT_CANARY]);
    let part = Part::bytes(hwpx)
        .file_name(ATTACHMENT_NAME_CANARY)
        .mime_str("application/octet-stream")
        .expect("valid mime");
    let upload = session
        .http
        .post(format!(
            "{}/api/v1{ws}/containers/{board_id}/files",
            session.base
        ))
        .bearer_auth(&session.token)
        .header("X-Requested-With", "XMLHttpRequest")
        .multipart(Form::new().part("file", part))
        .send()
        .await
        .expect("uploaded");
    assert_eq!(
        upload.status(),
        StatusCode::CREATED,
        "attachment upload created"
    );
    let uploaded: Value = upload.json().await.expect("upload json");
    let file_id = uploaded["fileId"].as_str().expect("fileId").to_owned();
    let card = json!({
        "title": "배포",
        "body": {
            "type": "doc",
            "content": [
                {"type": "paragraph", "content": [{"type": "text", "text": "문서를 정리한다"}]},
                {"type": "file", "attrs": {"fileId": file_id}},
            ],
        },
    });
    let cards = format!("{ws}/boards/{board_id}/cards");
    id_in(&session.ask(reqwest::Method::POST, &cards, &card).await.1)
}

/// Stores the organization's key, reads and tries it, refuses one that is no key, and
/// asks about a card with it, with it refused, and with the operator's key, refused
/// too. Returns the byte offset in `captured` right before the first `ai_assist` call.
async fn use_both_keys(
    session: &mut Session,
    fake: &FakeAnthropic,
    org_id: &str,
    ws: &str,
    captured: &Captured,
) -> usize {
    let settings = format!("/org/{org_id}/ai");
    let (get, put, post) = (
        reqwest::Method::GET,
        reqwest::Method::PUT,
        reqwest::Method::POST,
    );
    let stored = session
        .ask(
            put.clone(),
            &settings,
            &json!({"enabled": true, "apiKey": ORG_KEY}),
        )
        .await;
    assert_eq!(stored.0, StatusCode::OK, "{}", stored.1);
    session.ask(get, &settings, &json!({})).await;
    let test = format!("{settings}/test");
    session
        .ask(post.clone(), &test, &json!({"apiKey": ORG_KEY}))
        .await;
    session.ask(post.clone(), &test, &json!({})).await;
    let not_a_key = json!({"apiKey": format!("{ORG_KEY} x")});
    let refused = session.ask(put.clone(), &settings, &not_a_key).await;
    assert_eq!(refused.0, StatusCode::BAD_REQUEST, "{}", refused.1);
    // A key where another member's value goes, or as the name of a member: the
    // decoder's words would repeat it.
    for (method, path, misplaced) in [
        (&put, &settings, json!({"enabled": ORG_KEY})),
        (
            &put,
            &settings,
            json!({"enabled": true, "clearApiKey": ORG_KEY}),
        ),
        (&post, &test, json!({ ORG_KEY: true })),
    ] {
        let refused = session.ask(method.clone(), path, &misplaced).await;
        assert_eq!(refused.0, StatusCode::BAD_REQUEST, "{}", refused.1);
    }
    let board = json!({"title": "계획", "visibility": "private"});
    let board_id = id_in(
        &session
            .ask(post.clone(), &format!("{ws}/boards"), &board)
            .await
            .1,
    );
    let card_id = create_card_with_attachment(session, ws, &board_id).await;
    let ai_log_start = captured.len();
    let assist = format!("{ws}/ai/assist");
    let asking = json!({
        "containerId": board_id,
        "blockId": card_id,
        "action": "summarize",
        "includeAttachments": true,
    });
    let streamed = session.ask(post.clone(), &assist, &asking).await;
    assert_eq!(streamed.0, StatusCode::OK, "{}", streamed.1);
    assert!(streamed.1.contains("event: done"), "{}", streamed.1);
    assert!(
        fake.requests().iter().any(|req| {
            let raw = req.body.to_string();
            raw.contains(ATTACHMENT_NAME_CANARY) && raw.contains(ATTACHMENT_TEXT_CANARY)
        }),
        "attachment canary reached AI provider"
    );
    fake.reject_key(ORG_KEY);
    let rejected = session.ask(post.clone(), &assist, &asking).await;
    assert_eq!(
        rejected.0,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        rejected.1
    );
    let cleared = json!({"enabled": true, "clearApiKey": true});
    session.ask(put, &settings, &cleared).await;
    let operator = session.ask(post.clone(), &assist, &asking).await;
    assert_eq!(operator.0, StatusCode::OK, "{}", operator.1);
    fake.reject_key(OPERATOR_KEY);
    session.ask(post, &assist, &asking).await;
    let sent_with = |key: &str| {
        fake.requests()
            .iter()
            .any(|sent| sent.api_key.as_deref() == Some(key))
    };
    assert!(
        sent_with(OPERATOR_KEY) && sent_with(ORG_KEY),
        "both keys were sent"
    );
    ai_log_start
}

#[tokio::test]
async fn the_keys_of_the_assistant_are_not_logged() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let fake = FakeAnthropic::start().await;
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ai-secret-log")
        .join(new_id());
    std::fs::create_dir_all(&directory).expect("the directory is made");
    let database = TestDatabase::create().await;
    let key_text = base64::engine::general_purpose::STANDARD.encode([9_u8; 32]);
    let config = Configuration {
        database_connection: database.database_connection().to_owned(),
        file_storage: "local".to_owned(),
        file_storage_path: directory.join("uploads").display().to_string(),
        skip_template_init: true,
        login_address_attempts_per_minute: 0,
        secret_key: Some(SecretKey::from_base64(&key_text).expect("a key")),
        ai: fake.settings(),
        ..Configuration::default()
    };
    let server = Server::new(config, "").await.expect("the server starts");
    tracing::debug!(config = ?server.app().config(), "the configuration");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("a local port is free");
    let base = format!("http://{}", listener.local_addr().expect("an address"));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(server.serve(listener, async move {
        let _ = stopped.await;
    }));

    let (mut session, org_id, ws) = signed_in(&base).await;
    let ai_log_start = use_both_keys(&mut session, &fake, &org_id, &ws, &captured).await;

    let _ = stop.send(());
    serving
        .await
        .expect("the server's task ends")
        .expect("the server stops");
    database.remove().await;
    let _ = std::fs::remove_dir_all(&directory);
    fake.stop();

    let log = captured.text();
    let ai_log = captured.text_from(ai_log_start);
    assert!(
        log.contains("has_anthropic_api_key: true")
            && log.contains("the AI assistant was set")
            && log.contains("the AI provider gave no answer")
            && log.contains("key_rejected"),
        "the log was caught: {log}"
    );
    for secret in [
        OPERATOR_KEY,
        ORG_KEY,
        &key_text,
        "fedcba9876543210",
        ATTACHMENT_TEXT_CANARY,
    ] {
        assert!(!log.contains(secret), "{secret} is not logged: {log}");
        for (status, body) in &session.answers {
            assert!(!body.contains(secret), "{status}: {body}");
        }
    }
    for canary in [ATTACHMENT_NAME_CANARY, ATTACHMENT_TEXT_CANARY] {
        assert!(
            !ai_log.contains(canary),
            "{canary} must not be logged during ai_assist: {ai_log}"
        );
    }
}

async fn exercise_openai_compatible(
    session: &mut Session,
    fake: &fake_openai::FakeOpenAi,
    org_id: &str,
    ws: &str,
    url_secret: &str,
) {
    use fake_openai::OPENAI_ORG_KEY;
    let settings_path = format!("/org/{org_id}/ai");
    let (put, post) = (reqwest::Method::PUT, reqwest::Method::POST);

    let stored = session
        .ask(
            put.clone(),
            &settings_path,
            &json!({
                "enabled": true,
                "provider": "openai_compatible",
                "baseUrl": format!("{}/org/v1", fake.url),
                "model": "gpt-4o",
                "apiKey": OPENAI_ORG_KEY,
            }),
        )
        .await;
    assert_eq!(stored.0, StatusCode::OK, "{}", stored.1);

    let bad_url = session
        .ask(
            put.clone(),
            &settings_path,
            &json!({
                "enabled": true,
                "provider": "openai_compatible",
                "baseUrl": format!("https://user:{url_secret}@api.example.com/v1"),
                "model": "gpt-4o",
            }),
        )
        .await;
    assert_eq!(bad_url.0, StatusCode::BAD_REQUEST, "{}", bad_url.1);

    let board_id = id_in(
        &session
            .ask(
                post.clone(),
                &format!("{ws}/boards"),
                &json!({"title": "계획", "visibility": "private"}),
            )
            .await
            .1,
    );
    let card_id = id_in(
        &session
            .ask(
                post.clone(),
                &format!("{ws}/boards/{board_id}/cards"),
                &json!({"title": "배포", "bodyMarkdown": "본문"}),
            )
            .await
            .1,
    );
    let assist_body = json!({
        "containerId": board_id,
        "blockId": card_id,
        "action": "summarize",
    });
    let ok_org = session
        .ask(post.clone(), &format!("{ws}/ai/assist"), &assist_body)
        .await;
    assert_eq!(ok_org.0, StatusCode::OK, "{}", ok_org.1);

    fake.reject_key(OPENAI_ORG_KEY);
    let rej_org = session
        .ask(post.clone(), &format!("{ws}/ai/assist"), &assist_body)
        .await;
    assert_eq!(rej_org.0, StatusCode::SERVICE_UNAVAILABLE, "{}", rej_org.1);

    session
        .ask(
            put,
            &settings_path,
            &json!({"enabled": true, "provider": "anthropic", "clearApiKey": true}),
        )
        .await;
    let ok_op = session
        .ask(post, &format!("{ws}/ai/assist"), &assist_body)
        .await;
    assert_eq!(ok_op.0, StatusCode::OK, "{}", ok_op.1);
}

#[tokio::test]
async fn openai_compatible_keys_and_url_credentials_are_not_logged() {
    use fake_openai::{FakeOpenAi, OPENAI_OPERATOR_KEY, OPENAI_ORG_KEY};

    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let fake = FakeOpenAi::start().await;
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ai-secret-log-openai")
        .join(new_id());
    std::fs::create_dir_all(&directory).expect("dir");
    let database = TestDatabase::create().await;
    let key_text = base64::engine::general_purpose::STANDARD.encode([7_u8; 32]);
    let config = Configuration {
        database_connection: database.database_connection().to_owned(),
        file_storage: "local".to_owned(),
        file_storage_path: directory.join("uploads").display().to_string(),
        skip_template_init: true,
        login_address_attempts_per_minute: 0,
        secret_key: Some(SecretKey::from_base64(&key_text).expect("key")),
        ai: fvoci_server::config::ai::AiSettings {
            ai_provider: "openai_compatible".to_owned(),
            ai_api_url: format!("{}/local/v1", fake.url),
            ai_api_key: OPENAI_OPERATOR_KEY.to_owned(),
            ai_default_model: "gpt-4o".to_owned(),
            allow_private_org_urls: true,
            ..fvoci_server::config::ai::AiSettings::default()
        },
        ..Configuration::default()
    };
    let server = Server::new(config, "").await.expect("server starts");
    tracing::debug!(config = ?server.app().config(), "the configuration");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("port");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(server.serve(listener, async move {
        let _ = stopped.await;
    }));

    let url_secret = "super-secret-url-pass-9876";
    let (mut session, org_id, ws) = signed_in(&base).await;
    exercise_openai_compatible(&mut session, &fake, &org_id, &ws, url_secret).await;

    let _ = stop.send(());
    serving.await.expect("task").expect("stop");
    database.remove().await;
    let _ = std::fs::remove_dir_all(&directory);
    fake.stop();

    let log = captured.text();
    assert!(log.contains("has_ai_api_key: true"), "log captured");
    for (label, secret) in [
        ("openai_operator_key", OPENAI_OPERATOR_KEY),
        ("openai_org_key", OPENAI_ORG_KEY),
        ("url_secret", url_secret),
        ("server_secret_key", key_text.as_str()),
        ("org_key_middle", "fedcba9876543210"),
    ] {
        let secret_len = secret.len();
        let leaked_in_log = log.contains(secret);
        assert!(
            !leaked_in_log,
            "{label} (len={secret_len}) must not appear in logs"
        );
        for (status, body) in &session.answers {
            let leaked_in_response = body.contains(secret);
            assert!(
                !leaked_in_response,
                "{label} (len={secret_len}) must not appear in response (status={status})"
            );
        }
    }
}
