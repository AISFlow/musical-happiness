//! Immediate statutory hard-purge of a shared organization (`DELETE /org/{orgId}`),
//! bypassing Trash, decrementing blob refcounts, dooming all storage objects, and
//! recording a 0%-PII entry in `privacy_destruction_log`.

use fvoci_model::{OrgKind, OrgRole, PrivacyDestructionChannel, PrivacyDestructionKind};
use serde_json::json;

use crate::Store;
use crate::account_erasure::RemovedOrganization;
use crate::db::{Id, LockRank, OrganizationHeld, RowLock, Scope};
use crate::error::StoreError;
use crate::operator_compliance::{self, NewPrivacyDestruction, subject_ref_hash};
use crate::sessions::{EndedSessionScope, SessionsEnded};
use crate::{org_admin, trash};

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
            let held = hold_for_removal(scope).await?;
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
            let removed = remove_organization(scope, held).await?;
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

/// The handle's organization held for its removal ([`hold_for_removal`]), which alone
/// makes one: [`remove_organization`] takes one, so whatever removes an organization
/// has taken the turn of its blobs alone first.
pub(crate) struct HeldForRemoval<'c> {
    org: OrganizationHeld<'c>,
}

impl<'c> HeldForRemoval<'c> {
    /// The hold of the organization's row that comes with it.
    pub(crate) const fn org(&self) -> OrganizationHeld<'c> {
        self.org
    }
}

/// Takes the turn of the handle's organization's blobs alone
/// ([`crate::blobs::take_blobs_turn_in_tx`]), which waits for the blobs being committed
/// into it and holds off those that come after, then holds its row
/// ([`org_admin::hold_organization_row`]): first in a transaction that may remove it.
pub(crate) async fn hold_for_removal<'c>(
    scope: &mut Scope<'c>,
) -> Result<HeldForRemoval<'c>, StoreError> {
    crate::blobs::take_blobs_turn_in_tx(scope).await?;
    let org = org_admin::hold_organization_row(scope).await?;
    Ok(HeldForRemoval { org })
}

/// Locks every workspace of the scope's organization in ascending [`LockRank::Workspace`]
/// order, locks all their live containers (`LockRank::Container`) and blocks
/// (`LockRank::Block`) in ascending ID order, and moves those containers into
/// `deleted_containers`.
async fn lock_and_trash_org_workspaces(scope: &mut Scope<'_>) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql("SELECT id FROM workspaces WHERE org_id = ");
    sql.bind(scope.org()?).push(" ORDER BY id");
    let workspaces: Vec<String> = scope.all(sql).await?;
    if workspaces.is_empty() {
        return Ok(workspaces);
    }
    let mut lock_ws = scope.sql("SELECT id FROM workspaces WHERE id IN (");
    lock_ws
        .bind_list(workspaces.iter().map(|id| Id(id)))
        .push(") ORDER BY id")
        .push_lock(scope.rows_lock(
            LockRank::Workspace,
            workspaces.iter().map(String::as_str),
            RowLock::Update,
        ));
    scope.fetch_all(lock_ws).await?;

    let mut containers_sql = scope.sql("SELECT id FROM containers WHERE workspace_id IN (");
    containers_sql
        .bind_list(workspaces.iter().map(|id| Id(id)))
        .push(") ORDER BY id");
    let containers: Vec<String> = scope.all(containers_sql).await?;
    for container_id in &containers {
        crate::containers::lock_container_for_deletion(scope, container_id).await?;
    }
    let container_refs: Vec<&str> = containers.iter().map(String::as_str).collect();
    trash::hold_blocks_of_containers(scope, &container_refs).await?;
    for container_id in &containers {
        trash::delete_container(scope, container_id, "").await?;
    }
    Ok(workspaces)
}

/// Hard-purges the scope's organization and all of its workspaces, Trash, WebDAV trees,
/// sessions, and doomed blobs in strict global [`LockRank`] order:
/// `OrgBlobs -> Organization -> Workspace (sorted) -> Container (sorted) -> Block (sorted)
/// -> DavTree (sorted) -> StagedBlob (sorted) -> Blob (sorted) -> OrgStorage`.
pub(crate) async fn remove_organization<'c>(
    scope: &mut Scope<'c>,
    _held: HeldForRemoval<'c>,
) -> Result<RemovedOrganization, StoreError> {
    let mut sql = scope.sql("UPDATE organizations SET default_workspace_id = NULL WHERE id = ");
    sql.bind(scope.org()?);
    scope.execute(sql).await?;

    let workspaces = lock_and_trash_org_workspaces(scope).await?;
    let org_col = crate::loose_objects::org_column(scope);
    let deleted_containers = if workspaces.is_empty() {
        Vec::new()
    } else {
        let mut del = scope.sql("DELETE FROM deleted_containers WHERE workspace_id IN (");
        del.bind_list(workspaces.iter().map(|id| Id(id)))
            .push(") RETURNING id, files");
        if let Some(column) = org_col {
            del.push([", ", column]);
        }
        scope.fetch_all(del).await?
    };

    let (dav_deltas, dav_bytes) = crate::dav::trash::take_organization_trees_in_tx(scope).await?;
    crate::blobs::take_staged_of_organization_in_tx(scope).await?;
    let mut removed = trash::release_deleted_container_rows(
        scope,
        &deleted_containers,
        org_col,
        dav_deltas,
        vec![(None, dav_bytes)],
    )
    .await?;
    removed.records += trash::remove_what_they_left(scope).await?;

    if !workspaces.is_empty() {
        for table in ["categories", "workspace_members"] {
            let mut del = scope.sql(["DELETE FROM ", table, " WHERE workspace_id IN ("]);
            del.bind_list(workspaces.iter().map(|id| Id(id))).push(")");
            scope.execute(del).await?;
        }
        let mut del = scope.sql("DELETE FROM workspaces WHERE id IN (");
        del.bind_list(workspaces.iter().map(|id| Id(id))).push(")");
        scope.execute(del).await?;
    }

    let mut sql = scope.sql("DELETE FROM time_entries WHERE org_id = ");
    sql.bind(scope.org()?);
    scope.execute(sql).await?;
    crate::api_tokens::revoke_of_organization_providers(scope).await?;
    let mut sql = scope.sql("SELECT id FROM sessions WHERE login_org_id = ");
    sql.bind(scope.org()?);
    let sessions: Vec<String> = scope.all(sql).await?;
    let mut sql = scope.sql("DELETE FROM sessions WHERE login_org_id = ");
    sql.bind(scope.org()?);
    scope.execute(sql).await?;
    let org_blobs = crate::dav::tree::doom_blobs_of_organization_in_tx(scope).await?;
    removed.zeroed_blob_paths.extend(org_blobs);
    removed.zeroed_blob_paths.sort_unstable();
    removed.zeroed_blob_paths.dedup();
    let mut sql = scope.sql("DELETE FROM organizations WHERE id = ");
    sql.bind(scope.org()?);
    scope.execute(sql).await?;
    Ok(RemovedOrganization {
        purged: removed,
        ended: if sessions.is_empty() {
            SessionsEnded::none()
        } else {
            SessionsEnded::new(EndedSessionScope::Sessions(sessions))
        },
    })
}
