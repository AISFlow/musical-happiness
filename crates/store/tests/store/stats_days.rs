//! The days of the product statistics, bound as a `date` of any year a day holds.

use fvoci_model::product_stats::UtcDay;

use crate::common;

fn day(text: &str) -> UtcDay {
    text.parse().expect("a UTC day")
}

#[tokio::test]
async fn the_statistics_are_listed_from_a_day_past_the_last_month_of_a_period() {
    let test = common::setup().await;
    test.system()
        .execute_unchecked(
            "INSERT INTO product_daily_stats (day, metric, bucket, count) \
             VALUES ('9999-01-01', 'edu_conversions', 'all', 5)",
        )
        .await
        .expect("a row of 9999-01-01");
    for since in ["9998-12-31", "9999-01-01"] {
        let listed = test
            .product_daily_stats(day(since))
            .await
            .unwrap_or_else(|error| panic!("listed since {since}: {error}"));
        let days: Vec<String> = listed.iter().map(|row| row.day.to_string()).collect();
        assert_eq!(days, ["9999-01-01"], "since {since}");
    }
    let later = test
        .product_daily_stats(day("9999-01-02"))
        .await
        .expect("listed since 9999-01-02");
    assert!(later.is_empty(), "{later:?}");
    test.teardown().await;
}
