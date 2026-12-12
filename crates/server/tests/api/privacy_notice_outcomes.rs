//! What became of each yearly privacy notice (PIPA Article 20-2), as its claim keeps it:
//! one the mail server took or refused for good is sent no more that year, one given up
//! is claimed again by a sweep a day after its claim, and one a killed server left is
//! sent by the next server, once. And what
//! the notice says of who the account's data came from: the organization of the link
//! mailed to the address, as it was named then.

use std::time::Duration;

use fvoci_server::auth::now_millis;
use fvoci_server::config::Configuration;
use serde_json::{Value, json};

use crate::common::{ORG_NAME, PASSWORD, ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::fake_smtp::FakeSmtp;
use crate::invitation_mail::invite_tokens;

const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;

/// The notice says no personal data was given to a third party.
fn no_provision(config: &mut Configuration) {
    config.legal.privacy_notice_provision = Some("none".to_owned());
}

/// Makes `user1` a year and a month old, and so the one account owed the notice.
async fn age_the_first(th: &TestServer) {
    th.app
        .store()
        .execute_unchecked(
            "UPDATE users SET created_at = created_at - INTERVAL '400 days' \
             WHERE username = 'user1'",
        )
        .await
        .expect("the account is made older");
}

/// The calendar year (UTC) of `millis`.
fn year(millis: i64) -> i16 {
    jiff::tz::TimeZone::UTC
        .to_datetime(jiff::Timestamp::from_millisecond(millis).expect("a time"))
        .year()
}

/// When the sweeps of a test run: now, or three days before near the end of a year, so
/// that the sweep two days later is of the same year.
fn sweep_time() -> i64 {
    let now = now_millis();
    if year(now) == year(now + 2 * DAY) {
        now
    } else {
        now - 3 * DAY
    }
}

/// Two sweeps of one year a day apart, the later now or before: what they queue is due.
fn a_day_apart() -> (i64, i64) {
    let now = now_millis();
    let later = if year(now - DAY) == year(now) {
        now
    } else {
        now - 2 * DAY
    };
    (later - DAY, later)
}

/// The claims of the notices, as `user|outcome`, in order: `delivered`, `refused`, or
/// `waiting` for one without an outcome.
async fn outcomes(th: &TestServer) -> Vec<String> {
    th.app
        .store()
        .texts_unchecked(
            "SELECT u.username || '|' || CASE WHEN l.delivered_at IS NOT NULL THEN 'delivered' \
             WHEN l.refused_at IS NOT NULL THEN 'refused' ELSE 'waiting' END \
             FROM user_privacy_notice_log AS l JOIN users AS u ON u.id = l.user_id \
             ORDER BY u.username",
        )
        .await
        .expect("the claims are read")
}

/// A notice the mail server refused for good is written so, and not sent again that
/// year, whatever sweeps follow.
#[tokio::test]
async fn a_refused_notice_is_not_sent_again_that_year() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .configure(no_provision)
        .start()
        .await
        .init_basic()
        .await;
    age_the_first(&th).await;
    smtp.reject_next(1);
    let at = sweep_time();
    let swept = th
        .app
        .send_privacy_notices(at, None)
        .await
        .expect("a sweep");
    assert_eq!(swept.queued, 1, "{swept:?}");
    smtp.attempted(1).await;
    assert!(th.app.finish_background(Duration::from_secs(10)).await);
    assert_eq!(outcomes(&th).await, ["user1|refused"]);

    let later = th
        .app
        .send_privacy_notices(at + 2 * DAY, None)
        .await
        .expect("a sweep");
    assert_eq!(later.queued, 0, "{later:?}");
    assert!(th.app.finish_background(Duration::from_secs(10)).await);
    assert!(smtp.messages().await.is_empty());
    assert_eq!(smtp.attempts(), 1);
    th.teardown().await;
    smtp.stop().await;
}

/// A notice the mail server deferred at every attempt is given up and its claim waits
/// for a sweep a day later, which sends it again, and it is then written as delivered. The
/// deferrals in a row hold the notices back a minute; a recovery message, which they do
/// not hold, taken lets them go again.
#[tokio::test]
async fn a_notice_given_up_is_claimed_again_by_the_next_sweep() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .configure(no_provision)
        .configure(|config| config.smtp.mail_attempts = 3)
        .start()
        .await
        .init_basic()
        .await;
    age_the_first(&th).await;
    smtp.fail_next(3);
    let (first, next) = a_day_apart();
    let swept = th
        .app
        .send_privacy_notices(first, None)
        .await
        .expect("a sweep");
    assert_eq!(swept.queued, 1, "{swept:?}");
    assert_eq!(
        crate::mail_outbox::settled(&th, 1).await,
        ["privacy_notice user1@sample.com given_up deferred 3"]
    );
    assert!(smtp.messages().await.is_empty());
    assert_eq!(outcomes(&th).await, ["user1|waiting"]);
    th.anonymous()
        .post(
            "/password-reset/request",
            &json!({"email": "user2@sample.com"}),
        )
        .await
        .check_no_content();
    smtp.received(1).await;

    let soon = th
        .app
        .send_privacy_notices(next - 1, None)
        .await
        .expect("a sweep");
    assert_eq!(soon.queued, 0, "not within a day of its claim: {soon:?}");
    let next = th
        .app
        .send_privacy_notices(next, None)
        .await
        .expect("a sweep");
    assert_eq!(next.queued, 1, "{next:?}");
    let messages = smtp.received(2).await;
    assert_eq!(messages[1].recipient, "user1@sample.com");
    crate::mail_outbox::settled(&th, 3).await;
    assert_eq!(outcomes(&th).await, ["user1|delivered"]);
    th.teardown().await;
    smtp.stop().await;
}

/// A notice the mail server took whose outcome fails to be written is written again,
/// rather than sent again a day later: a database error that passes leaves no duplicate.
/// The owner of the tables makes the first write of an outcome fail.
#[tokio::test]
async fn an_outcome_that_fails_to_be_written_is_written_again() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .configure(no_provision)
        .start()
        .await
        .init_basic()
        .await;
    age_the_first(&th).await;
    for statement in [
        "CREATE SEQUENCE test_outcome_writes",
        "GRANT SELECT ON SEQUENCE test_outcome_writes TO PUBLIC",
        "CREATE FUNCTION test_outcome_fails_once() RETURNS trigger LANGUAGE plpgsql \
         SECURITY DEFINER AS $$ BEGIN \
         IF nextval('test_outcome_writes') = 1 THEN RAISE EXCEPTION 'the first write fails'; \
         END IF; RETURN NEW; END $$",
        "CREATE TRIGGER test_outcome_fails_once BEFORE UPDATE ON user_privacy_notice_log \
         FOR EACH ROW EXECUTE FUNCTION test_outcome_fails_once()",
    ] {
        th.execute_as_administrator(statement).await;
    }
    let swept = th
        .app
        .send_privacy_notices(sweep_time(), None)
        .await
        .expect("a sweep");
    assert_eq!(swept.queued, 1, "{swept:?}");
    smtp.received(1).await;
    assert!(th.app.finish_background(Duration::from_secs(10)).await);
    assert_eq!(outcomes(&th).await, ["user1|delivered"]);
    let writes = th
        .app
        .store()
        .texts_unchecked("SELECT last_value::text FROM test_outcome_writes")
        .await
        .expect("the writes are counted");
    assert_eq!(
        writes,
        ["2"],
        "the first write failed, and the second was made"
    );
    th.teardown().await;
    smtp.stop().await;
}

/// What a server that was killed left of the notices: the notice it was sending, whose
/// message is in the outbox, is sent by the next server and not claimed again; one whose
/// message ended unsent a day ago is claimed again by the next server's sweep. Each goes
/// once.
#[tokio::test]
async fn a_notice_a_killed_server_left_goes_once_when_the_next_starts() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .configure(|config| config.legal.annual_privacy_notice = true)
        .configure(no_provision)
        .start()
        .await
        .init_basic()
        .await;
    let store = th.app.store();
    store
        .execute_unchecked("UPDATE users SET created_at = created_at - INTERVAL '400 days'")
        .await
        .expect("the accounts are made older");
    for username in ["user1", "user2"] {
        store
            .execute_unchecked(&format!(
                "INSERT INTO user_privacy_notice_log (id, user_id, notice_year, claimed_at) \
                 SELECT '{id}', id, {YEAR_NOW}, CURRENT_TIMESTAMP - INTERVAL '25 hours' \
                 FROM users WHERE username = '{username}'",
                id = fvoci_model::new_id(),
            ))
            .await
            .expect("the claim the killed server wrote");
    }
    store
        .execute_unchecked(&format!(
            "INSERT INTO mail_outbox (id, kind, lane, recipient, user_id, notice_year, payload, \
             created_at, not_before, attempts, leased_until, leased_by) SELECT '{id}', \
             'privacy_notice', 2, email, id, {YEAR_NOW}, '{{}}', now(), now(), 1, \
             now() + INTERVAL '1 hour', '{lease}' FROM users WHERE username = 'user1'",
            id = fvoci_model::new_id(),
            lease = fvoci_model::new_id(),
        ))
        .await
        .expect("the message it was sending");

    let th = th.killed_and_started_again(async |_| {}).await;
    let messages = smtp.received(2).await;
    let mut recipients: Vec<&str> = messages.iter().map(|m| m.recipient.as_str()).collect();
    recipients.sort_unstable();
    assert_eq!(recipients, ["user1@sample.com", "user2@sample.com"]);
    crate::mail_outbox::settled(&th, 2).await;
    assert_eq!(smtp.messages().await.len(), 2, "each goes once");
    assert_eq!(outcomes(&th).await, ["user1|delivered", "user2|delivered"]);
    th.teardown().await;
    smtp.stop().await;
}

/// The calendar year (UTC) now, as SQL.
const YEAR_NOW: &str = "extract(year FROM CURRENT_TIMESTAMP AT TIME ZONE 'UTC')::int";

/// Without word of what was given to third parties the notice is not sent: the
/// operator's command is refused, and the server sends none by itself.
#[tokio::test]
async fn without_a_provision_no_notice_is_sent() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .configure(|config| config.legal.annual_privacy_notice = true)
        .start()
        .await
        .init_basic()
        .await;
    age_the_first(&th).await;
    let th = th.killed_and_started_again(async |_| {}).await;
    let refused = th
        .app
        .send_privacy_notices(sweep_time(), None)
        .await
        .expect_err("refused");
    assert_eq!(refused.status(), 409, "{refused}");
    assert!(
        refused.to_string().contains("privacy_notice_provision"),
        "{refused}"
    );
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    assert_eq!(outcomes(&th).await, Vec::<String>::new());
    assert!(smtp.messages().await.is_empty());
    th.teardown().await;
    smtp.stop().await;
}

/// An account made through the link a mailed guest link made for its address names the
/// organization as it was named then, in its export and in its yearly notice, which
/// also says what was given to third parties; one made through a link for anyone says
/// its person gave the data themselves.
#[tokio::test]
async fn the_link_mailed_to_an_address_names_the_organization_as_it_was() {
    let smtp = FakeSmtp::start_on(0).await;
    let th = Setup::native()
        .smtp(smtp.settings())
        .configure(no_provision)
        .start()
        .await
        .init_basic()
        .await;
    let board = th
        .create_board(ROOT_WORKSPACE_ID, fvoci_model::ContainerVisibility::Open)
        .await;
    let path = format!("/w/{ROOT_WORKSPACE_ID}/invitations");
    let link: fvoci_model::Invitation = th
        .client
        .post(
            &path,
            &json!({"role": "guest", "containerId": board.id, "containerRole": "viewer"}),
        )
        .await
        .created_json();
    th.client
        .post(
            &format!("{path}/mail"),
            &json!({"token": link.token, "recipients": ["guest@sample.com"]}),
        )
        .await
        .check_no_content();
    let mailed = smtp.received(1).await;
    assert!(
        mailed[0]
            .decoded
            .contains(&format!("a person in {ORG_NAME} entered this address")),
        "{}",
        mailed[0].decoded
    );
    let token = invite_tokens(&mailed[0]).remove(0);
    let joining = json!({
        "token": token,
        "account": {"username": "guest", "email": "guest@sample.com", "password": PASSWORD},
    });
    th.anonymous()
        .post("/invitations/accept", &joining)
        .await
        .check_ok();
    th.app
        .store()
        .execute_unchecked("UPDATE organizations SET name = 'Renamed Co'")
        .await
        .expect("the organization is renamed");

    let guest = th.login("guest@sample.com", PASSWORD).await;
    let exported: Value = guest.get("/users/me/personal-data").await.ok_json();
    let sources = &exported["collectionNotice"]["sources"];
    assert_eq!(sources.as_array().map(Vec::len), Some(1), "{sources}");
    assert_eq!(sources[0]["kind"], json!("invitation"));
    assert_eq!(sources[0]["organization"], json!(ORG_NAME));
    let member: Value = th.client2.get("/users/me/personal-data").await.ok_json();
    assert_eq!(
        member["collectionNotice"]["sources"][0]["kind"],
        json!("direct"),
        "{member}"
    );

    th.app
        .store()
        .execute_unchecked("UPDATE users SET created_at = created_at - INTERVAL '400 days'")
        .await
        .expect("the accounts are made older");
    let swept = th
        .app
        .send_privacy_notices(sweep_time(), None)
        .await
        .expect("a sweep");
    assert_eq!(swept.queued, 3, "{swept:?}");
    let messages = smtp.received(4).await;
    let to = |address: &str| {
        messages
            .iter()
            .find(|message| message.recipient == address && message.decoded.contains("20-2"))
            .map(|message| message.decoded.clone())
            .expect("a yearly notice")
    };
    let to_guest = to("guest@sample.com");
    for said in [
        format!("{ORG_NAME} invited you"),
        "we provided your personal data to no third party".to_owned(),
        "제3자에게 제공한 개인정보가 없습니다".to_owned(),
    ] {
        assert!(to_guest.contains(&said), "{said}: {to_guest}");
    }
    assert!(!to_guest.contains("Renamed Co"), "{to_guest}");
    let to_member = to("user2@sample.com");
    assert!(
        to_member.contains("You gave it yourself") && !to_member.contains("invited you"),
        "{to_member}"
    );
    assert!(th.app.finish_background(Duration::from_secs(10)).await);
    th.teardown().await;
    smtp.stop().await;
}
