//! How far a key result, and a goal from its key results, has come.

use super::KeyResultView;

/// How far `current` has come from `start` toward `target`, as a percentage clamped to
/// `0..=100`: a target below the start counts down. A start equal to the target, which
/// the store refuses, counts as done once reached.
#[must_use]
pub fn key_result_percent(start: f64, current: f64, target: f64) -> f64 {
    let span = target - start;
    if !span.is_finite() || !current.is_finite() {
        return 0.0;
    }
    if span == 0.0 {
        #[expect(clippy::float_cmp, reason = "exact match when start equals target")]
        return if current == target { 100.0 } else { 0.0 };
    }
    let ratio = (current - start) / span;
    if ratio.is_nan() {
        return 0.0;
    }
    (ratio * 100.0).clamp(0.0, 100.0)
}

/// The progress of a goal: its key results' percentages weighted by their weights,
/// rounded to a whole percent; `fallback` (its latest check-in's) without key results.
#[must_use]
pub fn goal_percent(key_results: &[KeyResultView], fallback: u8) -> u8 {
    let (weighted, weights) = key_results
        .iter()
        .filter(|kr| kr.weight.is_finite() && kr.weight > 0.0)
        .fold((0.0_f64, 0.0_f64), |(sum, weights), kr| {
            (sum + kr.progress_percent * kr.weight, weights + kr.weight)
        });
    if weights <= 0.0 {
        return fallback.min(100);
    }
    let percent = (weighted / weights).round();
    // The whole percent it is: the largest of 0..=100 not over it, with no cast.
    (0_u8..=100)
        .rev()
        .find(|whole| f64::from(*whole) <= percent)
        .unwrap_or(0)
}
