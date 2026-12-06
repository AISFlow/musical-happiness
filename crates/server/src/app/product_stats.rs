//! Cookieless, de-identified daily product statistics (`product_daily_stats`) and
//! non-diary MCP daily activity recording.
//!
//! All counts are computed directly from database state on the server: no client beacon,
//! no cookie, no event stream, and no diary table is ever read or written.

use fvoci_model::{
    OperatorProductStats, OrgActivitySurface, PRODUCT_STATS_MAX_DAYS,
    PRODUCT_STATS_SUPPRESSION_THRESHOLD, utc_day_of,
};

use super::App;
use crate::auth::now_millis;
use crate::error::AppError;

/// Milliseconds in one UTC calendar day.
const MILLIS_PER_DAY: i64 = 24 * 60 * 60 * 1000;

impl App {
    /// Best-effort recording of one non-diary MCP tool call for the handle's organization
    /// on the current UTC day. Logs a warning on failure rather than failing the MCP call.
    pub(crate) async fn record_mcp_daily_activity(&self) {
        if let Err(error) = self
            .store()
            .record_org_daily_activity(OrgActivitySurface::Mcp, now_millis())
            .await
        {
            tracing::warn!(%error, "unable to record MCP daily organization activity");
        }
    }

    /// Computes and upserts every closed-set `product_daily_stats` row for UTC `day`
    /// (`YYYY-MM-DD`). Idempotent per day (`ON CONFLICT ... DO UPDATE`).
    ///
    /// # Errors
    ///
    /// Returns an error if `day` is invalid or the database computation fails.
    pub async fn compute_product_daily_stats(&self, day: &str) -> Result<(), AppError> {
        self.store()
            .compute_product_daily_stats(day, self.config().max_org_storage_bytes)
            .await?;
        Ok(())
    }

    /// Periodic housekeeping entry point: recomputes today's UTC `product_daily_stats`
    /// rows when this server holds the server lock, logging any failure for the next run.
    pub async fn refresh_product_daily_stats_upkeep(&self) {
        if !self.holds_server_lock() {
            return;
        }
        let today = utc_day_of(now_millis());
        if let Err(error) = self.compute_product_daily_stats(&today).await {
            tracing::error!(%error, day = %today, "unable to compute product daily statistics");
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
        let now = now_millis();
        let to_day = utc_day_of(now);
        let span_days = i64::from(days.saturating_sub(1));
        let from_day = utc_day_of(now.saturating_sub(span_days.saturating_mul(MILLIS_PER_DAY)));
        let rows = self
            .store()
            .product_daily_stats(&from_day)
            .await?
            .into_iter()
            .filter(|row| row.day <= to_day)
            .collect();
        Ok(OperatorProductStats {
            days,
            suppression_threshold: u32::try_from(PRODUCT_STATS_SUPPRESSION_THRESHOLD).unwrap_or(5),
            rows,
        })
    }
}
