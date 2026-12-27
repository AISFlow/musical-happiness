//! The room a page keeps, as claims at the same moment meet it: the time around a slot,
//! asked for by either page, and the most bookings of a day, counted over every page of
//! the host. Each race is of slots that do not overlap, so nothing but the rule under the
//! host's turn keeps the second out.

use std::time::Duration;

use fvoci_model::scheduling::booking::{BookingPage, BookingStatus, SLOT_NOT_OFFERED};
use fvoci_store::{HostPage, Store, StoreError, Taken};
use sqlx::Connection as _;

use super::{
    MONDAY_SEOUL, SLOT, TWO_PM, board, book, claim, count, opened, page as plain_page, token,
};
use crate::common::{self, TestStore};

/// How often each race is run: two claims at once do not always meet.
const ROUNDS: usize = 8;

/// A page of Mondays 14:00-15:00 whose window keeps `before` and `after` minutes and lets
/// a day have `most` bookings.
fn page(
    (board_id, host_id, seed): (&str, &str, char),
    (before, after, most): (u16, u16, Option<u16>),
) -> BookingPage {
    let mut made = plain_page(board_id, host_id, &token(seed));
    let window = &mut made.settings.windows[0];
    window.buffer_before_minutes = before;
    window.buffer_after_minutes = after;
    window.max_bookings_per_day = most;
    made
}

/// How many of `outcomes` are booked; every other was told the slot is taken.
fn booked(outcomes: &[Result<String, StoreError>]) -> usize {
    for outcome in outcomes {
        assert!(
            matches!(outcome, Ok(_) | Err(StoreError::Conflict(Taken::Slot))),
            "booked or taken: {outcomes:?}"
        );
    }
    outcomes.iter().filter(|outcome| outcome.is_ok()).count()
}

/// Cancels every slot booked through `page`, so that a race can be run again.
async fn cancel_all(store: &Store, workspace_id: &str, page: &BookingPage) {
    let of = HostPage {
        workspace_id,
        host_id: &page.host_id,
        page_id: &page.id,
    };
    let slots = store.booked_slots(of).await.expect("read").expect("a page");
    for slot in slots {
        if slot.status == BookingStatus::Booked {
            store
                .cancel_booked_slot(of, &slot.id, MONDAY_SEOUL)
                .await
                .expect("cancelled");
        }
    }
}

/// When the slots that whoever opens the address of `page` is offered start, in slots
/// after 14:00.
async fn offered(test: &TestStore, page: &BookingPage) -> Vec<i64> {
    let (_, read) = test
        .public_booking_page(&page.token, MONDAY_SEOUL)
        .await
        .expect("read")
        .expect("a page");
    let slots = read.slots.iter();
    slots.map(|slot| (slot.start - TWO_PM) / SLOT).collect()
}

#[tokio::test]
async fn of_two_claims_at_once_closer_than_a_page_keeps_free_one_is_booked() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    // Two boards: what each claim holds of its own board keeps the other out of nothing.
    let left = board(&test, &test.workspace_id, &host).await;
    let right = board(&test, &test.workspace_id, &host).await;
    let keeps = test
        .create_booking_page(&page((&left, &host, 'a'), (0, 10, None)))
        .await
        .expect("a page that keeps ten minutes after a slot");
    let plain = test
        .create_booking_page(&page((&right, &host, 'b'), (0, 0, None)))
        .await
        .expect("a page that keeps none");
    let (at_keeps, at_plain) = (opened(&test.org_id, &keeps), opened(&test.org_id, &plain));
    for round in 0..ROUNDS {
        let (ada, bea) = (claim("ada", TWO_PM), claim("bea", TWO_PM + SLOT));
        let (one, other) = tokio::join!(
            book(&test, &at_keeps, &keeps.token, &ada),
            book(&test, &at_plain, &plain.token, &bea),
        );
        assert_eq!(
            booked(&[one, other]),
            1,
            "14:00-14:20 keeps free to 14:30, and 14:20-14:40 is in it (round {round})"
        );
        cancel_all(&test, &test.workspace_id, &keeps).await;
        cancel_all(&test, &test.workspace_id, &plain).await;
    }
    // The other two of the three slots are as far apart as is asked: both are booked.
    let (ada, bea) = (claim("ada", TWO_PM), claim("bea", TWO_PM + 2 * SLOT));
    let (one, other) = tokio::join!(
        book(&test, &at_keeps, &keeps.token, &ada),
        book(&test, &at_plain, &plain.token, &bea),
    );
    assert_eq!(booked(&[one, other]), 2);
    assert_eq!(offered(&test, &keeps).await, Vec::<i64>::new());
    assert_eq!(
        offered(&test, &plain).await,
        Vec::<i64>::new(),
        "the page that asks for nothing honours the booking of the one that does"
    );
    test.teardown().await;
}

#[tokio::test]
async fn of_claims_at_once_for_the_last_room_of_a_day_one_is_booked() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let left = board(&test, &test.workspace_id, &host).await;
    let right = board(&test, &test.workspace_id, &host).await;
    let first = test
        .create_booking_page(&page((&left, &host, 'c'), (0, 0, Some(1))))
        .await
        .expect("a page of one booking a day");
    let second = test
        .create_booking_page(&page((&right, &host, 'd'), (0, 0, Some(1))))
        .await
        .expect("another of the host's");
    let (at_first, at_second) = (opened(&test.org_id, &first), opened(&test.org_id, &second));
    for round in 0..ROUNDS {
        let guests = [
            claim("ada", TWO_PM),
            claim("bea", TWO_PM + SLOT),
            claim("cyd", TWO_PM + 2 * SLOT),
        ];
        let (one, two, three) = tokio::join!(
            book(&test, &at_first, &first.token, &guests[0]),
            book(&test, &at_first, &first.token, &guests[1]),
            book(&test, &at_second, &second.token, &guests[2]),
        );
        assert_eq!(
            booked(&[one, two, three]),
            1,
            "three slots apart from each other, room for one (round {round})"
        );
        assert_eq!(offered(&test, &first).await, Vec::<i64>::new());
        assert_eq!(offered(&test, &second).await, Vec::<i64>::new());
        cancel_all(&test, &test.workspace_id, &first).await;
        cancel_all(&test, &test.workspace_id, &second).await;
        assert_eq!(
            offered(&test, &first).await,
            [0, 1, 2],
            "a cancelled slot gives its room back"
        );
    }
    let held = "SELECT count(*) FROM booking_slots WHERE status = 'booked'";
    assert_eq!(count(&test, held).await, 0);
    test.teardown().await;
}

#[tokio::test]
async fn a_page_stored_before_it_kept_room_opens_and_books_as_it_did() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let board_id = board(&test, &test.workspace_id, &host).await;
    let made = test
        .create_booking_page(&page((&board_id, &host, 'e'), (0, 0, None)))
        .await
        .expect("the page is made");
    let stored = test
        .system()
        .texts_unchecked("SELECT CAST(windows AS TEXT) FROM booking_pages")
        .await
        .expect("read");
    assert_eq!(
        stored,
        [r#"[{"end": "15:00", "start": "14:00", "weekday": 1}]"#],
        "a window that keeps nothing is stored as one was before there was room to keep"
    );
    let at = opened(&test.org_id, &made);
    for (guest, slot) in [("ada", 0), ("bea", 1), ("cyd", 2)] {
        book(&test, &at, &made.token, &claim(guest, TWO_PM + slot * SLOT))
            .await
            .expect("one right after another");
    }
    test.teardown().await;
}

/// A page of `host_id` in slots of `minutes` in the hours `start` to `end` of `weekday` in
/// `time_zone`, whose window keeps `before` and `after` minutes.
fn hours(
    (board_id, host_id, seed): (&str, &str, char),
    (time_zone, weekday, start, end): (&str, u8, &str, &str),
    (minutes, before, after): (u16, u16, u16),
) -> BookingPage {
    let mut made = page((board_id, host_id, seed), (before, after, None));
    time_zone.clone_into(&mut made.settings.time_zone);
    made.settings.slot_minutes = minutes;
    let window = &mut made.settings.windows[0];
    window.weekday = weekday;
    start.clone_into(&mut window.start);
    end.clone_into(&mut window.end);
    made
}

/// Midnight between Monday and Tuesday in Seoul, `minutes` after it.
fn tuesday(minutes: i64) -> i64 {
    MONDAY_SEOUL + (24 * 60 + minutes) * 60_000
}

#[tokio::test]
async fn a_booking_of_the_day_before_or_after_counts_to_the_last_minute_it_reaches() {
    let test = common::setup().await;
    let before = common::user(&test, "before").await;
    let after = common::user(&test, "after").await;
    let boards = [
        board(&test, &test.workspace_id, &before).await,
        board(&test, &test.workspace_id, &after).await,
    ];
    let make = async |page: BookingPage| {
        let made = test.create_booking_page(&page).await.expect("a page");
        (opened(&test.org_id, &made), made)
    };
    let try_at = async |(at, page): &(_, BookingPage), guest: &str, start: i64| {
        booked(&[book(&test, at, &page.token, &claim(guest, start)).await]) == 1
    };
    // The longest slot there is, 20:20 on Monday to 00:20 in Seoul, and slots from 02:00
    // that keep the longest time free before them.
    let at = (boards[0].as_str(), before.as_str());
    let long = hours((at.0, at.1, 'f'), ("UTC", 1, "11:20", "15:20"), (240, 0, 0));
    let early = hours(
        (at.0, at.1, 'g'),
        ("Asia/Seoul", 2, "02:00", "03:00"),
        (20, 120, 0),
    );
    let (long, early) = (make(long).await, make(early).await);
    assert!(try_at(&long, "ada", tuesday(-220)).await);
    assert!(
        !try_at(&early, "bea", tuesday(120)).await,
        "00:20 is in its two hours"
    );
    assert!(
        try_at(&early, "bea", tuesday(140)).await,
        "00:20 is where they start"
    );
    // The last slot of Monday, which keeps two hours after it, and slots from 01:40.
    let at = (boards[1].as_str(), after.as_str());
    let last = hours(
        (at.0, at.1, 'h'),
        ("Asia/Seoul", 1, "23:40", "24:00"),
        (20, 0, 120),
    );
    let night = hours(
        (at.0, at.1, 'i'),
        ("Asia/Seoul", 2, "01:40", "02:20"),
        (20, 0, 0),
    );
    let (last, night) = (make(last).await, make(night).await);
    assert!(try_at(&night, "ada", tuesday(100)).await);
    assert!(
        !try_at(&last, "bea", tuesday(-20)).await,
        "01:40 is in its two hours"
    );
    cancel_all(&test, &test.workspace_id, &night.1).await;
    assert!(try_at(&night, "ada", tuesday(120)).await);
    assert!(
        try_at(&last, "bea", tuesday(-20)).await,
        "02:00 is where they end"
    );
    test.teardown().await;
}

#[tokio::test]
async fn the_last_slot_of_the_days_ahead_is_booked_once_and_none_past_it() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let board_id = board(&test, &test.workspace_id, &host).await;
    // A week ahead of Monday: Sunday is its last day, to midnight.
    let sunday = hours(
        (&board_id, &host, 'k'),
        ("Asia/Seoul", 7, "23:40", "24:00"),
        (20, 0, 0),
    );
    let sunday = test.create_booking_page(&sunday).await.expect("a page");
    let at = opened(&test.org_id, &sunday);
    let last = MONDAY_SEOUL + 7 * 24 * 3_600_000 - SLOT;
    let starts = [(last - TWO_PM) / SLOT];
    assert_eq!(offered(&test, &sunday).await, starts);
    let past = book(&test, &at, &sunday.token, &claim("ada", last + SLOT)).await;
    assert!(
        matches!(past, Err(StoreError::InvalidInput(SLOT_NOT_OFFERED))),
        "{past:?}"
    );
    book(&test, &at, &sunday.token, &claim("ada", last))
        .await
        .expect("the last slot is booked");
    assert_eq!(offered(&test, &sunday).await, [0_i64; 0]);
    let again = book(&test, &at, &sunday.token, &claim("bea", last)).await;
    assert!(
        matches!(again, Err(StoreError::Conflict(Taken::Slot))),
        "{again:?}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_time_the_page_has_no_slot_at_is_refused_without_reading_what_is_booked() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let board_id = board(&test, &test.workspace_id, &host).await;
    let made = test
        .create_booking_page(&page((&board_id, &host, 'j'), (0, 0, None)))
        .await
        .expect("the page is made");
    let at = opened(&test.org_id, &made);
    // Whoever reads a booked slot now waits for this to end.
    let mut holder = common::connect_past_the_store(&test.database_connection()).await;
    let mut lock = holder
        .begin()
        .await
        .expect("a transaction of the test's own");
    sqlx::raw_sql("LOCK TABLE booking_slots IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .expect("the table lock is held");
    let week = 7 * 24 * 3_600_000;
    for (start, why) in [
        (TWO_PM + SLOT / 2, "off a step"),
        (TWO_PM + 3 * SLOT, "after the hours"),
        (TWO_PM + week, "past the days it books ahead"),
        (TWO_PM - week, "past"),
    ] {
        let asked = claim("ada", start);
        let refused = book(&test, &at, &made.token, &asked);
        let refused = tokio::time::timeout(Duration::from_secs(10), refused)
            .await
            .unwrap_or_else(|_| panic!("{why}: it waits to read what is booked"));
        assert!(
            matches!(refused, Err(StoreError::InvalidInput(SLOT_NOT_OFFERED))),
            "{why}: {refused:?}"
        );
    }
    lock.rollback().await.expect("the table lock is let go");
    holder.close().await.expect("the connection closes");
    book(&test, &at, &made.token, &claim("ada", TWO_PM))
        .await
        .expect("a slot of the page is booked");
    test.teardown().await;
}
