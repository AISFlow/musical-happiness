//! Whether an organization requires passkeys: its administrators step up with a passkey
//! alone for what they do there (deleting it, taking that back, this policy itself, its
//! provider's and its AI assistant's secrets). An enterprise plan's to switch on; the
//! server checks the plan, the store keeps the switch.

use fvoci_model::org_deletion::OrgPasskeyPolicyChange;
use fvoci_model::passkey::{
    PASSKEY_PASSWORD_COOLDOWN_MILLIS, PasskeyMadeBy, STEP_UP_WINDOW_MILLIS, StepUp, StepUpMethod,
};
use fvoci_model::{AuditAction, EntitlementMode};

use super::record;
use crate::Store;
use crate::db::{Id, LockRank, OptTime, OrganizationHeld, RowLock, Scope, Time};
use crate::entitlements::{PlanRead, read_plan};
use crate::error::StoreError;
use crate::org_admin;

/// Why a session did not satisfy an organization's active `require_passkey` policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasskeyStepUpFailure {
    /// The session lacks a recent passkey step-up backed by an active passkey.
    Missing,
    /// The passkey used for step-up was minted with a password after `require_passkey`
    /// was enabled and is still within the 24-hour cooldown.
    Cooldown,
}

/// Verifies an organization's current `require_passkey` policy against `session_id` inside
/// an already-locked [`LockRank::Organization`] transaction, respecting
/// `Organization -> Session -> OrgPlan` lock ordering. Returns `Ok(Ok(()))` immediately when
/// `require_passkey` is off (zero lockout).
pub(crate) async fn verify_org_passkey_step_up_in_tx<'c>(
    scope: &mut Scope<'c>,
    _held: OrganizationHeld<'c>,
    actor_id: &str,
    session_id: &str,
) -> Result<Result<(), PasskeyStepUpFailure>, StoreError> {
    let mut pol_sql =
        scope.sql("SELECT require_passkey, require_passkey_at FROM organizations WHERE id = ");
    pol_sql.bind(scope.org()?);
    let Some(pol_row) = scope.fetch_optional(pol_sql).await? else {
        return Ok(Ok(()));
    };
    if !pol_row.bool(0)? {
        return Ok(Ok(()));
    }
    let required_since = pol_row.opt_time(1)?;
    let now = scope.now_millis();
    let mut sess_sql = scope
        .sql("SELECT stepped_up_at, step_up_method, step_up_passkey_id FROM sessions WHERE id = ");
    sess_sql
        .bind(Id(session_id))
        .push_bind(" AND user_id = ", Id(actor_id))
        .push_bind(" AND expires_at > ", Time(now))
        .push_lock(scope.row_lock(LockRank::Session, session_id, RowLock::Share));
    let failure = match scope.fetch_optional(sess_sql).await? {
        None => Some(PasskeyStepUpFailure::Missing),
        Some(row) => check_session_passkey(scope, actor_id, &row, required_since, now).await?,
    };
    let Some(failure) = failure else {
        return Ok(Ok(()));
    };
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::On) {
        let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
        if !read_plan(scope, &org_id, PlanRead::Held)
            .await?
            .resolve(mode)
            .can_manage_enterprise_policies
        {
            return Ok(Ok(()));
        }
    }
    Ok(Err(failure))
}

async fn check_session_passkey(
    scope: &mut Scope<'_>,
    actor_id: &str,
    row: &crate::db::Row,
    required_since: Option<i64>,
    now: i64,
) -> Result<Option<PasskeyStepUpFailure>, StoreError> {
    let step_up = match (row.opt_time(0)?, row.opt_text(1)?) {
        (Some(at), Some(method)) => Some(StepUp {
            at,
            method: method.parse().map_err(|reason| StoreError::Corrupt {
                column: "step_up_method",
                reason,
            })?,
        }),
        _ => None,
    };
    let valid_recent = step_up
        .filter(|s| s.within(now, STEP_UP_WINDOW_MILLIS))
        .is_some_and(|s| s.method == StepUpMethod::Passkey);
    let Some(passkey_id) = row.opt_id(2)? else {
        return Ok(Some(PasskeyStepUpFailure::Missing));
    };
    if !valid_recent {
        return Ok(Some(PasskeyStepUpFailure::Missing));
    }
    let mut pk_sql = scope.sql("SELECT created_at, made_by_step_up FROM user_passkeys WHERE id = ");
    pk_sql
        .bind(Id(&passkey_id))
        .push_bind(" AND user_id = ", Id(actor_id));
    let Some(pk_row) = scope.fetch_optional(pk_sql).await? else {
        return Ok(Some(PasskeyStepUpFailure::Missing));
    };
    let created_at = pk_row.time(0)?;
    let made_by =
        pk_row
            .text(1)?
            .parse::<PasskeyMadeBy>()
            .map_err(|reason| StoreError::Corrupt {
                column: "made_by_step_up",
                reason,
            })?;
    let minted_after_policy = required_since.is_none_or(|since| created_at > since);
    let in_cooldown = now.saturating_sub(created_at) < PASSKEY_PASSWORD_COOLDOWN_MILLIS;
    if made_by == PasskeyMadeBy::Password && minted_after_policy && in_cooldown {
        Ok(Some(PasskeyStepUpFailure::Cooldown))
    } else {
        Ok(None)
    }
}

/// Whether an organization requires passkeys of its administrators, and when the policy
/// was enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrgPasskeyRequirement {
    /// Passkeys are not required.
    Off,
    /// Passkeys are required; `since` is when the requirement was enabled (or `None` if
    /// recorded without a timestamp).
    Required {
        /// Milliseconds since Unix epoch when `require_passkey` was enabled.
        since: Option<i64>,
    },
}

impl Store {
    /// Whether the handle's organization requires passkeys, and when it was enabled;
    /// [`OrgPasskeyRequirement::Off`] for one there is not.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn org_passkey_requirement(&self) -> Result<OrgPasskeyRequirement, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope
                .sql("SELECT require_passkey, require_passkey_at FROM organizations WHERE id = ");
            sql.bind(scope.org()?);
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(OrgPasskeyRequirement::Off);
            };
            if row.bool(0)? {
                Ok(OrgPasskeyRequirement::Required {
                    since: row.opt_time(1)?,
                })
            } else {
                Ok(OrgPasskeyRequirement::Off)
            }
        })
        .await
    }

    /// Whether the handle's organization requires passkeys; `false` for one there is
    /// not.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn org_requires_passkey(&self) -> Result<bool, StoreError> {
        Ok(matches!(
            self.org_passkey_requirement().await?,
            OrgPasskeyRequirement::Required { .. }
        ))
    }

    /// Makes the handle's organization require passkeys, or not, for `actor_id`, its
    /// administrator, and records a change in its audit log. Says whether it is in use
    /// and `actor_id` administers it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is changed then.
    pub async fn set_org_passkey_requirement(
        &self,
        actor_id: &str,
        change: OrgPasskeyPolicyChange,
        now: i64,
    ) -> Result<bool, StoreError> {
        let required = change.required;
        let required_at = required.then_some(now);
        self.transaction(async |scope| {
            let (_, _held) = match org_admin::held_by_admin(scope, actor_id).await {
                Ok(held) => held,
                Err(error) if error.is_not_found() => return Ok(false),
                Err(error) => return Err(error),
            };
            let mut sql = scope.sql("UPDATE organizations SET require_passkey = ");
            sql.bind(required)
                .push_bind(", require_passkey_at = ", OptTime(required_at))
                .push(" WHERE deleted_at IS NULL AND require_passkey <> ")
                .bind(required)
                .push_bind(" AND id = ", scope.org()?);
            if scope.execute(sql).await? > 0 {
                let action = if required {
                    AuditAction::PasskeyRequired
                } else {
                    AuditAction::PasskeyReleased
                };
                record(scope, actor_id, action, now).await?;
            }
            Ok(true)
        })
        .await
    }
}
