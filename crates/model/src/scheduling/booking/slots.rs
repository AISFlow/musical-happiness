//! The slots a page offers: each step of its slots in each of its windows, on each day
//! it books ahead, in its time zone, that starts after now, is as far from every slot
//! booked of its host as either asks for ([`Buffers`]), and falls on a day whose windows
//! let it have one more.
//!
//! Between two slots the longer of the time kept after the first and of the time kept
//! before the second is free, not the two together. What a booked slot asks for is what
//! the page it was booked through says now: nothing of it is kept with the slot.

use std::collections::BTreeMap;

use jiff::ToSpan;
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use super::{BOOKING_BUFFER_MINUTES_MAX, BookingPageSettings, Buffers};

/// The longest a slot keeps free on one side of it, in milliseconds.
fn longest_buffer() -> i64 {
    i64::from(BOOKING_BUFFER_MINUTES_MAX) * 60_000
}

/// A slot a page offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OpenSlot {
    /// When it starts, in milliseconds since the Unix epoch.
    pub start: i64,
    /// When it ends, in milliseconds since the Unix epoch.
    pub end: i64,
}

/// A slot booked of a host, through whichever of their pages, with the time that page
/// keeps free around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookedSpan {
    /// When it starts and ends.
    pub slot: OpenSlot,
    /// The time kept free around it.
    pub buffers: Buffers,
}

impl BookedSpan {
    /// The slot `slot`, booked through the page of `settings`: with the buffers of the
    /// windows it lies in, or, where the page's hours were moved since and it lies in none,
    /// the longest of the page.
    #[must_use]
    pub fn through(settings: &BookingPageSettings, slot: OpenSlot) -> Self {
        let within = settings
            .zone()
            .zip(jiff::Timestamp::from_millisecond(slot.start).ok())
            .and_then(|(zone, start)| {
                let day = zone.to_datetime(start).date();
                buffers_within(&hours_on(settings, &zone, day), slot)
            });
        let buffers = within.unwrap_or_else(|| {
            let every = settings.windows.iter().map(super::BookingWindow::buffers);
            every.fold(Buffers::default(), Buffers::longest)
        });
        Self { slot, buffers }
    }

    /// Whether it leaves `slot`, which asks for `buffers` around itself, no room.
    fn is_in_the_way_of(&self, slot: OpenSlot, buffers: Buffers) -> bool {
        let before = buffers.before.max(self.buffers.after);
        let after = buffers.after.max(self.buffers.before);
        self.slot.start < slot.end.saturating_add(after)
            && slot.start.saturating_sub(before) < self.slot.end
    }
}

/// A stretch of time, of which the slots booked of a host count that reach into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stretch {
    /// A slot counts that ends after this,
    pub from: i64,
    /// and starts before this.
    pub until: i64,
}

/// What a page answers who asks for a slot it has at that time ([`PageSlot::offer`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotOffer {
    /// The slot is free.
    Open(OpenSlot),
    /// A slot booked first is in its way, or its day has as many as it may.
    Taken,
}

/// The slots `settings` offers at `now` (milliseconds since the Unix epoch) that
/// the host's `booked` slots leave free, earliest first, at most `limit` of them.
/// `booked` holds every slot of the host in [`offered_within`]. None for a page whose time
/// zone is unknown.
#[must_use]
pub fn offered_slots(
    settings: &BookingPageSettings,
    now: i64,
    booked: &[BookedSpan],
    limit: usize,
) -> Vec<OpenSlot> {
    let Some(zone) = settings.zone() else {
        return Vec::new();
    };
    let days = bookings_by_day(&zone, booked);
    every_slot(settings, &zone, now)
        .into_values()
        .filter(|candidate| candidate.is_free(booked, &days))
        .map(|candidate| candidate.slot)
        .take(limit)
        .collect()
}

/// The slot that starts at `start`, where `settings` has one there at `now`; `None` for a
/// time it has none at. Nothing booked is looked at yet ([`PageSlot::offer`]).
#[must_use]
pub fn slot_at(settings: &BookingPageSettings, start: i64, now: i64) -> Option<PageSlot> {
    let zone = settings.zone()?;
    let candidate = every_slot(settings, &zone, now).remove(&start)?;
    Some(PageSlot { candidate, zone })
}

/// A slot a page has, whether or not it is free ([`slot_at`]).
#[derive(Debug)]
pub struct PageSlot {
    candidate: Candidate,
    zone: TimeZone,
}

impl PageSlot {
    /// Which slots booked of the host say whether it is free: those of its day, which count
    /// for the most the day may have, and those as near as a buffer reaches.
    #[must_use]
    pub fn counted_within(&self) -> Stretch {
        let Candidate { slot, day, .. } = self.candidate;
        let midnight = moment_at(&self.zone, day, 0).unwrap_or(slot.start);
        let next = moment_at(&self.zone, day, 24 * 60).unwrap_or(slot.end);
        Stretch {
            from: midnight.min(slot.start).saturating_sub(longest_buffer()),
            until: next.max(slot.end).saturating_add(longest_buffer()),
        }
    }

    /// Whether it is free of `booked`, every slot booked of the host in
    /// [`PageSlot::counted_within`], as [`offered_slots`] reads them.
    #[must_use]
    pub fn offer(&self, booked: &[BookedSpan]) -> SlotOffer {
        let days = bookings_by_day(&self.zone, booked);
        if self.candidate.is_free(booked, &days) {
            SlotOffer::Open(self.candidate.slot)
        } else {
            SlotOffer::Taken
        }
    }
}

/// Which slots booked of the host count for what the page of `settings` offers at `now`:
/// from today in its time zone, whose bookings that ended already still count for the most
/// the day may have, to the last day it books ahead, and on either side as far as a buffer
/// reaches. For a page whose time zone is unknown, which offers nothing, none.
#[must_use]
pub fn offered_within(settings: &BookingPageSettings, now: i64) -> Stretch {
    let days = settings
        .zone()
        .zip(jiff::Timestamp::from_millisecond(now).ok())
        .and_then(|(zone, at)| {
            let today = zone.to_datetime(at).date();
            let after = today
                .checked_add(i64::from(settings.days_ahead).days())
                .ok()?;
            Some((moment_at(&zone, today, 0)?, moment_at(&zone, after, 0)?))
        });
    let Some((midnight, end)) = days else {
        return Stretch {
            from: now,
            until: now,
        };
    };
    Stretch {
        from: midnight.min(now.saturating_sub(longest_buffer())),
        until: end.saturating_add(longest_buffer()),
    }
}

/// How many of `booked` start on each day of `zone`.
fn bookings_by_day(zone: &TimeZone, booked: &[BookedSpan]) -> BTreeMap<Date, usize> {
    let mut days = BTreeMap::new();
    for span in booked {
        if let Ok(start) = jiff::Timestamp::from_millisecond(span.slot.start) {
            *days.entry(zone.to_datetime(start).date()).or_default() += 1;
        }
    }
    days
}

/// A slot of the page, before what is booked is looked at.
#[derive(Debug)]
struct Candidate {
    slot: OpenSlot,
    /// The time it asks to be kept free around it.
    buffers: Buffers,
    /// The day it is on in the page's time zone.
    day: Date,
    /// The most bookings that day may have.
    most: Option<u16>,
}

impl Candidate {
    /// Whether the slots `booked`, `days` of them by day, leave it free.
    fn is_free(&self, booked: &[BookedSpan], days: &BTreeMap<Date, usize>) -> bool {
        let held = days.get(&self.day).copied().unwrap_or(0);
        self.most.is_none_or(|most| held < usize::from(most))
            && !booked
                .iter()
                .any(|span| span.is_in_the_way_of(self.slot, self.buffers))
    }
}

/// A window of the page on one day, as moments.
struct Hours {
    open: i64,
    close: i64,
    buffers: Buffers,
}

/// The windows of `settings` on `day`.
fn hours_on(settings: &BookingPageSettings, zone: &TimeZone, day: Date) -> Vec<Hours> {
    let of_the_day = settings.windows.iter().filter(|window| window.is_of(day));
    of_the_day
        .filter_map(|window| {
            let (open, close) = window.minutes()?;
            Some(Hours {
                open: moment_at(zone, day, open)?,
                close: moment_at(zone, day, close)?,
                buffers: window.buffers(),
            })
        })
        .collect()
}

/// The longest buffers of the windows among `hours` that `slot` lies in; `None` where it
/// lies in none.
fn buffers_within(hours: &[Hours], slot: OpenSlot) -> Option<Buffers> {
    hours
        .iter()
        .filter(|window| window.open <= slot.start && slot.end <= window.close)
        .map(|window| window.buffers)
        .reduce(Buffers::longest)
}

/// Every slot of the page from `now` on, by its start.
fn every_slot(
    settings: &BookingPageSettings,
    zone: &TimeZone,
    now: i64,
) -> BTreeMap<i64, Candidate> {
    let mut slots = BTreeMap::new();
    let step = i64::from(settings.slot_minutes) * 60_000;
    let Ok(at) = jiff::Timestamp::from_millisecond(now) else {
        return slots;
    };
    if step <= 0 {
        return slots;
    }
    let mut day = zone.to_datetime(at).date();
    for _ in 0..settings.days_ahead {
        let hours = hours_on(settings, zone, day);
        let of_the_day = settings.windows.iter().filter(|window| window.is_of(day));
        let most = of_the_day
            .filter_map(|window| window.max_bookings_per_day)
            .min();
        for window in &hours {
            let mut start = window.open;
            while let Some(end) = start.checked_add(step).filter(|end| *end <= window.close) {
                let slot = OpenSlot { start, end };
                if start > now {
                    let buffers = buffers_within(&hours, slot).unwrap_or(window.buffers);
                    slots.insert(
                        start,
                        Candidate {
                            slot,
                            buffers,
                            day,
                            most,
                        },
                    );
                }
                start = end;
            }
        }
        let Some(next) = day.tomorrow().ok() else {
            break;
        };
        day = next;
    }
    slots
}

/// The civil date-time `minute` minutes after midnight of `day` (`24 * 60` is midnight of
/// the following day).
fn wall_datetime(day: Date, minute: u16) -> Option<jiff::civil::DateTime> {
    if minute == 24 * 60 {
        return Some(day.tomorrow().ok()?.to_datetime(Time::midnight()));
    }
    let hour = i8::try_from(minute / 60).ok()?;
    let minute = i8::try_from(minute % 60).ok()?;
    let time = Time::new(hour, minute, 0, 0).ok()?;
    Some(day.to_datetime(time))
}

/// The moment `minute` minutes after midnight of `day` is in `zone`: a wall time inside a
/// DST spring-forward gap resolves to the instant clocks resume (never shifting past the
/// gap), so no slot starts inside a nonexistent hour or runs past its window's closing
/// instant.
fn moment_at(zone: &TimeZone, day: Date, minute: u16) -> Option<i64> {
    let dt = wall_datetime(day, minute)?;
    let ambiguous = zone.to_ambiguous_timestamp(dt);
    let at = match ambiguous.offset() {
        jiff::tz::AmbiguousOffset::Gap { after, .. } => {
            let before_gap = after.to_timestamp(dt).ok()?;
            zone.following(before_gap).next()?.timestamp()
        }
        _ => ambiguous.compatible().ok()?,
    };
    Some(at.as_millisecond())
}
