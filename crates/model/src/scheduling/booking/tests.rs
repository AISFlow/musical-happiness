use super::{
    BookingClaim, BookingPagePatch, BookingPageSettings, BookingWindow, offered_slots, offers,
};

/// 2026-03-02, a Monday, 00:00 in Seoul (2026-03-01T15:00:00Z).
const MONDAY_SEOUL: i64 = 1_772_377_200_000;
const MINUTE: i64 = 60_000;

fn page() -> BookingPageSettings {
    BookingPageSettings {
        title: "Office hours".to_owned(),
        description: String::new(),
        time_zone: "Asia/Seoul".to_owned(),
        windows: vec![BookingWindow {
            weekday: 1,
            start: "14:00".to_owned(),
            end: "15:00".to_owned(),
        }],
        slot_minutes: 20,
        days_ahead: 7,
        enabled: true,
    }
}

#[test]
fn a_window_is_cut_into_slots_in_the_pages_time_zone() {
    let slots = offered_slots(&page(), MONDAY_SEOUL, &[], 100);
    let starts: Vec<i64> = slots.iter().map(|slot| slot.start).collect();
    let two_pm = MONDAY_SEOUL + 14 * 60 * MINUTE;
    assert_eq!(starts, [two_pm, two_pm + 20 * MINUTE, two_pm + 40 * MINUTE]);
    assert_eq!(slots[0].end, two_pm + 20 * MINUTE);
    assert_eq!(
        offers(&page(), two_pm + 20 * MINUTE, MONDAY_SEOUL),
        Some(two_pm + 40 * MINUTE)
    );
    assert_eq!(
        offers(&page(), two_pm + 10 * MINUTE, MONDAY_SEOUL),
        None,
        "off a step"
    );
    assert_eq!(offers(&page(), two_pm, two_pm), None, "started already");
}

#[test]
fn a_busy_time_takes_every_slot_it_overlaps() {
    let two_pm = MONDAY_SEOUL + 14 * 60 * MINUTE;
    let busy = [(two_pm + 10 * MINUTE, two_pm + 25 * MINUTE)];
    let slots = offered_slots(&page(), MONDAY_SEOUL, &busy, 100);
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].start, two_pm + 40 * MINUTE);
}

#[test]
fn a_page_books_only_the_days_ahead_it_says() {
    let mut two_weeks = page();
    two_weeks.days_ahead = 14;
    assert_eq!(offered_slots(&two_weeks, MONDAY_SEOUL, &[], 100).len(), 6);
    let mut one_day = page();
    one_day.days_ahead = 1;
    assert_eq!(offered_slots(&one_day, MONDAY_SEOUL, &[], 100).len(), 3);
}

#[test]
fn a_page_is_checked_before_it_is_stored() {
    assert!(page().validate().is_ok());
    let mut wrong = page();
    wrong.title = " ".to_owned();
    wrong.time_zone = "Mars/Olympus".to_owned();
    wrong.windows[0].end = "13:00".to_owned();
    wrong.slot_minutes = 5;
    wrong.days_ahead = 0;
    let refused = wrong.validate().expect_err("refused");
    assert_eq!(refused.len(), 5, "{refused:?}");
    let mut patched = page();
    BookingPagePatch {
        days_ahead: Some(3),
        ..BookingPagePatch::default()
    }
    .apply(&mut patched);
    assert_eq!(patched.days_ahead, 3);
}

#[test]
fn what_a_guest_writes_is_checked() {
    let claim = BookingClaim {
        slot_start: 0,
        name: "Kim".to_owned(),
        email: "kim@example.com".to_owned(),
        note: String::new(),
    };
    assert!(claim.validate().is_ok());
    let wrong = BookingClaim {
        name: "a\u{7}".to_owned(),
        email: "nobody".to_owned(),
        ..claim
    };
    assert_eq!(wrong.validate().expect_err("refused").len(), 2);
}
