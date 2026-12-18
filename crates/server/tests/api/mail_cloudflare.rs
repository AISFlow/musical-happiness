//! Mail through Cloudflare Email Service's REST API, faked: recovery and invitation
//! messages leave through the queue under the account's token, and its answers sort
//! the attempts; a message past its last attempt is not sent again, and a retry of a
//! link's older message ends no link mailed after it.

use std::time::Duration;

use fvoci_model::{Invitation, new_id};
use fvoci_server::auth::now_millis;
use fvoci_server::auth::secret::token_digest;
use fvoci_store::SignupLookup;
use fvoci_store::testing::time_sql;
use reqwest::StatusCode;
use serde_json::json;

use crate::common::{ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::email_verification::registration;
use crate::fake_provider::{CLOUDFLARE_TOKEN, FakeProvider, Provider};
use crate::mail_outbox::settled;
use crate::metrics::{sample, scrape_until};

/// The token of the link to `page` in `text`.
fn token_of(text: &str, page: &str) -> String {
    let (_, rest) = text
        .split_once(&format!("{page}#"))
        .unwrap_or_else(|| panic!("a link to {page}: {text}"));
    rest.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect()
}

/// Makes every message that waits due now, as its retry comes, and starts the server
/// again, whose drain finds it so.
async fn retried(th: TestServer) -> TestServer {
    assert!(
        th.app.finish_background(Duration::from_secs(10)).await,
        "in-flight mail attempts finish before retrying"
    );
    th.app
        .store()
        .execute_unchecked("UPDATE mail_outbox SET not_before = created_at WHERE outcome IS NULL")
        .await
        .expect("due");
    th.killed_and_started_again(async |_| {}).await
}

async fn request_reset(th: &TestServer) {
    th.anonymous()
        .post(
            "/password-reset/request",
            &json!({"email":"user1@sample.com"}),
        )
        .await
        .check_no_content();
}

#[tokio::test]
async fn recovery_and_invitation_mail_leave_through_cloudflare() {
    let fake = FakeProvider::start().await;
    let th = Setup::native()
        .mail(fake.settings(Provider::Cloudflare))
        .start()
        .await
        .init_basic()
        .await;
    request_reset(&th).await;
    let reset = fake.taken(1).await.remove(0);
    assert!(reset.signed, "under the account's token");
    assert_eq!(reset.to, "user1@sample.com");
    assert_eq!(
        reset.body["from"],
        json!({"address": "sender@example.test", "name": "FVOCI"})
    );
    assert!(reset.text.contains("/reset-password#"), "{}", reset.text);
    assert!(
        reset.body["html"]
            .as_str()
            .is_some_and(|html| html.contains("lang=\"en\""))
    );

    let path = format!("/w/{ROOT_WORKSPACE_ID}/invitations");
    let link: Invitation = th
        .client
        .post(&path, &json!({"role":"member"}))
        .await
        .created_json();
    let token = link.token.expect("a new link has its token");
    th.client
        .post(
            &format!("{path}/mail"),
            &json!({"token":token,"recipients":["one@example.test","two@example.test"]}),
        )
        .await
        .check_no_content();
    let messages = fake.taken(3).await;
    let mut invited: Vec<&str> = messages[1..]
        .iter()
        .map(|message| message.to.as_str())
        .collect();
    invited.sort_unstable();
    assert_eq!(invited, ["one@example.test", "two@example.test"]);
    for message in &messages[1..] {
        assert!(message.signed);
        assert!(message.text.contains(&format!("/invite/{token}")));
        assert!(
            !message
                .body
                .to_string()
                .contains(if message.to == "one@example.test" {
                    "two@example.test"
                } else {
                    "one@example.test"
                }),
            "one recipient a message"
        );
    }
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    assert_eq!(fake.recorded().await.len(), 3, "nothing more was sent");
    th.teardown().await;
    fake.stop();
}

#[tokio::test]
async fn cloudflares_answers_sort_the_attempts() {
    let fake = FakeProvider::start().await;
    let th = Setup::native()
        .mail(fake.settings(Provider::Cloudflare))
        // Four messages to one account.
        .configure(|config| config.smtp.mail_reset_per_account_hour = 4)
        .metrics_at("127.0.0.1:0")
        .start()
        .await
        .init_basic()
        .await;
    let failed = |body: &str, class: &str| {
        let outcome = match class {
            "permanent" => "refused",
            _ => "given_up",
        };
        sample(
            body,
            "fvoci_mail_outcomes_total",
            &[("kind", "password_reset"), ("outcome", outcome)],
        )
    };

    // Throttled (429, code 10004) and an error of the provider: later, then taken.
    fake.answer_next(&[429, 500]).await;
    request_reset(&th).await;
    let statuses: Vec<u16> = fake.requests(3).await.iter().map(|r| r.status).collect();
    assert_eq!(statuses, [429, 500, 200]);

    // A request it will not take: this message only, once.
    fake.answer_next(&[400]).await;
    request_reset(&th).await;
    let body = scrape_until(&th, |body| failed(body, "permanent") == Some(1.0)).await;
    assert_eq!(failed(&body, "permanent"), Some(1.0), "{body}");
    assert_eq!(fake.recorded().await.len(), 4, "a 400 is not tried again");

    // Throttled for longer than another attempt may wait: given up at once, which only
    // the answer's Retry-After can have said.
    fake.answer_next_after(429, 3600).await;
    request_reset(&th).await;
    let body = scrape_until(&th, |body| failed(body, "temporary") == Some(1.0)).await;
    assert_eq!(failed(&body, "temporary"), Some(1.0), "{body}");
    assert_eq!(
        fake.recorded().await.len(),
        5,
        "not asked again before it said"
    );

    // A token it refuses: the whole way is closed, and no message is failed for it.
    fake.answer_next(&[401]).await;
    request_reset(&th).await;
    let body = scrape_until(&th, |body| {
        sample(body, "fvoci_mail_path_down", &[]) == Some(1.0)
    })
    .await;
    assert_eq!(
        sample(&body, "fvoci_mail_path_down", &[]),
        Some(1.0),
        "{body}"
    );
    assert_eq!(failed(&body, "permanent"), Some(1.0), "{body}");
    assert_eq!(failed(&body, "temporary"), Some(1.0), "{body}");
    assert_eq!(fake.recorded().await.len(), 6);
    th.teardown().await;
    fake.stop();
}

#[tokio::test]
async fn a_server_choosing_cloudflare_without_a_key_does_not_start() {
    let fake = FakeProvider::start().await;
    for key in ["cloudflare_account_id", "cloudflare_api_token"] {
        let (smtp, mut mail) = fake.settings(Provider::Cloudflare);
        match key {
            "cloudflare_account_id" => mail.cloudflare_account_id.clear(),
            _ => mail.cloudflare_api_token.clear(),
        }
        let Err(refusal) = Setup::native().mail((smtp, mail)).try_start().await else {
            panic!("{key}: the server started");
        };
        let refusal = format!("{refusal:#}");
        assert!(refusal.contains(key), "{key}: {refusal}");
        assert!(!refusal.contains(CLOUDFLARE_TOKEN), "{refusal}");
    }
    fake.stop();
}

/// A message left unfinished after its last attempt (its server stopped, or could not
/// write how the attempt ended) is claimed again once its lease runs out, or the
/// server starts again: given up then, not sent again.
#[tokio::test]
async fn a_message_left_after_its_last_attempt_is_not_sent_again() {
    let fake = FakeProvider::start().await;
    let th = Setup::native()
        .mail(fake.settings(Provider::Cloudflare))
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
    let last = th.config.smtp.mail_attempts;
    let now = now_millis();
    th.app
        .store()
        .execute_unchecked(&format!(
            "INSERT INTO mail_outbox (id, kind, lane, recipient, user_id, payload, created_at, \
             not_before, attempts, last_error, leased_until, leased_by) VALUES ('{}', \
             'password_reset', 0, '{}', '{}', '{{\"language\":\"en\"}}', {now}, {now}, {last}, \
             'deferred', {now}, '{}')",
            new_id(),
            user.email,
            user.id,
            new_id(),
            now = time_sql(now),
        ))
        .await
        .expect("left after its last attempt, its lease run out");
    let th = retried(th).await;
    assert_eq!(
        settled(&th, 1).await,
        [format!(
            "password_reset user1@sample.com given_up deferred {}",
            last + 1
        )]
    );
    assert!(th.app.finish_background(Duration::from_secs(5)).await);
    assert!(fake.recorded().await.is_empty(), "not sent again");
    th.teardown().await;
    fake.stop();
}

/// A registration's confirmation deferred, then a newer one asked for and delivered:
/// the older one's retry makes no link (withdrawn), so the newer link still confirms
/// the registration though the way refuses the retry.
#[tokio::test]
async fn a_stale_confirmation_retried_leaves_the_newer_link_standing() {
    let fake = FakeProvider::start().await;
    let th = Setup::native()
        .mail(fake.settings(Provider::Cloudflare))
        .configure(|config| config.mail.email_verification = true)
        .configure(|config| {
            fvoci_server::config::ORG_CREATION_OPEN.clone_into(&mut config.org_creation);
        })
        .start()
        .await;
    fake.answer_next_after(429, 60).await;
    th.anonymous()
        .post("/register", &registration("kim", "en"))
        .await
        .check_status(StatusCode::ACCEPTED);
    fake.requests(1).await;
    th.anonymous()
        .post(
            "/email-verification/request",
            &json!({"email": "kim@example.test", "language": "en"}),
        )
        .await
        .check_no_content();
    let token = token_of(&fake.taken(1).await[0].text, "/verify-email");
    fake.answer_next(&[400]).await;
    let th = retried(th).await;
    assert_eq!(
        settled(&th, 2).await,
        [
            "email_verification kim@example.test withdrawn deferred 2",
            "email_verification kim@example.test sent - 1",
        ]
    );
    let now = now_millis();
    let signup = th
        .app
        .store()
        .live_signup(SignupLookup::Username("kim"), now)
        .await
        .expect("read")
        .expect("the registration waits");
    assert!(
        th.app
            .store()
            .signup_link_stands(&signup.id, &token_digest(&token), now)
            .await
            .expect("read"),
        "the newer link confirms the registration"
    );
    assert_eq!(
        fake.recorded().await.len(),
        2,
        "the older one is not sent again"
    );
    th.teardown().await;
    fake.stop();
}

/// The same of a change of address: its message deferred, the link mailed again and
/// delivered, then the first one's retry refused by the way: the delivered link stands.
#[tokio::test]
async fn a_stale_change_of_address_retried_leaves_the_newer_link_standing() {
    let fake = FakeProvider::start().await;
    let th = Setup::native()
        .mail(fake.settings(Provider::Cloudflare))
        .start()
        .await
        .init_basic()
        .await;
    fake.answer_next_after(429, 60).await;
    th.client
        .post(
            "/users/me/email-change",
            &json!({"email": "moved@example.test", "password": crate::common::PASSWORD}),
        )
        .await
        .check_no_content();
    fake.requests(1).await;
    th.client
        .post("/users/me/email-change/resend", &json!({"language": "en"}))
        .await
        .check_no_content();
    let token = token_of(&fake.taken(1).await[0].text, "/confirm-email");
    fake.answer_next(&[400]).await;
    let th = retried(th).await;
    assert_eq!(
        settled(&th, 2).await,
        [
            "email_change moved@example.test withdrawn deferred 2",
            "email_change moved@example.test sent - 1",
        ]
    );
    let user = th
        .app
        .store()
        .get_user_by_username("user1")
        .await
        .expect("user1");
    assert!(
        th.app
            .store()
            .email_change_link_stands(&user.id, &token_digest(&token), now_millis())
            .await
            .expect("read"),
        "the newer link confirms the change"
    );
    assert_eq!(
        fake.recorded().await.len(),
        2,
        "the older one is not sent again"
    );
    th.teardown().await;
    fake.stop();
}

/// When all non-recovery drain permits are parked on a provider pause with another
/// invitation still due in the outbox, a deferred recovery message still wakes and
/// retries after its ~1s backoff instead of resting for `LONGEST_REST`.
#[tokio::test]
async fn a_deferred_recovery_message_retries_promptly_while_other_lanes_are_full_and_paused() {
    let fake = FakeProvider::start().await;
    let th = Setup::native()
        .mail(fake.settings(Provider::Cloudflare))
        .start()
        .await
        .init_basic()
        .await;
    for _ in 0..3 {
        fake.answer_next_after(429, 300).await;
    }
    let path = format!("/w/{ROOT_WORKSPACE_ID}/invitations");
    let link: Invitation = th
        .client
        .post(&path, &json!({"role": "member"}))
        .await
        .created_json();
    let token = link.token.expect("a new link has its token");
    // First send three invitations that all get 429 Retry-After: 300 so `later_streak`
    // reaches 3 and `invitations_paused_until` is guaranteed set before queueing more.
    th.client
        .post(
            &format!("{path}/mail"),
            &json!({"token": token, "recipients": [
                "inv1@example.test",
                "inv2@example.test",
                "inv3@example.test",
            ]}),
        )
        .await
        .check_no_content();
    fake.requests(3).await;
    assert!(th.app.finish_background(Duration::from_secs(10)).await);

    // Queue four more invitations: three take all `others` permits and park in
    // `pace.turn` while the fourth stays unleased and due in `mail_outbox`.
    th.client
        .post(
            &format!("{path}/mail"),
            &json!({"token": token, "recipients": [
                "inv4@example.test",
                "inv5@example.test",
                "inv6@example.test",
                "inv7@example.test",
            ]}),
        )
        .await
        .check_no_content();
    // Wait until the three `others` permits are leased and parked in `pace.turn` while
    // at least one invitation remains unleased and due in the outbox.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let leased = th
            .app
            .store()
            .texts_unchecked(
                "SELECT count(*)::text FROM mail_outbox \
                 WHERE kind = 'invitation' AND outcome IS NULL AND leased_until IS NOT NULL",
            )
            .await
            .expect("leased");
        let unleased_due = th
            .app
            .store()
            .texts_unchecked(
                "SELECT count(*)::text FROM mail_outbox \
                 WHERE kind = 'invitation' AND outcome IS NULL AND leased_until IS NULL \
                   AND not_before <= now()",
            )
            .await
            .expect("unleased due");
        if leased == ["3"] && unleased_due == ["1"] {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "invitations hold all others permits with one still due: leased={leased:?}, \
             unleased_due={unleased_due:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // One transient deferral (~1s backoff), then accepted.
    fake.answer_next(&[429]).await;
    request_reset(&th).await;
    let delivered = tokio::time::timeout(Duration::from_secs(5), fake.taken(1))
        .await
        .expect("recovery retry wakes within 5s instead of sleeping LONGEST_REST");
    assert_eq!(delivered[0].to, "user1@sample.com");
    th.teardown().await;
    fake.stop();
}

/// On an uncertain provider timeout (`408`), a guest invitation does not revoke the
/// child link it may already have delivered, and its retry reuses that same single
/// child link instead of minting a second one.
#[tokio::test]
async fn a_guest_invitation_uncertain_timeout_keeps_and_reuses_one_child_link() {
    let fake = FakeProvider::start().await;
    let th = Setup::native()
        .mail(fake.settings(Provider::Cloudflare))
        .start()
        .await
        .init_basic()
        .await;
    let board = th
        .create_board(ROOT_WORKSPACE_ID, fvoci_model::ContainerVisibility::Open)
        .await;
    let path = format!("/w/{ROOT_WORKSPACE_ID}/invitations");
    let parent: Invitation = th
        .client
        .post(
            &path,
            &json!({"role": "guest", "containerId": board.id, "containerRole": "viewer"}),
        )
        .await
        .created_json();
    let parent_token = parent.token.expect("guest link token");
    fake.answer_next(&[408]).await;
    th.client
        .post(
            &format!("{path}/mail"),
            &json!({"token": parent_token, "recipients": ["guest@example.test"]}),
        )
        .await
        .check_no_content();
    let requests = fake.requests(2).await;
    assert_eq!(requests[0].status, 408);
    assert_eq!(requests[1].status, 200);
    let extract = |text: &str| {
        text.split("/invite/")
            .nth(1)
            .and_then(|rest| {
                rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
                    .next()
            })
            .expect("invite token")
            .to_owned()
    };
    let first_token = extract(&requests[0].text);
    let second_token = extract(&requests[1].text);
    assert_eq!(
        first_token, second_token,
        "retry after uncertain 408 must reuse the same guest child link"
    );
    assert!(th.app.finish_background(Duration::from_secs(10)).await);
    let links: Vec<Invitation> = th.client.get(&path).await.ok_json();
    let children: Vec<&Invitation> = links
        .iter()
        .filter(|link| link.parent_id.as_deref() == Some(parent.id.as_str()))
        .collect();
    assert_eq!(
        children.len(),
        1,
        "exactly one child link exists for the guest recipient: {children:?}"
    );
    th.anonymous()
        .post(
            "/invitations/accept",
            &json!({
                "token": first_token,
                "account": {
                    "username": "guest1",
                    "email": "guest@example.test",
                    "password": crate::common::PASSWORD,
                }
            }),
        )
        .await
        .check_ok();
    th.teardown().await;
    fake.stop();
}
