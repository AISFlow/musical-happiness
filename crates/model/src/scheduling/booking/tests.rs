use super::{
    BookedSpan, BookingClaim, BookingPagePatch, BookingPageSettings, BookingWindow, Buffers,
    OpenSlot, SlotOffer, offered_slots, slot_at,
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
            ..BookingWindow::default()
        }],
        slot_minutes: 20,
        days_ahead: 7,
        enabled: true,
    }
}

/// What `settings` answers at `now` who asks for the slot that starts at `start`; `None`
/// where it has none.
fn offers(
    settings: &BookingPageSettings,
    start: i64,
    now: i64,
    booked: &[BookedSpan],
) -> Option<SlotOffer> {
    slot_at(settings, start, now).map(|slot| slot.offer(booked))
}

#[test]
fn a_window_is_cut_into_slots_in_the_pages_time_zone() {
    let slots = offered_slots(&page(), MONDAY_SEOUL, &[], 100);
    let starts: Vec<i64> = slots.iter().map(|slot| slot.start).collect();
    let two_pm = MONDAY_SEOUL + 14 * 60 * MINUTE;
    assert_eq!(starts, [two_pm, two_pm + 20 * MINUTE, two_pm + 40 * MINUTE]);
    assert_eq!(slots[0].end, two_pm + 20 * MINUTE);
    assert_eq!(
        offers(&page(), two_pm + 20 * MINUTE, MONDAY_SEOUL, &[]),
        Some(SlotOffer::Open(slots[1]))
    );
    assert_eq!(
        offers(&page(), two_pm + 10 * MINUTE, MONDAY_SEOUL, &[]),
        None,
        "off a step"
    );
    assert_eq!(
        offers(&page(), two_pm, two_pm, &[]),
        None,
        "started already"
    );
}

#[test]
fn a_busy_time_takes_every_slot_it_overlaps() {
    let two_pm = MONDAY_SEOUL + 14 * 60 * MINUTE;
    let busy = [BookedSpan {
        slot: OpenSlot {
            start: two_pm + 10 * MINUTE,
            end: two_pm + 25 * MINUTE,
        },
        buffers: Buffers::default(),
    }];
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

#[test]
fn title_rejects_line_breaks_and_description_control_chars_report_description() {
    let first_pointer = |refused: crate::Refusals| {
        refused
            .into_iter()
            .next()
            .expect("at least one refusal")
            .pointer
    };
    let mut newline_title = page();
    newline_title.title = "Office\nhours".to_owned();
    assert_eq!(
        first_pointer(newline_title.validate().expect_err("newline in title")),
        "/title"
    );

    let mut tab_title = page();
    tab_title.title = "Office\thours".to_owned();
    assert_eq!(
        first_pointer(tab_title.validate().expect_err("tab in title")),
        "/title"
    );

    let mut multiline_desc = page();
    multiline_desc.description = "Line 1\nLine 2\tindented".to_owned();
    assert!(multiline_desc.validate().is_ok());

    let mut bad_desc = page();
    bad_desc.description = "Hello\u{7}world".to_owned();
    let refused = bad_desc
        .validate()
        .expect_err("control char in description");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(first_pointer(refused), "/description");
}

#[test]
fn dst_spring_forward_never_shifts_past_close_or_overlaps() {
    let ts = |iso: &str| {
        iso.parse::<jiff::Timestamp>()
            .expect("valid timestamp")
            .as_millisecond()
    };
    // 2026-03-08 (Sunday) in America/New_York: 02:00-02:59 does not exist.
    let now = ts("2026-03-08T05:00:00Z"); // 00:00 EST
    let gap_only = BookingPageSettings {
        title: "Gap".to_owned(),
        description: String::new(),
        time_zone: "America/New_York".to_owned(),
        windows: vec![BookingWindow {
            weekday: 7,
            start: "02:00".to_owned(),
            end: "03:00".to_owned(),
            ..BookingWindow::default()
        }],
        slot_minutes: 30,
        days_ahead: 1,
        enabled: true,
    };
    assert_eq!(
        offered_slots(&gap_only, now, &[], 100),
        Vec::new(),
        "02:00-03:00 does not exist on spring-forward Sunday"
    );

    let spanning_short = BookingPageSettings {
        windows: vec![BookingWindow {
            weekday: 7,
            start: "01:30".to_owned(),
            end: "03:30".to_owned(),
            ..BookingWindow::default()
        }],
        slot_minutes: 45,
        ..gap_only.clone()
    };
    let close_330 = ts("2026-03-08T07:30:00Z"); // 03:30 EDT
    let slots = offered_slots(&spanning_short, now, &[], 100);
    assert_eq!(slots.len(), 1, "{slots:?}");
    assert_eq!(slots[0].start, ts("2026-03-08T06:30:00Z")); // 01:30 EST
    assert_eq!(slots[0].end, ts("2026-03-08T07:15:00Z")); // 03:15 EDT
    assert!(slots[0].end <= close_330);

    let spanning_long = BookingPageSettings {
        windows: vec![BookingWindow {
            weekday: 7,
            start: "01:30".to_owned(),
            end: "04:00".to_owned(),
            ..BookingWindow::default()
        }],
        slot_minutes: 45,
        ..gap_only
    };
    let close_400 = ts("2026-03-08T08:00:00Z"); // 04:00 EDT
    let slots = offered_slots(&spanning_long, now, &[], 100);
    assert_eq!(slots.len(), 2, "{slots:?}");
    assert!(slots[0].end <= slots[1].start, "no overlap: {slots:?}");
    assert!(slots[1].end <= close_400, "within close: {slots:?}");

    // Window closing at 24:00 works cleanly.
    let late = BookingPageSettings {
        windows: vec![BookingWindow {
            weekday: 1,
            start: "23:00".to_owned(),
            end: "24:00".to_owned(),
            ..BookingWindow::default()
        }],
        slot_minutes: 30,
        days_ahead: 1,
        ..page()
    };
    let late_slots = offered_slots(&late, MONDAY_SEOUL, &[], 100);
    assert_eq!(late_slots.len(), 2, "{late_slots:?}");
    assert_eq!(late_slots[0].start, MONDAY_SEOUL + 23 * 60 * MINUTE);
    assert_eq!(late_slots[1].end, MONDAY_SEOUL + 24 * 60 * MINUTE);
}

mod room;
