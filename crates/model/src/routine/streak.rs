//! The weekly streak of a routine: how many ISO weeks in a row met its target.
//!
//! A week is met when at least `target_days_per_week` of its days are done. The week of
//! today is still going: met, it counts; not met yet, it breaks nothing, and the streak
//! is that of the weeks before it. So missing one day of a five-day target does not end
//! a streak, and a new week starts without one until its target is reached.

use std::collections::HashMap;

use jiff::civil::Date;

use super::{ROUTINE_STREAK_WEEKS, RoutineKind};

/// The streak of one member on one routine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WeeklyStreak {
    /// Weeks in a row met, up to the week of today (counted when met).
    pub current: u32,
    /// The longest run of weeks met within [`ROUTINE_STREAK_WEEKS`].
    pub best: u32,
    /// The days of the week of today that are done.
    pub this_week_done: u8,
}

/// Whether a day with `value` is done for a routine of `kind` with `target`.
pub fn is_done(kind: RoutineKind, target: f64, value: f64) -> bool {
    match kind {
        RoutineKind::Check => value > 0.0,
        RoutineKind::Metric => value >= target,
    }
}

/// The Monday of the ISO week of `date` (`YYYY-MM-DD`), or none for a text that is no
/// day of the calendar.
pub fn monday_of(date: &str) -> Option<String> {
    let day: Date = date.parse().ok()?;
    monday(day).map(|monday| monday.to_string())
}

fn monday(day: Date) -> Option<Date> {
    let back = i64::from(day.weekday().to_monday_zero_offset());
    day.checked_sub(jiff::Span::new().try_days(back).ok()?).ok()
}

fn weeks_back(monday: Date, weeks: i64) -> Option<Date> {
    monday
        .checked_sub(jiff::Span::new().try_weeks(weeks).ok()?)
        .ok()
}

/// The streak of a member whose done days by week are `done_by_week` (the Monday of
/// the week, and its days done), on the day `today`, for a target of
/// `target_days_per_week`. Weeks after today's and before the window are not read.
/// None for a `today` that is no day of the calendar.
pub fn weekly_streak(
    today: &str,
    target_days_per_week: u8,
    done_by_week: &[(String, u8)],
) -> Option<WeeklyStreak> {
    let this_monday = monday(today.parse().ok()?)?;
    let done: HashMap<Date, u8> = done_by_week
        .iter()
        .filter_map(|(monday, days)| Some((monday.parse::<Date>().ok()?, *days)))
        .collect();
    let target = target_days_per_week.clamp(1, 7);
    let met = |week: Date| done.get(&week).is_some_and(|days| *days >= target);

    let this_week_done = done.get(&this_monday).copied().unwrap_or(0).min(7);
    let mut current = 0_u32;
    let start = i64::from(!met(this_monday));
    for back in start..ROUTINE_STREAK_WEEKS {
        if !weeks_back(this_monday, back).is_some_and(met) {
            break;
        }
        current += 1;
    }
    let mut best = 0_u32;
    let mut run = 0_u32;
    for back in (0..ROUTINE_STREAK_WEEKS).rev() {
        if weeks_back(this_monday, back).is_some_and(met) {
            run += 1;
            best = best.max(run);
        } else if back > 0 {
            run = 0;
        }
    }
    Some(WeeklyStreak {
        current,
        best: best.max(current),
        this_week_done,
    })
}
