//! The room a page keeps: the time free around each slot, whichever of the two bookings
//! asks for it, and the most bookings of a day in the page's time zone.

use serde_json::json;

use super::super::{
    BOOKING_BUFFER_MINUTES_MAX, BOOKING_PER_DAY_MAX, BookedSpan, BookingPageSettings,
    BookingWindow, OpenSlot, SlotOffer, Stretch, offered_slots, offered_within, slot_at,
};
use super::{MINUTE, MONDAY_SEOUL, offers, page};

const HOUR: i64 = 60 * MINUTE;
/// No slot is offered.
const NONE: [i64; 0] = [];

/// A page of Mondays 09:00-12:00 in Seoul in slots of half an hour, whose window keeps
/// `before` and `after` minutes and lets a day have `most` bookings.
fn mornings(before: u16, after: u16, most: Option<u16>) -> BookingPageSettings {
    BookingPageSettings {
        windows: vec![BookingWindow {
            weekday: 1,
            start: "09:00".to_owned(),
            end: "12:00".to_owned(),
            buffer_before_minutes: before,
            buffer_after_minutes: after,
            max_bookings_per_day: most,
        }],
        slot_minutes: 30,
        ..page()
    }
}

/// The slot of `minutes` that starts `at` minutes after midnight of that Monday.
fn slot(at: i64, minutes: i64) -> OpenSlot {
    let start = MONDAY_SEOUL + at * MINUTE;
    OpenSlot {
        start,
        end: start + minutes * MINUTE,
    }
}

/// When the slots of `settings` that `booked` leaves start, as minutes after midnight.
fn offered(settings: &BookingPageSettings, now: i64, booked: &[BookedSpan]) -> Vec<i64> {
    offered_slots(settings, now, booked, 100)
        .into_iter()
        .map(|slot| (slot.start - MONDAY_SEOUL) / MINUTE)
        .collect()
}

#[test]
fn a_window_stored_before_it_kept_room_reads_and_writes_as_it_was() {
    let stored = json!({"weekday": 1, "start": "09:00", "end": "12:00"});
    let read: BookingWindow = serde_json::from_value(stored.clone()).expect("a window");
    assert_eq!(read, mornings(0, 0, None).windows[0]);
    assert_eq!(serde_json::to_value(&read).expect("written"), stored);
    let kept = json!({
        "weekday": 1, "start": "09:00", "end": "12:00",
        "bufferBeforeMinutes": 5, "bufferAfterMinutes": 10, "maxBookingsPerDay": 2,
    });
    let read: BookingWindow = serde_json::from_value(kept.clone()).expect("a window");
    assert_eq!(read, mornings(5, 10, Some(2)).windows[0]);
    assert_eq!(serde_json::to_value(&read).expect("written"), kept);
}

#[test]
fn the_time_a_candidate_keeps_is_free_of_what_is_booked() {
    let plain = mornings(0, 0, None);
    let booked = [BookedSpan::through(&plain, slot(10 * 60, 30))];
    assert_eq!(
        offered(&plain, MONDAY_SEOUL, &booked),
        [540, 570, 630, 660, 690]
    );
    // Fifteen minutes before a slot: the one right after the booking goes.
    assert_eq!(
        offered(&mornings(15, 0, None), MONDAY_SEOUL, &booked),
        [540, 570, 660, 690]
    );
    // Fifteen minutes after a slot: the one right before the booking goes.
    assert_eq!(
        offered(&mornings(0, 15, None), MONDAY_SEOUL, &booked),
        [540, 630, 660, 690]
    );
    // As long as a slot exactly: the next but one is just far enough.
    assert_eq!(
        offered(&mornings(30, 30, None), MONDAY_SEOUL, &booked),
        [540, 660, 690]
    );
}

#[test]
fn the_time_a_booking_keeps_is_free_of_another_page_that_asks_for_none() {
    let plain = mornings(0, 0, None);
    let ten = slot(10 * 60, 30);
    let keeps_after = [BookedSpan::through(&mornings(0, 20, None), ten)];
    assert_eq!(
        offered(&plain, MONDAY_SEOUL, &keeps_after),
        [540, 570, 660, 690]
    );
    let keeps_before = [BookedSpan::through(&mornings(20, 0, None), ten)];
    assert_eq!(
        offered(&plain, MONDAY_SEOUL, &keeps_before),
        [540, 630, 660, 690]
    );
}

#[test]
fn between_two_slots_the_longer_time_is_kept_and_not_both() {
    let both = mornings(30, 30, None);
    let booked = [BookedSpan::through(&both, slot(9 * 60, 30))];
    // 09:30 is right after; 10:00 is half an hour after, not the hour of the two together.
    assert_eq!(offered(&both, MONDAY_SEOUL, &booked), [600, 630, 660, 690]);
}

#[test]
fn a_booking_outside_the_hours_the_page_has_now_keeps_the_longest_of_them() {
    let settings = mornings(0, 45, None);
    let moved_away_from = BookedSpan::through(&settings, slot(8 * 60 + 30, 30));
    assert_eq!(moved_away_from.buffers, settings.windows[0].buffers());
    assert_eq!(
        offered(&settings, MONDAY_SEOUL, &[moved_away_from]),
        [600, 630, 660, 690]
    );
}

#[test]
fn a_day_with_as_many_bookings_as_it_may_have_offers_no_more() {
    let capped = mornings(0, 0, Some(2));
    let first = BookedSpan::through(&capped, slot(9 * 60, 30));
    // Booked through a page of other hours: of the host all the same.
    let second = BookedSpan::through(&capped, slot(20 * 60, 30));
    assert_eq!(offered(&capped, MONDAY_SEOUL, &[first]).len(), 5);
    assert_eq!(offered(&capped, MONDAY_SEOUL, &[first, second]), NONE);
    let ten = slot(10 * 60, 30);
    assert_eq!(
        offers(&capped, ten.start, MONDAY_SEOUL, &[first]),
        Some(SlotOffer::Open(ten))
    );
    assert_eq!(
        offers(&capped, ten.start, MONDAY_SEOUL, &[first, second]),
        Some(SlotOffer::Taken)
    );
    assert_eq!(
        offers(&capped, ten.start + MINUTE, MONDAY_SEOUL, &[first, second]),
        None,
        "no slot of the page, full or not"
    );
    // The next Monday has room.
    let mut two_weeks = capped;
    two_weeks.days_ahead = 14;
    assert_eq!(
        offered_slots(&two_weeks, MONDAY_SEOUL, &[first, second], 100).len(),
        6
    );
}

#[test]
fn of_two_windows_of_a_day_the_least_bookings_count_and_a_free_one_stays_free() {
    let mut settings = mornings(0, 0, Some(1));
    settings.windows.push(BookingWindow {
        weekday: 1,
        start: "14:00".to_owned(),
        end: "15:00".to_owned(),
        max_bookings_per_day: Some(3),
        ..BookingWindow::default()
    });
    settings.windows.push(BookingWindow {
        weekday: 2,
        start: "14:00".to_owned(),
        end: "15:00".to_owned(),
        ..BookingWindow::default()
    });
    let booked = [BookedSpan::through(&settings, slot(9 * 60, 30))];
    assert_eq!(
        offered(&settings, MONDAY_SEOUL, &booked),
        [24 * 60 + 840, 24 * 60 + 870],
        "Tuesday alone"
    );
}

#[test]
fn a_booking_counts_on_the_day_it_starts_on_in_the_pages_time_zone() {
    // 23:30 on Sunday in Seoul is Sunday morning in New York, 00:30 Monday is as well.
    let capped = mornings(0, 0, Some(1));
    let sunday = BookedSpan::through(&capped, slot(-30, 30));
    let monday = BookedSpan::through(&capped, slot(30, 30));
    assert_eq!(offered(&capped, MONDAY_SEOUL - HOUR, &[sunday]).len(), 6);
    assert_eq!(offered(&capped, MONDAY_SEOUL - HOUR, &[monday]), NONE);
    let new_york = BookingPageSettings {
        time_zone: "America/New_York".to_owned(),
        windows: vec![BookingWindow {
            weekday: 7,
            ..capped.windows[0].clone()
        }],
        ..capped
    };
    // Sunday 00:00 in New York; its morning is Sunday night in Seoul.
    let sunday_there = MONDAY_SEOUL - 10 * HOUR;
    assert_eq!(offered(&new_york, sunday_there, &[monday]), NONE);
}

#[test]
fn what_ended_today_or_less_than_a_buffer_ago_still_counts() {
    let settings = mornings(0, 0, Some(1));
    let ten = MONDAY_SEOUL + 10 * HOUR;
    // The page books a week ahead; a buffer reaches two hours.
    let until = MONDAY_SEOUL + (7 * 24 + 2) * HOUR;
    let since = |now: i64| {
        let Stretch { from, until: to } = offered_within(&settings, now);
        assert_eq!(to, until);
        from
    };
    assert_eq!(since(ten), MONDAY_SEOUL, "since midnight");
    assert_eq!(
        since(MONDAY_SEOUL + HOUR),
        MONDAY_SEOUL - HOUR,
        "two hours, across midnight"
    );
    let ended = BookedSpan::through(&settings, slot(9 * 60, 30));
    assert_eq!(
        offered(&settings, ten, &[ended]),
        NONE,
        "the day had its one"
    );
    let keeps = mornings(0, 120, None);
    let just_ended = BookedSpan::through(&keeps, slot(9 * 60, 30));
    assert_eq!(offered(&keeps, ten, &[just_ended]), [690]);
}

/// Whether a slot is free hangs on the slots booked within its stretch alone: every other
/// may be left unread.
#[test]
fn what_is_booked_outside_the_stretch_of_a_slot_changes_nothing_of_it() {
    let reaches =
        |within: Stretch, slot: OpenSlot| slot.end > within.from && slot.start < within.until;
    let day = 24 * 60;
    for settings in [
        mornings(0, 0, None),
        mornings(120, 120, None),
        mornings(0, 0, Some(1)),
        mornings(120, 0, Some(1)),
    ] {
        let nine = slot_at(&settings, slot(9 * 60, 30).start, MONDAY_SEOUL).expect("a slot");
        let within = nine.counted_within();
        assert_eq!(
            within,
            Stretch {
                from: MONDAY_SEOUL - 2 * HOUR,
                until: MONDAY_SEOUL + 26 * HOUR,
            }
        );
        let whole = offered_within(&settings, MONDAY_SEOUL);
        for at in (-day..2 * day).step_by(10) {
            for minutes in [10, 240] {
                // A page that asks for as much room as one may, so that its slots reach far.
                let booked = BookedSpan::through(&mornings(120, 120, None), slot(at, minutes));
                let is_free = nine.offer(&[booked]) == nine.offer(&[]);
                assert!(
                    is_free || reaches(within, booked.slot),
                    "a slot of {minutes} minutes at {at} is in the way unread"
                );
                assert!(
                    offered(&settings, MONDAY_SEOUL, &[booked])
                        == offered(&settings, MONDAY_SEOUL, &[])
                        || reaches(whole, booked.slot),
                    "a slot of {minutes} minutes at {at} is in the way of the page unread"
                );
            }
        }
    }
}

/// The slots of the last day a page books ahead count like those of the first, up to the
/// midnight it ends at, where the clocks pass over that midnight or come to it twice too.
#[test]
fn a_slot_booked_at_either_end_of_the_days_ahead_is_offered_no_more() {
    let around_the_clock = |time_zone: &str, most: Option<u16>| BookingPageSettings {
        time_zone: time_zone.to_owned(),
        windows: (1..=7)
            .map(|weekday| BookingWindow {
                weekday,
                start: "00:00".to_owned(),
                end: "24:00".to_owned(),
                max_bookings_per_day: most,
                ..BookingWindow::default()
            })
            .collect(),
        slot_minutes: 60,
        days_ahead: 2,
        ..page()
    };
    for (time_zone, midnight) in [
        ("Asia/Seoul", MONDAY_SEOUL),
        // Passed over on 30 April 2027, and on 5 September.
        ("Africa/Cairo", 1_809_036_000_000),
        ("America/Santiago", 1_820_116_800_000),
        // Come to for the second time on 7 November 2027.
        ("America/Havana", 1_825_563_600_000),
    ] {
        // It is the end of the days ahead, one between them, the start of today, and past.
        for hours in [-40, -20, 0, 20] {
            let now = midnight + hours * HOUR + MINUTE;
            let settings = around_the_clock(time_zone, None);
            let zone = settings.zone().expect("a zone");
            let day = |slot: &OpenSlot| {
                let start = jiff::Timestamp::from_millisecond(slot.start).expect("a time");
                zone.to_datetime(start).date()
            };
            let within = offered_within(&settings, now);
            let open = offered_slots(&settings, now, &[], 100);
            let (first, last) = (open[0], open[open.len() - 1]);
            for slot in [first, last] {
                let what = format!("{time_zone}, {hours} hours on: {slot:?}");
                assert!(
                    slot.end > within.from && slot.start < within.until,
                    "{what}"
                );
                let booked = [BookedSpan::through(&settings, slot)];
                let left = offered_slots(&settings, now, &booked, 100);
                assert_eq!(left.len(), open.len() - 1, "{what}");
                assert!(!left.contains(&slot), "{what}");
                assert!(slot_at(&settings, slot.start, now).is_some(), "{what}");
                let one_a_day = around_the_clock(time_zone, Some(1));
                let left = offered_slots(&one_a_day, now, &booked, 100);
                assert!(left.iter().all(|one| day(one) != day(&slot)), "{what}");
            }
            assert!(
                slot_at(&settings, last.end, now).is_none(),
                "{time_zone}, {hours}"
            );
        }
    }
}

#[test]
fn a_time_the_page_has_no_slot_at_is_none_before_anything_booked_is_known() {
    let settings = mornings(0, 0, None);
    let nine = slot(9 * 60, 30).start;
    let is_a_slot = |start: i64| slot_at(&settings, start, MONDAY_SEOUL).is_some();
    assert!(is_a_slot(nine));
    for (start, why) in [
        (nine + MINUTE, "off a step"),
        (nine - 30 * MINUTE, "before the hours"),
        (nine + 24 * HOUR, "on a day without hours"),
        (nine + 7 * 24 * HOUR, "past the days it books ahead"),
        (nine - 7 * 24 * HOUR, "past"),
        (i64::MAX, "no time at all"),
        (i64::MIN, "no time at all"),
    ] {
        assert!(!is_a_slot(start), "{why}");
    }
}

#[test]
fn the_room_a_window_keeps_is_bounded() {
    let most = mornings(BOOKING_BUFFER_MINUTES_MAX, 120, Some(BOOKING_PER_DAY_MAX));
    assert_eq!(most.validate(), Ok(()));
    let places = |settings: &BookingPageSettings| -> Vec<String> {
        let refused = settings.validate().expect_err("refused");
        refused.into_iter().map(|one| one.pointer).collect()
    };
    assert_eq!(
        places(&mornings(121, 121, Some(51))),
        [
            "/windows/0/bufferBeforeMinutes",
            "/windows/0/bufferAfterMinutes",
            "/windows/0/maxBookingsPerDay",
        ]
    );
    assert_eq!(
        places(&mornings(0, 0, Some(0))),
        ["/windows/0/maxBookingsPerDay"]
    );
    let mut backwards = mornings(0, 0, None);
    backwards.windows[0].end = "08:00".to_owned();
    assert_eq!(places(&backwards), ["/windows/0"]);
}
