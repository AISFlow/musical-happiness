//! Per-organization trash and unreferenced-file retention cutoffs.

use fvoci_model::{EntitlementMode, OrgKind, Tier};

use crate::db::{Sql, Time};

/// Seconds in one UTC day (`24 * 60 * 60`), matching `MILLIS_PER_DAY` in `fvoci-server`.
const SECONDS_PER_DAY: i64 = 86_400;

/// Which timestamps qualify for trash purge or unreferenced-file collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrashCutoff {
    /// Fixed server-wide cutoff (`ts < cutoff`), used when entitlements are off or
    /// when a caller supplies an explicit cutoff.
    Before(i64),
    /// Per-organization resolved `trash_retention_days` evaluated at `now`
    /// (milliseconds since the Unix epoch). Shared organizations use
    /// `COALESCE(oe.trash_retention_days, et.trash_retention_days)` (`NULL` = indefinite,
    /// never purged); personal spaces use `FREE`'s `trash_retention_days`.
    ByPlan { now: i64 },
}

impl TrashCutoff {
    /// Selects fixed server-wide retention when plans are off, and per-organization
    /// retention evaluated at `now` when plans are on.
    pub(crate) fn for_mode(mode: EntitlementMode, now: i64, default_retention_millis: i64) -> Self {
        match mode {
            EntitlementMode::Off => Self::Before(now.saturating_sub(default_retention_millis)),
            EntitlementMode::On => Self::ByPlan { now },
        }
    }

    /// Pushes a SQL predicate onto `sql` that matches rows whose `ts_col` has aged past
    /// the effective retention cutoff for `org_col`.
    pub(crate) fn push_expired(self, sql: &mut Sql, org_col: &'static str, ts_col: &'static str) {
        match self {
            Self::Before(cutoff) => {
                sql.push([ts_col, " < "]).bind(Time(cutoff));
            }
            Self::ByPlan { now } => {
                sql.push([ts_col, " < "])
                    .bind(Time(now))
                    .push(
                        " AND EXISTS (\
                         SELECT 1 FROM organizations AS _o \
                         LEFT JOIN org_entitlements AS _oe ON _oe.org_id = _o.id \
                         LEFT JOIN entitlement_tiers AS _et ON _et.tier = _oe.tier \
                         JOIN entitlement_tiers AS _ft ON _ft.tier = ",
                    )
                    .bind(Tier::Free.as_str())
                    .push([" WHERE _o.id = ", org_col, " AND (CASE WHEN _o.kind = "])
                    .bind(OrgKind::Personal.as_str())
                    .push(
                        " THEN _ft.trash_retention_days \
                          ELSE COALESCE(_oe.trash_retention_days, _et.trash_retention_days) \
                          END) IS NOT NULL AND EXTRACT(EPOCH FROM (",
                    )
                    .bind(Time(now))
                    .push([" - ", ts_col, ")) > (CASE WHEN _o.kind = "])
                    .bind(OrgKind::Personal.as_str())
                    .push(
                        " THEN _ft.trash_retention_days \
                          ELSE COALESCE(_oe.trash_retention_days, _et.trash_retention_days) \
                          END)::bigint * ",
                    )
                    .bind(SECONDS_PER_DAY)
                    .push(")");
            }
        }
    }
}

/// SQL expression selecting the resolved `trash_retention_days::bigint` for organization
/// alias `o` joined via [`push_org_retention_joins`].
pub(crate) const ORG_RETENTION_DAYS_EXPR: &str = "(CASE WHEN o.kind = 'personal' \
     THEN _ft.trash_retention_days \
     ELSE COALESCE(_oe.trash_retention_days, _et.trash_retention_days) END)::bigint";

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
