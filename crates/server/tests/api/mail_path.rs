//! A way of sending closed to the server as a whole (a relay that wants credentials,
//! one that cannot be reached): no message is refused for it, invitations wait, and the
//! metric says so.

use std::time::Duration;

use fvoci_model::{Invitation, new_id};
use fvoci_store::testing::time_sql;
use serde_json::json;

use crate::common::{ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::fake_smtp::FakeSmtp;
use crate::metrics::{sample, scrape_until};

/// Asks for a recovery message for user1, and waits until the way is closed.
async fn close_the_way_with_a_reset(th: &TestServer) -> String {
    th.anonymous()
        .post(
            "/password-reset/request",
            &json!({"email":"user1@sample.com"}),
        )
        .await
        .check_no_content();
    scrape_until(th, |body| {
        sample(body, "fvoci_mail_path_down", &[]) == Some(1.0)
    })
    .await
}

/// No message of either kind was given up.
pub(crate) fn assert_nothing_given_up(body: &str) {
    for kind in ["password_reset", "invitation"] {
        for outcome in ["refused", "given_up"] {
            assert_eq!(
                sample(
                    body,
                    "fvoci_mail_outcomes_total",
                    &[("kind", kind), ("outcome", outcome)]
                ),
                Some(0.0),
                "{kind} {outcome}: a closed way gives no message up at once"
            );
        }
    }
}

#[tokio::test]
async fn a_relay_that_wants_credentials_closes_the_way_and_invitations_wait() {
    let smtp = FakeSmtp::start_on(0).await;
    smtp.require_credentials_next(1);
    let th = Setup::native()
        .smtp(smtp.settings())
        .metrics_at("127.0.0.1:0")
        .start()
        .await
        .init_basic()
        .await;
    let body = close_the_way_with_a_reset(&th).await;
    assert_eq!(
        sample(&body, "fvoci_mail_path_down", &[]),
        Some(1.0),
        "{body}"
    );
    assert_nothing_given_up(&body);
    assert_eq!(smtp.attempts(), 1);

    let link: Invitation = th
        .client
        .post(
            &format!("/w/{ROOT_WORKSPACE_ID}/invitations"),
            &json!({"role":"member"}),
        )
        .await
        .created_json();
    th.client
        .post(
            &format!("/w/{ROOT_WORKSPACE_ID}/invitations/mail"),
            &json!({"token":link.token,"recipients":["new@example.test"]}),
        )
        .await
        .check_no_content();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        smtp.attempts(),
        1,
        "nothing more is tried until the minute's attempt"
    );
    assert!(smtp.messages().await.is_empty());
    th.teardown().await;
    smtp.stop().await;
}

#[tokio::test]
async fn a_relay_that_cannot_be_reached_as_asked_closes_the_way() {
    use fvoci_server::config::smtp::SmtpTls;
    // The sink speaks plain SMTP and offers no STARTTLS: neither a TLS handshake nor
    // the upgrade can be made.
    for tls in [SmtpTls::Tls, SmtpTls::Starttls] {
        let smtp = FakeSmtp::start_on(0).await;
        let mut settings = smtp.settings();
        settings.smtp_tls = tls;
        let th = Setup::native()
            .smtp(settings)
            .metrics_at("127.0.0.1:0")
            .start()
            .await
            .init_basic()
            .await;
        let body = close_the_way_with_a_reset(&th).await;
        assert_eq!(
            sample(&body, "fvoci_mail_path_down", &[]),
            Some(1.0),
            "{tls:?}: {body}"
        );
        assert_nothing_given_up(&body);
        assert!(smtp.messages().await.is_empty());
        th.teardown().await;
        smtp.stop().await;
    }
}

/// When the way is closed, a recovery message hitting its 15-minute deadline while
/// waiting for a probe turn records `way_closed`.
#[tokio::test]
async fn a_recovery_message_timing_out_on_a_closed_way_records_way_closed() {
    let smtp = FakeSmtp::start_on(0).await;
    smtp.require_credentials_next(1);
    let th = Setup::native()
        .smtp(smtp.settings())
        .metrics_at("127.0.0.1:0")
        .start()
        .await
        .init_basic()
        .await;
    let _ = close_the_way_with_a_reset(&th).await;
    let user2 = th
        .app
        .store()
        .get_user_by_username("user2")
        .await
        .expect("user2");
    let now = fvoci_server::auth::now_millis();
    let created = now - 15 * 60_000 + 350;
    let due = now - 5_000;
    th.app
        .store()
        .execute_unchecked(&format!(
            "INSERT INTO mail_outbox (id, kind, lane, recipient, user_id, payload, created_at, \
             not_before, attempts, last_error) VALUES ('{}', 'password_reset', 0, '{}', '{}', \
             '{{\"language\":\"en\"}}', {created}, {due}, 1, 'deferred')",
            new_id(),
            user2.email,
            user2.id,
            created = time_sql(created),
            due = time_sql(due),
        ))
        .await
        .expect("seeded near-deadline recovery message");
    // Wake the drain so it claims user2's row and times out waiting on the closed way.
    th.anonymous()
        .post(
            "/password-reset/request",
            &json!({"email":"user1@sample.com"}),
        )
        .await
        .check_no_content();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let rows = th
            .app
            .store()
            .texts_unchecked(
                "SELECT concat_ws(' ', kind, recipient, coalesce(outcome, 'waits'), \
                 coalesce(last_error, '-'), attempts) FROM mail_outbox \
                 WHERE recipient = 'user2@sample.com'",
            )
            .await
            .expect("read");
        if rows == ["password_reset user2@sample.com given_up way_closed 2"] {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "closed-way pace timeout must record way_closed: {rows:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    th.teardown().await;
    smtp.stop().await;
}
