use super::*;

fn new_card(now: i64) -> FsrsSnapshot {
    FsrsSnapshot {
        state: FsrsState::New,
        stability: 0.0,
        difficulty: 0.0,
        elapsed_days: 0.0,
        scheduled_days: 0.0,
        reps: 0,
        lapses: 0,
        due_at: now,
        last_review_at: None,
    }
}

#[test]
fn scheduling_is_deterministic_and_monotonic_across_ratings() {
    let t0 = 1_760_000_000_000_i64;
    let card = new_card(t0);
    let p1 = preview_intervals(&card, t0, DEFAULT_DESIRED_RETENTION);
    let p2 = preview_intervals(&card, t0, DEFAULT_DESIRED_RETENTION);
    assert_eq!(p1, p2, "identical input produces identical previews");
    assert_eq!(p1.again.interval_seconds, AGAIN_STEP_SECONDS);
    assert_eq!(p1.hard.interval_seconds, NEW_HARD_STEP_SECONDS);
    assert!(p1.again.interval_seconds < p1.hard.interval_seconds);
    assert!(p1.hard.interval_seconds < p1.good.interval_seconds);
    assert!(p1.good.interval_seconds < p1.easy.interval_seconds);

    // Graduate card with Good, then advance to due date and verify Review monotonicity.
    let first = schedule_review(&card, FsrsRating::Good, t0, DEFAULT_DESIRED_RETENTION);
    assert_eq!(first.next.state, FsrsState::Review);
    assert_eq!(first.next.reps, 1);
    assert_eq!(first.next.lapses, 0);

    let t1 = first.next.due_at;
    let review_previews = preview_intervals(&first.next, t1, DEFAULT_DESIRED_RETENTION);
    assert!(review_previews.again.interval_seconds < review_previews.hard.interval_seconds);
    assert!(review_previews.hard.interval_seconds < review_previews.good.interval_seconds);
    assert!(review_previews.good.interval_seconds < review_previews.easy.interval_seconds);

    // Subsequent Good review increases stability and interval.
    let second = schedule_review(&first.next, FsrsRating::Good, t1, DEFAULT_DESIRED_RETENTION);
    assert!(second.next.stability > first.next.stability);
    assert!(second.interval_seconds > first.interval_seconds);
    assert_eq!(second.next.reps, 2);

    // Lapse from Review increments lapses and transitions to Relearning.
    let lapse = schedule_review(
        &second.next,
        FsrsRating::Again,
        second.next.due_at,
        DEFAULT_DESIRED_RETENTION,
    );
    assert_eq!(lapse.next.state, FsrsState::Relearning);
    assert_eq!(lapse.next.lapses, 1);
    assert!(lapse.next.stability <= second.next.stability);
    assert_eq!(lapse.interval_seconds, AGAIN_STEP_SECONDS);
}

#[test]
fn retrievability_matches_fsrs5_calibration_and_bounds() {
    let r_at_s = retrievability(10.0, 10.0);
    assert!((r_at_s - 0.9).abs() < 1e-9, "R(S, S) == 0.9, got {r_at_s}");
    assert_eq!(retrievability(0.0, 5.0), 1.0);
    assert_eq!(retrievability(f64::NAN, 5.0), 0.0);
    assert_eq!(retrievability(5.0, 0.0), 0.0);
}

#[test]
fn codes_round_trip_and_reject_out_of_range() {
    for state in [
        FsrsState::New,
        FsrsState::Learning,
        FsrsState::Review,
        FsrsState::Relearning,
    ] {
        assert_eq!(FsrsState::from_code(state.code()), Ok(state));
    }
    assert!(FsrsState::from_code(4).is_err());
    for rating in FsrsRating::ALL {
        assert_eq!(FsrsRating::from_code(rating.code()), Ok(rating));
    }
    assert!(FsrsRating::from_code(0).is_err());
    assert!(FsrsRating::from_code(5).is_err());
}

#[test]
fn forget_stability_applies_fsrs5_short_term_post_lapse_upper_cap() {
    let t0 = 1_760_000_000_000_i64;
    let graduated = schedule_review(
        &new_card(t0),
        FsrsRating::Good,
        t0,
        DEFAULT_DESIRED_RETENTION,
    );
    assert!((graduated.next.stability - 3.173).abs() < 1e-9);

    let after_100_days = t0 + 100 * SECONDS_PER_DAY * MILLIS_PER_SECOND;
    let lapsed = schedule_review(
        &graduated.next,
        FsrsRating::Again,
        after_100_days,
        DEFAULT_DESIRED_RETENTION,
    );
    let expected_cap =
        graduated.next.stability / (FSRS5_DEFAULT_WEIGHTS[17] * FSRS5_DEFAULT_WEIGHTS[18]).exp();
    assert!(
        (lapsed.next.stability - expected_cap).abs() < 1e-9,
        "got {}, expected {expected_cap}",
        lapsed.next.stability
    );
    assert!(
        (lapsed.next.stability - 2.254).abs() < 0.001,
        "post-lapse stability at +100d should cap near 2.254, got {}",
        lapsed.next.stability
    );
}
