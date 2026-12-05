//! The outbox of outgoing mail: a message is queued with its cause or not at all, each
//! claim takes a message no other claim holds, a lease keeps it from every other claim
//! until it is let go of, an organization sending its share is passed over, an outcome
//! is written once, and the retention removes the addresses of the messages that ended.

use std::collections::HashSet;

use fvoci_model::{MailError, MailKind, MailLane, MailOutcome, User, new_id};
use fvoci_store::{Attempt, ClaimedMail, MailClaim, MailPayload, NewMail, Store};

use crate::common::{self, TestStore};
use crate::signups::signup;

const NOW: i64 = 1_780_272_000_000;
const HOUR: i64 = 3_600_000;
const ALL: [MailLane; 3] = [MailLane::Recovery, MailLane::Invitations, MailLane::Notices];

/// Queues a message of `kind` to `recipient` at `now`, of `org_id` if given; its id.
async fn queue(
    store: &Store,
    kind: MailKind,
    recipient: &str,
    org_id: Option<&str>,
    now: i64,
) -> String {
    let id = new_id();
    let payload = MailPayload::new("{}".to_owned());
    store
        .queue_mail(&[NewMail {
            id: &id,
            kind,
            recipient,
            user_id: None,
            org_id,
            payload: &payload,
            now,
        }])
        .await
        .expect("queued");
    id
}

/// A claim at `now` of every lane.
fn claim_at(now: i64) -> MailClaim<'static> {
    MailClaim {
        now,
        lease_until: now + HOUR,
        lanes: &ALL,
        passing_orgs: &[],
        passing: &[],
    }
}

async fn claim(store: &Store, now: i64) -> Option<ClaimedMail> {
    store
        .claim_mail(&claim_at(now))
        .await
        .expect("the claim runs")
}

/// The outbox as `recipient outcome attempts`, oldest first.
async fn outbox(test: &TestStore) -> Vec<String> {
    test.texts_unchecked(
        "SELECT concat_ws(' ', recipient, coalesce(outcome, 'waits'), attempts) \
         FROM mail_outbox ORDER BY created_at, id",
    )
    .await
    .expect("the outbox is read")
}

/// Claims made at once from many connections take every message once, and none twice.
#[tokio::test]
async fn claims_at_once_take_each_message_once() {
    let test = common::setup().await;
    for n in 0..40 {
        queue(
            &test,
            MailKind::PasswordReset,
            &format!("r{n}@example.test"),
            None,
            NOW + n,
        )
        .await;
    }
    let claimers = (0..8).map(|_| {
        let store: Store = (*test).clone();
        tokio::spawn(async move {
            let mut taken = Vec::new();
            while let Some(mail) = claim(&store, NOW + HOUR).await {
                taken.push(mail.id);
            }
            taken
        })
    });
    let mut taken = Vec::new();
    for claimer in claimers {
        taken.extend(claimer.await.expect("a claimer"));
    }
    let once: HashSet<&String> = taken.iter().collect();
    assert_eq!(taken.len(), 40);
    assert_eq!(once.len(), 40, "no message was claimed twice");
    test.teardown().await;
}

/// A leased message is claimed by nobody else until its lease runs out or it is let go
/// of, and every claim counts an attempt; one let go of after an attempt given back is
/// due again when it was told to be.
#[tokio::test]
async fn a_lease_keeps_its_message_until_it_runs_out_or_is_let_go_of() {
    let test = common::setup().await;
    let id = queue(&test, MailKind::PasswordReset, "a@example.test", None, NOW).await;
    let first = claim(&test, NOW).await.expect("due");
    assert_eq!((first.id.as_str(), first.attempts), (id.as_str(), 1));
    assert_eq!(claim(&test, NOW + 1).await, None, "leased");
    let late = claim(&test, NOW + HOUR).await.expect("its lease ran out");
    assert_eq!(late.attempts, 2);
    assert_eq!(test.release_mail_leases().await.expect("let go of"), 1);
    assert_eq!(
        claim(&test, NOW + HOUR).await.map(|mail| mail.attempts),
        Some(3)
    );
    assert!(
        test.retry_mail(
            &id,
            NOW + 2 * HOUR,
            Some(MailError::WayClosed),
            Attempt::GivenBack
        )
        .await
        .expect("let go of")
    );
    assert_eq!(claim(&test, NOW + 2 * HOUR - 1).await, None, "not due yet");
    assert_eq!(
        test.next_mail_due().await.expect("read"),
        Some(NOW + 2 * HOUR)
    );
    let again = claim(&test, NOW + 2 * HOUR).await.expect("due again");
    assert_eq!(again.attempts, 3, "the attempt given back is not counted");
    test.teardown().await;
}

/// Recovery goes first whatever was queued before it, and an organization passed over
/// leaves its message to another's, older as its own is.
#[tokio::test]
async fn recovery_goes_first_and_an_organization_passed_over_waits() {
    let test = common::setup().await;
    let (busy, _) = common::organization(&test, "Busy").await;
    let (other, _) = common::organization(&test, "Other").await;
    queue(
        &test,
        MailKind::Invitation,
        "busy@example.test",
        Some(&busy),
        NOW,
    )
    .await;
    queue(
        &test,
        MailKind::Invitation,
        "other@example.test",
        Some(&other),
        NOW + 1,
    )
    .await;
    queue(
        &test,
        MailKind::PasswordReset,
        "reset@example.test",
        None,
        NOW + 2,
    )
    .await;
    let first = claim(&test, NOW + 10).await.expect("due");
    assert_eq!(first.recipient, "reset@example.test");
    let passing = [busy.clone()];
    let fair = MailClaim {
        passing_orgs: &passing,
        ..claim_at(NOW + 10)
    };
    let second = test.claim_mail(&fair).await.expect("claimed").expect("due");
    assert_eq!(second.recipient, "other@example.test");
    assert_eq!(test.claim_mail(&fair).await.expect("claimed"), None);
    let only_recovery = MailClaim {
        lanes: &ALL[..1],
        ..claim_at(NOW + 10)
    };
    assert_eq!(
        test.claim_mail(&only_recovery).await.expect("claimed"),
        None
    );
    let last = claim(&test, NOW + 10).await.expect("due");
    assert_eq!(last.recipient, "busy@example.test");
    test.teardown().await;
}

/// An outcome is written once, and no statement changes it after.
#[tokio::test]
async fn an_outcome_is_written_once() {
    let test = common::setup().await;
    let id = queue(&test, MailKind::PasswordReset, "a@example.test", None, NOW).await;
    claim(&test, NOW).await.expect("due");
    assert!(
        test.finish_mail(&id, MailOutcome::Refused, Some(MailError::Refused), NOW + 1)
            .await
            .expect("written")
    );
    assert!(
        !test
            .finish_mail(&id, MailOutcome::Sent, None, NOW + 2)
            .await
            .expect("ran")
    );
    assert!(
        !test
            .retry_mail(&id, NOW + 3, None, Attempt::Counted)
            .await
            .expect("ran")
    );
    assert!(
        test.execute_unchecked(&format!(
            "UPDATE mail_outbox SET outcome = 'sent' WHERE id = '{id}'"
        ))
        .await
        .is_err(),
        "the outcome is kept"
    );
    assert_eq!(claim(&test, NOW + HOUR).await, None);
    assert_eq!(outbox(&test).await, ["a@example.test refused 1"]);
    test.teardown().await;
}

/// The retention removes a message, with its address, once its outcome is that old, and
/// gives up one that waited as long, unless it is being sent; what is left is kept.
#[tokio::test]
async fn the_retention_removes_the_ended_and_gives_up_the_stale() {
    let test = common::setup().await;
    let ended = queue(
        &test,
        MailKind::PasswordReset,
        "ended@example.test",
        None,
        NOW,
    )
    .await;
    claim(&test, NOW).await.expect("due");
    test.finish_mail(&ended, MailOutcome::Sent, None, NOW)
        .await
        .expect("written");
    queue(
        &test,
        MailKind::EmailVerification,
        "stale@example.test",
        None,
        NOW,
    )
    .await;
    let sending = queue(
        &test,
        MailKind::EmailChange,
        "sending@example.test",
        None,
        NOW,
    )
    .await;
    test.execute_unchecked(&format!(
        "UPDATE mail_outbox SET leased_until = created_at + interval '30 days' \
         WHERE id = '{sending}'"
    ))
    .await
    .expect("being sent");
    queue(
        &test,
        MailKind::PasswordReset,
        "fresh@example.test",
        None,
        NOW + 2 * HOUR,
    )
    .await;
    let pruned = test
        .prune_mail_outbox(NOW + HOUR, NOW + 3 * HOUR)
        .await
        .expect("pruned");
    assert_eq!(pruned.removed, 1);
    assert_eq!(pruned.given_up, [MailKind::EmailVerification]);
    assert_eq!(
        outbox(&test).await,
        [
            "stale@example.test given_up 0",
            "sending@example.test waits 0",
            "fresh@example.test waits 0",
        ]
    );
    let addresses = test
        .texts_unchecked("SELECT recipient FROM mail_outbox WHERE recipient = 'ended@example.test'")
        .await
        .expect("read");
    assert!(addresses.is_empty(), "the address went with its message");
    test.teardown().await;
}

/// A message that cannot be queued takes its cause with it: the registration it was to
/// confirm is not made.
#[tokio::test]
async fn a_message_not_queued_takes_its_cause_with_it() {
    let test = common::setup().await;
    let mut pending = signup("pia", "pia@example.test", NOW);
    let payload = MailPayload::new("{}".to_owned());
    let mail = NewMail {
        id: &new_id(),
        kind: MailKind::EmailVerification,
        recipient: "not an address",
        user_id: None,
        org_id: None,
        payload: &payload,
        now: NOW,
    };
    test.create_signup(&mut pending, None, NOW, None, Some(mail))
        .await
        .expect_err("the message is refused");
    assert_eq!(
        test.live_signup(fvoci_store::SignupLookup::Email("pia@example.test"), NOW)
            .await
            .expect("read"),
        None,
        "the registration went with its message"
    );
    assert_eq!(outbox(&test).await, Vec::<String>::new());
    let id = new_id();
    let mail = NewMail {
        id: &id,
        recipient: "pia@example.test",
        ..mail
    };
    test.create_signup(&mut pending, None, NOW, None, Some(mail))
        .await
        .expect("made with its message");
    assert_eq!(outbox(&test).await, ["pia@example.test waits 0"]);
    test.teardown().await;
}

/// The link of a change of address is queued with the change, or neither is.
#[tokio::test]
async fn a_change_of_address_is_asked_with_its_link_or_not_at_all() {
    let test = common::setup().await;
    let mut ada = User {
        id: new_id(),
        username: "ada".to_owned(),
        email: "ada@example.test".to_owned(),
        password_hash: "hash".to_owned(),
        ..User::default()
    };
    test.create_user(&mut ada).await.expect("an account");
    let payload = MailPayload::new("{}".to_owned());
    let mail = NewMail {
        id: &new_id(),
        kind: MailKind::EmailChange,
        recipient: "not an address",
        user_id: Some(&ada.id),
        org_id: None,
        payload: &payload,
        now: NOW,
    };
    test.ask_email_change(&ada.id, "hash", "new@example.test", NOW, Some(&mail))
        .await
        .expect_err("the message is refused");
    assert_eq!(
        test.email_change_of(&ada.id, NOW).await.expect("read"),
        None,
        "the change went with its message"
    );
    assert_eq!(outbox(&test).await, Vec::<String>::new());
    let id = new_id();
    let mail = NewMail {
        id: &id,
        recipient: "new@example.test",
        ..mail
    };
    assert!(
        test.ask_email_change(&ada.id, "hash", "new@example.test", NOW, Some(&mail))
            .await
            .expect("asked with its message")
    );
    assert_eq!(outbox(&test).await, ["new@example.test waits 0"]);
    test.teardown().await;
}
/// A message left leased by a server whose last writes failed, its lease run out, is
/// given up by the retention as one without a lease is: its lease goes with it.
#[tokio::test]
async fn the_retention_gives_up_a_stale_message_whose_lease_ran_out() {
    let test = common::setup().await;
    let left = queue(
        &test,
        MailKind::PasswordReset,
        "left@example.test",
        None,
        NOW,
    )
    .await;
    test.execute_unchecked(&format!(
        "UPDATE mail_outbox SET leased_until = created_at + interval '1 hour' \
         WHERE id = '{left}'"
    ))
    .await
    .expect("left leased");
    let pruned = test
        .prune_mail_outbox(NOW + 2 * HOUR, NOW + 3 * HOUR)
        .await
        .expect("pruned");
    assert_eq!(pruned.given_up, [MailKind::PasswordReset]);
    assert_eq!(outbox(&test).await, ["left@example.test given_up 0"]);
    test.teardown().await;
}
