//! Operator-managed `OpenCode` written approvals (`org_opencode_approvals`):
//! - Organization administrators may read their own organization's row through `org_wall`.
//! - Only the operator's system path writes or deletes approvals (enforced by trigger).
//! - The instance's own organization needs no written approval (`is_instance_org = true`):
//!   the one `instance.own_org_id` pins, the first shared organization made; once it is
//!   erased no other takes its place.
//! - Withdrawing an approval disables `OpenCode` and removes its sealed API key in the
//!   same transaction, and records `operator_audit_log`.

use fvoci_model::ai::{
    OpencodeApprovalRecord, OperatorOpencodeApproval, ValidatedOpencodeApproval,
};
use fvoci_model::{AiProvider, OrgKind};
use serde_json::json;

use crate::Store;
use crate::db::{Id, LockRank, OptId, Param, Row, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::operator_compliance::{NewOperatorAudit, record_operator_audit_in_tx};

/// Condition for an organization eligible for operator `OpenCode` endpoints:
/// a live shared organization, not the system organization.
const ELIGIBLE_ORG: &str = " AND deleted_at IS NULL AND NOT is_system AND kind = ";

/// Result of an operator write (`PUT` / `DELETE`) on an organization's `OpenCode` approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpencodeApprovalOutcome {
    /// Updated view after recording, changing, or withdrawing the approval.
    Updated(OperatorOpencodeApproval),
    /// Target organization does not exist, is deleted, is the system org, or is personal.
    NotEligible,
    /// Target organization is the instance's own organization, which needs no approval.
    IsInstanceOrg,
}

fn read_record_from_row(row: &Row, offset: usize) -> Result<OpencodeApprovalRecord, StoreError> {
    let recorded_by = row.id(offset + 3)?;
    Ok(OpencodeApprovalRecord {
        reference: row.text(offset)?,
        approved_on: row.text(offset + 1)?,
        expires_on: row.opt_text(offset + 2)?,
        recorded_by: (!recorded_by.is_empty()).then_some(recorded_by),
        recorded_at: row.time(offset + 4)?,
        active: row.bool(offset + 5)?,
    })
}

async fn read_approval_for_org(
    scope: &mut Scope<'_>,
    org_id: &str,
) -> Result<Option<OpencodeApprovalRecord>, StoreError> {
    let mut sql = scope.sql(
        "SELECT reference, to_char(approved_on, 'YYYY-MM-DD'), \
         to_char(expires_on, 'YYYY-MM-DD'), recorded_by, recorded_at, \
         (approved_on <= (now() AT TIME ZONE 'UTC')::date \
          AND (expires_on IS NULL OR expires_on >= (now() AT TIME ZONE 'UTC')::date)) \
         FROM org_opencode_approvals WHERE org_id = ",
    );
    sql.bind(Id(org_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    Ok(Some(read_record_from_row(&row, 0)?))
}

/// The organization `instance.own_org_id` pins, if it is still there.
async fn instance_own_org_id(scope: &mut Scope<'_>) -> Result<Option<String>, StoreError> {
    let sql = scope.sql("SELECT own_org_id FROM instance WHERE id = 1 AND own_org_id IS NOT NULL");
    scope.first(sql).await
}

/// The condition that organization `o` may use `OpenCode` today: it is the instance's
/// own organization, or its written approval is active (UTC dates).
const OPENCODE_ALLOWED: &str = " AND (EXISTS (SELECT 1 FROM instance AS i \
     WHERE i.id = 1 AND i.own_org_id = o.id) \
     OR EXISTS (SELECT 1 FROM org_opencode_approvals AS a WHERE a.org_id = o.id \
     AND a.approved_on <= (now() AT TIME ZONE 'UTC')::date \
     AND (a.expires_on IS NULL OR a.expires_on >= (now() AT TIME ZONE 'UTC')::date)))";

/// Whether the scope's organization may use `OpenCode` today ([`OPENCODE_ALLOWED`]).
pub(super) async fn opencode_allowed(scope: &mut Scope<'_>) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM organizations AS o WHERE o.id = ");
    sql.bind(scope.org()?).push(OPENCODE_ALLOWED);
    Ok(scope.fetch_optional(sql).await?.is_some())
}

fn approval_snapshot(record: Option<&OpencodeApprovalRecord>) -> serde_json::Value {
    match record {
        Some(r) => json!({
            "reference": r.reference,
            "approvedOn": r.approved_on,
            "expiresOn": r.expires_on,
            "active": r.active,
        }),
        None => serde_json::Value::Null,
    }
}

impl Store {
    /// Reads the handle organization's own `OpenCode` written approval row through
    /// `org_wall`, if one exists.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn org_opencode_approval(
        &self,
    ) -> Result<Option<OpencodeApprovalRecord>, StoreError> {
        self.with_conn(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            read_approval_for_org(scope, &org_id).await
        })
        .await
    }

    /// Whether the handle's organization is the instance's own, which needs no written
    /// approval for `OpenCode`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn is_instance_own_organization(&self) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT 1 FROM instance WHERE id = 1 AND own_org_id = ");
            sql.bind(scope.org()?);
            Ok(scope.fetch_optional(sql).await?.is_some())
        })
        .await
    }

    /// Whether the handle's organization may send one more request to `OpenCode` now:
    /// its settings still name `OpenCode` with its own key, and it is the instance's own
    /// organization or holds an active approval. The organization's row is held as a
    /// withdrawal holds it, so a request asked for after a withdrawal is refused.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn opencode_dispatch_allowed(&self) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            let mut lock_org = scope.sql("SELECT 1 FROM organizations WHERE id = ");
            lock_org.bind(Id(&org_id));
            scope
                .hold(LockRank::Organization, &org_id, lock_org, RowLock::KeyShare)
                .await?;
            let mut sql = scope.sql(
                "SELECT 1 FROM org_ai_settings AS s JOIN organizations AS o ON o.id = s.org_id \
                 WHERE s.enabled AND s.api_key_sealed IS NOT NULL AND s.org_id = ",
            );
            sql.bind(Id(&org_id))
                .push_bind(" AND s.provider = ", AiProvider::Opencode.as_str())
                .push(OPENCODE_ALLOWED);
            Ok(scope.fetch_optional(sql).await?.is_some())
        })
        .await
    }

    /// Returns whether `user_id` is a member of the handle's organization
    /// (`organization_members`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn is_org_member(&self, user_id: &str) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT 1 FROM organization_members WHERE org_id = ");
            sql.bind(scope.org()?)
                .push_bind(" AND user_id = ", Id(user_id));
            Ok(scope.fetch_optional(sql).await?.is_some())
        })
        .await
    }

    /// Operator read of an organization's `OpenCode` approval state.
    /// Returns `None` for missing, deleted, system, or personal organizations.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "operator reads an organization's OpenCode approval across orgs"
    )]
    pub async fn operator_opencode_approval(
        &self,
        org_id: &str,
    ) -> Result<Option<OperatorOpencodeApproval>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql("SELECT id, name FROM organizations WHERE id = ");
                sql.bind(Id(org_id))
                    .push_bind(ELIGIBLE_ORG, OrgKind::Shared.as_str());
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(None);
                };
                let id = row.id(0)?;
                let name = row.text(1)?;
                let is_instance_org = instance_own_org_id(scope).await?.as_deref() == Some(&id);
                if is_instance_org {
                    return Ok(Some(OperatorOpencodeApproval {
                        org_id: id,
                        name,
                        is_instance_org: true,
                        allowed: true,
                        approval: None,
                    }));
                }
                let approval = read_approval_for_org(scope, &id).await?;
                let allowed = approval.as_ref().is_some_and(|a| a.active);
                Ok(Some(OperatorOpencodeApproval {
                    org_id: id,
                    name,
                    is_instance_org: false,
                    allowed,
                    approval,
                }))
            })
            .await
    }

    /// Operator write: records or updates a shared organization's written `OpenCode`
    /// approval and appends `audit` in one system transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "operator records an OpenCode approval in a system transaction (required by trigger)"
    )]
    pub async fn put_opencode_approval(
        &self,
        org_id: &str,
        approval: &ValidatedOpencodeApproval,
        recorded_by: Option<&str>,
        audit: &NewOperatorAudit<'_>,
    ) -> Result<OpencodeApprovalOutcome, StoreError> {
        self.system()
            .transaction(async |scope| {
                let mut lock_org = scope.sql("SELECT 1 FROM organizations WHERE id = ");
                lock_org.bind(Id(org_id));
                scope
                    .hold(LockRank::Organization, org_id, lock_org, RowLock::Update)
                    .await?;
                let mut read_org = scope.sql("SELECT id, name FROM organizations WHERE id = ");
                read_org
                    .bind(Id(org_id))
                    .push_bind(ELIGIBLE_ORG, OrgKind::Shared.as_str());
                let Some(org_row) = scope.fetch_optional(read_org).await? else {
                    return Ok(OpencodeApprovalOutcome::NotEligible);
                };
                let id = org_row.id(0)?;
                let name = org_row.text(1)?;
                if instance_own_org_id(scope).await?.as_deref() == Some(&id) {
                    return Ok(OpencodeApprovalOutcome::IsInstanceOrg);
                }
                if let Some(actor_id) = recorded_by.filter(|u| !u.is_empty()) {
                    let mut lock_user = scope.sql("SELECT 1 FROM users WHERE id = ");
                    lock_user.bind(Id(actor_id));
                    scope
                        .hold(LockRank::Users, actor_id, lock_user, RowLock::KeyShare)
                        .await?;
                }
                let before = read_approval_for_org(scope, &id).await?;
                let now = scope.now_millis();
                let mut upsert = scope.sql(
                    "INSERT INTO org_opencode_approvals \
                     (org_id, reference, approved_on, expires_on, recorded_by, recorded_at) \
                     VALUES (",
                );
                upsert
                    .bind(Id(&id))
                    .push_bind(", ", &approval.reference)
                    .push_bind(", ", &approval.approved_on)
                    .push("::date")
                    .push_bind(", ", Param::OptText(approval.expires_on.clone()))
                    .push("::date")
                    .push_bind(", ", OptId(recorded_by.unwrap_or("")))
                    .push_bind(", ", Time(now))
                    .push(
                        ") ON CONFLICT (org_id) DO UPDATE SET \
                         reference = excluded.reference, \
                         approved_on = excluded.approved_on, \
                         expires_on = excluded.expires_on, \
                         recorded_by = excluded.recorded_by, \
                         recorded_at = excluded.recorded_at",
                    );
                scope.execute(upsert).await?;
                let after = read_approval_for_org(scope, &id).await?;
                let mut audit_row = audit.clone();
                audit_row.detail = json!({
                    "before": approval_snapshot(before.as_ref()),
                    "after": approval_snapshot(after.as_ref()),
                })
                .into();
                record_operator_audit_in_tx(scope, &audit_row).await?;
                let allowed = after.as_ref().is_some_and(|a| a.active);
                Ok(OpencodeApprovalOutcome::Updated(OperatorOpencodeApproval {
                    org_id: id,
                    name,
                    is_instance_org: false,
                    allowed,
                    approval: after,
                }))
            })
            .await
    }

    /// Operator withdraw: deletes the organization's written `OpenCode` approval, turns
    /// `OpenCode` off and removes its sealed API key in `org_ai_settings`, and records
    /// `audit` atomically in one system transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "operator withdraws an OpenCode approval and disables OpenCode atomically"
    )]
    pub async fn withdraw_opencode_approval(
        &self,
        org_id: &str,
        audit: &NewOperatorAudit<'_>,
    ) -> Result<OpencodeApprovalOutcome, StoreError> {
        self.system()
            .transaction(async |scope| {
                let mut lock_org = scope.sql("SELECT 1 FROM organizations WHERE id = ");
                lock_org.bind(Id(org_id));
                scope
                    .hold(LockRank::Organization, org_id, lock_org, RowLock::Update)
                    .await?;
                let mut read_org = scope.sql("SELECT id, name FROM organizations WHERE id = ");
                read_org
                    .bind(Id(org_id))
                    .push_bind(ELIGIBLE_ORG, OrgKind::Shared.as_str());
                let Some(org_row) = scope.fetch_optional(read_org).await? else {
                    return Ok(OpencodeApprovalOutcome::NotEligible);
                };
                let id = org_row.id(0)?;
                let name = org_row.text(1)?;
                if instance_own_org_id(scope).await?.as_deref() == Some(&id) {
                    return Ok(OpencodeApprovalOutcome::IsInstanceOrg);
                }
                let before = read_approval_for_org(scope, &id).await?;
                let mut del = scope.sql("DELETE FROM org_opencode_approvals WHERE org_id = ");
                del.bind(Id(&id));
                scope.execute(del).await?;

                let now = scope.now_millis();
                let mut disable =
                    scope.sql("UPDATE org_ai_settings SET enabled = false, provider = ");
                disable
                    .bind(AiProvider::Anthropic.as_str())
                    .push(
                        ", base_url = NULL, opencode_plan = NULL, model = '', \
                         api_key_sealed = NULL, key_hint = '', updated_at = ",
                    )
                    .bind(Time(now))
                    .push(", updated_by = NULL WHERE org_id = ")
                    .bind(Id(&id))
                    .push_bind(" AND provider = ", AiProvider::Opencode.as_str());
                let disabled_rows = scope.execute(disable).await?;

                let mut audit_row = audit.clone();
                audit_row.detail = json!({
                    "before": approval_snapshot(before.as_ref()),
                    "after": null,
                    "disabledOpencodeSettings": disabled_rows > 0,
                })
                .into();
                record_operator_audit_in_tx(scope, &audit_row).await?;
                Ok(OpencodeApprovalOutcome::Updated(OperatorOpencodeApproval {
                    org_id: id,
                    name,
                    is_instance_org: false,
                    allowed: false,
                    approval: None,
                }))
            })
            .await
    }
}
