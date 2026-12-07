use super::*;

#[test]
fn every_metric_and_bucket_round_trips() {
    for metric in ProductStatMetric::ALL {
        assert_eq!(metric.as_str().parse(), Ok(metric), "{metric:?}");
        assert!(!metric.buckets().is_empty(), "{metric:?}");
    }
    for bucket in ProductStatBucket::ALL {
        assert_eq!(bucket.as_str().parse(), Ok(bucket), "{bucket:?}");
        assert_eq!(
            serde_json::to_value(bucket).expect("bucket json"),
            serde_json::Value::from(bucket.as_str()),
            "{bucket:?}"
        );
    }
    for surface in OrgActivitySurface::ALL {
        assert_eq!(surface.as_str().parse(), Ok(surface), "{surface:?}");
    }
}

#[test]
fn utilization_buckets_match_exact_boundaries() {
    for (used, cap, expected) in [
        (0, 100, ProductStatBucket::Pct0To25),
        (24, 100, ProductStatBucket::Pct0To25),
        (25, 100, ProductStatBucket::Pct25To50),
        (49, 100, ProductStatBucket::Pct25To50),
        (50, 100, ProductStatBucket::Pct50To75),
        (74, 100, ProductStatBucket::Pct50To75),
        (75, 100, ProductStatBucket::Pct75To90),
        (89, 100, ProductStatBucket::Pct75To90),
        (90, 100, ProductStatBucket::Pct90To100),
        (100, 100, ProductStatBucket::Pct90To100),
        (101, 100, ProductStatBucket::Over100),
        (0, 0, ProductStatBucket::Pct0To25),
        (1, 0, ProductStatBucket::Over100),
        (u64::MAX, u64::MAX, ProductStatBucket::Pct90To100),
    ] {
        assert_eq!(
            ProductStatBucket::of_utilization(used, cap),
            expected,
            "{used}/{cap}"
        );
    }
}

#[test]
fn k_suppression_hides_counts_under_five() {
    for small in [0, 1, 2, 3, 4] {
        assert_eq!(suppress_below_k(small), None, "{small}");
    }
    for shown in [5, 6, 100] {
        assert_eq!(suppress_below_k(shown), Some(shown), "{shown}");
    }
}

#[test]
fn secondary_suppression_prevents_complementary_subtraction() {
    // 1 FREE + 5 TEAM: TEAM (smallest published cell) must also be suppressed.
    let one_free_five_team = suppress_partition(&[
        (ProductStatBucket::Free, 1),
        (ProductStatBucket::Edu, 0),
        (ProductStatBucket::Team, 5),
        (ProductStatBucket::Enterprise, 0),
    ]);
    assert_eq!(
        one_free_five_team,
        [
            (ProductStatBucket::Free, None),
            (ProductStatBucket::Edu, None),
            (ProductStatBucket::Team, None),
            (ProductStatBucket::Enterprise, None),
        ]
    );

    // 1 FREE + 2 EDU + 5 TEAM + 7 ENTERPRISE: hidden sum is 3 (< 5), so TEAM (5) is
    // suppressed (new hidden sum = 8 >= 5) while ENTERPRISE (7) stays published.
    let mixed = suppress_partition(&[
        (ProductStatBucket::Free, 1),
        (ProductStatBucket::Edu, 2),
        (ProductStatBucket::Team, 5),
        (ProductStatBucket::Enterprise, 7),
    ]);
    assert_eq!(
        mixed,
        [
            (ProductStatBucket::Free, None),
            (ProductStatBucket::Edu, None),
            (ProductStatBucket::Team, None),
            (ProductStatBucket::Enterprise, Some(7)),
        ]
    );

    // 3 FREE + 2 EDU + 5 TEAM: hidden sum is already 5 (>= 5), so TEAM stays published.
    let hidden_at_k = suppress_partition(&[
        (ProductStatBucket::Free, 3),
        (ProductStatBucket::Edu, 2),
        (ProductStatBucket::Team, 5),
        (ProductStatBucket::Enterprise, 0),
    ]);
    assert_eq!(
        hidden_at_k,
        [
            (ProductStatBucket::Free, None),
            (ProductStatBucket::Edu, None),
            (ProductStatBucket::Team, Some(5)),
            (ProductStatBucket::Enterprise, None),
        ]
    );

    // 5 FREE + 0 everywhere else: hidden sum is 0, so FREE stays published.
    let exact_five = suppress_partition(&[
        (ProductStatBucket::Free, 5),
        (ProductStatBucket::Edu, 0),
        (ProductStatBucket::Team, 0),
        (ProductStatBucket::Enterprise, 0),
    ]);
    assert_eq!(
        exact_five,
        [
            (ProductStatBucket::Free, Some(5)),
            (ProductStatBucket::Edu, None),
            (ProductStatBucket::Team, None),
            (ProductStatBucket::Enterprise, None),
        ]
    );
}

#[test]
fn utc_day_parses_orders_subtracts_and_computes_window() {
    let day: UtcDay = "2026-12-06".parse().expect("valid day");
    let prev = day.minus_days(1).expect("yesterday");
    assert_eq!(prev.to_string(), "2026-12-05");
    assert!(prev < day);
    let (period, start_ms, end_ms) = day.window().expect("window");
    assert_eq!(period.to_string(), "2026-12");
    assert_eq!(start_ms, 1_796_515_200_000);
    assert_eq!(end_ms - start_ms, MILLIS_PER_DAY);
    assert_eq!(UtcDay::of_millis(start_ms), Ok(day));
    assert_eq!(
        UtcDay::from(jiff::Timestamp::from_millisecond(start_ms).expect("ts")),
        day
    );
    assert_eq!(serde_json::to_value(day).expect("json"), "2026-12-06");
    assert_eq!(
        serde_json::from_value::<UtcDay>(serde_json::json!("2026-12-06")).expect("de"),
        day
    );
    for bad in ["", "2026-12-6", "2026-02-30", "yesterday"] {
        assert!(bad.parse::<UtcDay>().is_err(), "{bad:?}");
    }
}
