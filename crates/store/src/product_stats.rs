//! Cookieless, de-identified daily product statistics (`product_daily_stats`) and
//! per-day shared-organization surface activity markers (`org_daily_activity`).
//!
//! All counts in `product_daily_stats` are computed from database state across live
//! shared organizations only (never personal spaces, diaries, client beacons, or cookies),
//! apply primary and secondary k >= 5 cell suppression (`NULL` when fewer than 5
//! organizations fall in a cell or when needed to prevent complementary subtraction), and
//! are idempotent per UTC day (`ON CONFLICT DO UPDATE`).

use std::collections::BTreeMap;

use fvoci_model::PeriodYm;
use fvoci_model::product_stats::{
    OrgActivitySurface, ParseOrgActivitySurfaceError, ParseProductStatBucketError,
    ParseProductStatMetricError, ProductDailyStat, ProductStatBucket, ProductStatMetric, UtcDay,
    suppress_partition,
};

use crate::Store;
use crate::db::{Id, Param, Scope, Time};
use crate::error::StoreError;

/// Records that `org_id` was active on `surface` on the UTC day of `at`, inside an
/// existing transaction. Writes nothing for personal spaces, deleted organizations, or
/// system organizations.
pub(crate) async fn record_activity_in_tx(
    scope: &mut Scope<'_>,
    org_id: &str,
    surface: OrgActivitySurface,
    at: i64,
) -> Result<(), StoreError> {
    let day = UtcDay::of_millis(at).map_err(|_| StoreError::TimeOutOfRange(at))?;
    let mut sql = scope.sql("INSERT INTO org_daily_activity (org_id, day, surface) SELECT o.id, ");
    sql.changing_no_access()
        .bind(day)
        .push_bind(", ", surface.as_str())
        .push_bind(" FROM organizations AS o WHERE o.id = ", Id(org_id))
        .push(
            " AND o.kind = 'shared' AND o.deleted_at IS NULL AND NOT o.is_system \
             ON CONFLICT (org_id, day, surface) DO NOTHING",
        );
    scope.execute(sql).await?;
    Ok(())
}

impl Store {
    /// Marks the handle's shared organization active on `surface` on the UTC calendar day
    /// of `at` (`ON CONFLICT DO NOTHING`). Personal spaces record nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`], [`StoreError::TimeOutOfRange`], or
    /// [`StoreError::Database`].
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

    /// Removes `org_daily_activity` rows strictly older than `before` (UTC calendar day).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the delete fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "activity retention sweep prunes expired daily markers across organizations"
    )]
    pub async fn prune_org_daily_activity(&self, before: UtcDay) -> Result<u64, StoreError> {
        self.system()
            .with_write_conn(async |scope| {
                let mut sql = scope.sql("DELETE FROM org_daily_activity WHERE day < ");
                sql.changing_no_access().bind(before);
                scope.execute(sql).await
            })
            .await
    }

    /// Computes and idempotently stores all [`ProductStatMetric`] rows for UTC calendar
    /// `day` in `product_daily_stats` across live shared organizations.
    ///
    /// Applies primary and secondary k >= 5 suppression so no cell or subtraction reveals
    /// fewer than 5 organizations. Personal spaces and diaries are never included.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on SQL failure, or [`StoreError::Corrupt`] if
    /// `day` falls outside supported period years.
    #[expect(
        clippy::disallowed_methods,
        reason = "daily aggregate product statistics scan across organizations"
    )]
    pub async fn compute_product_daily_stats(
        &self,
        day: UtcDay,
        server_max_org_storage_bytes: u64,
    ) -> Result<(), StoreError> {
        let (period, start_ms, end_ms) = day.window().map_err(|error| StoreError::Corrupt {
            column: "day",
            reason: error.to_string(),
        })?;
        self.system()
            .transaction(async |scope| {
                let mut counts: BTreeMap<(ProductStatMetric, ProductStatBucket), i64> =
                    BTreeMap::new();
                count_orgs_by_tier(scope, &mut counts).await?;
                count_storage_utilization(scope, server_max_org_storage_bytes, &mut counts).await?;
                count_monthly_utilization(scope, &period, &mut counts).await?;
                count_active_surfaces(scope, day, &mut counts).await?;
                count_edu_conversions(scope, start_ms, end_ms, &mut counts).await?;
                upsert_daily_stats(scope, day, &counts).await
            })
            .await
    }

    /// Lists stored `product_daily_stats` rows from `since_day` (inclusive) onwards, newest
    /// day first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn product_daily_stats(
        &self,
        since_day: UtcDay,
    ) -> Result<Vec<ProductDailyStat>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope
                .sql("SELECT day, metric, bucket, count FROM product_daily_stats WHERE day >= ");
            sql.bind(since_day)
                .push(" ORDER BY day DESC, metric ASC, bucket ASC");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| {
                    let day = row.utc_day(0)?;
                    let metric: ProductStatMetric =
                        row.text(1)?
                            .parse()
                            .map_err(|error: ParseProductStatMetricError| StoreError::Corrupt {
                                column: "metric",
                                reason: error.to_string(),
                            })?;
                    let bucket: ProductStatBucket =
                        row.text(2)?
                            .parse()
                            .map_err(|error: ParseProductStatBucketError| StoreError::Corrupt {
                                column: "bucket",
                                reason: error.to_string(),
                            })?;
                    Ok(ProductDailyStat {
                        day,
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

async fn count_orgs_by_tier(
    scope: &mut Scope<'_>,
    counts: &mut BTreeMap<(ProductStatMetric, ProductStatBucket), i64>,
) -> Result<(), StoreError> {
    let sql = scope.sql(
        "SELECT e.tier, COUNT(*)::bigint FROM organizations AS o \
         JOIN org_entitlements AS e ON e.org_id = o.id \
         WHERE o.deleted_at IS NULL AND NOT o.is_system AND o.kind = 'shared' \
         GROUP BY e.tier",
    );
    for row in scope.fetch_all(sql).await? {
        let bucket: ProductStatBucket =
            row.text(0)?
                .parse()
                .map_err(|error: ParseProductStatBucketError| StoreError::Corrupt {
                    column: "tier",
                    reason: error.to_string(),
                })?;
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
        "SELECT (COALESCE(s.used_bytes, 0) + COALESCE(s.reserved_bytes, 0))::bigint AS used, \
         LEAST(",
    );
    sql.bind(ceiling)
        .push(
            ", COALESCE(e.max_storage_bytes, \
             CASE WHEN e.billing_mode = 'per_seat' AND e.licensed_seats IS NOT NULL \
                  AND t.per_seat_storage_bytes IS NOT NULL \
                  AND e.licensed_seats < t.per_seat_break_even_seats \
             THEN LEAST(e.licensed_seats::numeric * t.per_seat_storage_bytes::numeric, \
                  COALESCE(t.max_storage_bytes::numeric, \
                  e.licensed_seats::numeric * t.per_seat_storage_bytes::numeric))::bigint \
             ELSE t.max_storage_bytes END, ",
        )
        .bind(ceiling)
        .push(
            "))::bigint AS cap \
             FROM organizations AS o \
             JOIN org_entitlements AS e ON e.org_id = o.id \
             JOIN entitlement_tiers AS t ON t.tier = e.tier \
             LEFT JOIN org_storage AS s ON s.org_id = o.id \
             WHERE o.deleted_at IS NULL AND NOT o.is_system AND o.kind = 'shared'",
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
         COALESCE(e.form_submissions_per_month, \
           CASE WHEN e.billing_mode = 'per_seat' AND e.licensed_seats IS NOT NULL \
                AND t.per_seat_forms_per_month IS NOT NULL \
                AND e.licensed_seats < t.per_seat_break_even_seats \
           THEN LEAST(e.licensed_seats::numeric * t.per_seat_forms_per_month::numeric, \
                COALESCE(t.form_submissions_per_month::numeric, \
                e.licensed_seats::numeric * t.per_seat_forms_per_month::numeric))::bigint \
           ELSE t.form_submissions_per_month END), \
         COALESCE(u.workspace_mail, 0)::bigint, \
         COALESCE(e.workspace_mail_per_month, \
           CASE WHEN e.billing_mode = 'per_seat' AND e.licensed_seats IS NOT NULL \
                AND t.per_seat_mail_per_month IS NOT NULL \
                AND e.licensed_seats < t.per_seat_break_even_seats \
           THEN LEAST(e.licensed_seats::numeric * t.per_seat_mail_per_month::numeric, \
                COALESCE(t.workspace_mail_per_month::numeric, \
                e.licensed_seats::numeric * t.per_seat_mail_per_month::numeric))::bigint \
           ELSE t.workspace_mail_per_month END) \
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

/// The metric that counts the organizations active on `surface` in a day.
fn active_orgs_metric(surface: OrgActivitySurface) -> ProductStatMetric {
    match surface {
        OrgActivitySurface::Forms => ProductStatMetric::ActiveOrgsForms,
        OrgActivitySurface::Mcp => ProductStatMetric::ActiveOrgsMcp,
        OrgActivitySurface::Webdav => ProductStatMetric::ActiveOrgsWebdav,
    }
}

/// The shared organizations active on each surface on `day`, in one statement: the
/// key of `org_daily_activity` names an organization once a day on a surface.
async fn count_active_surfaces(
    scope: &mut Scope<'_>,
    day: UtcDay,
    counts: &mut BTreeMap<(ProductStatMetric, ProductStatBucket), i64>,
) -> Result<(), StoreError> {
    for surface in [
        OrgActivitySurface::Forms,
        OrgActivitySurface::Mcp,
        OrgActivitySurface::Webdav,
    ] {
        counts.insert((active_orgs_metric(surface), ProductStatBucket::All), 0);
    }
    let mut sql = scope.sql(
        "SELECT a.surface, COUNT(*)::bigint FROM org_daily_activity AS a \
         JOIN organizations AS o ON o.id = a.org_id \
         WHERE a.day = ",
    );
    sql.bind(day).push(
        " AND o.deleted_at IS NULL AND NOT o.is_system AND o.kind = 'shared' GROUP BY a.surface",
    );
    for row in scope.fetch_all(sql).await? {
        let surface: OrgActivitySurface =
            row.text(0)?
                .parse()
                .map_err(|error: ParseOrgActivitySurfaceError| StoreError::Corrupt {
                    column: "org_daily_activity.surface",
                    reason: error.to_string(),
                })?;
        counts.insert(
            (active_orgs_metric(surface), ProductStatBucket::All),
            row.int(1)?,
        );
    }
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
        .push(" AND o.deleted_at IS NULL AND NOT o.is_system AND o.kind = 'shared'");
    let count: i64 = scope.first(sql).await?.unwrap_or(0);
    counts.insert(
        (ProductStatMetric::EduConversions, ProductStatBucket::All),
        count,
    );
    Ok(())
}

async fn upsert_daily_stats(
    scope: &mut Scope<'_>,
    day: UtcDay,
    counts: &BTreeMap<(ProductStatMetric, ProductStatBucket), i64>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("INSERT INTO product_daily_stats (day, metric, bucket, count) VALUES ");
    sql.changing_no_access();
    let mut first = true;
    for metric in ProductStatMetric::ALL {
        let raw: Vec<(ProductStatBucket, i64)> = metric
            .buckets()
            .iter()
            .map(|&bucket| (bucket, counts.get(&(metric, bucket)).copied().unwrap_or(0)))
            .collect();
        for (bucket, stored) in suppress_partition(&raw) {
            if !first {
                sql.push(", ");
            }
            first = false;
            sql.push("(")
                .bind(day)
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
