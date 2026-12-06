//! Cookieless, de-identified daily product statistics types.
//!
//! [`ProductStatMetric`] and [`ProductStatBucket`] define closed sets mirrored by
//! PostgreSQL `CHECK` constraints on `product_daily_stats (day, metric, bucket, count)`.
//! No column or struct here holds any identifier, address, email, IP, or free text.
//!
//! [`ProductStatMetric`] is the single place to extend when adding a new product
//! statistic (for example, Wave 25A adds `ActiveOrgsWebdav`).

use serde::{Deserialize, Serialize};

use crate::PeriodYm;

/// Milliseconds in one UTC calendar day.
const MILLIS_PER_DAY: i64 = 24 * 60 * 60 * 1_000;

/// Minimum number of organizations required in a cell before its count is stored; any
/// cell counting fewer than this is stored as suppressed (`None` / `NULL`).
pub const PRODUCT_STATS_SUPPRESSION_THRESHOLD: i64 = 5;

/// Default number of UTC days returned by the operator statistics endpoint.
pub const PRODUCT_STATS_DEFAULT_DAYS: u32 = 30;

/// Maximum number of UTC days requested in one operator statistics query.
pub const PRODUCT_STATS_MAX_DAYS: u32 = 90;

/// Closed set of de-identified daily product metrics.
///
/// Wave 25A extends this single enum to add WebDAV daily active organizations.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ProductStatMetric {
    /// Live non-system organizations grouped by tier.
    OrgsByTier,
    /// Live non-system organizations grouped by storage utilization bucket.
    StorageUtilization,
    /// Live shared organizations grouped by monthly form submission utilization bucket.
    FormsUtilization,
    /// Live shared organizations grouped by monthly workspace mail utilization bucket.
    MailUtilization,
    /// Live non-system organizations with intake form activity on that UTC day.
    ActiveOrgsForms,
    /// Live non-system organizations with non-diary MCP tool activity on that UTC day.
    ActiveOrgsMcp,
    /// Organizations that completed EDU self-service verification on that UTC day.
    EduConversions,
}

/// Text that names no product statistics metric.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no product statistics metric is called {0:?}")]
pub struct ParseProductStatMetricError(String);

words!(
    ProductStatMetric,
    ParseProductStatMetricError,
    OrgsByTier => "orgs_by_tier",
    StorageUtilization => "storage_utilization",
    FormsUtilization => "forms_utilization",
    MailUtilization => "mail_utilization",
    ActiveOrgsForms => "active_orgs_forms",
    ActiveOrgsMcp => "active_orgs_mcp",
    EduConversions => "edu_conversions",
);

/// Closed set of buckets for [`ProductStatMetric`].
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
pub enum ProductStatBucket {
    /// Tier bucket: `free`.
    #[serde(rename = "free")]
    Free,
    /// Tier bucket: `edu`.
    #[serde(rename = "edu")]
    Edu,
    /// Tier bucket: `team`.
    #[serde(rename = "team")]
    Team,
    /// Tier bucket: `enterprise`.
    #[serde(rename = "enterprise")]
    Enterprise,
    /// Utilization bucket: `[0%, 25%)`.
    #[serde(rename = "0_25")]
    Pct0To25,
    /// Utilization bucket: `[25%, 50%)`.
    #[serde(rename = "25_50")]
    Pct25To50,
    /// Utilization bucket: `[50%, 75%)`.
    #[serde(rename = "50_75")]
    Pct50To75,
    /// Utilization bucket: `[75%, 90%)`.
    #[serde(rename = "75_90")]
    Pct75To90,
    /// Utilization bucket: `[90%, 100%]`.
    #[serde(rename = "90_100")]
    Pct90To100,
    /// Utilization bucket: strictly over `100%`.
    #[serde(rename = "over_100")]
    Over100,
    /// Unbucketed daily total (`all`).
    #[serde(rename = "all")]
    All,
}

/// Text that names no product statistics bucket.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no product statistics bucket is called {0:?}")]
pub struct ParseProductStatBucketError(String);

words!(
    ProductStatBucket,
    ParseProductStatBucketError,
    Free => "free",
    Edu => "edu",
    Team => "team",
    Enterprise => "enterprise",
    Pct0To25 => "0_25",
    Pct25To50 => "25_50",
    Pct50To75 => "50_75",
    Pct75To90 => "75_90",
    Pct90To100 => "90_100",
    Over100 => "over_100",
    All => "all",
);

const TIER_BUCKETS: [ProductStatBucket; 4] = [
    ProductStatBucket::Free,
    ProductStatBucket::Edu,
    ProductStatBucket::Team,
    ProductStatBucket::Enterprise,
];

const UTILIZATION_BUCKETS: [ProductStatBucket; 6] = [
    ProductStatBucket::Pct0To25,
    ProductStatBucket::Pct25To50,
    ProductStatBucket::Pct50To75,
    ProductStatBucket::Pct75To90,
    ProductStatBucket::Pct90To100,
    ProductStatBucket::Over100,
];

const TOTAL_BUCKETS: [ProductStatBucket; 1] = [ProductStatBucket::All];

impl ProductStatMetric {
    /// The closed set of buckets valid for this metric.
    #[must_use]
    pub const fn buckets(self) -> &'static [ProductStatBucket] {
        match self {
            Self::OrgsByTier => &TIER_BUCKETS,
            Self::StorageUtilization | Self::FormsUtilization | Self::MailUtilization => {
                &UTILIZATION_BUCKETS
            }
            Self::ActiveOrgsForms | Self::ActiveOrgsMcp | Self::EduConversions => &TOTAL_BUCKETS,
        }
    }
}

impl ProductStatBucket {
    /// Maps a usage ratio `used / cap` into a utilization bucket using exact integer math.
    ///
    /// - `0% <= ratio < 25%` -> `0_25`
    /// - `25% <= ratio < 50%` -> `25_50`
    /// - `50% <= ratio < 75%` -> `50_75`
    /// - `75% <= ratio < 90%` -> `75_90`
    /// - `90% <= ratio <= 100%` -> `90_100`
    /// - `ratio > 100%` -> `over_100`
    #[must_use]
    pub fn of_utilization(used: u64, cap: u64) -> Self {
        if cap == 0 {
            return if used > 0 {
                Self::Over100
            } else {
                Self::Pct0To25
            };
        }
        let used = u128::from(used);
        let cap = u128::from(cap);
        if used > cap {
            Self::Over100
        } else if used * 100 >= cap * 90 {
            Self::Pct90To100
        } else if used * 100 >= cap * 75 {
            Self::Pct75To90
        } else if used * 100 >= cap * 50 {
            Self::Pct50To75
        } else if used * 100 >= cap * 25 {
            Self::Pct25To50
        } else {
            Self::Pct0To25
        }
    }
}

/// Applies k-anonymity cell suppression (`k >= 5`): counts strictly below 5 become `None`.
#[must_use]
pub const fn suppress_below_k(count: i64) -> Option<i64> {
    if count >= PRODUCT_STATS_SUPPRESSION_THRESHOLD {
        Some(count)
    } else {
        None
    }
}

/// Parses a UTC calendar day (`YYYY-MM-DD`) into its [`PeriodYm`] and half-open
/// `[start_ms, end_ms)` epoch-millisecond window.
///
/// # Errors
///
/// Returns an error message if `day` is not a valid `YYYY-MM-DD` calendar date within
/// supported years.
pub fn utc_day_window(day: &str) -> Result<(PeriodYm, i64, i64), String> {
    let parsed: jiff::civil::Date = day
        .parse()
        .map_err(|error| format!("invalid UTC day {day:?}: {error}"))?;
    let start_ms = jiff::tz::TimeZone::UTC
        .to_timestamp(parsed.at(0, 0, 0, 0))
        .map_err(|error| error.to_string())?
        .as_millisecond();
    let period = PeriodYm::of_millis(start_ms).map_err(|error| error.to_string())?;
    Ok((period, start_ms, start_ms.saturating_add(MILLIS_PER_DAY)))
}

/// Formats an epoch millisecond timestamp as a UTC calendar date (`YYYY-MM-DD`).
#[must_use]
pub fn utc_day_of(millis: i64) -> String {
    let ts = jiff::Timestamp::from_millisecond(millis).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    jiff::tz::TimeZone::UTC.to_datetime(ts).date().to_string()
}

/// Product surfaces tracked per organization per UTC day for daily active-org counts.
///
/// Never written for diaries. Wave 25A extends this with `Webdav`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrgActivitySurface {
    /// Public intake form submission.
    Forms,
    /// Non-diary MCP workspace tool invocation.
    Mcp,
}

/// Text that names no organization activity surface.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no activity surface is called {0:?}")]
pub struct ParseOrgActivitySurfaceError(String);

words!(
    OrgActivitySurface,
    ParseOrgActivitySurfaceError,
    Forms => "forms",
    Mcp => "mcp",
);

/// One row of `product_daily_stats`: a UTC day, a metric, a bucket, and its count
/// (`null` when fewer than 5 organizations fall in the cell).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProductDailyStat {
    /// UTC calendar day (`YYYY-MM-DD`).
    pub day: String,
    /// Which aggregate metric this row measures.
    pub metric: ProductStatMetric,
    /// Which closed bucket within `metric`.
    pub bucket: ProductStatBucket,
    /// Count of organizations when at least 5; `null` when suppressed (`< 5`).
    pub count: Option<i64>,
}

/// Response of `GET /api/v1/operator/stats`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperatorProductStats {
    /// Number of UTC calendar days covered.
    pub days: u32,
    /// Minimum count required per cell before a number is shown (always 5).
    pub suppression_threshold: u32,
    /// Aggregate rows, ordered newest day first then by metric and bucket.
    pub rows: Vec<ProductDailyStat>,
}

#[cfg(test)]
mod tests {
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
}
