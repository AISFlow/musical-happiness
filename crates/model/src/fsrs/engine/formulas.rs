//! Pure FSRS-5 stability, difficulty, and monotonic interval math helpers.

use super::{
    AGAIN_STEP_SECONDS, FSRS5_DEFAULT_WEIGHTS, FsrsRating, FsrsSnapshot, FsrsState, MAX_DIFFICULTY,
    MAX_SCHEDULED_DAYS, MILLIS_PER_SECOND, MIN_DIFFICULTY, MIN_STABILITY_DAYS,
    NEW_HARD_STEP_SECONDS, SECONDS_PER_DAY, interval_days_for_retention, retrievability,
};

const SECONDS_PER_DAY_F64: f64 = 86_400.0;
const MILLIS_PER_DAY: i64 = SECONDS_PER_DAY * MILLIS_PER_SECOND;
const MILLIS_PER_DAY_F64: f64 = 86_400_000.0;

pub(super) fn seconds_to_days_f64(seconds: i64) -> f64 {
    let clamped = seconds.max(0);
    let whole_days = i32::try_from(clamped / SECONDS_PER_DAY).unwrap_or(36_500);
    let rem_seconds = i32::try_from(clamped % SECONDS_PER_DAY).unwrap_or(0);
    f64::from(whole_days) + f64::from(rem_seconds) / SECONDS_PER_DAY_F64
}

pub(super) fn elapsed_days_since(last_review_at: Option<i64>, now_ms: i64) -> f64 {
    let Some(last) = last_review_at else {
        return 0.0;
    };
    let delta_ms = now_ms.saturating_sub(last).max(0);
    let whole_days = i32::try_from(delta_ms / MILLIS_PER_DAY).unwrap_or(i32::MAX);
    let rem_ms = i32::try_from(delta_ms % MILLIS_PER_DAY).unwrap_or(0);
    f64::from(whole_days) + f64::from(rem_ms) / MILLIS_PER_DAY_F64
}

fn init_stability(rating: FsrsRating) -> f64 {
    let w = &FSRS5_DEFAULT_WEIGHTS;
    let index = usize::try_from(rating.code() - 1).unwrap_or(0);
    sanitize_stability(w[index])
}

fn init_difficulty(rating: FsrsRating) -> f64 {
    let w = &FSRS5_DEFAULT_WEIGHTS;
    let g = f64::from(rating.code());
    sanitize_difficulty(w[4] - (w[5] * (g - 1.0)).exp() + 1.0)
}

pub(super) fn next_difficulty_value(card: &FsrsSnapshot, rating: FsrsRating) -> f64 {
    if card.state == FsrsState::New || card.difficulty < MIN_DIFFICULTY {
        return init_difficulty(rating);
    }
    let w = &FSRS5_DEFAULT_WEIGHTS;
    let d = sanitize_difficulty(card.difficulty);
    let g = f64::from(rating.code());
    let delta = -w[6] * (g - 3.0);
    let damped = d + delta * (MAX_DIFFICULTY - d) / 9.0;
    let mean_reverted = w[7] * init_difficulty(FsrsRating::Easy) + (1.0 - w[7]) * damped;
    sanitize_difficulty(mean_reverted)
}

fn short_term_stability(stability: f64, rating: FsrsRating) -> f64 {
    let w = &FSRS5_DEFAULT_WEIGHTS;
    let g = f64::from(rating.code());
    sanitize_stability(stability * (w[17] * (g - 3.0 + w[18])).exp())
}

fn recall_stability(d: f64, s: f64, r: f64, rating: FsrsRating) -> f64 {
    let w = &FSRS5_DEFAULT_WEIGHTS;
    let hard_penalty = if rating == FsrsRating::Hard {
        w[15]
    } else {
        1.0
    };
    let easy_bonus = if rating == FsrsRating::Easy {
        w[16]
    } else {
        1.0
    };
    let growth = w[8].exp()
        * (11.0 - d)
        * s.powf(-w[9])
        * ((w[10] * (1.0 - r)).exp() - 1.0)
        * hard_penalty
        * easy_bonus
        + 1.0;
    sanitize_stability(s * growth)
}

fn forget_stability(d: f64, s: f64, r: f64) -> f64 {
    let w = &FSRS5_DEFAULT_WEIGHTS;
    let candidate =
        w[11] * d.powf(-w[12]) * ((s + 1.0).powf(w[13]) - 1.0) * (w[14] * (1.0 - r)).exp();
    // FSRS-5 upper cap on post-lapse stability derived from the short-term stability factor.
    let max_post_lapse = s / (w[17] * w[18]).exp();
    sanitize_stability(candidate.min(max_post_lapse))
}

pub(super) fn raw_candidate_stabilities(
    card: &FsrsSnapshot,
    elapsed_days: f64,
) -> (f64, f64, f64, f64) {
    if card.state == FsrsState::New || card.stability <= 0.0 {
        return (
            init_stability(FsrsRating::Again),
            init_stability(FsrsRating::Hard),
            init_stability(FsrsRating::Good),
            init_stability(FsrsRating::Easy),
        );
    }
    let s = sanitize_stability(card.stability);
    let d = sanitize_difficulty(card.difficulty);
    if elapsed_days < 1.0 {
        return (
            short_term_stability(s, FsrsRating::Again).min(s),
            short_term_stability(s, FsrsRating::Hard),
            short_term_stability(s, FsrsRating::Good),
            short_term_stability(s, FsrsRating::Easy),
        );
    }
    let r = retrievability(elapsed_days, s);
    (
        forget_stability(d, s, r),
        recall_stability(d, s, r, FsrsRating::Hard),
        recall_stability(d, s, r, FsrsRating::Good),
        recall_stability(d, s, r, FsrsRating::Easy),
    )
}

fn days_to_seconds(days: f64) -> i64 {
    let target = days.clamp(1.0, MAX_SCHEDULED_DAYS).round();
    let mut lo = 1_i32;
    let mut hi = 36_500_i32;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if f64::from(mid) < target {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    i64::from(lo).saturating_mul(SECONDS_PER_DAY)
}

pub(super) fn monotonic_intervals(
    state: FsrsState,
    _again_s: f64,
    hard_s: f64,
    good_s: f64,
    easy_s: f64,
    retention: f64,
) -> (i64, i64, i64, i64) {
    let again_sec = AGAIN_STEP_SECONDS;
    let good_days = interval_days_for_retention(good_s, retention);
    let (hard_sec, good_sec) = if state == FsrsState::New {
        (NEW_HARD_STEP_SECONDS, days_to_seconds(good_days))
    } else {
        let hard_days = interval_days_for_retention(hard_s, retention).min(good_days);
        let good_adjusted = if good_days <= hard_days {
            (hard_days + 1.0).min(MAX_SCHEDULED_DAYS)
        } else {
            good_days
        };
        (days_to_seconds(hard_days), days_to_seconds(good_adjusted))
    };
    let good_days_final = seconds_to_days_f64(good_sec).floor();
    let easy_days = interval_days_for_retention(easy_s, retention)
        .max(good_days_final + 1.0)
        .min(MAX_SCHEDULED_DAYS);
    let easy_sec = days_to_seconds(easy_days).max(good_sec);
    (
        again_sec,
        hard_sec.max(again_sec),
        good_sec.max(hard_sec),
        easy_sec,
    )
}

pub(super) fn sanitize_stability(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(MIN_STABILITY_DAYS, MAX_SCHEDULED_DAYS)
    } else {
        MIN_STABILITY_DAYS
    }
}

pub(super) fn sanitize_difficulty(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(MIN_DIFFICULTY, MAX_DIFFICULTY)
    } else {
        5.0
    }
}
