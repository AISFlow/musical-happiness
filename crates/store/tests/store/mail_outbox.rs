//! The outbox of outgoing mail: a message is queued with its cause or not at all, each
//! claim takes a message no other claim holds, a lease keeps it from every other claim
//! until it is let go of, an organization sending its share is passed over, an outcome
//! is written once, and the retention removes the addresses of the messages that ended.

use std::collections::HashSet;

use fvoci_model::{MailError, MailKind, MailLane, MailOutcome, User, new_id};
use fvoci_store::{
    Attempt, ClaimedMail, MailClaim, MailPayload, NewMail, ServerFence, ServerLock, Store,
};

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

async fn claim(store: &Store, fence: &ServerFence, now: i64) -> Option<ClaimedMail> {
    store
        .claim_mail(fence, &claim_at(now))
        .await
        .expect("the claim runs")
}

/// The lock of the server of the test's database, taken as a server takes it, and its
/// proof, which a claim asks for.
async fn server_lock(store: &Store) -> (ServerLock, ServerFence) {
    let lock = store
        .try_lock_server("a test")
        .await
        .expect("asked for")
        .expect("nobody holds it");
    let fence = lock.fence();
    (lock, fence)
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
    let (_lock, fence) = server_lock(&test).await;
    let claimers = (0..8).map(|_| {
        let store: Store = (*test).clone();
        tokio::spawn(async move {
            let mut taken = Vec::new();
            while let Some(mail) = claim(&store, &fence, NOW + HOUR).await {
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
    let (_lock, fence) = server_lock(&test).await;
    let first = claim(&test, &fence, NOW).await.expect("due");
    assert_eq!((first.id.as_str(), first.attempts), (id.as_str(), 1));
    assert_eq!(claim(&test, &fence, NOW + 1).await, None, "leased");
    let late = claim(&test, &fence, NOW + HOUR)
        .await
        .expect("its lease ran out");
    assert_eq!(late.attempts, 2);
    assert_eq!(
        test.release_mail_leases(&fence).await.expect("let go of"),
        1
    );
    let third = claim(&test, &fence, NOW + HOUR).await.expect("let go of");
    assert_eq!(third.attempts, 3);
    assert!(
        test.retry_mail(
            &third,
            NOW + 2 * HOUR,
            Some(MailError::WayClosed),
            Attempt::GivenBack
        )
        .await
        .expect("let go of")
    );
    assert_eq!(
        claim(&test, &fence, NOW + 2 * HOUR - 1).await,
        None,
        "not due yet"
    );
    assert_eq!(
        test.next_mail_due().await.expect("read"),
        Some(NOW + 2 * HOUR)
    );
    let again = claim(&test, &fence, NOW + 2 * HOUR)
        .await
        .expect("due again");
    assert_eq!(again.attempts, 3, "the attempt given back is not counted");
    test.teardown().await;
}

/// Only the server claims, and lets go of what others left: under the proof of a lock
/// that is gone, a claim and a letting go take nothing, though the next server took
/// the lock since. A claimed message is the claim's while its lease is the one it
/// took: once the next server let go of it and claimed it again, the first claim's try
/// again writes nothing.
#[tokio::test]
async fn a_claim_needs_its_lock_held_and_its_message_its_lease() {
    let test = common::setup().await;
    queue(&test, MailKind::PasswordReset, "a@example.test", None, NOW).await;
    let (lock, fence) = server_lock(&test).await;
    let first = claim(&test, &fence, NOW).await.expect("due");
    assert!(test.still_claimed(&fence, &first).await.expect("read"));
    lock.release().await;
    let (_next, next_fence) = server_lock(&test).await;
    assert!(
        !test.still_claimed(&fence, &first).await.expect("read"),
        "its lock is gone"
    );
    assert_eq!(test.release_mail_leases(&fence).await.expect("ran"), 0);
    assert_eq!(
        test.release_mail_leases(&next_fence)
            .await
            .expect("let go of"),
        1
    );
    assert_eq!(
        claim(&test, &fence, NOW + 1).await,
        None,
        "its lock is gone"
    );
    let second = claim(&test, &next_fence, NOW + 1).await.expect("due");
    assert_eq!(second.attempts, 2);
    assert!(
        !test.still_claimed(&next_fence, &first).await.expect("read"),
        "it has another lease"
    );
    assert!(
        test.still_claimed(&next_fence, &second)
            .await
            .expect("read")
    );
    assert!(
        !test
            .retry_mail(&first, NOW + 2, None, Attempt::GivenBack)
            .await
            .expect("ran"),
        "the next claim's lease stays"
    );
    assert_eq!(outbox(&test).await, ["a@example.test waits 2"]);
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
    let (_lock, fence) = server_lock(&test).await;
    let first = claim(&test, &fence, NOW + 10).await.expect("due");
    assert_eq!(first.recipient, "reset@example.test");
    let passing = [busy.clone()];
    let fair = MailClaim {
        passing_orgs: &passing,
        ..claim_at(NOW + 10)
    };
    let second = test
        .claim_mail(&fence, &fair)
        .await
        .expect("claimed")
        .expect("due");
    assert_eq!(second.recipient, "other@example.test");
    assert_eq!(test.claim_mail(&fence, &fair).await.expect("claimed"), None);
    let only_recovery = MailClaim {
        lanes: &ALL[..1],
        ..claim_at(NOW + 10)
    };
    assert_eq!(
        test.claim_mail(&fence, &only_recovery)
            .await
            .expect("claimed"),
        None
    );
    let last = claim(&test, &fence, NOW + 10).await.expect("due");
    assert_eq!(last.recipient, "busy@example.test");
    test.teardown().await;
}

/// An outcome is written once, and no statement changes it after.
#[tokio::test]
async fn an_outcome_is_written_once() {
    let test = common::setup().await;
    let id = queue(&test, MailKind::PasswordReset, "a@example.test", None, NOW).await;
    let (_lock, fence) = server_lock(&test).await;
    let claimed = claim(&test, &fence, NOW).await.expect("due");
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
            .retry_mail(&claimed, NOW + 3, None, Attempt::Counted)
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
    assert_eq!(claim(&test, &fence, NOW + HOUR).await, None);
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
    let (_lock, fence) = server_lock(&test).await;
    claim(&test, &fence, NOW).await.expect("due");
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

/// A reset's link is made for its message only while the message waits: the password
/// set withdraws it, in the same transaction, and no link is made for it after.
#[tokio::test]
async fn a_reset_link_is_made_for_its_message_only_while_it_waits() {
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
    let id = new_id();
    test.queue_mail(&[NewMail {
        id: &id,
        kind: MailKind::PasswordReset,
        recipient: &ada.email,
        user_id: Some(&ada.id),
        org_id: None,
        payload: &payload,
        now: NOW,
    }])
    .await
    .expect("queued");
    assert!(
        test.create_mailed_password_reset(&ada.id, &ada.email, "first", NOW, &id)
            .await
            .expect("ran")
    );
    test.consume_password_reset("first", "another hash", NOW + 1)
        .await
        .expect("ran")
        .expect("the password is set");
    assert_eq!(outbox(&test).await, ["ada@example.test withdrawn 0"]);
    assert!(
        !test
            .create_mailed_password_reset(&ada.id, &ada.email, "second", NOW + 2, &id)
            .await
            .expect("ran"),
        "its message was withdrawn"
    );
    let links = test
        .texts_unchecked("SELECT count(*)::text FROM password_resets")
        .await
        .expect("read");
    assert_eq!(links, ["0"], "no link was made for it");
    test.teardown().await;
}
