//! Where Anki's reviews left a card, as the FSRS state it starts from.
//!
//! FSRS's forgetting curve here, `R = (1 + 19/81 · t/S)^-0.5`, is at 90% when `t = S`:
//! a review card Anki scheduled `ivl` days out, at Anki's usual 90% retention, has a
//! stability of `ivl` days. Its ease (`factor`, ‰) becomes a difficulty on the line
//! through ease 1.3 at 10 and ease 2.5 (Anki's start) at 5, held to FSRS's `1..=10`. The
//! due date is Anki's: a review card's `due` counts days from the collection's creation,
//! a learning card's (queue 1) is a time in seconds. Every number is held to what
//! `fsrs_cards` takes; a card never reviewed (`type` 0) starts new.

use fvoci_model::fsrs::{FsrsSnapshot, FsrsState};

use fvoci_anki_collection::Card;

const MS_PER_DAY: i64 = 86_400_000;
/// How far before or after now a date read from a deck may be: a hundred years.
const SPAN_MS: i64 = 100 * 365 * MS_PER_DAY;
/// The longest interval kept, as FSRS's own longest.
const MAX_INTERVAL_DAYS: i64 = 36_500;
/// The most reviews or lapses kept of a card.
const MAX_COUNT: i64 = 100_000;

/// The FSRS state `card` starts from, or `None` for a card never reviewed: its
/// collection was created at `created_secs`, its last review (from `revlog`) was at
/// `last_review_ms`, and it is imported at `now_ms`.
pub(crate) fn anki_schedule(
    card: &Card,
    created_secs: i64,
    last_review_ms: Option<i64>,
    now_ms: i64,
) -> Option<FsrsSnapshot> {
    let clamp_time = |ms: i64| {
        ms.clamp(
            now_ms.saturating_sub(SPAN_MS),
            now_ms.saturating_add(SPAN_MS),
        )
    };
    let count = |n: i64| i32::try_from(n.clamp(0, MAX_COUNT)).unwrap_or(0);
    let difficulty = difficulty_of(card.factor);
    let day_due = |due: i64| {
        clamp_time(
            created_secs
                .saturating_add(due.saturating_mul(86_400))
                .saturating_mul(1_000),
        )
    };
    let (state, interval, due_at) = match card.kind {
        2 => {
            let interval = card.ivl.clamp(1, MAX_INTERVAL_DAYS);
            (FsrsState::Review, interval, day_due(card.due))
        }
        1 | 3 => {
            // A learning card's `due` is a time in seconds in queue 1, and days in queue
            // 3; a suspended or buried one's queue no longer says, and its size does.
            let in_seconds = card.queue == 1 || (card.queue < 0 && card.due > 1_000_000_000);
            let due = if in_seconds {
                clamp_time(card.due.saturating_mul(1_000))
            } else {
                day_due(card.due)
            };
            let state = if card.kind == 1 {
                FsrsState::Learning
            } else {
                FsrsState::Relearning
            };
            (state, card.ivl.clamp(1, MAX_INTERVAL_DAYS), due)
        }
        _ => return None,
    };
    let last_review_at = last_review_ms
        .map_or_else(
            || due_at.saturating_sub(interval.saturating_mul(MS_PER_DAY)),
            clamp_time,
        )
        .min(now_ms);
    let days = f64::from(i32::try_from(interval).unwrap_or(i32::MAX));
    Some(FsrsSnapshot {
        state,
        stability: if state == FsrsState::Review {
            days
        } else {
            1.0_f64.min(days)
        },
        difficulty,
        elapsed_days: 0.0,
        scheduled_days: if state == FsrsState::Review {
            days
        } else {
            0.0
        },
        reps: count(card.reps).max(1),
        lapses: count(card.lapses),
        due_at,
        last_review_at: Some(last_review_at),
    })
}

/// FSRS difficulty of an Anki ease in ‰: 10 at 1300, 5 at 2500, held to `1..=10`; a card
/// with no ease yet (learning) is 5.
fn difficulty_of(factor: i64) -> f64 {
    if factor <= 0 {
        return 5.0;
    }
    let ease = f64::from(i32::try_from(factor.min(10_000)).unwrap_or(10_000)) / 1_000.0;
    (10.0 - (ease - 1.3) * (5.0 / 1.2)).clamp(1.0, 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_765_000_000_000;
    const CREATED: i64 = 1_700_000_000;

    fn review(ivl: i64, factor: i64, due_day: i64) -> Card {
        Card {
            kind: 2,
            queue: 2,
            ivl,
            factor,
            due: due_day,
            reps: 7,
            lapses: 1,
            ..Card::default()
        }
    }

    #[test]
    fn a_review_card_keeps_its_interval_as_stability_and_its_due_date() {
        let due_day = (NOW / 1_000 - CREATED) / 86_400 + 3;
        let snapshot =
            anki_schedule(&review(21, 2500, due_day), CREATED, None, NOW).expect("reviewed");
        assert_eq!(snapshot.state, FsrsState::Review);
        assert!((snapshot.stability - 21.0).abs() < f64::EPSILON);
        assert!((snapshot.difficulty - 5.0).abs() < 1e-9);
        assert_eq!(snapshot.due_at, (CREATED + due_day * 86_400) * 1_000);
        assert_eq!((snapshot.reps, snapshot.lapses), (7, 1));
        assert!(snapshot.last_review_at.is_some_and(|at| at <= NOW));
    }

    #[test]
    fn every_number_a_deck_gives_is_held_to_what_fsrs_cards_takes() {
        let wild = Card {
            kind: 2,
            ivl: i64::MAX,
            factor: i64::MAX,
            due: i64::MAX,
            reps: -5,
            lapses: i64::MAX,
            ..Card::default()
        };
        let snapshot = anki_schedule(&wild, i64::MIN, Some(i64::MAX), NOW).expect("reviewed");
        assert!((1.0..=10.0).contains(&snapshot.difficulty));
        assert!(snapshot.stability > 0.0 && snapshot.stability <= 36_500.0);
        assert!(snapshot.due_at <= NOW + SPAN_MS && snapshot.due_at >= NOW - SPAN_MS);
        assert!(snapshot.last_review_at.is_some_and(|at| at <= NOW));
        assert_eq!((snapshot.reps, snapshot.lapses), (1, 100_000));
        assert_eq!(
            anki_schedule(&Card::default(), CREATED, None, NOW),
            None,
            "a new card starts new"
        );
    }

    #[test]
    fn a_learning_card_is_due_at_its_time_in_seconds() {
        let learning = Card {
            kind: 1,
            queue: 1,
            due: NOW / 1_000 + 600,
            ..Card::default()
        };
        let snapshot = anki_schedule(&learning, CREATED, None, NOW).expect("learning");
        assert_eq!(snapshot.state, FsrsState::Learning);
        assert_eq!(snapshot.due_at, NOW + 600_000);
        assert!((snapshot.difficulty - 5.0).abs() < f64::EPSILON);
    }
}
