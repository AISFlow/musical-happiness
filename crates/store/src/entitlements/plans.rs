//! An organization's plan: its row with its tier's values and orthogonal billing mode,
//! read, held, made with the organization, and set by an operator.

use fvoci_model::{
    BillingMode, BillingSelection, EntitlementGrant, EntitlementMode, EntitlementOverrides,
    Entitlements, InvalidBillingSelection, OrgKind, PerSeatScaling, Tier,
};
use serde_json::{Value, json};

use super::rows::{
    PLAN_COLUMN_COUNT, PLAN_FROM, PLAN_SELECT_PARTS, TIERS_SELECT_PARTS, TierRow, plan_from_row,
    tier_row_from_row, write_grant,
};
use crate::Store;
use crate::db::{Bound, Id, LockRank, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::operator_compliance::{NewOperatorAudit, record_operator_audit_in_tx};

/// An organization's plan as it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgPlan {
    /// The organization.
    pub org_id: String,
    /// Its kind: a space is bounded in storage, file size, and retention alone.
    pub kind: OrgKind,
    /// Its name.
    pub name: String,
    /// Its tier.
    pub tier: Tier,
    /// Orthogonal billing mode (`flat` or `per_seat`).
    pub billing_mode: BillingMode,
    /// Licensed seat count (`Some(1..break_even)` when `per_seat`, `None` when `flat`).
    pub licensed_seats: Option<u32>,
    /// Whether it is on a paid tier as an early adopter of the alpha.
    pub alpha_early_adopter: bool,
    /// Who set the plan last, if an operator did.
    pub granted_by: Option<String>,
    /// When the plan was set last: when the organization was made, at first.
    pub granted_at: i64,
    /// Why it was set last; empty for the plan an organization starts on.
    pub reason: String,
    /// Whether an operator may set it: one people work in together, no system's, in use.
    pub grantable: bool,
    /// Per-seat pool scaling parameters of its tier, if the tier supports per-seat billing.
    pub per_seat: Option<PerSeatScaling>,
    /// What its tier grants at flat rate.
    pub tier_values: Entitlements,
    /// What takes the place of those.
    pub overrides: EntitlementOverrides,
}

impl OrgPlan {
    /// Stored billing axis as a [`BillingSelection`].
    #[must_use]
    pub const fn billing(&self) -> BillingSelection {
        BillingSelection::from_stored(self.billing_mode, self.licensed_seats)
    }

    /// What the organization may use under `mode`, before the server's own limits.
    #[must_use]
    pub fn resolve(&self, mode: EntitlementMode) -> Entitlements {
        Entitlements::resolve(
            mode,
            self.kind,
            &self.tier_values,
            self.billing(),
            self.per_seat,
            &self.overrides,
        )
    }
}

/// An organization's stored plan together with its EDU verification facts, read in a single
/// SQL statement so tier, `edu_verified_at`, and `has_pending_edu_request` share one snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgPlanEduSnapshot {
    /// The organization's stored plan.
    pub plan: OrgPlan,
    /// When the organization completed EDU self-service verification, if ever.
    pub edu_verified_at: Option<i64>,
    /// Whether the organization has an actionable pending EDU verification request at `now`.
    pub has_pending_edu_request: bool,
}

/// What an operator sets of an organization's plan, and the record of it.
#[derive(Debug, Clone, Copy)]
pub struct PlanGrant<'a> {
    /// The plan, checked.
    pub grant: &'a EntitlementGrant,
    /// The operator, if a person.
    pub granted_by: Option<&'a str>,
    /// The record of `operator_audit_log`, written in the same transaction, whose
    /// `detail` is the plan before the grant and after it (`before`, `after`).
    pub audit: &'a NewOperatorAudit<'a>,
}

/// Outcome of [`Store::grant_plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanGrantOutcome {
    /// Plan was updated and recorded in `operator_audit_log`.
    Granted(Box<OrgPlan>),
    /// Organization does not exist or is not grantable (personal, system, or deleted).
    NotGrantable,
    /// Requested billing mode or seat count is invalid for the resulting tier.
    InvalidBilling(InvalidBillingSelection),
}

impl Store {
    /// Every tier row from `entitlement_tiers`, ordered by [`Tier::ALL`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, or [`StoreError::Corrupt`] if a
    /// stored tier name or capability value cannot be decoded.
    pub async fn entitlement_tiers(&self) -> Result<Vec<TierRow>, StoreError> {
        self.with_conn(async |scope| {
            let sql = scope.sql(TIERS_SELECT_PARTS);
            let mut rows = scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(tier_row_from_row)
                .collect::<Result<Vec<_>, StoreError>>()?;
            rows.sort_by_key(|row| {
                Tier::ALL
                    .iter()
                    .position(|each| *each == row.tier)
                    .unwrap_or(usize::MAX)
            });
            Ok(rows)
        })
        .await
    }

    /// The plan of the handle's organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none,
    /// [`StoreError::NotFound`] if the organization has no plan to read (none is taken
    /// for FREE), and [`StoreError::Database`] if the query fails.
    pub async fn org_plan(&self) -> Result<OrgPlan, StoreError> {
        self.with_conn(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            read_plan(scope, &org_id, PlanRead::Read).await
        })
        .await
    }

    /// The plan of the handle's organization together with `edu_verified_at` and whether
    /// an actionable EDU verification request is pending at `now`, read in one SQL snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none,
    /// [`StoreError::NotFound`] if the organization has no plan, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn org_plan_with_edu(&self, now: i64) -> Result<OrgPlanEduSnapshot, StoreError> {
        self.with_conn(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            let mut sql = scope.sql(PLAN_SELECT_PARTS);
            sql.push(
                ", (SELECT ev.verified_at FROM edu_verifications AS ev WHERE ev.org_id = e.org_id), \
                 EXISTS (SELECT 1 FROM edu_verification_requests AS r WHERE r.org_id = e.org_id",
            );
            crate::edu::push_pending_edu_conditions(&mut sql, now);
            sql.push(")").push(PLAN_FROM).bind(Id(&org_id));
            let row = scope
                .fetch_optional(sql)
                .await?
                .ok_or_else(|| StoreError::not_found("organization plan"))?;
            Ok(OrgPlanEduSnapshot {
                plan: plan_from_row(&row)?,
                edu_verified_at: row.opt_time(PLAN_COLUMN_COUNT)?,
                has_pending_edu_request: row.bool(PLAN_COLUMN_COUNT + 1)?,
            })
        })
        .await
    }

    /// The plan of the handle's organization as an operator sees it, if an operator may
    /// set it ([`OrgPlan::grantable`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn operator_org_plan(&self) -> Result<Option<OrgPlan>, StoreError> {
        self.with_conn(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            let plan = read_plan_if_any(scope, &org_id, PlanRead::Read).await?;
            Ok(plan.filter(|plan| plan.grantable))
        })
        .await
    }

    /// Sets the plan of the handle's organization as an operator grants it, with its
    /// record, in one transaction; and returns the plan as it is then. Auto-snaps
    /// `per_seat` counts at or above the target tier's `per_seat_break_even_seats` to
    /// `flat`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails; nothing is written then.
    pub async fn grant_plan(&self, grant: &PlanGrant<'_>) -> Result<PlanGrantOutcome, StoreError> {
        self.transaction(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            if let Some(grantor_id) = grant.granted_by.filter(|id| !id.is_empty()) {
                // Hold the grantor's account before `org_entitlements` (Users < OrgPlan) so
                // the FK check on `granted_by` cannot deadlock with `issue_api_token`.
                let mut sql = scope.sql("SELECT 1 FROM users WHERE id = ");
                sql.bind(Id(grantor_id));
                scope
                    .hold(LockRank::Users, grantor_id, sql, RowLock::KeyShare)
                    .await?;
            }
            let Some(current) = read_plan_if_any(scope, &org_id, PlanRead::Held).await? else {
                return Ok(PlanGrantOutcome::NotGrantable);
            };
            if !current.grantable {
                return Ok(PlanGrantOutcome::NotGrantable);
            }
            let tier = grant.grant.tier_over(current.tier);
            let break_even = read_tier_break_even(scope, tier).await?;
            let billing =
                match grant
                    .grant
                    .billing_over(current.tier, current.billing(), tier, break_even)
                {
                    Ok(billing) => billing,
                    Err(invalid) => return Ok(PlanGrantOutcome::InvalidBilling(invalid)),
                };
            write_grant(scope, &org_id, grant, tier, billing).await?;
            let set = read_plan(scope, &org_id, PlanRead::Read).await?;
            update_retention_lowered_at(scope, &org_id, &current, &set).await?;
            // The record says the plan before and after, as they were in this
            // transaction: a grant that keeps the tier, or auto-snaps seats, says which.
            let mut audit = grant.audit.clone();
            audit.detail = json!({"before": recorded(&current), "after": recorded(&set)}).into();
            record_operator_audit_in_tx(scope, &audit).await?;
            Ok(PlanGrantOutcome::Granted(Box::new(set)))
        })
        .await
    }
}

/// Stamps `retention_lowered_at` when a grant shortens resolved trash retention so
/// already-trashed items keep a full non-retroactive grace window, clears it when
/// switching to indefinite (`NULL`) retention, and leaves it untouched otherwise.
async fn update_retention_lowered_at(
    scope: &mut Scope<'_>,
    org_id: &str,
    before: &OrgPlan,
    after: &OrgPlan,
) -> Result<(), StoreError> {
    let old_days = before.resolve(EntitlementMode::On).trash_retention_days;
    let new_days = after.resolve(EntitlementMode::On).trash_retention_days;
    let lowered = match (old_days, new_days) {
        (None, Some(_)) => true,
        (Some(old), Some(new)) => new < old,
        (_, None) => false,
    };
    if lowered {
        let mut sql = scope.sql("UPDATE org_entitlements SET retention_lowered_at = ");
        sql.changing_no_access()
            .bind(Time(after.granted_at))
            .push_bind(" WHERE org_id = ", Id(org_id));
        scope.execute(sql).await?;
    } else if new_days.is_none() {
        let mut sql =
            scope.sql("UPDATE org_entitlements SET retention_lowered_at = NULL WHERE org_id = ");
        sql.changing_no_access()
            .bind(Id(org_id))
            .push(" AND retention_lowered_at IS NOT NULL");
        scope.execute(sql).await?;
    }
    Ok(())
}

/// Reads `per_seat_break_even_seats` of `tier` from `entitlement_tiers`.
async fn read_tier_break_even(
    scope: &mut Scope<'_>,
    tier: Tier,
) -> Result<Option<u32>, StoreError> {
    let mut sql =
        scope.sql("SELECT per_seat_break_even_seats::bigint FROM entitlement_tiers WHERE tier = ");
    sql.bind(tier.as_str());
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Err(StoreError::Corrupt {
            column: "tier",
            reason: format!("missing entitlement_tiers row for {tier}"),
        });
    };
    row.opt_int(0)?
        .map(u32::try_from)
        .transpose()
        .map_err(|error| StoreError::Corrupt {
            column: "per_seat_break_even_seats",
            reason: error.to_string(),
        })
}

/// What the record of a grant says of a plan.
fn recorded(plan: &OrgPlan) -> Value {
    json!({
        "tier": plan.tier.as_str(),
        "billingMode": plan.billing_mode.as_str(),
        "licensedSeats": plan.licensed_seats,
        "alphaEarlyAdopter": plan.alpha_early_adopter,
        "overrides": plan.overrides,
    })
}

/// Starts the plan of the organization `org`, made in this transaction: FREE flat, set by
/// nobody, now.
pub(crate) async fn start_plan(scope: &mut Scope<'_>, org: Bound) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let mut sql = scope.sql("INSERT INTO org_entitlements (org_id, granted_at) VALUES (");
    sql.bind(org).push_bind(", ", Time(now)).push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// How a plan is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanRead {
    /// As it is.
    Read,
    /// Held against any change but a read to the end of the transaction (`FOR NO KEY
    /// UPDATE`, [`LockRank::OrgPlan`]), by what counts against it.
    Held,
}

/// Whether `org_id` is a live grantable organization currently eligible for EDU self-service
/// (FREE tier only; EDU never replaces `EDU_PRO`, TEAM, `TEAM_PRO`, or ENTERPRISE).
pub(crate) async fn can_self_verify_edu(
    scope: &mut Scope<'_>,
    org_id: &str,
) -> Result<bool, StoreError> {
    Ok(read_plan_if_any(scope, org_id, PlanRead::Read)
        .await?
        .is_some_and(|plan| plan.grantable && plan.tier.can_self_verify_edu()))
}

/// Upgrades `org_id` from FREE to EDU inside the current transaction, holding `OrgPlan`.
/// Returns `Ok(true)` if upgraded, or `Ok(false)` if not a live FREE shared organization.
pub(crate) async fn upgrade_free_to_edu(
    scope: &mut Scope<'_>,
    org_id: &str,
    now: i64,
) -> Result<bool, StoreError> {
    let Some(current) = read_plan_if_any(scope, org_id, PlanRead::Held).await? else {
        return Ok(false);
    };
    if !current.grantable || !current.tier.can_self_verify_edu() {
        return Ok(false);
    }
    let mut sql = scope.sql("UPDATE org_entitlements SET tier = ");
    sql.bind(Tier::Edu.as_str())
        .push_bind(", billing_mode = ", BillingMode::Flat.as_str())
        .push(", licensed_seats = NULL, alpha_early_adopter = false, granted_by = NULL")
        .push_bind(", granted_at = ", Time(now))
        .push_bind(", reason = ", "edu_self_service")
        .push_bind(" WHERE org_id = ", Id(org_id));
    scope.execute(sql).await?;
    Ok(true)
}

/// Counts live organizations currently holding EDU that were verified by `user_id`.
pub(crate) async fn count_active_edu_orgs_by_user(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<u64, StoreError> {
    let mut sql = scope.sql(
        "SELECT COUNT(*) FROM edu_verifications AS ev \
         JOIN organizations AS o ON o.id = ev.org_id \
         JOIN org_entitlements AS e ON e.org_id = ev.org_id \
         WHERE ev.user_id = ",
    );
    sql.bind(Id(user_id))
        .push(" AND o.deleted_at IS NULL AND NOT o.is_system")
        .push_bind(" AND e.tier = ", Tier::Edu.as_str());
    let count: i64 = scope.first(sql).await?.unwrap_or(0);
    Ok(u64::try_from(count).unwrap_or(0))
}

/// Counts live organizations currently holding EDU that were verified with `address_digest`.
pub(crate) async fn count_active_edu_orgs_by_digest(
    scope: &mut Scope<'_>,
    address_digest: &str,
) -> Result<u64, StoreError> {
    let mut sql = scope.sql(
        "SELECT COUNT(*) FROM edu_verifications AS ev \
         JOIN organizations AS o ON o.id = ev.org_id \
         JOIN org_entitlements AS e ON e.org_id = ev.org_id \
         WHERE ev.address_digest = ",
    );
    sql.bind(address_digest)
        .push(" AND o.deleted_at IS NULL AND NOT o.is_system")
        .push_bind(" AND e.tier = ", Tier::Edu.as_str());
    let count: i64 = scope.first(sql).await?.unwrap_or(0);
    Ok(u64::try_from(count).unwrap_or(0))
}

/// The plan of the organization `org_id`, read as `how` says.
///
/// # Errors
///
/// Returns [`StoreError::NotFound`] if the scope reads no plan of it: an organization
/// without one, or one the scope does not reach, is never taken for FREE.
pub(crate) async fn read_plan(
    scope: &mut Scope<'_>,
    org_id: &str,
    how: PlanRead,
) -> Result<OrgPlan, StoreError> {
    read_plan_if_any(scope, org_id, how)
        .await?
        .ok_or_else(|| StoreError::not_found("organization plan"))
}

async fn read_plan_if_any(
    scope: &mut Scope<'_>,
    org_id: &str,
    how: PlanRead,
) -> Result<Option<OrgPlan>, StoreError> {
    let mut sql = scope.sql(PLAN_SELECT_PARTS);
    sql.push(PLAN_FROM).bind(Id(org_id));
    if how == PlanRead::Held {
        let clause = scope.row_lock(LockRank::OrgPlan, org_id, RowLock::NoKeyUpdate.of("e"));
        sql.push_lock(clause);
    }
    scope
        .fetch_optional(sql)
        .await?
        .map(|row| plan_from_row(&row))
        .transpose()
}
