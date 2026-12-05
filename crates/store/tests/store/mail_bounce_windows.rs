//! The windows of bounces for a while: a suppression takes along only a count whose
//! window is still open, events that take the address's turn out of the order they were
//! received in suppress only for that many bounces within one window's length, and the
//! hourly prune passes over what an event holds rather than wait on it in a cycle.

use std::time::Duration;

use fvoci_model::{MailEventSource, MailSuppression};
use fvoci_store::testing::time_sql;
use fvoci_store::{MailEventKind, NewMailEvent, SoftBouncePolicy, Store};

use crate::common::{self, connect_past_the_store};

const T0: i64 = 1_800_000_000_000;
const DAY: i64 = 86_400_000;
const WEEK: i64 = 7 * DAY;
const POLICY: SoftBouncePolicy = SoftBouncePolicy {
    threshold: 3,
    window_millis: WEEK,
};

/// Takes the event `id` of `kind` for the address `digest`, received at `at`.
async fn take(store: &Store, id: &str, kind: MailEventKind, digest: &str, at: i64) {
    let digests = [digest.to_owned()];
    let event = NewMailEvent {
        source: MailEventSource::Ses,
        event_id: id,
        kind,
        address_digests: &digests,
        occurred_at: at,
        received_at: at,
    };
    store
        .take_mail_event(&event, POLICY)
        .await
        .expect("the event is taken");
}

/// The suppression of `digest`, if the address is on the list.
async fn suppression(store: &Store, digest: &str) -> Option<MailSuppression> {
    let (row, _) = store
        .mail_suppression_lookup(digest, 0)
        .await
        .expect("looked up");
    row
}

/// A bounce for good after the window of a bounce for a while ended counts its own event
/// only, as it would had the prune deleted the window first; within the window it takes
/// the count along.
#[tokio::test]
async fn a_hard_bounce_takes_along_only_a_window_still_open() {
    let test = common::setup().await;
    let (late, soon) = ("1".repeat(64), "2".repeat(64));
    take(&test, "s-1", MailEventKind::SoftBounce, &late, T0).await;
    take(
        &test,
        "h-1",
        MailEventKind::HardBounce,
        &late,
        T0 + WEEK + 1,
    )
    .await;
    let row = suppression(&test, &late).await.expect("on the list");
    assert_eq!((row.event_count, row.first_seen_at), (1, T0 + WEEK + 1));
    take(&test, "s-2", MailEventKind::SoftBounce, &soon, T0).await;
    take(
        &test,
        "h-2",
        MailEventKind::HardBounce,
        &soon,
        T0 + WEEK - 1,
    )
    .await;
    let row = suppression(&test, &soon).await.expect("on the list");
    assert_eq!((row.event_count, row.first_seen_at), (2, T0));
    test.teardown().await;
}

/// Bounces taken in another order than they were received in: one received before a
/// window that started again is not counted in it when the window's latest bounce is a
/// window's length past it, so three bounces in two windows suppress nothing; three
/// within a window's length suppress, and the record keeps the first and the latest.
#[tokio::test]
async fn bounces_out_of_order_suppress_only_within_a_windows_length() {
    let test = common::setup().await;
    let (spread, close) = ("3".repeat(64), "4".repeat(64));
    take(&test, "a-1", MailEventKind::SoftBounce, &spread, T0).await;
    take(&test, "a-2", MailEventKind::SoftBounce, &spread, T0 + WEEK).await;
    take(
        &test,
        "a-3",
        MailEventKind::SoftBounce,
        &spread,
        T0 + WEEK - 1,
    )
    .await;
    take(
        &test,
        "a-4",
        MailEventKind::SoftBounce,
        &spread,
        T0 + 2 * WEEK - 1,
    )
    .await;
    assert!(suppression(&test, &spread).await.is_none(), "two windows");

    take(&test, "b-1", MailEventKind::SoftBounce, &close, T0 + 1).await;
    take(&test, "b-2", MailEventKind::SoftBounce, &close, T0 + 2).await;
    take(&test, "b-3", MailEventKind::SoftBounce, &close, T0).await;
    let row = suppression(&test, &close)
        .await
        .expect("three within a window");
    assert_eq!(
        (row.event_count, row.first_seen_at, row.last_seen_at),
        (3, T0, T0 + 2)
    );
    test.teardown().await;
}

/// A window of bounces of the address of `digest` that began, and ended, long ago.
async fn ended_window(test: &common::TestStore, digest: &str) {
    test.execute_unchecked(&format!(
        "INSERT INTO mail_soft_bounces (address_digest, source, window_started_at, \
         last_bounced_at, bounce_count) VALUES ('{digest}', 'ses', {at}, {at}, 1)",
        at = time_sql(0),
    ))
    .await
    .expect("a window");
}

/// An event holds the window of `a` and is about to change that of `c`, while the prune
/// deletes every ended window, `c` before `a` in the table: the prune passes over `a`,
/// which the next prune takes, and the event goes on.
#[tokio::test]
async fn a_prune_passes_over_the_windows_an_event_holds() {
    let test = common::setup().await;
    let (a, c) = ("a".repeat(64), "c".repeat(64));
    ended_window(&test, &c).await;
    ended_window(&test, &a).await;
    let mut event = connect_past_the_store(&test.database_connection()).await;
    for statement in [
        "BEGIN".to_owned(),
        format!("UPDATE mail_soft_bounces SET bounce_count = 2 WHERE address_digest = '{a}'"),
    ] {
        sqlx::raw_sql(sqlx::AssertSqlSafe(statement))
            .execute(&mut event)
            .await
            .expect("the event's statement");
    }
    let store: fvoci_store::Store = (*test).clone();
    let prune = tokio::spawn(async move { store.prune_mail_events(1, 1).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The event goes on to the other window while the prune runs.
    for statement in [
        format!("UPDATE mail_soft_bounces SET bounce_count = 2 WHERE address_digest = '{c}'"),
        "COMMIT".to_owned(),
    ] {
        sqlx::raw_sql(sqlx::AssertSqlSafe(statement))
            .execute(&mut event)
            .await
            .expect("the event goes on");
    }
    let pruned = tokio::time::timeout(Duration::from_secs(10), prune)
        .await
        .expect("the prune ends")
        .expect("the prune's task")
        .expect("the prune runs");
    assert_eq!(pruned, 1, "the window the event held is passed over");
    assert_eq!(
        test.prune_mail_events(1, 1).await.expect("the prune runs"),
        1
    );
    test.teardown().await;
}
