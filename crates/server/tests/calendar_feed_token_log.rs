//! Live request-log redaction, SHA-256-only storage, rotate/revoke invalidation,
//! RFC 5987 Content-Disposition headers, and 0% personal diary isolation for the
//! revocable-token `.ics` calendar feed (`/api/v1/calendar/{token}.ics`).
//!
//! Runs as its own integration test binary so a thread-local TRACE subscriber captures
//! every HTTP request log emitted by the server without cross-test subscriber interference.

#![expect(
    clippy::disallowed_methods,
    reason = "integration tests use cross-organization helpers to set up and inspect fixtures"
)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fvoci_model::{Container, IssuedCalendarFeed, OrgKind, UserWorkspace, new_id};
use fvoci_server::Server;
use fvoci_server::app::App;
use fvoci_server::config::Configuration;
use fvoci_store::testing::TestDatabase;
use serde_json::{Value, json};

const PASSWORD: &str = "Pa$$word1";
const PERSONAL_CARD_TITLE: &str = "Private Personal Space Task";
const DIARY_PLACE: &str = "Private Personal Diary Entry";
const SHARED_CARD_TITLE: &str = "Shared Sprint Deadline";
const PROBE_TOKEN: &str = "probe_unknown_calendar_secret_token";

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("lock poisoned")).into_owned()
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

struct Api {
    http: reqwest::Client,
    base: String,
    session: Option<String>,
}

impl Api {
    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> (u16, reqwest::header::HeaderMap, String) {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .header("X-Requested-With", "XMLHttpRequest");
        if let Some(session) = &self.session {
            request = request.bearer_auth(session);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let answer = request.send().await.expect("server answers");
        let status = answer.status().as_u16();
        let headers = answer.headers().clone();
        (status, headers, answer.text().await.expect("body text"))
    }

    async fn signed_in(&self, email: &str) -> Self {
        let answer = self
            .http
            .post(format!("{}/api/v1/login", self.base))
            .header("X-Requested-With", "XMLHttpRequest")
            .json(&json!({"email": email, "password": PASSWORD}))
            .send()
            .await
            .expect("login response");
        let session = answer
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|c| c.split(';').next()?.strip_prefix("fvoci_session="))
            .expect("session cookie")
            .to_owned();
        Self {
            http: self.http.clone(),
            base: self.base.clone(),
            session: Some(session),
        }
    }
}

fn extract_token(https_url: &str) -> String {
    https_url
        .split("/api/v1/calendar/")
        .nth(1)
        .and_then(|rest| rest.strip_suffix(".ics"))
        .expect("token in calendar url")
        .to_owned()
}

fn parse_json<T: serde::de::DeserializeOwned>(
    (status, _, body): (u16, reqwest::header::HeaderMap, String),
) -> T {
    assert!((200..300).contains(&status), "{status}: {body}");
    serde_json::from_str(&body).expect("json body")
}

async fn create_board_with_due_card(
    admin: &Api,
    workspace_id: &str,
    me_id: &str,
    today: &str,
    board_title: &str,
    card_title: &str,
) {
    let board: Container = parse_json(
        admin
            .send(
                reqwest::Method::POST,
                &format!("/api/v1/w/{workspace_id}/boards"),
                Some(&json!({
                    "visibility": "open",
                    "title": board_title,
                    "dueDatePropertyId": "due",
                    "cardProperties": [
                        {"id": "assignee", "name": "Assignee", "type": "person", "options": []},
                        {"id": "due", "name": "Due", "type": "date", "options": []},
                    ],
                })),
            )
            .await,
    );
    let (card_status, _, card_body) = admin
        .send(
            reqwest::Method::POST,
            &format!("/api/v1/w/{workspace_id}/boards/{}/cards", board.id),
            Some(&json!({
                "title": card_title,
                "properties": {"assignee": me_id, "due": {"from": today}},
            })),
        )
        .await;
    assert_eq!(card_status, 201, "{card_body}");
}

async fn seed_card_and_personal_diary(api: &Api, app: &App) -> Api {
    let (status, _, body) = api
        .send(
            reqwest::Method::POST,
            "/api/v1/register",
            Some(&json!({
                "username": "alice",
                "email": "alice@example.com",
                "password": PASSWORD,
                "organizationName": "Calendar Org",
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let admin = api.signed_in("alice@example.com").await;
    let me: Value = parse_json(
        admin
            .send(reqwest::Method::GET, "/api/v1/users/me", None)
            .await,
    );
    let me_id = me["id"].as_str().expect("me id");
    let workspaces: Vec<UserWorkspace> = parse_json(
        admin
            .send(reqwest::Method::GET, "/api/v1/users/me/workspaces", None)
            .await,
    );
    let shared_ws = workspaces
        .iter()
        .find(|w| w.kind == OrgKind::Shared)
        .expect("shared workspace");
    let personal_ws = workspaces
        .iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("personal workspace");
    let today = jiff::Timestamp::now().strftime("%Y-%m-%d").to_string();

    create_board_with_due_card(
        &admin,
        &shared_ws.id,
        me_id,
        &today,
        "Sprint Board",
        SHARED_CARD_TITLE,
    )
    .await;
    // Seed a real personal-space board card with a valid due_date and card_assignees row
    // so the personal-space exclusion filter in the .ics query is genuinely exercised.
    create_board_with_due_card(
        &admin,
        &personal_ws.id,
        me_id,
        &today,
        "Personal Board",
        PERSONAL_CARD_TITLE,
    )
    .await;
    let assigned_cards = app
        .store()
        .system()
        .texts_unchecked("SELECT b.title FROM card_assignees ca JOIN blocks b ON b.id = ca.card_id WHERE b.due_date IS NOT NULL")
        .await
        .expect("seeded assigned cards");
    assert!(
        assigned_cards.iter().any(|t| t == SHARED_CARD_TITLE)
            && assigned_cards.iter().any(|t| t == PERSONAL_CARD_TITLE),
        "both shared and personal assigned due cards must exist in card_assignees: {assigned_cards:?}"
    );

    let diary: Container = parse_json(
        admin
            .send(
                reqwest::Method::POST,
                &format!("/api/v1/w/{}/diaries", personal_ws.id),
                Some(&json!({})),
            )
            .await,
    );
    let (entry_status, _, entry_body) = admin
        .send(
            reqwest::Method::POST,
            &format!("/api/v1/w/{}/diaries/{}/entries", personal_ws.id, diary.id),
            Some(&json!({"date": today, "place": DIARY_PLACE})),
        )
        .await;
    assert_eq!(entry_status, 201, "{entry_body}");
    admin
}

async fn verify_initial_feed(api: &Api, admin: &Api) -> String {
    let first: IssuedCalendarFeed = parse_json(
        admin
            .send(
                reqwest::Method::POST,
                "/api/v1/users/me/calendar-feed",
                None,
            )
            .await,
    );
    let first_token = extract_token(&first.https_url);
    let (ics_status, ics_headers, ics_body) = api
        .send(
            reqwest::Method::GET,
            &format!("/api/v1/calendar/{first_token}.ics"),
            None,
        )
        .await;
    assert_eq!(ics_status, 200, "{ics_body}");
    assert_eq!(
        ics_headers
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("text/calendar; charset=utf-8"),
        "calendar feed Content-Type"
    );
    assert_eq!(
        ics_headers
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok()),
        Some("inline; filename=\"fvoci.ics\"; filename*=UTF-8''fvoci.ics"),
        "calendar feed Content-Disposition"
    );
    assert!(
        ics_body.contains("BEGIN:VCALENDAR\r\n"),
        "valid RFC 5545 header"
    );
    assert!(
        ics_body.contains(SHARED_CARD_TITLE),
        "shared card appears in feed"
    );
    assert!(
        !ics_body.contains(PERSONAL_CARD_TITLE),
        "personal-space card leaked into feed: {ics_body}"
    );
    assert!(
        !ics_body.contains(DIARY_PLACE),
        "diary leaked into feed: {ics_body}"
    );
    let (_, _, status_body) = admin
        .send(reqwest::Method::GET, "/api/v1/users/me/calendar-feed", None)
        .await;
    assert!(
        !status_body.contains(&first_token),
        "status endpoint never re-exposes plaintext token"
    );
    first_token
}

async fn rotate_and_revoke_feed(api: &Api, admin: &Api, app: &App, first_token: &str) -> String {
    let second: IssuedCalendarFeed = parse_json(
        admin
            .send(
                reqwest::Method::POST,
                "/api/v1/users/me/calendar-feed",
                None,
            )
            .await,
    );
    let rotated_token = extract_token(&second.https_url);
    assert_ne!(first_token, rotated_token, "rotation mints fresh token");
    assert_eq!(
        api.send(
            reqwest::Method::GET,
            &format!("/api/v1/calendar/{first_token}.ics"),
            None
        )
        .await
        .0,
        404,
        "rotated-out token immediately 404"
    );
    assert_eq!(
        api.send(
            reqwest::Method::GET,
            &format!("/api/v1/calendar/{rotated_token}.ics"),
            None
        )
        .await
        .0,
        200,
        "rotated token serves feed"
    );
    assert_eq!(
        api.send(
            reqwest::Method::GET,
            &format!("/api/v1/calendar/{PROBE_TOKEN}.ics"),
            None
        )
        .await
        .0,
        404,
        "unknown probe token 404"
    );
    let stored = app
        .store()
        .system()
        .texts_unchecked("SELECT token_hash FROM calendar_feed_tokens")
        .await
        .expect("token_hash")
        .join("\n");
    assert!(
        !stored.contains(first_token) && !stored.contains(&rotated_token),
        "DB stores SHA-256 digest only"
    );
    assert_eq!(stored.trim().len(), 64, "SHA-256 hex digest length");

    assert_eq!(
        admin
            .send(
                reqwest::Method::DELETE,
                "/api/v1/users/me/calendar-feed",
                None
            )
            .await
            .0,
        204,
        "revoke returns 204"
    );
    assert_eq!(
        api.send(
            reqwest::Method::GET,
            &format!("/api/v1/calendar/{rotated_token}.ics"),
            None
        )
        .await
        .0,
        404,
        "revoked token immediately 404"
    );
    rotated_token
}

#[tokio::test]
async fn calendar_feed_token_is_redacted_in_logs_and_excludes_diaries() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("calendar-feed-token-log")
        .join(new_id());
    let web_app_path = directory.join("web");
    std::fs::create_dir_all(&web_app_path).expect("web dir");
    std::fs::write(web_app_path.join("index.html"), "<html></html>").expect("index");

    let database = TestDatabase::create().await;
    let config = Configuration {
        database_connection: database.database_connection().to_owned(),
        web_app_path: web_app_path.display().to_string(),
        file_storage: "local".to_owned(),
        file_storage_path: directory.join("uploads").display().to_string(),
        skip_template_init: true,
        login_address_attempts_per_minute: 0,
        ..Configuration::default()
    };
    let server = Server::new(config, "").await.expect("server starts");
    let app = server.app().clone();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("local port");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(server.serve(listener, async move {
        let _ = stopped.await;
    }));
    let api = Api {
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .expect("http client"),
        base,
        session: None,
    };

    let admin = seed_card_and_personal_diary(&api, &app).await;
    let first_token = verify_initial_feed(&api, &admin).await;
    let rotated_token = rotate_and_revoke_feed(&api, &admin, &app, &first_token).await;

    let _ = stop.send(());
    serving
        .await
        .expect("server task finishes")
        .expect("clean shutdown");

    let log = captured.text();
    assert!(
        log.contains("/api/v1/calendar/<token>"),
        "request log records redacted calendar path"
    );
    for secret in [&first_token, &rotated_token, &PROBE_TOKEN.to_owned()] {
        assert!(
            !log.contains(secret.as_str()),
            "calendar token leaked in logs"
        );
    }

    database.remove().await;
    let _ = std::fs::remove_dir_all(&directory);
}
