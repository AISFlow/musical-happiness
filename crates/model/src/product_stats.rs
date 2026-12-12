//! Cookieless, de-identified daily product statistics types.
//!
//! [`ProductStatMetric`] and [`ProductStatBucket`] define closed sets mirrored by
//! PostgreSQL `CHECK` constraints on `product_daily_stats (day, metric, bucket, count)`.
//! No column or struct here holds any identifier, address, email, IP, or free text.
//!
//! [`ProductStatMetric`] is the single place to extend when adding a new product
//! statistic.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::PeriodYm;

/// Milliseconds in one UTC calendar day.
const MILLIS_PER_DAY: i64 = 24 * 60 * 60 * 1_000;

/// Minimum number of organizations required in a cell before its count is stored; any
/// cell counting fewer than this is stored as suppressed (`None` / `NULL`).
pub const PRODUCT_STATS_SUPPRESSION_THRESHOLD: u32 = 5;

/// Default number of UTC days returned by the operator statistics endpoint.
pub const PRODUCT_STATS_DEFAULT_DAYS: u32 = 30;

/// Maximum number of UTC days requested in one operator statistics query.
pub const PRODUCT_STATS_MAX_DAYS: u32 = 90;

/// A parsed UTC calendar day (`YYYY-MM-DD`) used for daily product statistics and
/// activity retention windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UtcDay(jiff::civil::Date);

/// Text or timestamp that is not a valid UTC calendar day (`YYYY-MM-DD`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid UTC day {0:?}")]
pub struct ParseUtcDayError(String);

impl UtcDay {
    /// Converts an epoch-millisecond timestamp into its UTC calendar day.
    ///
    /// # Errors
    ///
    /// Returns [`ParseUtcDayError`] if `millis` is outside `jiff::Timestamp`'s range.
    pub fn of_millis(millis: i64) -> Result<Self, ParseUtcDayError> {
        let ts = jiff::Timestamp::from_millisecond(millis)
            .map_err(|_| ParseUtcDayError(format!("{millis} ms")))?;
        Ok(Self::from(ts))
    }

    /// Returns the UTC calendar day `days` before this day, or `None` if out of range.
    #[must_use]
    pub fn minus_days(self, days: i64) -> Option<Self> {
        let span = jiff::Span::new().try_days(days).ok()?;
        let date = self.0.checked_sub(span).ok()?;
        (1..=9999).contains(&date.year()).then_some(Self(date))
    }

    /// Returns the epoch milliseconds of this day's midnight, UTC: the day of any year
    /// it holds, [`PeriodYm`]'s or not.
    ///
    /// # Errors
    ///
    /// Returns [`ParseUtcDayError`] if that instant is outside `jiff::Timestamp`'s range.
    pub fn midnight_millis(self) -> Result<i64, ParseUtcDayError> {
        Ok(jiff::tz::Offset::UTC
            .to_timestamp(self.0.at(0, 0, 0, 0))
            .map_err(|_| ParseUtcDayError(self.to_string()))?
            .as_millisecond())
    }

    /// Returns this UTC day's [`PeriodYm`] and half-open `[start_ms, end_ms)`
    /// epoch-millisecond window.
    ///
    /// # Errors
    ///
    /// Returns [`ParseUtcDayError`] if the day falls outside [`PeriodYm`]'s supported years.
    pub fn window(self) -> Result<(PeriodYm, i64, i64), ParseUtcDayError> {
        let start_ms = self.midnight_millis()?;
        let period =
            PeriodYm::of_millis(start_ms).map_err(|_| ParseUtcDayError(self.to_string()))?;
        Ok((period, start_ms, start_ms.saturating_add(MILLIS_PER_DAY)))
    }
}

impl From<jiff::Timestamp> for UtcDay {
    fn from(ts: jiff::Timestamp) -> Self {
        Self(jiff::tz::Offset::UTC.to_datetime(ts).date())
    }
}

impl fmt::Display for UtcDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02}",
            self.0.year(),
            self.0.month(),
            self.0.day()
        )
    }
}

impl FromStr for UtcDay {
    type Err = ParseUtcDayError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if !crate::is_calendar_date(text) {
            return Err(ParseUtcDayError(text.to_owned()));
        }
        text.parse::<jiff::civil::Date>()
            .map(Self)
            .map_err(|_| ParseUtcDayError(text.to_owned()))
    }
}

impl Serialize for UtcDay {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for UtcDay {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Closed set of de-identified daily product metrics across live shared organizations.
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
    /// Live shared organizations grouped by tier.
    OrgsByTier,
    /// Live shared organizations grouped by storage utilization bucket.
    StorageUtilization,
    /// Live shared organizations grouped by monthly form submission utilization bucket.
    FormsUtilization,
    /// Live shared organizations grouped by monthly workspace mail utilization bucket.
    MailUtilization,
    /// Live shared organizations with intake form activity on that UTC day.
    ActiveOrgsForms,
    /// Live shared organizations with MCP tool activity on that UTC day.
    ActiveOrgsMcp,
    /// Live shared organizations with WebDAV activity on that UTC day.
    ActiveOrgsWebdav,
    /// Shared organizations that completed EDU self-service verification on that UTC day.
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
    ActiveOrgsWebdav => "active_orgs_webdav",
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
    /// Tier bucket: `edu_pro`.
    #[serde(rename = "edu_pro")]
    EduPro,
    /// Tier bucket: `team`.
    #[serde(rename = "team")]
    Team,
    /// Tier bucket: `team_pro`.
    #[serde(rename = "team_pro")]
    TeamPro,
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
    EduPro => "edu_pro",
    Team => "team",
    TeamPro => "team_pro",
    Enterprise => "enterprise",
    Pct0To25 => "0_25",
    Pct25To50 => "25_50",
    Pct50To75 => "50_75",
    Pct75To90 => "75_90",
    Pct90To100 => "90_100",
    Over100 => "over_100",
    All => "all",
);

const TIER_BUCKETS: [ProductStatBucket; 6] = [
    ProductStatBucket::Free,
    ProductStatBucket::Edu,
    ProductStatBucket::EduPro,
    ProductStatBucket::Team,
    ProductStatBucket::TeamPro,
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
            Self::ActiveOrgsForms
            | Self::ActiveOrgsMcp
            | Self::ActiveOrgsWebdav
            | Self::EduConversions => &TOTAL_BUCKETS,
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

/// Applies primary k-anonymity cell suppression (`k >= 5`): counts strictly below 5 become
/// `None`.
#[must_use]
pub fn suppress_below_k(count: i64) -> Option<i64> {
    if count >= i64::from(PRODUCT_STATS_SUPPRESSION_THRESHOLD) {
        Some(count)
    } else {
        None
    }
}

/// Applies primary (`count < 5`) and secondary k-anonymity suppression to a bucket
/// partition of one metric.
///
/// Whenever the suppressed non-zero cells sum to `1..5`, the smallest published cell
/// (`>= 5`) is also suppressed until the total hidden count is `0` or `>= 5`, preventing
/// recovery of a suppressed cell by subtracting published cells from a partition total.
#[must_use]
pub fn suppress_partition(
    raw: &[(ProductStatBucket, i64)],
) -> Vec<(ProductStatBucket, Option<i64>)> {
    let threshold = i64::from(PRODUCT_STATS_SUPPRESSION_THRESHOLD);
    let mut out: Vec<(ProductStatBucket, Option<i64>)> = raw
        .iter()
        .map(|&(bucket, count)| (bucket, suppress_below_k(count)))
        .collect();
    let mut hidden: i64 = raw
        .iter()
        .zip(&out)
        .filter(|(_, (_, published))| published.is_none())
        .map(|((_, count), _)| (*count).max(0))
        .sum();
    while hidden > 0 && hidden < threshold {
        let Some((idx, smallest)) = out
            .iter()
            .enumerate()
            .filter_map(|(idx, (_, published))| published.map(|count| (idx, count)))
            .min_by_key(|&(_, count)| count)
        else {
            break;
        };
        out[idx].1 = None;
        hidden = hidden.saturating_add(smallest);
    }
    out
}

/// Product surfaces tracked per shared organization per UTC day for daily active-org
/// counts. Never written for personal spaces or diaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrgActivitySurface {
    /// Public intake form submission.
    Forms,
    /// Shared-organization MCP workspace tool invocation.
    Mcp,
    /// Shared-organization WebDAV request.
    Webdav,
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
    Webdav => "webdav",
);

/// One row of `product_daily_stats`: a UTC day, a metric, a bucket, and its count
/// (`null` when fewer than 5 organizations fall in the cell or secondary suppression hides
/// the cell).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProductDailyStat {
    /// UTC calendar day (`YYYY-MM-DD`).
    #[schema(value_type = String)]
    pub day: UtcDay,
    /// Which aggregate metric this row measures.
    pub metric: ProductStatMetric,
    /// Which closed bucket within `metric`.
    pub bucket: ProductStatBucket,
    /// Count of organizations when published (`>= 5`); `null` when suppressed.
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
mod tests;
