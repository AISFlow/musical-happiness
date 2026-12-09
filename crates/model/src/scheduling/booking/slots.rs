//! The slots a page offers: each step of its slots in each of its windows, on each day
//! it books ahead, in its time zone, that starts after now and overlaps nothing busy.

use std::collections::BTreeMap;

use jiff::civil::{Date, Time};
use serde::{Deserialize, Serialize};

use super::BookingPageSettings;

/// A slot a page offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OpenSlot {
    /// When it starts, in milliseconds since the Unix epoch.
    pub start: i64,
    /// When it ends, in milliseconds since the Unix epoch.
    pub end: i64,
}

/// The slots `settings` offers at `now` (milliseconds since the Unix epoch) that
/// overlap none of `busy` (each a start and an end), earliest first, at most `limit` of
/// them. None for a page whose time zone is unknown.
#[must_use]
pub fn offered_slots(
    settings: &BookingPageSettings,
    now: i64,
    busy: &[(i64, i64)],
    limit: usize,
) -> Vec<OpenSlot> {
    every_slot(settings, now)
        .into_values()
        .filter(|slot| {
            !busy
                .iter()
                .any(|(start, end)| *start < slot.end && slot.start < *end)
        })
        .take(limit)
        .collect()
}

/// The end of the slot that starts at `start`, where `settings` offers one there at
/// `now`, whatever is busy.
#[must_use]
pub fn offers(settings: &BookingPageSettings, start: i64, now: i64) -> Option<i64> {
    every_slot(settings, now).get(&start).map(|slot| slot.end)
}

/// Every slot of the page from `now` on, by its start.
fn every_slot(settings: &BookingPageSettings, now: i64) -> BTreeMap<i64, OpenSlot> {
    let mut slots = BTreeMap::new();
    let (Some(zone), Ok(at)) = (settings.zone(), jiff::Timestamp::from_millisecond(now)) else {
        return slots;
    };
    let step = i64::from(settings.slot_minutes) * 60_000;
    if step <= 0 {
        return slots;
    }
    let today = zone.to_datetime(at).date();
    let mut day = today;
    for _ in 0..settings.days_ahead {
        let weekday = day.weekday().to_monday_one_offset();
        for window in &settings.windows {
            let Some((open, close)) = window.minutes() else {
                continue;
            };
            if i8::try_from(window.weekday).ok() != Some(weekday) {
                continue;
            }
            let (Some(open_ts), Some(close_ts)) =
                (moment_at(&zone, day, open), moment_at(&zone, day, close))
            else {
                continue;
            };
            let mut start = open_ts;
            while let Some(end) = start.checked_add(step) {
                if end > close_ts {
                    break;
                }
                if start > now {
                    slots.insert(start, OpenSlot { start, end });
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
fn moment_at(zone: &jiff::tz::TimeZone, day: Date, minute: u16) -> Option<i64> {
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
