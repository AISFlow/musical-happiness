//! Immediate statutory hard-purge of a shared organization (`DELETE /org/{orgId}`),
//! bypassing Trash, decrementing blob refcounts, dooming all storage objects, and
//! recording a 0%-PII entry in `privacy_destruction_log`.

use fvoci_model::{OrgKind, OrgRole, PrivacyDestructionChannel, PrivacyDestructionKind};
use serde_json::json;

use crate::Store;
use crate::account_erasure::{self, RemovedOrganization};
use crate::db::Id;
use crate::error::StoreError;
use crate::operator_compliance::{self, NewPrivacyDestruction, subject_ref_hash};
use crate::org_admin;

/// Result of attempting to immediately hard-purge an organization.
#[derive(Debug, PartialEq, Eq)]
pub enum OrgErasureOutcome {
    /// Organization and all of its workspaces, boards, wikis, Trash, and WebDAV files
    /// were permanently erased. Caller must close ended sessions and delete zeroed blobs.
    Erased(RemovedOrganization),
    /// Caller is not an administrator of this organization, or the organization does not exist.
    NotFound,
    /// The instance's built-in system organization cannot be deleted.
    SystemOrganization,
}

impl Store {
    /// Immediately hard-purges the handle's shared organization, bypassing Trash.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn delete_organization_immediately(
        &self,
        actor_user_id: &str,
        now: i64,
    ) -> Result<OrgErasureOutcome, StoreError> {
        self.transaction(async |scope| {
            let held_org = org_admin::hold_organization_row(scope).await?;
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            let mut sql =
                scope.sql("SELECT kind, is_system, deleted_at FROM organizations WHERE id = ");
            sql.bind(scope.org()?);
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(OrgErasureOutcome::NotFound);
            };
            if row.opt_time(2)?.is_some() || row.text(0)? != OrgKind::Shared.as_str() {
                return Ok(OrgErasureOutcome::NotFound);
            }
            if row.bool(1)? {
                return Ok(OrgErasureOutcome::SystemOrganization);
            }
            let mut admin_sql = scope.sql("SELECT 1 FROM organization_members WHERE org_id = ");
            admin_sql
                .bind(scope.org()?)
                .push_bind(" AND user_id = ", Id(actor_user_id))
                .push_bind(" AND role = ", OrgRole::Admin.as_str());
            if !scope.exists(admin_sql).await? {
                return Ok(OrgErasureOutcome::NotFound);
            }
            let removed = account_erasure::remove_organization(scope, held_org).await?;
            let subject_ref = subject_ref_hash("organization", &org_id);
            let destruction = NewPrivacyDestruction {
                subject_ref: &subject_ref,
                kind: PrivacyDestructionKind::OrganizationErased,
                actor_channel: PrivacyDestructionChannel::OrgAdmin,
                actor_user_id: Some(actor_user_id),
                destroyed_items: json!({
                    "records": removed.purged.records,
                    "files": removed.purged.files.len(),
                    "blobs": removed.purged.zeroed_blob_paths.len(),
                }),
                created_at: now,
            };
            operator_compliance::record_privacy_destruction_in_tx(scope, &destruction).await?;
            Ok(OrgErasureOutcome::Erased(removed))
        })
        .await
    }
}
