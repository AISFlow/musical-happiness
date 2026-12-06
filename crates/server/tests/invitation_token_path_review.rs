//! The request log through the whole server: the addresses that carry a credential,
//! as it writes them (an encoded invitation page, and a form's public address, whose
//! line names the form's organization), and the request named by the work it leaves
//! behind.

#[path = "api/common.rs"]
mod common;
#[path = "api/fake_provider.rs"]
mod fake_provider;

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fvoci_model::{Container, Invitation, UserWorkspace};
use reqwest::Method;
use serde_json::{Value, json};
use tracing::subscriber::DefaultGuard;

use common::{Client, ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS};
use fake_provider::{FakeProvider, Provider};

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .expect("the capture lock is not poisoned")
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Captured {
    /// Catches every line this thread logs until the guard is dropped.
    fn on_this_thread(&self) -> DefaultGuard {
        let writer = self.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::set_default(subscriber)
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("the capture lock is not poisoned"))
            .into_owned()
    }
}

#[tokio::test]
async fn encoded_invitation_page_paths_do_not_log_the_live_token() {
    let captured = Captured::default();
    let _logging = captured.on_this_thread();
    let th = Setup::native()
        .base_path("/app")
        .start()
        .await
        .init_basic()
        .await;
    let link: Invitation = th
        .client
        .post(
            &format!("/w/{ROOT_WORKSPACE_ID}/invitations"),
            &json!({"role": "member"}),
        )
        .await
        .created_json();
    let token = link.token.expect("the link has its token once");

    // parseRoute decodes each path segment before matching "invite". These are
    // invitation pages just like the canonical spelling, including under a base path.
    for segment in ["invite", "%69nvite", "inv%69te"] {
        let response = Client::send(
            th.anonymous()
                .raw_request(Method::GET, &format!("/{segment}/{token}")),
        )
        .await;
        response.check_ok();
        assert!(
            String::from_utf8_lossy(&response.body).contains("test web app"),
            "the invitation page serves the application"
        );
    }
    th.teardown().await;

    let log = captured.text();
    assert!(
        log.contains("/app/invite/<token>"),
        "requests were captured"
    );
    assert!(
        !log.contains(&token),
        "a live invitation token was written to the request log for an encoded page path"
    );
}

#[tokio::test]
async fn reading_a_form_by_its_address_is_logged_with_its_organization_and_not_its_token() {
    let captured = Captured::default();
    let _logging = captured.on_this_thread();
    let ts = Setup::local_mode().start().await.init_basic().await;
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let org_id = workspaces
        .first()
        .expect("user1 is in a workspace")
        .org_id
        .clone();
    let board: Container = ts
        .client
        .post(
            &format!("{TEST_WS}/boards"),
            &json!({"workspaceId": TEST_WORKSPACE_ID, "visibility": "open", "title": "Board"}),
        )
        .await
        .created_json();
    let form: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/boards/{}/forms", board.id),
            &json!({"title": "Ask"}),
        )
        .await
        .created_json();
    let token = form["token"].as_str().expect("a token").to_owned();
    ts.anonymous()
        .get(&format!("/forms/{token}"))
        .await
        .check_ok();
    ts.teardown().await;

    let log = captured.text();
    let read = log
        .lines()
        .find(|line| line.contains("GET") && line.contains("/api/v1/forms/<token>"))
        .unwrap_or_else(|| panic!("the read of the form is logged: {log}"));
    assert!(read.contains(&format!("org_id={org_id}")), "{read}");
    // As every request that enters its organization: the handlers run as tasks of
    // their own (`run_to_completion`), in the request's span.
    let board_made = format!("method=POST path=\"/api/v1{TEST_WS}/boards\" status=201");
    let made = log
        .lines()
        .find(|line| line.contains(&board_made))
        .unwrap_or_else(|| panic!("the board's making is logged: {log}"));
    assert!(made.contains(&format!("org_id={org_id}")), "{made}");
    assert!(!log.contains(&token), "the token of the form is in no line");
}

/// What a request leaves to the background after its answer goes on in the request's
/// span (`App::spawn_background`): its lines name the request, as the request's own do
/// (`request_log`). Mail is no such work: the drain of the outbox sends it, for whichever
/// request queued it, or none; see the next test for how its lines lead to the request.
#[tokio::test]
async fn the_work_a_request_leaves_behind_logs_in_its_span() {
    let captured = Captured::default();
    let _logging = captured.on_this_thread();
    let ts = Setup::native().start().await;
    let request = tracing::error_span!("request", request_id = %"the-request");
    request.in_scope(|| {
        ts.app.spawn_background(async {
            tracing::warn!("left behind by its request");
        });
    });
    assert!(
        ts.app.finish_background(Duration::from_secs(10)).await,
        "the work ends"
    );
    ts.teardown().await;

    let log = captured.text();
    let left = log
        .lines()
        .find(|line| line.contains("left behind by its request"))
        .unwrap_or_else(|| panic!("the work logs: {log}"));
    assert!(left.contains("request_id=the-request"), "{left}");
}

/// An error of the mail a request queued names the message, and the line of its
/// queuing, in the request's span, names the request and the message: the drain sends
/// it in no request's span, and the one leads to the other.
#[tokio::test]
async fn an_error_of_the_mail_a_request_queued_leads_back_to_the_request() {
    let captured = Captured::default();
    let _logging = captured.on_this_thread();
    let fake = FakeProvider::start().await;
    let ts = Setup::native()
        .mail(fake.settings(Provider::Cloudflare))
        .start()
        .await
        .init_basic()
        .await;
    let links = format!("/w/{ROOT_WORKSPACE_ID}/invitations");
    let link: Invitation = ts
        .client
        .post(&links, &json!({"role": "member"}))
        .await
        .created_json();
    fake.answer_next(&[404]).await;
    let token = link.token.expect("the link has its token once");
    let mailed = ts
        .client
        .post(
            &format!("{links}/mail"),
            &json!({"token": token, "recipients": ["someone@example.test"]}),
        )
        .await;
    mailed.check_no_content();
    let request_id = mailed
        .headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("the answer names its request")
        .to_owned();
    // The message held after the way closes waits for the minute's attempt, so the work
    // is not waited for: its line is.
    let closing = |log: &str| {
        log.lines()
            .find(|line| line.contains("ERROR") && line.contains("the way of sending is closed"))
            .map(str::to_owned)
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while closing(&captured.text()).is_none() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    ts.teardown().await;
    fake.stop();

    let log = captured.text();
    let closed = closing(&log).unwrap_or_else(|| panic!("the way closes: {log}"));
    let queued = log
        .lines()
        .find(|line| line.contains("mail queued"))
        .unwrap_or_else(|| panic!("the mail is queued: {log}"));
    assert!(
        queued.contains(&format!("request_id={request_id}")),
        "{queued}"
    );
    let (_, named) = queued
        .split_once("mail_id=")
        .unwrap_or_else(|| panic!("the line names the message: {queued}"));
    let mail_id: String = named
        .chars()
        .take_while(|c| c.is_ascii_hexdigit() || *c == '-')
        .collect();
    assert!(closed.contains(&format!("mail_id={mail_id}")), "{closed}");
    assert!(!closed.contains("request_id="), "{closed}");
}

/// A request for a reset link, for a confirmation link again or for the change of
/// address mailed again leaves its work for after its answer, which HTTP releases once
/// the request's span has closed: the work goes on in that span all the same, and the
/// message it queues names the request.
#[tokio::test]
async fn the_mail_a_request_queues_after_its_answer_names_the_request() {
    let captured = Captured::default();
    let _logging = captured.on_this_thread();
    let fake = FakeProvider::start().await;
    let mut ts = Setup::native()
        .mail(fake.settings(Provider::Cloudflare))
        .configure(|config| {
            fvoci_server::config::ORG_CREATION_OPEN.clone_into(&mut config.org_creation);
        })
        .start()
        .await
        .init_basic()
        .await;
    // Registrations wait for their link from here on, as an operator turns it on.
    ts.config.mail.email_verification = true;
    let ts = ts.killed_and_started_again(async |_| {}).await;
    ts.anonymous()
        .post(
            "/register",
            &json!({
                "username": "kim",
                "email": "kim@example.test",
                "password": "Pa$$word-1",
                "organizationName": "kim works",
                "language": "en",
            }),
        )
        .await
        .check_status(reqwest::StatusCode::ACCEPTED);
    ts.client
        .post(
            "/users/me/email-change",
            &json!({"email": "moved@example.test", "password": common::PASSWORD}),
        )
        .await
        .check_no_content();
    let anonymous = ts.anonymous();
    let asked = [
        (
            &anonymous,
            "/email-verification/request",
            json!({"email": "kim@example.test", "language": "en"}),
            "email_verification",
        ),
        (
            &anonymous,
            "/password-reset/request",
            json!({"email": "user1@sample.com", "language": "en"}),
            "password_reset",
        ),
        (
            &ts.client,
            "/users/me/email-change/resend",
            json!({"language": "en"}),
            "email_change",
        ),
    ];
    let mut named = Vec::new();
    for (client, path, body, kind) in asked {
        let answer = client.post(path, &body).await;
        answer.check_no_content();
        let request_id = answer
            .headers
            .get("x-request-id")
            .and_then(|value| value.to_str().ok())
            .expect("the answer names its request")
            .to_owned();
        named.push((request_id, kind));
    }
    assert!(
        ts.app.finish_background(Duration::from_secs(10)).await,
        "the work ends"
    );
    ts.teardown().await;
    fake.stop();

    let log = captured.text();
    for (request_id, kind) in named {
        assert!(
            log.lines().any(|line| line.contains("mail queued")
                && line.contains(&format!("kind=\"{kind}\""))
                && line.contains(&format!("request_id={request_id}"))),
            "the {kind} message queued after its answer names the request {request_id}: {log}"
        );
    }
}
