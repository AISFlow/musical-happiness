//! An organization's plan: its row with its tier's values, read, held, made with the
//! organization, and set by an operator.

use fvoci_model::{
    EntitlementGrant, EntitlementMode, EntitlementOverrides, Entitlements, Limit, OrgKind, Tier,
};

use serde_json::{Value, json};

use crate::Store;
use crate::db::{Bound, Id, LockRank, OptId, Param, Row, RowLock, Scope, Time};
use crate::directory::org_kind;
use crate::error::StoreError;
use crate::operator_compliance::{NewOperatorAudit, record_operator_audit_in_tx};

/// What a plan is read from, in [`plan_from_row`]'s order: the organization, its tier and
/// who set it, whether an operator may set it, then the values of the tier and the
/// overrides, each in the order of [`fvoci_model::Capability::ALL`].
const PLAN_COLUMNS: &str = "e.org_id, o.kind, o.name, e.tier, e.alpha_early_adopter, \
     e.granted_by, e.granted_at, e.reason, \
     (o.kind = 'shared' AND NOT o.is_system AND o.deleted_at IS NULL), \
     t.max_members, t.max_storage_bytes, t.max_file_bytes, t.form_submissions_per_month, \
     t.workspace_mail_per_month, t.can_require_sso, t.max_api_tokens_per_member, \
     t.max_org_webhooks, t.can_hide_form_badge, t.can_export_audit_log, t.can_edit_hwp_studio, \
     e.max_members, e.max_storage_bytes, e.max_file_bytes, e.form_submissions_per_month, \
     e.workspace_mail_per_month, e.can_require_sso, e.max_api_tokens_per_member, \
     e.max_org_webhooks, e.can_hide_form_badge, e.can_export_audit_log, e.can_edit_hwp_studio";

/// The tables of [`PLAN_COLUMNS`], up to the organization's identifier.
const PLAN_FROM: &str = " FROM org_entitlements AS e \
     JOIN entitlement_tiers AS t ON t.tier = e.tier \
     JOIN organizations AS o ON o.id = e.org_id WHERE e.org_id = ";

/// Where the values of the tier start among [`PLAN_COLUMNS`]; the overrides follow them.
const TIER_VALUES_AT: usize = 9;

/// An organization's plan as it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgPlan {
    /// The organization.
    pub org_id: String,
    /// Its kind: a space is bounded in storage alone.
    pub kind: OrgKind,
    /// Its name.
    pub name: String,
    /// Its tier.
    pub tier: Tier,
    /// Whether it is on TEAM as an early adopter of the alpha.
    pub alpha_early_adopter: bool,
    /// Who set the plan last, if an operator did.
    pub granted_by: Option<String>,
    /// When the plan was set last: when the organization was made, at first.
    pub granted_at: i64,
    /// Why it was set last; empty for the plan an organization starts on.
    pub reason: String,
    /// Whether an operator may set it: one people work in together, no system's, in use.
    pub grantable: bool,
    /// What its tier grants.
    pub tier_values: Entitlements,
    /// What takes the place of those.
    pub overrides: EntitlementOverrides,
}

impl OrgPlan {
    /// What the organization may use under `mode`, before the server's own limits.
    #[must_use]
    pub fn resolve(&self, mode: EntitlementMode) -> Entitlements {
        Entitlements::resolve(mode, self.kind, &self.tier_values, &self.overrides)
    }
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

impl Store {
    /// Every tier row from `entitlement_tiers`, ordered by [`Tier::ALL`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, or [`StoreError::Corrupt`] if a
    /// stored tier name or capability value cannot be decoded.
    pub async fn entitlement_tiers(&self) -> Result<Vec<(Tier, Entitlements)>, StoreError> {
        self.with_conn(async |scope| {
            let sql = scope.sql(
                "SELECT tier, max_members, max_storage_bytes, max_file_bytes, \
                 form_submissions_per_month, workspace_mail_per_month, can_require_sso, \
                 max_api_tokens_per_member, max_org_webhooks, can_hide_form_badge, \
                 can_export_audit_log, can_edit_hwp_studio FROM entitlement_tiers",
            );
            let mut rows = scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| {
                    let tier: Tier =
                        row.text(0)?
                            .parse()
                            .map_err(|error: fvoci_model::ParseTierError| StoreError::Corrupt {
                                column: "tier",
                                reason: error.to_string(),
                            })?;
                    Ok((tier, tier_values(row, 1)?))
                })
                .collect::<Result<Vec<_>, StoreError>>()?;
            rows.sort_by_key(|(tier, _)| {
                Tier::ALL
                    .iter()
                    .position(|each| each == tier)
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
    /// record, in one transaction; and returns the plan as it is then. `None`, with
    /// nothing written, if an operator may not set it ([`OrgPlan::grantable`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails; nothing is written then.
    pub async fn grant_plan(&self, grant: &PlanGrant<'_>) -> Result<Option<OrgPlan>, StoreError> {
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
                return Ok(None);
            };
            if !current.grantable {
                return Ok(None);
            }
            let tier = grant.grant.tier_over(current.tier);
            write_grant(scope, &org_id, grant, tier).await?;
            let set = read_plan(scope, &org_id, PlanRead::Read).await?;
            // The record says the plan before and after, as they were in this
            // transaction: a grant that keeps the tier, or the alpha's, says which.
            let mut audit = grant.audit.clone();
            audit.detail = json!({"before": recorded(&current), "after": recorded(&set)});
            record_operator_audit_in_tx(scope, &audit).await?;
            Ok(Some(set))
        })
        .await
    }
}

/// What the record of a grant says of a plan.
fn recorded(plan: &OrgPlan) -> Value {
    json!({
        "tier": plan.tier.as_str(),
        "alphaEarlyAdopter": plan.alpha_early_adopter,
        "overrides": plan.overrides,
    })
}

/// Writes `grant` with `tier` to the plan of `org_id`, held already.
async fn write_grant(
    scope: &mut Scope<'_>,
    org_id: &str,
    grant: &PlanGrant<'_>,
    tier: Tier,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let set = grant.grant;
    let overrides = &set.overrides;
    let mut sql = scope.sql("UPDATE org_entitlements SET tier = ");
    sql.bind(tier.as_str())
        .push_bind(", alpha_early_adopter = ", set.alpha_early_adopter)
        .push_bind(
            ", granted_by = ",
            OptId(grant.granted_by.unwrap_or_default()),
        )
        .push_bind(", granted_at = ", Time(now))
        .push_bind(", reason = ", set.reason.as_str())
        .push_bind(", max_members = ", count(overrides.max_members)?)
        .push_bind(
            ", max_storage_bytes = ",
            count(overrides.max_storage_bytes)?,
        )
        .push_bind(", max_file_bytes = ", count(overrides.max_file_bytes)?)
        .push_bind(
            ", form_submissions_per_month = ",
            count(overrides.form_submissions_per_month)?,
        )
        .push_bind(
            ", workspace_mail_per_month = ",
            count(overrides.workspace_mail_per_month)?,
        )
        .push_bind(", can_require_sso = ", flag(overrides.can_require_sso))
        .push_bind(
            ", max_api_tokens_per_member = ",
            count(overrides.max_api_tokens_per_member)?,
        )
        .push_bind(", max_org_webhooks = ", count(overrides.max_org_webhooks)?)
        .push_bind(
            ", can_hide_form_badge = ",
            flag(overrides.can_hide_form_badge),
        )
        .push_bind(
            ", can_export_audit_log = ",
            flag(overrides.can_export_audit_log),
        )
        .push_bind(
            ", can_edit_hwp_studio = ",
            flag(overrides.can_edit_hwp_studio),
        )
        .push_bind(" WHERE org_id = ", Id(org_id));
    scope.execute(sql).await?;
    Ok(())
}

/// An override of a number, as a `bigint` that may be `NULL`.
fn count(value: Option<u64>) -> Result<Param, StoreError> {
    let value = value
        .map(i64::try_from)
        .transpose()
        .map_err(|error| StoreError::Corrupt {
            column: "(parameter)",
            reason: error.to_string(),
        })?;
    Ok(Param::OptInt(value))
}

/// An override of a flag, as a `boolean` that may be `NULL`.
const fn flag(value: Option<bool>) -> Param {
    Param::OptBool(value)
}

/// Starts the plan of the organization `org`, made in this transaction: FREE, set by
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
pub(super) enum PlanRead {
    /// As it is.
    Read,
    /// Held against any change but a read to the end of the transaction (`FOR NO KEY
    /// UPDATE`, [`LockRank::OrgPlan`]), by what counts against it.
    Held,
}

/// Whether `org_id` is a live grantable organization currently eligible for EDU self-service
/// (FREE tier only; EDU never replaces TEAM or ENTERPRISE).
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
        .push(", alpha_early_adopter = false, granted_by = NULL")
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
    let mut sql = scope.sql(["SELECT ", PLAN_COLUMNS, PLAN_FROM]);
    sql.bind(Id(org_id));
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

fn plan_from_row(row: &Row) -> Result<OrgPlan, StoreError> {
    let tier = row.text(3)?;
    Ok(OrgPlan {
        org_id: row.id(0)?,
        kind: org_kind(row, 1)?,
        name: row.text(2)?,
        tier: tier
            .parse()
            .map_err(|error: fvoci_model::ParseTierError| StoreError::Corrupt {
                column: "tier",
                reason: error.to_string(),
            })?,
        alpha_early_adopter: row.bool(4)?,
        granted_by: row.opt_id(5)?,
        granted_at: row.time(6)?,
        reason: row.text(7)?,
        grantable: row.bool(8)?,
        tier_values: tier_values(row, TIER_VALUES_AT)?,
        overrides: overrides(row, TIER_VALUES_AT + 11)?,
    })
}

/// A number of a capability at `index`: `NULL` is none.
fn number(row: &Row, index: usize) -> Result<Option<u64>, StoreError> {
    row.opt_int(index)?
        .map(u64::try_from)
        .transpose()
        .map_err(|error| StoreError::Corrupt {
            column: "(a capability)",
            reason: error.to_string(),
        })
}

/// The values of a tier, from `at` on.
fn tier_values(row: &Row, at: usize) -> Result<Entitlements, StoreError> {
    let limit = |offset: usize| number(row, at + offset).map(Limit::of);
    Ok(Entitlements {
        max_members: limit(0)?,
        max_storage_bytes: limit(1)?,
        max_file_bytes: limit(2)?,
        form_submissions_per_month: limit(3)?,
        workspace_mail_per_month: limit(4)?,
        can_require_sso: row.bool(at + 5)?,
        max_api_tokens_per_member: limit(6)?,
        max_org_webhooks: limit(7)?,
        can_hide_form_badge: row.bool(at + 8)?,
        can_export_audit_log: row.bool(at + 9)?,
        can_edit_hwp_studio: row.bool(at + 10)?,
    })
}

/// The overrides of a plan, from `at` on.
fn overrides(row: &Row, at: usize) -> Result<EntitlementOverrides, StoreError> {
    Ok(EntitlementOverrides {
        max_members: number(row, at)?,
        max_storage_bytes: number(row, at + 1)?,
        max_file_bytes: number(row, at + 2)?,
        form_submissions_per_month: number(row, at + 3)?,
        workspace_mail_per_month: number(row, at + 4)?,
        can_require_sso: row.opt_bool(at + 5)?,
        max_api_tokens_per_member: number(row, at + 6)?,
        max_org_webhooks: number(row, at + 7)?,
        can_hide_form_badge: row.opt_bool(at + 8)?,
        can_export_audit_log: row.opt_bool(at + 9)?,
        can_edit_hwp_studio: row.opt_bool(at + 10)?,
    })
}
