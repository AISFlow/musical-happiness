//! The secret modules of an organization (`organizations.secret_accounting_enabled`):
//! switched by the server's operator alone, in a system transaction that records the
//! switch in `operator_audit_log` (the baseline's trigger refuses any other writer), and
//! read by the organization's own handle where a request asks whether one is on.
//!
//! Nothing here writes the organization's own audit log, sends an event or counts the
//! switch anywhere its administrators read: an organization a module is off for is told
//! nothing of it.

use fvoci_model::{OperatorSecretModules, OrgKind};
use serde_json::json;

use crate::Store;
use crate::db::{Id, LockRank, RowLock};
use crate::error::StoreError;
use crate::operator_compliance::{NewOperatorAudit, record_operator_audit_in_tx};

/// What became of the operator's switching of an organization's secret modules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretModulesSwitch {
    /// The modules are as asked now (they may have been so before), and the switch is
    /// recorded.
    Switched(OperatorSecretModules),
    /// No shared organization in use has the identifier: nothing was written.
    NotSwitchable,
}

/// The condition of an organization a secret module can be on for: a shared one in use,
/// not the system's.
const SWITCHABLE: &str = " AND deleted_at IS NULL AND NOT is_system AND kind = ";

impl Store {
    /// Whether the accounting data module is on for the handle's organization. False
    /// for an organization that is not in use.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn secret_accounting_enabled(&self) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT secret_accounting_enabled FROM organizations \
                 WHERE deleted_at IS NULL AND id = ",
            );
            sql.bind(scope.org()?);
            // An organization that is gone has no module on.
            Ok(scope.first::<bool>(sql).await?.unwrap_or(false))
        })
        .await
    }

    /// The secret modules of the shared organization `org_id`, as its operator reads
    /// them; `None` for one that is not there, not in use, the system's or an
    /// account's own space.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "the operator reads an organization by its identifier"
    )]
    pub async fn operator_secret_modules(
        &self,
        org_id: &str,
    ) -> Result<Option<OperatorSecretModules>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT id, name, secret_accounting_enabled FROM organizations WHERE id = ",
                );
                sql.bind(Id(org_id))
                    .push_bind(SWITCHABLE, OrgKind::Shared.as_str());
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(None);
                };
                Ok(Some(OperatorSecretModules {
                    org_id: row.id(0)?,
                    name: row.text(1)?,
                    secret_accounting_enabled: row.bool(2)?,
                }))
            })
            .await
    }

    /// Turns the accounting data module of the shared organization `org_id` on or off,
    /// and records `audit` with what the module was before and is after, in one
    /// system transaction that holds the organization's row. Nothing is written for an
    /// organization that cannot have it ([`SecretModulesSwitch::NotSwitchable`]): the
    /// caller records that refusal.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is written then.
    #[expect(
        clippy::disallowed_methods,
        reason = "the operator switches an organization by its identifier"
    )]
    pub async fn switch_secret_modules(
        &self,
        org_id: &str,
        enabled: bool,
        audit: &NewOperatorAudit<'_>,
    ) -> Result<SecretModulesSwitch, StoreError> {
        self.system()
            .transaction(async |scope| {
                let mut sql = scope.sql(
                    "SELECT id, name, secret_accounting_enabled FROM organizations WHERE id = ",
                );
                sql.bind(Id(org_id))
                    .push_bind(SWITCHABLE, OrgKind::Shared.as_str())
                    .push_lock(scope.row_lock(LockRank::Organization, org_id, RowLock::Update));
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(SecretModulesSwitch::NotSwitchable);
                };
                let (id, name, before) = (row.id(0)?, row.text(1)?, row.bool(2)?);
                if before != enabled {
                    let mut sql =
                        scope.sql("UPDATE organizations SET secret_accounting_enabled = ");
                    sql.bind(enabled).push_bind(" WHERE id = ", Id(&id));
                    scope.execute(sql).await?;
                }
                let mut entry = audit.clone();
                entry.detail = json!({
                    "secretAccountingEnabled": { "before": before, "after": enabled },
                });
                record_operator_audit_in_tx(scope, &entry).await?;
                Ok(SecretModulesSwitch::Switched(OperatorSecretModules {
                    org_id: id,
                    name,
                    secret_accounting_enabled: enabled,
                }))
            })
            .await
    }
}
