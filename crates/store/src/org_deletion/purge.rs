//! The removal of an organization for good, its 30 days over or at an operator's word,
//! and what the registers keep of it.

use fvoci_model::{
    BlobKey, OperatorAuditChannel, OperatorAuditOutcome, PrivacyDestructionChannel,
    PrivacyDestructionKind,
};
use serde_json::json;

use crate::account_erasure::RemovedOrganization;
use crate::db::{Scope, Time};
use crate::error::StoreError;
use crate::operator_compliance::{
    NewOperatorAudit, NewPrivacyDestruction, record_operator_audit_in_tx,
    record_privacy_destruction_in_tx, subject_ref_hash,
};
use crate::org_erasure::remove_organization;
use crate::{Store, loose_objects};

/// Who removes an organization for good, and so what the registers say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrgPurger<'a> {
    /// The housekeeping, its 30 days over.
    Housekeeping,
    /// An operator of the server, at once, from the console.
    Operator {
        /// The operator's account.
        actor_user_id: &'a str,
        /// Why, as the operator wrote it.
        reason: &'a str,
        /// Where the request came from.
        client_ip: &'a str,
        /// Its `User-Agent`.
        user_agent: &'a str,
    },
}

impl Store {
    /// Removes the handle's organization for good, if it was asked to be deleted, and
    /// for the housekeeping, if its 30 days ended by `now`: with every file object of it
    /// doomed, and the registers written, in one transaction. `None` where there was
    /// nothing to remove.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails; nothing is changed then.
    pub async fn purge_organization(
        &self,
        purger: OrgPurger<'_>,
        now: i64,
    ) -> Result<Option<RemovedOrganization>, StoreError> {
        self.transaction(async |scope| {
            let held = crate::org_erasure::hold_for_removal(scope).await?;
            let org_id = scope.org_id().unwrap_or_default();
            let mut sql = scope.sql("SELECT purge_after FROM organizations WHERE id = ");
            sql.bind(scope.org()?).push(" AND purge_after IS NOT NULL");
            if purger == OrgPurger::Housekeeping {
                sql.push_bind(" AND purge_after <= ", Time(now));
            }
            if scope.fetch_optional(sql).await?.is_none() {
                return Ok(None);
            }
            let mut sql = scope.sql("SELECT blob_id FROM blobs WHERE org_id = ");
            sql.bind(scope.org()?).push(" ORDER BY blob_id");
            let blobs: Vec<String> = scope.all(sql).await?;
            let mut sql = scope.sql("SELECT count(*) FROM workspaces WHERE org_id = ");
            sql.bind(scope.org()?);
            let workspaces: i64 = scope.one(sql, "a count of workspaces").await?;
            let removed = remove_organization(scope, held).await?;
            // What went with the organization's row: the objects of its files that no
            // workspace held. Every object of the organization is doomed, once.
            let doomed: Vec<(String, Option<String>)> = blobs
                .iter()
                .map(|blob_id| (BlobKey::for_id(blob_id), Some(org_id.clone())))
                .collect();
            loose_objects::doom(scope, &doomed).await?;
            let items = json!({
                "workspaces": workspaces,
                "records": removed.purged.records,
                "files": removed.purged.files.len(),
                "blobs": blobs.len(),
            });
            write_registers(scope, &org_id, purger, items, now).await?;
            Ok(Some(removed))
        })
        .await
    }
}

/// Writes what the removal of `org_id` destroyed: in the privacy destruction register by
/// the organization's digest, and in the operator's audit log.
async fn write_registers(
    scope: &mut Scope<'_>,
    org_id: &str,
    purger: OrgPurger<'_>,
    items: serde_json::Value,
    now: i64,
) -> Result<(), StoreError> {
    let (kind, channel, operator_channel, actor, reason, client_ip, user_agent) = match purger {
        OrgPurger::Housekeeping => (
            PrivacyDestructionKind::OrgPurgedGrace,
            PrivacyDestructionChannel::Housekeeping,
            OperatorAuditChannel::Housekeeping,
            None,
            "org_deletion_grace_expired",
            "",
            "",
        ),
        OrgPurger::Operator {
            actor_user_id,
            reason,
            client_ip,
            user_agent,
        } => (
            PrivacyDestructionKind::OrgPurgedOperator,
            PrivacyDestructionChannel::WebAdmin,
            OperatorAuditChannel::WebAdmin,
            Some(actor_user_id),
            reason,
            client_ip,
            user_agent,
        ),
    };
    let subject_ref = subject_ref_hash("organization", org_id);
    record_privacy_destruction_in_tx(
        scope,
        &NewPrivacyDestruction {
            subject_ref: &subject_ref,
            kind,
            actor_channel: channel,
            actor_user_id: actor,
            destroyed_items: items.clone().into(),
            created_at: now,
        },
    )
    .await?;
    record_operator_audit_in_tx(
        scope,
        &NewOperatorAudit {
            actor_user_id: actor,
            actor_channel: operator_channel,
            client_ip,
            user_agent,
            action: "org_purged",
            subject_user_id: None,
            target_org_id: Some(org_id),
            reason,
            outcome: OperatorAuditOutcome::Succeeded,
            detail: items.into(),
            created_at: now,
        },
    )
    .await?;
    Ok(())
}
