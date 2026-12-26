//! The room a page keeps, as claims at the same moment meet it: the time around a slot,
//! asked for by either page, and the most bookings of a day, counted over every page of
//! the host. Each race is of slots that do not overlap, so nothing but the rule under the
//! host's turn keeps the second out.

use fvoci_model::scheduling::booking::{BookingPage, BookingStatus};
use fvoci_store::{HostPage, Store, StoreError, Taken};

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
