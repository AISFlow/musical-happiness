//! A window of the week a page offers slots in ([`BookingWindow`]), with the time it keeps
//! free around each slot ([`Buffers`]) and the most bookings it lets a day have.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use super::{BOOKING_BUFFER_MINUTES_MAX, BOOKING_PER_DAY_MAX};
use crate::refusal::{RefusalReason, Refusals};

/// A window of the week a page offers slots in, in the page's time zone.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BookingWindow {
    /// The day of the week, 1 for Monday to 7 for Sunday.
    pub weekday: u8,
    /// When it opens, `HH:MM`.
    pub start: String,
    /// When it closes, `HH:MM`, after it opens on the same day.
    pub end: String,
    /// The minutes kept free of the host's other bookings before each of its slots. Left
    /// out, none.
    #[serde(default, skip_serializing_if = "is_none_kept")]
    #[schema(minimum = 0, maximum = 120)]
    pub buffer_before_minutes: u16,
    /// The minutes kept free of the host's other bookings after each of its slots. Left
    /// out, none.
    #[serde(default, skip_serializing_if = "is_none_kept")]
    #[schema(minimum = 0, maximum = 120)]
    pub buffer_after_minutes: u16,
    /// The bookings of the host, through any of their pages, from which on a day in the
    /// page's time zone offers no more slots; of several windows of one weekday, the least
    /// counts. Left out, as many as fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1, maximum = 50, nullable = false)]
    pub max_bookings_per_day: Option<u16>,
}

/// `skip_serializing_if` of the minutes a window keeps free: a window that keeps none is
/// written as one was before there were any.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
const fn is_none_kept(minutes: &u16) -> bool {
    *minutes == 0
}

/// The time kept free before and after a slot, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Buffers {
    /// Before it starts.
    pub before: i64,
    /// After it ends.
    pub after: i64,
}

impl Buffers {
    /// The longer of each side of the two.
    #[must_use]
    pub(super) fn longest(self, other: Self) -> Self {
        Self {
            before: self.before.max(other.before),
            after: self.after.max(other.after),
        }
    }
}

impl BookingWindow {
    /// The minutes since midnight it opens and closes at; `None` unless both are
    /// `HH:MM` and it closes after it opens.
    #[must_use]
    pub fn minutes(&self) -> Option<(u16, u16)> {
        let start = minutes_of(&self.start)?;
        let end = minutes_of(&self.end)?;
        (start < end).then_some((start, end))
    }

    /// Whether it is of the weekday of `day`.
    pub(super) fn is_of(&self, day: Date) -> bool {
        i8::try_from(self.weekday).ok() == Some(day.weekday().to_monday_one_offset())
    }

    /// The time it keeps free around a slot.
    pub(super) fn buffers(&self) -> Buffers {
        Buffers {
            before: i64::from(self.buffer_before_minutes) * 60_000,
            after: i64::from(self.buffer_after_minutes) * 60_000,
        }
    }

    /// Refuses what may not be stored of it, the window at `at` of its page.
    pub(super) fn check(&self, at: usize, refused: &mut Refusals) {
        if !(1..=7).contains(&self.weekday) || self.minutes().is_none() {
            refused.refuse_at(
                format!("/windows/{at}"),
                RefusalReason::Invalid,
                "a weekday from 1 to 7, and HH:MM that closes after it opens",
            );
        }
        for (member, minutes) in [
            ("bufferBeforeMinutes", self.buffer_before_minutes),
            ("bufferAfterMinutes", self.buffer_after_minutes),
        ] {
            if minutes > BOOKING_BUFFER_MINUTES_MAX {
                refused.refuse_at(
                    format!("/windows/{at}/{member}"),
                    RefusalReason::Invalid,
                    "from 0 to 120 minutes",
                );
            }
        }
        if self
            .max_bookings_per_day
            .is_some_and(|most| !(1..=BOOKING_PER_DAY_MAX).contains(&most))
        {
            refused.refuse_at(
                format!("/windows/{at}/maxBookingsPerDay"),
                RefusalReason::Invalid,
                "from 1 to 50 bookings, or none for as many as fit",
            );
        }
    }
}

/// The minutes since midnight of `HH:MM`, from `00:00` to `24:00`.
fn minutes_of(text: &str) -> Option<u16> {
    let (hours, minutes) = text.split_once(':')?;
    if hours.len() != 2 || minutes.len() != 2 {
        return None;
    }
    let hours: u16 = hours.parse().ok()?;
    let minutes: u16 = minutes.parse().ok()?;
    let total = hours.checked_mul(60)?.checked_add(minutes)?;
    (minutes < 60 && total <= 24 * 60).then_some(total)
}
