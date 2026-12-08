//! Whether an organization requires passkeys: its administrators step up with a passkey
//! alone for what they do there (deleting it, taking that back, this policy itself, its
//! provider's and its AI assistant's secrets). An enterprise plan's to switch on; the
//! server checks the plan, the store keeps the switch.

use fvoci_model::AuditAction;
use fvoci_model::org_deletion::OrgPasskeyPolicyChange;

use super::record;
use crate::Store;
use crate::db::OptTime;
use crate::error::StoreError;
use crate::org_admin;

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
