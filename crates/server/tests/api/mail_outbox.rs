//! The outbox as the server works it off: what a server that was killed left being
//! sent is sent when the next starts, a message the way asks to try later is tried
//! again until it had its attempts, one refused is tried no more, and what rests in the
//! outbox carries no secret in the clear.

use std::time::Duration;

use fvoci_model::{Invitation, new_id};
use fvoci_server::Server;
use fvoci_store::Store;
use fvoci_store::testing::time_sql;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::common::{PASSWORD, ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::email_revert::moved;
use crate::email_verification::registration;
use crate::fake_smtp::{FakeSmtp, Received};
use crate::metrics::{sample, scrape};
use crate::oidc::secret_key;

/// The outbox as `kind recipient outcome last_error attempts`, oldest first.
async fn outbox(th: &TestServer) -> Vec<String> {
    outbox_of(th.app.store()).await
}

/// The outbox of the database of `store`, as [`outbox`] reads it.
async fn outbox_of(store: &Store) -> Vec<String> {
    store
        .texts_unchecked(
            "SELECT concat_ws(' ', kind, recipient, coalesce(outcome, 'waits'), \
             coalesce(last_error, '-'), attempts) FROM mail_outbox ORDER BY created_at, id",
        )
        .await
        .expect("the outbox is read")
}

/// The outbox once it has `count` messages, each with its outcome.
pub(crate) async fn settled(th: &TestServer, count: usize) -> Vec<String> {
    settled_of(th.app.store(), count).await
}

/// The outbox of the database of `store` once it has `count` messages, each with its
/// outcome.
async fn settled_of(store: &Store, count: usize) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let rows = outbox_of(store).await;
        if rows.len() == count && rows.iter().all(|row| !row.contains(" waits ")) {
            return rows;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the outbox settles: {rows:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn reset(th: &TestServer, email: &str) {
    th.anonymous()
        .post(
            "/password-reset/request",
            &json!({"email": email, "language": "en"}),
        )
        .await
        .check_no_content();
}

/// The secret of every link in `message`: what follows its `#`.
fn secrets(message: &Received) -> Vec<String> {
    message
        .decoded
        .split_whitespace()
        .filter(|word| word.starts_with("http"))
        .filter_map(|link| link.split_once('#'))
        .map(|(_, secret)| secret.trim_end_matches(['"', '>', ')']).to_owned())
        .filter(|secret| secret.len() >= 16)
        .collect()
}

/// Asserts that no row of the outbox holds `secret` in any column.
async fn kept_sealed(th: &TestServer, secret: &str) {
    let rows = th
        .app
        .store()
        .texts_unchecked("SELECT m::text FROM mail_outbox m")
        .await
        .expect("the outbox is read");
    assert!(!rows.is_empty(), "the outbox keeps the messages");
    for row in rows {
        assert!(!row.contains(secret), "a secret in the clear: {row}");
    }
}

/// A message leased by a server that was killed while it sent it is sent by the next
/// server as it starts: not before, as its lease keeps it from every other claim.
#[tokio::test]
async fn what_a_killed_server_was_sending_is_sent_when_the_next_starts() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    let user = th
        .app
        .store()
        .get_user_by_username("user1")
        .await
        .expect("user1");
    let now = fvoci_server::auth::now_millis();
    th.app
        .store()
        .execute_unchecked(&format!(
            "INSERT INTO mail_outbox (id, kind, lane, recipient, user_id, payload, created_at, \
             not_before, attempts, leased_until, leased_by) VALUES ('{}', 'password_reset', 0, \
             '{}', '{}', '{{\"language\":\"en\"}}', {now}, {now}, 1, {lease}, '{}')",
            new_id(),
            user.email,
            user.id,
            new_id(),
            now = time_sql(now),
            lease = time_sql(now + 3_600_000),
        ))
        .await
        .expect("left as a killed server leaves it");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(smtp.attempts(), 0, "a leased message is not claimed again");

    let th = th.killed_and_started_again(async |_| {}).await;
    let messages = smtp.received(1).await;
    assert_eq!(messages[0].recipient, "user1@sample.com");
    assert_eq!(
        settled(&th, 1).await,
        ["password_reset user1@sample.com sent - 2"]
    );
    th.teardown().await;
    smtp.stop().await;
}

/// A message the way asks to try later is tried again after its backoff until it had
/// its attempts, and given up then; one refused for good is tried once.
#[tokio::test]
async fn a_deferred_message_is_tried_until_its_attempts_and_a_refused_one_once() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .configure(|config| {
            config.smtp.mail_attempts = 2;
            config.smtp.mail_reset_per_account_hour = 5;
        })
        .start()
        .await
        .init_basic()
        .await;
    smtp.fail_next(1);
    reset(&th, "user1@sample.com").await;
    smtp.received(1).await;
    smtp.fail_next(2);
    reset(&th, "user2@sample.com").await;
    settled(&th, 2).await;
    smtp.reject_next(1);
    reset(&th, "user1@sample.com").await;
    assert_eq!(
        settled(&th, 3).await,
        [
            "password_reset user1@sample.com sent deferred 2",
            "password_reset user2@sample.com given_up deferred 2",
            "password_reset user1@sample.com refused refused 1",
        ]
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(smtp.attempts(), 5, "nothing is tried after its outcome");
    th.teardown().await;
    smtp.stop().await;
}

/// No secret is kept in the clear: a reset's link is made as it is sent, a member's
/// invitation and the link back of a changed address are kept sealed.
#[tokio::test]
async fn the_outbox_keeps_no_secret_in_the_clear() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    reset(&th, "user2@sample.com").await;
    let mailed = smtp.received(1).await;
    let reset_secrets = secrets(&mailed[0]);
    assert_eq!(reset_secrets.len(), 1, "{:?}", mailed[0].decoded);
    kept_sealed(&th, &reset_secrets[0]).await;

    let path = format!("/w/{ROOT_WORKSPACE_ID}/invitations");
    let link: Invitation = th
        .client
        .post(&path, &json!({"role": "member"}))
        .await
        .created_json();
    let token = link.token.expect("a new link has its token");
    smtp.hold("@held.test");
    th.client
        .post(
            &format!("{path}/mail"),
            &json!({"token": token, "recipients": ["new@held.test"]}),
        )
        .await
        .check_no_content();
    smtp.attempted(2).await;
    kept_sealed(&th, &token).await;
    smtp.release();
    let mailed = smtp.received(2).await;
    assert!(
        mailed[1].decoded.contains(&token),
        "the member's link is the one sent"
    );

    let back = moved(&th, &smtp, &th.client, "moved@example.test").await;
    kept_sealed(&th, &back).await;
    for message in smtp.messages().await {
        for secret in secrets(&message) {
            kept_sealed(&th, &secret).await;
        }
    }
    th.teardown().await;
    smtp.stop().await;
}
/// A recovery message older than its quarter of an hour, claimed as a server starts, is
/// given up without being sent: its link would come late.
#[tokio::test]
async fn a_recovery_message_past_its_quarter_of_an_hour_is_given_up_unsent() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    let user = th
        .app
        .store()
        .get_user_by_username("user1")
        .await
        .expect("user1");
    let queued = fvoci_server::auth::now_millis() - 20 * 60_000;
    th.app
        .store()
        .execute_unchecked(&format!(
            "INSERT INTO mail_outbox (id, kind, lane, recipient, user_id, payload, created_at, \
             not_before) VALUES ('{}', 'password_reset', 0, '{}', '{}', \
             '{{\"language\":\"en\"}}', {queued}, {queued})",
            new_id(),
            user.email,
            user.id,
            queued = time_sql(queued),
        ))
        .await
        .expect("left by a server that stopped");

    let th = th.killed_and_started_again(async |_| {}).await;
    assert_eq!(
        settled(&th, 1).await,
        ["password_reset user1@sample.com given_up - 1"]
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(smtp.attempts(), 0, "nothing was sent");
    th.teardown().await;
    smtp.stop().await;
}
/// Cuts the connection that holds the lock of the server of the test's database, and
/// no other.
const CUT_THE_LOCK: &str = "SELECT pg_terminate_backend(pid) FROM pg_locks \
     WHERE locktype = 'advisory' \
     AND database = (SELECT oid FROM pg_database WHERE datname = current_database()) \
     AND classid = 1719037795::oid AND objid = hashtext(current_schema())::oid";

/// A server whose lock's connection is cut, its pool still there, claims and sends
/// nothing from then on: not the messages it holds for their turns, though it has not
/// yet seen the lock lost (it looks every five seconds). The server that takes the lock
/// then sends each message once.
#[tokio::test]
async fn a_server_that_lost_its_lock_sends_nothing_and_the_next_sends_each_once() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .configure(|config| {
            config.smtp.mail_per_second = 1;
            // As two servers of one database have: the next opens the sealed links.
            config.secret_key = Some(secret_key());
        })
        .start()
        .await
        .init_basic()
        .await;
    let path = format!("/w/{ROOT_WORKSPACE_ID}/invitations");
    let link: Invitation = th
        .client
        .post(&path, &json!({"role": "member"}))
        .await
        .created_json();
    let token = link.token.expect("a new link has its token");
    let recipients = [
        "one@example.test",
        "two@example.test",
        "three@example.test",
        "four@example.test",
    ];
    th.client
        .post(
            &format!("{path}/mail"),
            &json!({"token": token, "recipients": recipients}),
        )
        .await
        .check_no_content();
    // The first is sent at once; the others are claimed and wait for their turns.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while !outbox(&th).await.iter().any(|row| row.contains(" sent ")) {
        assert!(tokio::time::Instant::now() < deadline, "the first is sent");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let cut = th
        .app
        .store()
        .execute_unchecked(CUT_THE_LOCK)
        .await
        .expect("the lock's connection is cut");
    assert_eq!(cut, 1);
    let at_the_cut = smtp.attempts();
    // Past the turns of what it holds, one second apart.
    tokio::time::sleep(Duration::from_millis(2_200)).await;
    assert_eq!(
        smtp.attempts(),
        at_the_cut,
        "nothing is sent once the lock is lost: {:?}",
        outbox(&th).await
    );

    let next = Server::new((*th.config).clone(), "")
        .await
        .expect("the lock was let go");
    // Read through the next server: the first closes its pool once it sees the loss.
    let store = next.app().store().clone();
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("a local port is free");
    let (stop_next, stopped) = oneshot::channel::<()>();
    let serving = tokio::spawn(next.serve(listener, async move {
        let _ = stopped.await;
    }));
    let rows = settled_of(&store, 4).await;
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    let mut sent: Vec<String> = smtp
        .messages()
        .await
        .into_iter()
        .map(|message| message.recipient)
        .collect();
    sent.sort();
    assert_eq!(
        sent,
        [
            "four@example.test",
            "one@example.test",
            "three@example.test",
            "two@example.test"
        ],
        "{rows:?}"
    );
    let _ = stop_next.send(());
    serving
        .await
        .expect("the server task does not panic")
        .expect("the next server stops");
    let _ = th.stop().await;
    smtp.stop().await;
}
/// A reset asked for twice, the second waiting to be tried again: the first's link sets
/// the password, and the second is withdrawn with it. No link is made for it after.
#[tokio::test]
async fn a_reset_waiting_to_be_tried_again_is_withdrawn_once_the_password_is_set() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .start()
        .await
        .init_basic()
        .await;
    reset(&th, "user1@sample.com").await;
    let first = smtp.received(1).await;
    let link = secrets(&first[0]).pop().expect("the first's link");
    let user = th
        .app
        .store()
        .get_user_by_username("user1")
        .await
        .expect("user1");
    let now = fvoci_server::auth::now_millis();
    th.app
        .store()
        .execute_unchecked(&format!(
            "INSERT INTO mail_outbox (id, kind, lane, recipient, user_id, payload, created_at, \
             not_before, attempts, last_error) VALUES ('{}', 'password_reset', 0, '{}', '{}', \
             '{{\"language\":\"en\"}}', {now}, {later}, 1, 'deferred')",
            new_id(),
            user.email,
            user.id,
            now = time_sql(now),
            later = time_sql(now + 3_600_000),
        ))
        .await
        .expect("the second, waiting as a deferred attempt leaves it");
    th.anonymous()
        .post(
            "/password-reset/complete",
            &json!({"token": link, "password": "Reset-pass-1!"}),
        )
        .await
        .check_no_content();
    // Its retry comes.
    th.app
        .store()
        .execute_unchecked("UPDATE mail_outbox SET not_before = created_at WHERE outcome IS NULL")
        .await
        .expect("due");

    let th = th.killed_and_started_again(async |_| {}).await;
    assert_eq!(
        settled(&th, 2).await,
        [
            "password_reset user1@sample.com sent - 1",
            "password_reset user1@sample.com withdrawn deferred 1",
        ]
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(smtp.attempts(), 1, "the second was not sent");
    let links = th
        .app
        .store()
        .texts_unchecked("SELECT count(*)::text FROM password_resets")
        .await
        .expect("read");
    assert_eq!(links, ["0"], "no link was made for it");
    th.teardown().await;
    smtp.stop().await;
}

/// A resend of a confirmation to an address no registration waits for takes the turn of
/// the pace its link would have taken, as a reset does: the next message to anybody
/// waits as long, and tells nothing of the address.
#[tokio::test]
async fn a_resend_for_no_registration_takes_its_turn_of_the_pace() {
    let smtp = FakeSmtp::start_on(0).await;
    let mut settings = smtp.settings();
    settings.mail_per_second = 1;
    let th = Setup::native()
        .smtp(settings)
        .start()
        .await
        .init_basic()
        .await;
    // Past any turn taken before: the next is free.
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    let asked = tokio::time::Instant::now();
    th.anonymous()
        .post(
            "/email-verification/request",
            &json!({"email": "nobody@example.test", "language": "en"}),
        )
        .await
        .check_no_content();
    assert!(th.app.finish_background(Duration::from_secs(10)).await);
    reset(&th, "user1@sample.com").await;
    smtp.received(1).await;
    assert!(
        asked.elapsed() >= Duration::from_millis(950),
        "the reset waited for the resend's turn: {:?}",
        asked.elapsed()
    );
    th.teardown().await;
    smtp.stop().await;
}

/// A message whose outcome was already written in the database while an attempt was
/// mid-flight (such as a password change withdrawing a reset) does not increment
/// `fvoci_mail_outcomes_total` when `finish_mail` writes nothing.
#[tokio::test]
async fn a_message_withdrawn_while_sending_is_not_counted_as_an_outcome() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .metrics_at("127.0.0.1:0")
        .start()
        .await
        .init_basic()
        .await;
    smtp.hold("user1@sample.com");
    smtp.reject_next(1);
    reset(&th, "user1@sample.com").await;
    smtp.attempted(1).await;

    th.client
        .post(
            "/users/me/password",
            &json!({"oldPassword": PASSWORD, "newPassword": "Changed-pass-1!"}),
        )
        .await
        .check_no_content();
    assert_eq!(
        settled(&th, 1).await,
        ["password_reset user1@sample.com withdrawn - 1"]
    );
    smtp.release();
    assert!(th.app.finish_background(Duration::from_secs(10)).await);

    let body = scrape(&th).await;
    for outcome in ["refused", "withdrawn", "sent", "given_up"] {
        assert_eq!(
            sample(
                &body,
                "fvoci_mail_outcomes_total",
                &[("kind", "password_reset"), ("outcome", outcome)]
            ),
            Some(0.0),
            "outcome {outcome} must not be counted when finish_mail wrote nothing: {body}"
        );
    }
    th.teardown().await;
    smtp.stop().await;
}

/// A recovery message that hits its 15-minute deadline while waiting for an open pace
/// preserves its prior `last_error` instead of overwriting it with `way_closed`.
#[tokio::test]
async fn a_recovery_message_timing_out_on_an_open_pace_preserves_last_error() {
    let smtp = FakeSmtp::start_on(0).await;
    let mut settings = smtp.settings();
    settings.mail_per_second = 1;
    let th = Setup::native()
        .smtp(settings)
        .start()
        .await
        .init_basic()
        .await;
    // Consume the pace turn so the next turn is ~1s away while the way stays open.
    reset(&th, "user2@sample.com").await;
    smtp.received(1).await;

    let user1 = th
        .app
        .store()
        .get_user_by_username("user1")
        .await
        .expect("user1");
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
            user1.email,
            user1.id,
            created = time_sql(created),
            due = time_sql(due),
        ))
        .await
        .expect("seeded near-deadline recovery retry");

    // Wake the drain; user1's older row is claimed first and hits its deadline in `pace.turn`.
    reset(&th, "user2@sample.com").await;
    let rows = settled(&th, 3).await;
    assert!(
        rows.iter()
            .any(|row| row == "password_reset user1@sample.com given_up deferred 2"),
        "open pace timeout must preserve last_error 'deferred': {rows:?}"
    );
    assert_eq!(
        smtp.received(2).await.len(),
        2,
        "the way stayed open and delivered user2's second reset"
    );
    th.teardown().await;
    smtp.stop().await;
}

/// Verification resends keep pace parity with unknown addresses through the hourly
/// limit: the 3rd resend for a freshly registered address still takes a pace turn, and
/// the 4th resend takes no turn for either a registered or an unknown address.
#[tokio::test]
async fn resend_keeps_pace_parity_through_the_third_resend_at_the_hours_limit() {
    let smtp = FakeSmtp::start_on(0).await;
    let mut settings = smtp.settings();
    settings.mail_per_second = 1;
    let mut th = Setup::native()
        .configure(|config| {
            fvoci_server::config::ORG_CREATION_OPEN.clone_into(&mut config.org_creation);
        })
        .start()
        .await
        .init_basic()
        .await;
    th.config.smtp = settings;
    th.config.mail.email_verification = true;
    th.config.secret_key = Some(secret_key());
    let th = th.killed_and_started_again(async |_| {}).await;
    th.anonymous()
        .post("/register", &registration("fresh", "en"))
        .await
        .check_status(reqwest::StatusCode::ACCEPTED);
    smtp.received(1).await;
    assert!(th.app.finish_background(Duration::from_secs(10)).await);

    let resend = async |email: &str| {
        th.anonymous()
            .post(
                "/email-verification/request",
                &json!({"email": email, "language": "en"}),
            )
            .await
            .check_no_content();
    };
    for n in 1..=2 {
        resend("fresh@example.test").await;
        smtp.received(1 + n).await;
        assert!(th.app.finish_background(Duration::from_secs(10)).await);
        resend("unknown@example.test").await;
        assert!(th.app.finish_background(Duration::from_secs(10)).await);
    }

    let probe = async |target: &str, probe_account: &str, expected_for_probe: usize| {
        tokio::time::sleep(Duration::from_millis(1_200)).await;
        let asked = tokio::time::Instant::now();
        resend(target).await;
        assert!(th.app.finish_background(Duration::from_secs(10)).await);
        reset(&th, probe_account).await;
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let count = smtp
                    .messages()
                    .await
                    .iter()
                    .filter(|m| m.recipient == probe_account)
                    .count();
                if count >= expected_for_probe {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("probe reset arrives");
        asked.elapsed()
    };

    // 3rd resend: both registered and unknown take a pace turn (~1s).
    let fresh_third = probe("fresh@example.test", "user1@sample.com", 1).await;
    assert!(
        fresh_third >= Duration::from_millis(850),
        "3rd resend for registered address must still take a pace turn: {fresh_third:?}"
    );
    let unknown_third = probe("unknown@example.test", "user2@sample.com", 1).await;
    assert!(
        unknown_third >= Duration::from_millis(850),
        "3rd resend for unknown address must take a pace turn: {unknown_third:?}"
    );

    // 4th resend (over the hourly resend limit): neither takes a pace turn nor mails.
    let fresh_fourth = probe("fresh@example.test", "user1@sample.com", 2).await;
    assert!(
        fresh_fourth < Duration::from_millis(600),
        "4th resend for registered address should not take a pace turn: {fresh_fourth:?}"
    );
    let unknown_fourth = probe("unknown@example.test", "user2@sample.com", 2).await;
    assert!(
        unknown_fourth < Duration::from_millis(600),
        "4th resend for unknown address should not take a pace turn: {unknown_fourth:?}"
    );
    assert_eq!(
        smtp.messages()
            .await
            .iter()
            .filter(|m| m.recipient == "fresh@example.test")
            .count(),
        4,
        "1 initial confirmation plus 3 resends"
    );
    th.teardown().await;
    smtp.stop().await;
}

/// An `email_changed` security alert carrying a revert link is not dropped by the
/// 15-minute `RECOVERY_DEADLINE` cutoff while remaining in the recovery lane.
#[tokio::test]
async fn an_email_changed_notice_older_than_fifteen_minutes_is_still_sent() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .configure(|config| {
            config.secret_key = Some(secret_key());
            config.smtp.mail_reset_per_account_hour = 4;
        })
        .start()
        .await
        .init_basic()
        .await;
    th.client
        .post(
            "/users/me/email-change",
            &json!({"email": "moved@example.test", "password": PASSWORD}),
        )
        .await
        .check_no_content();
    let confirm_mail = smtp.received(1).await.pop().expect("confirm mail");
    let confirm_token = secrets(&confirm_mail).pop().expect("confirm token");

    // Hold all four drain connections so `email_changed` waits unclaimed.
    smtp.hold("user2@sample.com");
    for _ in 0..4 {
        reset(&th, "user2@sample.com").await;
    }
    smtp.attempted(5).await;

    th.anonymous()
        .post("/email-change/confirm", &json!({"token": confirm_token}))
        .await
        .check_no_content();
    // Age the queued `email_changed` row past 15 minutes, then restart the server.
    th.app
        .store()
        .execute_unchecked(
            "UPDATE mail_outbox SET created_at = created_at - interval '20 minutes', \
             not_before = not_before - interval '20 minutes' WHERE kind = 'email_changed'",
        )
        .await
        .expect("aged email_changed row");
    smtp.release();
    let th = th.killed_and_started_again(async |_| {}).await;
    let rows = settled(&th, 6).await;
    assert!(
        rows.iter()
            .any(|row| row.starts_with("email_changed user1@sample.com sent ")),
        "email_changed older than 15m must still be sent: {rows:?}"
    );
    assert!(
        smtp.messages()
            .await
            .iter()
            .any(|m| m.recipient == "user1@sample.com" && m.decoded.contains("/revert-email#")),
        "old address must receive the revert-link alert"
    );
    th.teardown().await;
    smtp.stop().await;
}

/// Outbox retention pruning still runs under the server lock even when outbound mail
/// transport is disabled, purging expired rows and their recipient addresses.
#[tokio::test]
async fn expired_outbox_rows_are_pruned_even_when_mail_is_disabled() {
    let th = Setup::native().start().await.init_basic().await;
    let old = fvoci_server::auth::now_millis() - 8 * 86_400_000;
    th.app
        .store()
        .execute_unchecked(&format!(
            "INSERT INTO mail_outbox (id, kind, lane, recipient, payload, created_at, \
             not_before, attempts, outcome, outcome_at) VALUES ('{}', 'password_reset', 0, \
             'old@example.test', '{{}}', {old}, {old}, 1, 'sent', {old})",
            new_id(),
            old = time_sql(old),
        ))
        .await
        .expect("seeded expired sent row");
    let th = th.killed_and_started_again(async |_| {}).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if outbox(&th).await.is_empty() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "expired row must be pruned even with mail disabled: {:?}",
            outbox(&th).await
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    th.teardown().await;
}

/// Outbound mail requires `FVOCI_SECRET_KEY` at startup so sealed outbox payloads
/// survive restarts; starting without it fails naming `FVOCI_SECRET_KEY`.
#[tokio::test]
async fn a_server_with_mail_enabled_refuses_to_start_without_secret_key() {
    let smtp = FakeSmtp::start_on(0).await;
    let Err(error) = Setup::native()
        .smtp(smtp.settings())
        .configure(|config| config.secret_key = None)
        .try_start()
        .await
    else {
        panic!("enabled mail without FVOCI_SECRET_KEY must fail startup");
    };
    assert!(
        error.to_string().contains("FVOCI_SECRET_KEY"),
        "expected FVOCI_SECRET_KEY in startup error: {error}"
    );
    smtp.stop().await;
}
