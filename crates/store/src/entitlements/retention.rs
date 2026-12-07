//! Per-organization trash and unreferenced-file retention cutoffs, with non-retroactive
//! grace windows across `on <-> off` entitlement-mode switches and plan retention
//! downgrades.

use fvoci_model::{EntitlementMode, OrgKind, Tier};

use crate::Store;
use crate::db::{Scope, Sql, Time};
use crate::error::StoreError;

/// Seconds in one UTC day (`24 * 60 * 60`), matching `MILLIS_PER_DAY` in `fvoci-server`.
const SECONDS_PER_DAY: i64 = 86_400;

/// Milliseconds in one UTC day (`SECONDS_PER_DAY * 1_000`), the minimum finite retention
/// (`trash_retention_days >= 1`) used as an outer sargable B-tree prefilter.
const MILLIS_PER_DAY: i64 = SECONDS_PER_DAY * 1_000;

/// Which timestamps qualify for trash purge or unreferenced-file collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrashCutoff {
    /// Nothing qualifies (for example, a server-wide `on -> off` grace window has not
    /// yet elapsed).
    None,
    /// Fixed server-wide cutoff (`ts < cutoff`), used when entitlements are off or
    /// when a caller supplies an explicit cutoff.
    Before(i64),
    /// Per-organization resolved `trash_retention_days` evaluated at `now`
    /// (milliseconds since the Unix epoch). Shared organizations use
    /// `COALESCE(oe.trash_retention_days, et.trash_retention_days)` (`NULL` = indefinite,
    /// never purged); personal spaces use `FREE`'s `trash_retention_days`. Both
    /// `org_entitlements.retention_lowered_at` and `mode_changed_at` anchor a full
    /// non-retroactive grace window.
    ByPlan {
        now: i64,
        mode_changed_at: Option<i64>,
    },
}

impl Store {
    /// Observes the active [`EntitlementMode`] against `instance` (`id = 1`) and returns
    /// `entitlements_mode_changed_at` (milliseconds since the Unix epoch) if a real
    /// `on <-> off` mode switch has occurred.
    ///
    /// Runs a plain lock-free `SELECT` in steady state; writes only on first observation
    /// (`entitlements_mode IS NULL`, leaving `entitlements_mode_changed_at = NULL`) or
    /// when `entitlements_mode` transitions between `'off'` and `'on'`.
    pub(crate) async fn observe_entitlement_mode(
        &self,
        now: i64,
    ) -> Result<Option<i64>, StoreError> {
        let active = match self.entitlement_mode() {
            EntitlementMode::Off => "off",
            EntitlementMode::On => "on",
        };
        self.with_conn(async |scope| {
            let (db_mode, changed_at) = read_instance_entitlement_mode(scope).await?;
            if db_mode.as_deref() == Some(active) {
                return Ok(changed_at);
            }
            if db_mode.is_none() {
                let mut sql = scope.sql("UPDATE instance SET entitlements_mode = ");
                sql.changing_no_access()
                    .bind(active)
                    .push(" WHERE id = 1 AND entitlements_mode IS NULL");
                scope.execute(sql).await?;
            } else {
                let mut sql = scope.sql("UPDATE instance SET entitlements_mode = ");
                sql.changing_no_access()
                    .bind(active)
                    .push_bind(", entitlements_mode_changed_at = ", Time(now))
                    .push_bind(
                        " WHERE id = 1 AND entitlements_mode IS DISTINCT FROM ",
                        active,
                    );
                scope.execute(sql).await?;
            }
            Ok(read_instance_entitlement_mode(scope).await?.1)
        })
        .await
    }
}

async fn read_instance_entitlement_mode(
    scope: &mut Scope<'_>,
) -> Result<(Option<String>, Option<i64>), StoreError> {
    let sql = scope
        .sql("SELECT entitlements_mode, entitlements_mode_changed_at FROM instance WHERE id = 1");
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok((None, None));
    };
    Ok((row.opt_text(0)?, row.opt_time(1)?))
}

impl TrashCutoff {
    /// Observes the active mode against `instance` and returns the effective cutoff at
    /// `now`: fixed server-wide retention when plans are off (deferred while an
    /// `on -> off` grace window is active), or per-organization plan retention when on.
    pub(crate) async fn observe(
        store: &Store,
        now: i64,
        default_retention_millis: i64,
    ) -> Result<Self, StoreError> {
        let mode_changed_at = store.observe_entitlement_mode(now).await?;
        match store.entitlement_mode() {
            EntitlementMode::Off => {
                let cutoff = now.saturating_sub(default_retention_millis);
                if mode_changed_at.is_some_and(|switched_at| switched_at >= cutoff) {
                    Ok(Self::None)
                } else {
                    Ok(Self::Before(cutoff))
                }
            }
            EntitlementMode::On => Ok(Self::ByPlan {
                now,
                mode_changed_at,
            }),
        }
    }

    /// Pushes a SQL predicate onto `sql` that matches rows whose `ts_col` has aged past
    /// the effective retention cutoff and any active grace window for `org_col`.
    pub(crate) fn push_expired(self, sql: &mut Sql, org_col: &'static str, ts_col: &'static str) {
        match self {
            Self::None => {
                sql.push("FALSE");
            }
            Self::Before(cutoff) => {
                sql.push([ts_col, " < "]).bind(Time(cutoff));
            }
            Self::ByPlan {
                now,
                mode_changed_at,
            } => {
                // Every finite `trash_retention_days` is >= 1 day, so this outer bound
                // stays sargable on B-tree indexes before evaluating per-org retention.
                sql.push([ts_col, " < "])
                    .bind(Time(now.saturating_sub(MILLIS_PER_DAY)))
                    .push(
                        " AND EXISTS (\
                         SELECT 1 FROM organizations AS _o \
                         LEFT JOIN org_entitlements AS _oe ON _oe.org_id = _o.id \
                         LEFT JOIN entitlement_tiers AS _et ON _et.tier = _oe.tier \
                         JOIN entitlement_tiers AS _ft ON _ft.tier = ",
                    )
                    .bind(Tier::Free.as_str())
                    .push(" CROSS JOIN LATERAL (SELECT ");
                push_org_retention_days(sql, "_o");
                sql.push([
                    " AS days) AS _r WHERE _o.id = ",
                    org_col,
                    " AND _r.days IS NOT NULL AND ",
                    ts_col,
                    " < ",
                ])
                .bind(Time(now))
                .push(
                    " - make_interval(days => _r.days) \
                      AND (_oe.retention_lowered_at IS NULL \
                      OR _oe.retention_lowered_at < ",
                )
                .bind(Time(now))
                .push(" - make_interval(days => _r.days))");
                if let Some(switched_at) = mode_changed_at {
                    sql.push(" AND ")
                        .bind(Time(switched_at))
                        .push(" < ")
                        .bind(Time(now))
                        .push(" - make_interval(days => _r.days)");
                }
                sql.push(")");
            }
        }
    }
}

/// Pushes the SQL expression resolving `trash_retention_days` (`integer`, or `NULL` for
/// indefinite) for organization alias `org_alias` joined via [`push_org_retention_joins`].
pub(crate) fn push_org_retention_days(sql: &mut Sql, org_alias: &'static str) {
    sql.push(["CASE WHEN ", org_alias, ".kind = "])
        .bind(OrgKind::Personal.as_str())
        .push(
            " THEN _ft.trash_retention_days \
              ELSE COALESCE(_oe.trash_retention_days, _et.trash_retention_days) END",
        );
}

/// Joins `org_entitlements`, the org's tier, and the `free` tier onto an outer query
/// with organization alias `o`, for reading resolved per-organization `trash_retention_days`.
pub(crate) fn push_org_retention_joins(sql: &mut Sql) {
    sql.push(
        " LEFT JOIN org_entitlements AS _oe ON _oe.org_id = o.id \
          LEFT JOIN entitlement_tiers AS _et ON _et.tier = _oe.tier \
          JOIN entitlement_tiers AS _ft ON _ft.tier = ",
    )
    .bind(Tier::Free.as_str());
}
