//! Cookieless, de-identified daily product statistics (`product_daily_stats`) and
//! shared-organization MCP daily activity recording.
//!
//! All counts are computed directly from database state on the server across live shared
//! organizations only: no client beacon, no cookie, no event stream, and no personal
//! space or diary table is ever read or written.

use fvoci_model::product_stats::{
    OperatorProductStats, OrgActivitySurface, PRODUCT_STATS_MAX_DAYS,
    PRODUCT_STATS_SUPPRESSION_THRESHOLD, UtcDay,
};

use super::App;
use crate::auth::now_millis;
use crate::error::AppError;

/// Number of trailing days of `org_daily_activity` retained to cover the recompute window
/// (today, yesterday, and one buffer day).
const ACTIVITY_RETENTION_DAYS: i64 = 2;

impl App {
    /// Best-effort recording of one successful shared-organization MCP tool call for the
    /// handle's organization on the current UTC day. Logs a warning on failure rather than
    /// failing the MCP call.
    pub(crate) async fn record_mcp_daily_activity(&self) {
        if let Err(error) = self
            .store()
            .record_org_daily_activity(OrgActivitySurface::Mcp, now_millis())
            .await
        {
            tracing::warn!(%error, "unable to record MCP daily organization activity");
        }
    }

    /// Best-effort recording of one successful shared-organization WebDAV request for the
    /// handle's organization on the current UTC day. Never records personal spaces.
    pub(crate) async fn record_webdav_daily_activity(&self) {
        if let Err(error) = self
            .store()
            .record_org_daily_activity(OrgActivitySurface::Webdav, now_millis())
            .await
        {
            tracing::warn!(%error, "unable to record WebDAV daily organization activity");
        }
    }

    /// Computes and upserts every closed-set `product_daily_stats` row for UTC `day`.
    /// Idempotent per day (`ON CONFLICT ... DO UPDATE`).
    ///
    /// # Errors
    ///
    /// Returns an error if `day` is outside supported period years or the database
    /// computation fails.
    pub async fn compute_product_daily_stats(&self, day: UtcDay) -> Result<(), AppError> {
        self.store()
            .compute_product_daily_stats(day, self.config().max_org_storage_bytes)
            .await?;
        Ok(())
    }

    /// Periodic housekeeping entry point: when this server holds the server lock,
    /// recomputes both yesterday's and today's UTC `product_daily_stats` rows (so
    /// late-evening activity before 00:00 UTC is never lost) and prunes
    /// `org_daily_activity` rows strictly older than `today - 2`.
    pub async fn refresh_product_daily_stats_upkeep(&self) {
        if !self.holds_server_lock() {
            return;
        }
        let today = UtcDay::from(jiff::Timestamp::now());
        if let Some(yesterday) = today.minus_days(1)
            && let Err(error) = self.compute_product_daily_stats(yesterday).await
        {
            tracing::error!(%error, day = %yesterday, "unable to compute yesterday's product daily statistics");
        }
        if let Err(error) = self.compute_product_daily_stats(today).await {
            tracing::error!(%error, day = %today, "unable to compute product daily statistics");
        }
        if let Some(prune_before) = today.minus_days(ACTIVITY_RETENTION_DAYS)
            && let Err(error) = self.store().prune_org_daily_activity(prune_before).await
        {
            tracing::warn!(%error, before = %prune_before, "unable to prune old organization daily activity");
        }
    }

    /// Reads the trailing `days` (`1..=90`) UTC calendar days of `product_daily_stats`
    /// for the operator `/admin` view.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `days` if outside `1..=90`, or the store's error on DB failure.
    pub async fn operator_product_stats(
        &self,
        days: u32,
    ) -> Result<OperatorProductStats, AppError> {
        if !(1..=PRODUCT_STATS_MAX_DAYS).contains(&days) {
            return Err(AppError::bad_request(format_args!(
                "days must be between 1 and {PRODUCT_STATS_MAX_DAYS}"
            ))
            .with_parameter("days"));
        }
        let to_day = UtcDay::from(jiff::Timestamp::now());
        let span_days = i64::from(days.saturating_sub(1));
        let from_day = to_day
            .minus_days(span_days)
            .ok_or_else(|| AppError::internal("product statistics date window out of range"))?;
        let rows = self
            .store()
            .product_daily_stats(from_day)
            .await?
            .into_iter()
            .filter(|row| row.day <= to_day)
            .collect();
        Ok(OperatorProductStats {
            days,
            suppression_threshold: PRODUCT_STATS_SUPPRESSION_THRESHOLD,
            rows,
        })
    }
}
