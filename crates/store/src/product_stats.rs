//! Cookieless, de-identified daily product statistics (`product_daily_stats`) and
//! per-day surface activity markers (`org_daily_activity`).
//!
//! All counts in `product_daily_stats` are computed from database state (never client
//! beacons or cookies), apply k >= 5 cell suppression (`NULL` when fewer than 5
//! organizations fall in a cell), are idempotent per UTC day (`ON CONFLICT DO UPDATE`),
//! and never read diary content or diary activity.

use std::collections::BTreeMap;

use fvoci_model::{
    OrgActivitySurface, PeriodYm, ProductDailyStat, ProductStatBucket, ProductStatMetric, TimeZone,
    day_at, suppress_below_k, utc_day_window,
};

use crate::Store;
use crate::db::{Id, Param, Scope, Time};
use crate::error::StoreError;

/// Records that `org_id` was active on `surface` on the UTC day of `at`, inside an
/// existing transaction. Never called for diaries.
pub(crate) async fn record_activity_in_tx(
    scope: &mut Scope<'_>,
    org_id: &str,
    surface: OrgActivitySurface,
    at: i64,
) -> Result<(), StoreError> {
    let Some(day) = day_at(at, &TimeZone::default()) else {
        return Ok(());
    };
    let mut sql = scope.sql("INSERT INTO org_daily_activity (org_id, day, surface) VALUES (");
    sql.changing_no_access()
        .bind(Id(org_id))
        .push_bind(", ", day.as_str())
        .push("::date")
        .push_bind(", ", surface.as_str())
        .push(") ON CONFLICT (org_id, day, surface) DO NOTHING");
    scope.execute(sql).await?;
    Ok(())
}

impl Store {
    /// Marks the handle's organization active on `surface` on the UTC calendar day of
    /// `at` (`ON CONFLICT DO NOTHING`). Never called for diaries.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn record_org_daily_activity(
        &self,
        surface: OrgActivitySurface,
        at: i64,
    ) -> Result<(), StoreError> {
        self.with_write_conn(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            record_activity_in_tx(scope, &org_id, surface, at).await
        })
        .await
    }

    /// Computes and idempotently stores all [`ProductStatMetric`] rows for UTC calendar
    /// `day` (`YYYY-MM-DD`) in `product_daily_stats`.
    ///
    /// Cells counting fewer than 5 organizations are stored as `NULL` (suppressed).
    /// Diaries and diary activity are never read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on SQL failure, or [`StoreError::Corrupt`] if
    /// `day` is not a valid `YYYY-MM-DD` date.
    #[expect(
        clippy::disallowed_methods,
        reason = "daily aggregate product statistics scan across organizations"
    )]
    pub async fn compute_product_daily_stats(
        &self,
        day: &str,
        server_max_org_storage_bytes: u64,
    ) -> Result<(), StoreError> {
        let (period, start_ms, end_ms) = day_window(day)?;
        self.system()
            .transaction(async |scope| {
                let mut counts: BTreeMap<(ProductStatMetric, ProductStatBucket), i64> =
                    BTreeMap::new();
                count_orgs_by_tier(scope, &mut counts).await?;
                count_storage_utilization(scope, server_max_org_storage_bytes, &mut counts).await?;
                count_monthly_utilization(scope, &period, &mut counts).await?;
                count_active_surface(
                    scope,
                    day,
                    OrgActivitySurface::Forms,
                    ProductStatMetric::ActiveOrgsForms,
                    &mut counts,
                )
                .await?;
                count_active_surface(
                    scope,
                    day,
                    OrgActivitySurface::Mcp,
                    ProductStatMetric::ActiveOrgsMcp,
                    &mut counts,
                )
                .await?;
                count_edu_conversions(scope, start_ms, end_ms, &mut counts).await?;
                upsert_daily_stats(scope, day, &counts).await
            })
            .await
    }

    /// Lists stored `product_daily_stats` rows from `since_day` (`YYYY-MM-DD`, inclusive)
    /// onwards, newest day first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn product_daily_stats(
        &self,
        since_day: &str,
    ) -> Result<Vec<ProductDailyStat>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT day::text, metric, bucket, count FROM product_daily_stats \
                 WHERE day >= ",
            );
            sql.bind(since_day)
                .push("::date ORDER BY day DESC, metric ASC, bucket ASC");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| {
                    let metric: ProductStatMetric = row.text(1)?.parse().map_err(
                        |error: fvoci_model::ParseProductStatMetricError| StoreError::Corrupt {
                            column: "metric",
                            reason: error.to_string(),
                        },
                    )?;
                    let bucket: ProductStatBucket = row.text(2)?.parse().map_err(
                        |error: fvoci_model::ParseProductStatBucketError| StoreError::Corrupt {
                            column: "bucket",
                            reason: error.to_string(),
                        },
                    )?;
                    Ok(ProductDailyStat {
                        day: row.text(0)?,
                        metric,
                        bucket,
                        count: row.opt_int(3)?,
                    })
                })
                .collect()
        })
        .await
    }
}

/// Parses `YYYY-MM-DD` into its UTC month (`PeriodYm`) and `[start_ms, end_ms)` window.
fn day_window(day: &str) -> Result<(PeriodYm, i64, i64), StoreError> {
    utc_day_window(day).map_err(|reason| StoreError::Corrupt {
        column: "day",
        reason,
    })
}

async fn count_orgs_by_tier(
    scope: &mut Scope<'_>,
    counts: &mut BTreeMap<(ProductStatMetric, ProductStatBucket), i64>,
) -> Result<(), StoreError> {
    let sql = scope.sql(
        "SELECT e.tier, COUNT(*)::bigint FROM organizations AS o \
         JOIN org_entitlements AS e ON e.org_id = o.id \
         WHERE o.deleted_at IS NULL AND NOT o.is_system \
         GROUP BY e.tier",
    );
    for row in scope.fetch_all(sql).await? {
        let bucket: ProductStatBucket =
            row.text(0)?
                .parse()
                .map_err(
                    |error: fvoci_model::ParseProductStatBucketError| StoreError::Corrupt {
                        column: "tier",
                        reason: error.to_string(),
                    },
                )?;
        counts.insert((ProductStatMetric::OrgsByTier, bucket), row.int(1)?);
    }
    Ok(())
}

async fn count_storage_utilization(
    scope: &mut Scope<'_>,
    server_max_org_storage_bytes: u64,
    counts: &mut BTreeMap<(ProductStatMetric, ProductStatBucket), i64>,
) -> Result<(), StoreError> {
    let ceiling = i64::try_from(server_max_org_storage_bytes).unwrap_or(i64::MAX);
    let mut sql = scope.sql(
        "SELECT \
         (COALESCE(f.bytes, 0) + COALESCE(fv.bytes, 0) + COALESCE(u.bytes, 0))::bigint AS used, \
         LEAST(",
    );
    sql.bind(ceiling).push(
        ", COALESCE(e.max_storage_bytes, t.max_storage_bytes, ",
    )
    .bind(ceiling)
    .push(
        "))::bigint AS cap \
         FROM organizations AS o \
         JOIN org_entitlements AS e ON e.org_id = o.id \
         JOIN entitlement_tiers AS t ON t.tier = e.tier \
         LEFT JOIN (SELECT org_id, SUM(size)::bigint AS bytes FROM files GROUP BY org_id) AS f \
           ON f.org_id = o.id \
         LEFT JOIN (SELECT org_id, SUM(size)::bigint AS bytes FROM file_versions GROUP BY org_id) AS fv \
           ON fv.org_id = o.id \
         LEFT JOIN (SELECT org_id, SUM(size)::bigint AS bytes FROM uploads WHERE closed_at IS NULL GROUP BY org_id) AS u \
           ON u.org_id = o.id \
         WHERE o.deleted_at IS NULL AND NOT o.is_system",
    );
    for row in scope.fetch_all(sql).await? {
        let used = u64::try_from(row.int(0)?).unwrap_or(0);
        let cap = u64::try_from(row.int(1)?).unwrap_or(0);
        let bucket = ProductStatBucket::of_utilization(used, cap);
        *counts
            .entry((ProductStatMetric::StorageUtilization, bucket))
            .or_default() += 1;
    }
    Ok(())
}

async fn count_monthly_utilization(
    scope: &mut Scope<'_>,
    period: &PeriodYm,
    counts: &mut BTreeMap<(ProductStatMetric, ProductStatBucket), i64>,
) -> Result<(), StoreError> {
    let period_text = period.to_string();
    let mut sql = scope.sql(
        "SELECT COALESCE(u.form_submissions, 0)::bigint, \
         COALESCE(e.form_submissions_per_month, t.form_submissions_per_month), \
         COALESCE(u.workspace_mail, 0)::bigint, \
         COALESCE(e.workspace_mail_per_month, t.workspace_mail_per_month) \
         FROM organizations AS o \
         JOIN org_entitlements AS e ON e.org_id = o.id \
         JOIN entitlement_tiers AS t ON t.tier = e.tier \
         LEFT JOIN org_usage AS u ON u.org_id = o.id AND u.period_ym = ",
    );
    sql.bind(period_text.as_str())
        .push(" WHERE o.deleted_at IS NULL AND NOT o.is_system AND o.kind = 'shared'");
    for row in scope.fetch_all(sql).await? {
        if let Some(forms_cap) = row.opt_int(1)? {
            let used = u64::try_from(row.int(0)?).unwrap_or(0);
            let cap = u64::try_from(forms_cap).unwrap_or(0);
            let bucket = ProductStatBucket::of_utilization(used, cap);
            *counts
                .entry((ProductStatMetric::FormsUtilization, bucket))
                .or_default() += 1;
        }
        if let Some(mail_cap) = row.opt_int(3)? {
            let used = u64::try_from(row.int(2)?).unwrap_or(0);
            let cap = u64::try_from(mail_cap).unwrap_or(0);
            let bucket = ProductStatBucket::of_utilization(used, cap);
            *counts
                .entry((ProductStatMetric::MailUtilization, bucket))
                .or_default() += 1;
        }
    }
    Ok(())
}

async fn count_active_surface(
    scope: &mut Scope<'_>,
    day: &str,
    surface: OrgActivitySurface,
    metric: ProductStatMetric,
    counts: &mut BTreeMap<(ProductStatMetric, ProductStatBucket), i64>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "SELECT COUNT(DISTINCT a.org_id)::bigint FROM org_daily_activity AS a \
         JOIN organizations AS o ON o.id = a.org_id \
         WHERE a.day = ",
    );
    sql.bind(day)
        .push("::date")
        .push_bind(" AND a.surface = ", surface.as_str())
        .push(" AND o.deleted_at IS NULL AND NOT o.is_system");
    let count: i64 = scope.first(sql).await?.unwrap_or(0);
    counts.insert((metric, ProductStatBucket::All), count);
    Ok(())
}

async fn count_edu_conversions(
    scope: &mut Scope<'_>,
    start_ms: i64,
    end_ms: i64,
    counts: &mut BTreeMap<(ProductStatMetric, ProductStatBucket), i64>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "SELECT COUNT(DISTINCT ev.org_id)::bigint FROM edu_verifications AS ev \
         JOIN organizations AS o ON o.id = ev.org_id \
         WHERE ev.verified_at >= ",
    );
    sql.bind(Time(start_ms))
        .push_bind(" AND ev.verified_at < ", Time(end_ms))
        .push(" AND o.deleted_at IS NULL AND NOT o.is_system");
    let count: i64 = scope.first(sql).await?.unwrap_or(0);
    counts.insert(
        (ProductStatMetric::EduConversions, ProductStatBucket::All),
        count,
    );
    Ok(())
}

async fn upsert_daily_stats(
    scope: &mut Scope<'_>,
    day: &str,
    counts: &BTreeMap<(ProductStatMetric, ProductStatBucket), i64>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("INSERT INTO product_daily_stats (day, metric, bucket, count) VALUES ");
    let mut first = true;
    for metric in ProductStatMetric::ALL {
        for &bucket in metric.buckets() {
            if !first {
                sql.push(", ");
            }
            first = false;
            let raw = counts.get(&(metric, bucket)).copied().unwrap_or(0);
            let stored = suppress_below_k(raw);
            sql.push("(")
                .bind(day)
                .push("::date")
                .push_bind(", ", metric.as_str())
                .push_bind(", ", bucket.as_str())
                .push_bind(", ", Param::OptInt(stored))
                .push(")");
        }
    }
    sql.push(" ON CONFLICT (day, metric, bucket) DO UPDATE SET count = EXCLUDED.count");
    scope.execute(sql).await?;
    Ok(())
}
