//! The room a page keeps, as claims at the same moment meet it: the time around a slot,
//! asked for by either page, and the most bookings of a day, counted over every page of
//! the host. Each race is of slots that do not overlap, so nothing but the rule under the
//! host's turn keeps the second out.

use std::time::Duration;

use fvoci_model::scheduling::booking::{BookingPage, BookingStatus, SLOT_NOT_OFFERED};
use fvoci_store::StoreError;
use sqlx::Connection as _;

use super::{MONDAY_SEOUL, Office, SLOT, TWO_PM, book, booked, page as plain_page};
use crate::calls::read;
use crate::common;

/// How often each race is run: two claims at once do not always meet.
const ROUNDS: usize = 8;

/// A page of Mondays 14:00-15:00 whose window keeps `before` and `after` minutes and lets
/// a day have `most` bookings.
fn page(
    (board_id, host_id, seed): (&str, &str, char),
    (before, after, most): (u16, u16, Option<u16>),
) -> BookingPage {
    let mut made = plain_page(board_id, host_id, seed);
    let window = &mut made.settings.windows[0];
    window.buffer_before_minutes = before;
    window.buffer_after_minutes = after;
    window.max_bookings_per_day = most;
    made
}

impl Office {
    /// Cancels every slot booked through `page`, so that a race can be run again.
    async fn cancel_all(&self, page: &BookingPage) {
        for slot in self.slots(page).await {
            if slot.status == BookingStatus::Booked {
                self.cancel(page, &slot).await;
            }
        }
    }

    /// When the slots that whoever opens the address of `page` is offered start, in slots
    /// after 14:00.
    async fn offered(&self, page: &BookingPage) -> Vec<i64> {
        let read = self.public_booking_page(&page.token, MONDAY_SEOUL).await;
        let (_, read) = read.expect("read").expect("a page");
        let slots = read.slots.iter();
        slots.map(|slot| (slot.start - TWO_PM) / SLOT).collect()
    }
}

#[tokio::test]
async fn of_two_claims_at_once_closer_than_a_page_keeps_free_one_is_booked() {
    let (office, _) = Office::start().await;
    // Two boards: what each claim holds of its own board keeps the other out of nothing.
    let (host, left) = office.host("host").await;
    let right = office.board(&host).await;
    let keeps = office.make(page((&left, &host, 'a'), (0, 10, None))).await;
    let plain = office.make(page((&right, &host, 'b'), (0, 0, None))).await;
    for round in 0..ROUNDS {
        let (one, other) = tokio::join!(
            book(&office, &keeps, "ada", TWO_PM),
            book(&office, &plain, "bea", TWO_PM + SLOT),
        );
        assert_eq!(
            booked(&[one, other]),
            1,
            "14:00-14:20 keeps free to 14:30, and 14:20-14:40 is in it (round {round})"
        );
        office.cancel_all(&keeps).await;
        office.cancel_all(&plain).await;
    }
    // The other two of the three slots are as far apart as is asked: both are booked.
    let (one, other) = tokio::join!(
        book(&office, &keeps, "ada", TWO_PM),
        book(&office, &plain, "bea", TWO_PM + 2 * SLOT),
    );
    assert_eq!(booked(&[one, other]), 2);
    // The page that asks for nothing honours the booking of the one that does.
    assert_eq!(office.offered(&keeps).await, [0_i64; 0]);
    assert_eq!(office.offered(&plain).await, [0_i64; 0]);
}

#[tokio::test]
async fn of_claims_at_once_for_the_last_room_of_a_day_one_is_booked() {
    let (office, _) = Office::start().await;
    let (host, left) = office.host("host").await;
    let right = office.board(&host).await;
    let one_a_day = (0, 0, Some(1));
    let first = office.make(page((&left, &host, 'c'), one_a_day)).await;
    let second = office.make(page((&right, &host, 'd'), one_a_day)).await;
    for round in 0..ROUNDS {
        let (one, two, three) = tokio::join!(
            book(&office, &first, "ada", TWO_PM),
            book(&office, &first, "bea", TWO_PM + SLOT),
            book(&office, &second, "cyd", TWO_PM + 2 * SLOT),
        );
        let booked = booked(&[one, two, three]);
        assert_eq!(booked, 1, "three slots, room for one (round {round})");
        for page in [&first, &second] {
            assert_eq!(office.offered(page).await, [0_i64; 0]);
        }
        office.cancel_all(&first).await;
        office.cancel_all(&second).await;
        let offered = office.offered(&first).await;
        assert_eq!(offered, [0, 1, 2], "a cancelled slot gives its room back");
    }
    let held = "booking_slots WHERE status = 'booked'";
    assert_eq!(office.count(held).await, 0);
}

#[tokio::test]
async fn a_page_stored_before_it_kept_room_opens_and_books_as_it_did() {
    let (office, _) = Office::start().await;
    let (host, board) = office.host("host").await;
    let page = office.make(page((&board, &host, 'e'), (0, 0, None))).await;
    let stored = "SELECT windows::text FROM booking_pages";
    assert_eq!(
        read(&office.system(), stored).await,
        [r#"[{"end": "15:00", "start": "14:00", "weekday": 1}]"#],
        "a window that keeps nothing is stored as one was before there was room to keep"
    );
    for (guest, slot) in [("ada", 0), ("bea", 1), ("cyd", 2)] {
        let booked = book(&office, &page, guest, TWO_PM + slot * SLOT).await;
        booked.expect("one right after another");
    }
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
    let (office, _) = Office::start().await;
    let books = async |page: &BookingPage, guest: &str, start: i64| {
        booked(&[book(&office, page, guest, start).await]) == 1
    };
    // The longest slot there is, 20:20 on Monday to 00:20 in Seoul, and slots from 02:00
    // that keep the longest time free before them.
    let (host, board) = office.host("before").await;
    let evening = ("UTC", 1, "11:20", "15:20");
    let long = hours((&board, &host, 'f'), evening, (240, 0, 0));
    let from_two = ("Asia/Seoul", 2, "02:00", "03:00");
    let early = hours((&board, &host, 'g'), from_two, (20, 120, 0));
    let (long, early) = (office.make(long).await, office.make(early).await);
    assert!(books(&long, "ada", tuesday(-220)).await);
    let is_booked = books(&early, "bea", tuesday(120)).await;
    assert!(!is_booked, "00:20 is in its two hours");
    let is_booked = books(&early, "bea", tuesday(140)).await;
    assert!(is_booked, "00:20 is where they start");
    // The last slot of Monday, which keeps two hours after it, and slots from 01:40.
    let (host, board) = office.host("after").await;
    let to_midnight = ("Asia/Seoul", 1, "23:40", "24:00");
    let last = hours((&board, &host, 'h'), to_midnight, (20, 0, 120));
    let small_hours = ("Asia/Seoul", 2, "01:40", "02:20");
    let night = hours((&board, &host, 'i'), small_hours, (20, 0, 0));
    let (last, night) = (office.make(last).await, office.make(night).await);
    assert!(books(&night, "ada", tuesday(100)).await);
    let is_booked = books(&last, "bea", tuesday(-20)).await;
    assert!(!is_booked, "01:40 is in its two hours");
    office.cancel_all(&night).await;
    assert!(books(&night, "ada", tuesday(120)).await);
    let is_booked = books(&last, "bea", tuesday(-20)).await;
    assert!(is_booked, "02:00 is where they end");
}

/// Whether the claim was refused as of a time the page has no slot at.
fn is_not_offered(answer: &Result<String, StoreError>) -> bool {
    matches!(answer, Err(StoreError::InvalidInput(SLOT_NOT_OFFERED)))
}

#[tokio::test]
async fn the_last_slot_of_the_days_ahead_is_booked_once_and_none_past_it() {
    let (office, _) = Office::start().await;
    let (host, board) = office.host("host").await;
    // A week ahead of Monday: Sunday is its last day, to midnight.
    let to_midnight = ("Asia/Seoul", 7, "23:40", "24:00");
    let sunday = hours((&board, &host, 'k'), to_midnight, (20, 0, 0));
    let sunday = office.make(sunday).await;
    let last = MONDAY_SEOUL + 7 * 24 * 3_600_000 - SLOT;
    assert_eq!(office.offered(&sunday).await, [(last - TWO_PM) / SLOT]);
    let past = book(&office, &sunday, "ada", last + SLOT).await;
    assert!(is_not_offered(&past), "{past:?}");
    let ada = book(&office, &sunday, "ada", last).await;
    assert_eq!(booked(&[ada]), 1, "the last slot is booked");
    assert_eq!(office.offered(&sunday).await, [0_i64; 0]);
    let bea = book(&office, &sunday, "bea", last).await;
    assert_eq!(booked(&[bea]), 0, "it is taken");
}

#[tokio::test]
async fn a_time_the_page_has_no_slot_at_is_refused_without_reading_what_is_booked() {
    let (office, _) = Office::start().await;
    let (host, board) = office.host("host").await;
    let page = office.make(page((&board, &host, 'j'), (0, 0, None))).await;
    // Whoever reads a booked slot now waits for this to end.
    let mut holder = common::connect_past_the_store(&office.database_connection()).await;
    let mut lock = holder.begin().await.expect("the test's transaction");
    let held = sqlx::raw_sql("LOCK TABLE booking_slots IN ACCESS EXCLUSIVE MODE");
    let held = held.execute(&mut *lock).await;
    held.expect("the table lock is held");
    let week = 7 * 24 * 3_600_000;
    for (start, why) in [
        (TWO_PM + SLOT / 2, "off a step"),
        (TWO_PM + 3 * SLOT, "after the hours"),
        (TWO_PM + week, "past the days it books ahead"),
        (TWO_PM - week, "past"),
    ] {
        let refused = book(&office, &page, "ada", start);
        let refused = tokio::time::timeout(Duration::from_secs(10), refused)
            .await
            .unwrap_or_else(|_| panic!("{why}: it waits to read what is booked"));
        assert!(is_not_offered(&refused), "{why}: {refused:?}");
    }
    lock.rollback().await.expect("the table lock is let go");
    holder.close().await.expect("the connection closes");
    let booked = book(&office, &page, "ada", TWO_PM).await;
    booked.expect("a slot of the page is booked");
}
