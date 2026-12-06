//! The outbox of outgoing mail as the server drains it: each claim takes a message no
//! other claim holds, and only under the proof of the server's lock; a lease keeps it
//! from every other claim until it is let go of, an organization sending its share is
//! passed over, an outcome is written once, and the retention removes the addresses of
//! the messages that ended. What other writes do to it is in `mail_outbox_causes`.

use std::collections::{BTreeMap, HashSet};

use fvoci_model::{MailError, MailKind, MailLane, MailOutcome, new_id};
use fvoci_store::{
    ClaimedMail, MailAttempt, MailClaim, MailPayload, NewMail, ServerFence, ServerLock, Store,
};

use crate::common::{self, TestStore};
use crate::lock_gate::Gate;

pub(crate) const NOW: i64 = 1_780_272_000_000;
const HOUR: i64 = 3_600_000;
const ALL: [MailLane; 3] = [MailLane::Recovery, MailLane::Invitations, MailLane::Notices];

/// Queues a message of `kind` to `recipient` at `now`, of `org_id` if given, through
/// that organization's handle as the server queues it; its id.
pub(crate) async fn queue(
    store: &Store,
    kind: MailKind,
    recipient: &str,
    org_id: Option<&str>,
    now: i64,
) -> String {
    let id = new_id();
    let payload = MailPayload::new("{}".to_owned());
    let handle = match org_id {
        Some(org_id) => store.for_org(org_id).expect("an identifier"),
        None => store.clone(),
    };
    handle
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
pub(crate) async fn server_lock(store: &Store) -> (ServerLock, ServerFence) {
    let lock = store
        .try_lock_server("a test")
        .await
        .expect("asked for")
        .expect("nobody holds it");
    let fence = lock.fence();
    (lock, fence)
}

/// Claims the message `id` at `now` under `fence` as a drain does, passing over every
/// other; none once it has an outcome: what a drain holds as it writes the message.
pub(crate) async fn claim_of_under(
    test: &TestStore,
    fence: &ServerFence,
    id: &str,
    now: i64,
) -> Option<ClaimedMail> {
    let others = test
        .texts_unchecked(&format!(
            "SELECT id::text FROM mail_outbox WHERE id <> '{id}'"
        ))
        .await
        .expect("the outbox is read");
    let passing = MailClaim {
        passing: &others,
        ..claim_at(now)
    };
    test.claim_mail(fence, &passing)
        .await
        .expect("the claim runs")
}

/// Claims the message `id` at `now` as a drain does, passing over every other, under
/// a lock taken for the claim and let go of after; none once it has an outcome.
pub(crate) async fn claim_of(test: &TestStore, id: &str, now: i64) -> Option<ClaimedMail> {
    let (lock, fence) = server_lock(test).await;
    let claimed = claim_of_under(test, &fence, id, now).await;
    lock.release().await;
    claimed
}

/// The outbox as `recipient outcome attempts`, oldest first.
pub(crate) async fn outbox(test: &TestStore) -> Vec<String> {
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
    let claimers: Vec<_> = (0..8)
        .map(|_| {
            let store: Store = (*test).clone();
            tokio::spawn(async move {
                let mut taken = Vec::new();
                while let Some(mail) = claim(&store, &fence, NOW + HOUR).await {
                    taken.push(mail.id);
                }
                taken
            })
        })
        .collect();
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
    assert_eq!(
        test.next_mail_due(&ALL, &[]).await.expect("read"),
        Some(NOW + HOUR),
        "due again once its lease runs out"
    );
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
            MailAttempt::GivenBack,
            None,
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
        test.next_mail_due(&ALL, &[]).await.expect("read"),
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
/// the lock since. A claimed message is the claim's while the lease is its own: once
/// the next server let go of it and claimed it again, the first claim's try again and
/// its end write nothing, nor does a try again written twice; only that it was sent is
/// written by any claim, and the claim that holds it then has it no more.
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
            .retry_mail(&first, NOW + 2, None, MailAttempt::GivenBack, None)
            .await
            .expect("ran"),
        "the next claim's lease stays"
    );
    assert!(
        !test
            .finish_mail(&first, MailOutcome::Refused, None, NOW + 2)
            .await
            .expect("ran"),
        "a claim let go of ends nothing"
    );
    let updated_payload = MailPayload::new(r#"{"saved":true}"#.to_owned());
    assert!(
        !test
            .retry_mail(
                &first,
                NOW + 2,
                None,
                MailAttempt::GivenBack,
                Some(&updated_payload)
            )
            .await
            .expect("ran"),
        "a stale claim cannot overwrite the payload"
    );
    assert!(
        test.retry_mail(
            &second,
            NOW + 2,
            None,
            MailAttempt::GivenBack,
            Some(&updated_payload)
        )
        .await
        .expect("given back")
    );
    assert!(
        !test
            .retry_mail(&second, NOW + 2, None, MailAttempt::GivenBack, None)
            .await
            .expect("ran"),
        "given back once"
    );
    assert_eq!(outbox(&test).await, ["a@example.test waits 1"]);
    let third = claim(&test, &next_fence, NOW + 2).await.expect("due");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(third.payload.as_str()).expect("json"),
        serde_json::json!({"saved": true}),
        "retry_mail persists updated payload when the lease matches"
    );
    assert!(
        test.finish_mail(&first, MailOutcome::Sent, None, NOW + 3)
            .await
            .expect("written"),
        "that it was sent is so whoever holds it"
    );
    assert!(!test.still_claimed(&next_fence, &third).await.expect("read"));
    assert_eq!(outbox(&test).await, ["a@example.test sent 2"]);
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
        test.finish_mail(
            &claimed,
            MailOutcome::Refused,
            Some(MailError::Refused),
            NOW + 1
        )
        .await
        .expect("written")
    );
    assert!(
        !test
            .finish_mail(&claimed, MailOutcome::Sent, None, NOW + 2)
            .await
            .expect("ran")
    );
    assert!(
        !test
            .retry_mail(&claimed, NOW + 3, None, MailAttempt::Counted, None)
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
    let claimed = claim(&test, &fence, NOW).await.expect("due");
    assert_eq!(claimed.id, ended);
    test.finish_mail(&claimed, MailOutcome::Sent, None, NOW)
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
        "UPDATE mail_outbox SET leased_until = created_at + interval '30 days', \
         leased_by = '{}' WHERE id = '{sending}'",
        new_id()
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
        .prune_mail_outbox(&fence, NOW + HOUR, NOW + 3 * HOUR)
        .await
        .expect("pruned");
    assert_eq!(pruned.removed, 1);
    assert_eq!(
        pruned.given_up,
        BTreeMap::from([(MailKind::EmailVerification, 1)])
    );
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
        "UPDATE mail_outbox SET leased_until = created_at + interval '1 hour', \
         leased_by = '{}' WHERE id = '{left}'",
        new_id()
    ))
    .await
    .expect("left leased");
    let (_lock, fence) = server_lock(&test).await;
    let pruned = test
        .prune_mail_outbox(&fence, NOW + 2 * HOUR, NOW + 3 * HOUR)
        .await
        .expect("pruned");
    assert_eq!(
        pruned.given_up,
        BTreeMap::from([(MailKind::PasswordReset, 1)])
    );
    assert_eq!(outbox(&test).await, ["left@example.test given_up 0"]);
    test.teardown().await;
}

/// `next_mail_due` considers only the requested lanes and skips messages currently
/// in flight (`passing`), even if a skipped row has an expired lease.
#[tokio::test]
async fn next_mail_due_filters_by_lanes_and_passing() {
    let test = common::setup().await;
    let org = test.org_id.clone();
    let inv = queue(
        &test,
        MailKind::Invitation,
        "inv@example.test",
        Some(&org),
        NOW,
    )
    .await;
    let reset = queue(&test, MailKind::PasswordReset, "r@example.test", None, NOW).await;
    let (_lock, fence) = server_lock(&test).await;
    let claimed = claim(&test, &fence, NOW).await.expect("recovery claimed");
    assert_eq!(claimed.id, reset);
    assert!(
        test.retry_mail(
            &claimed,
            NOW + 1_000,
            Some(MailError::Deferred),
            MailAttempt::Counted,
            None,
        )
        .await
        .expect("retried")
    );
    assert_eq!(
        test.next_mail_due(&ALL, &[]).await.expect("all lanes"),
        Some(NOW)
    );
    assert_eq!(
        test.next_mail_due(&[MailLane::Recovery], &[])
            .await
            .expect("recovery lane only"),
        Some(NOW + 1_000)
    );
    assert_eq!(
        test.next_mail_due(&ALL, &[inv])
            .await
            .expect("passing invitation excluded"),
        Some(NOW + 1_000)
    );
    assert_eq!(test.next_mail_due(&[], &[]).await.expect("no lanes"), None);
    test.teardown().await;
}

/// `prune_mail_outbox` checks `ServerFence`, skips locked stale rows, and batches
/// `GivenUp` updates in chunks of 1,000.
#[tokio::test]
async fn prune_mail_outbox_honors_fence_skips_locked_rows_and_batches_stale_give_ups() {
    let test = common::setup().await;
    let (stale_lock, stale_fence) = server_lock(&test).await;
    let locked_id = queue(
        &test,
        MailKind::PasswordReset,
        "locked@example.test",
        None,
        NOW,
    )
    .await;
    let free_id = queue(&test, MailKind::EmailChange, "free@example.test", None, NOW).await;
    stale_lock.release().await;
    let (_lock, fence) = server_lock(&test).await;

    // A stale fence deletes and gives up nothing.
    let stale = test
        .prune_mail_outbox(&stale_fence, NOW + HOUR, NOW + 2 * HOUR)
        .await
        .expect("stale prune ran");
    assert_eq!(stale.removed, 0);
    assert_eq!(stale.given_up, BTreeMap::new());

    // Holding a row lock on `locked_id` lets `SKIP LOCKED` give up `free_id` without waiting.
    let gate = Gate::holding(
        &test,
        &format!("SELECT id FROM mail_outbox WHERE id = '{locked_id}' FOR UPDATE"),
    )
    .await;
    let pruned = test
        .prune_mail_outbox(&fence, NOW + HOUR, NOW + 2 * HOUR)
        .await
        .expect("skipped locked row");
    assert_eq!(
        pruned.given_up,
        BTreeMap::from([(MailKind::EmailChange, 1)])
    );
    gate.commit().await;
    let pruned = test
        .prune_mail_outbox(&fence, NOW + HOUR, NOW + 2 * HOUR)
        .await
        .expect("now unlocked");
    assert_eq!(
        pruned.given_up,
        BTreeMap::from([(MailKind::PasswordReset, 1)])
    );
    assert_ne!(locked_id, free_id);

    // Seed 1,005 stale waiting rows and verify `prune_mail_outbox_batch` caps at 1,000.
    let ts = fvoci_store::testing::time_sql(NOW);
    let values: Vec<String> = (1..=1005)
        .map(|g| {
            format!(
                "('{}', 'password_reset', 0, 'b{g}@example.test', '{{}}'::jsonb, {ts}, {ts})",
                new_id()
            )
        })
        .collect();
    test.execute_unchecked(&format!(
        "INSERT INTO mail_outbox (id, kind, lane, recipient, payload, created_at, not_before) \
         VALUES {}",
        values.join(", ")
    ))
    .await
    .expect("seeded 1005 rows");
    let first = test
        .prune_mail_outbox_batch(&fence, NOW + HOUR, NOW + 2 * HOUR)
        .await
        .expect("first batch");
    assert_eq!(
        first.given_up,
        BTreeMap::from([(MailKind::PasswordReset, 1000)])
    );
    assert!(first.more, "5 rows remain");
    let second = test
        .prune_mail_outbox_batch(&fence, NOW + HOUR, NOW + 2 * HOUR)
        .await
        .expect("second batch");
    assert_eq!(
        second.given_up,
        BTreeMap::from([(MailKind::PasswordReset, 5)])
    );
    assert!(!second.more, "no rows remain");
    test.teardown().await;
}
