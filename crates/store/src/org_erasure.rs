//! The removal of an organization for good, bypassing Trash and decrementing blob
//! refcounts: what its purge after the scheduled deletion and an account's erasure that
//! takes the organization along both do.

use crate::account_erasure::RemovedOrganization;
use crate::db::{Id, LockRank, OrganizationHeld, RowLock, Scope};
use crate::error::StoreError;
use crate::sessions::{EndedSessionScope, SessionsEnded};
use crate::{org_admin, trash};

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
/// `OrgBlobs -> Organization -> Provider (sorted) -> Workspace (sorted) -> Container (sorted)
/// -> Block (sorted) -> DavTree (sorted) -> StagedBlob (sorted) -> Blob (sorted) -> OrgStorage`.
pub(crate) async fn remove_organization<'c>(
    scope: &mut Scope<'c>,
    _held: HeldForRemoval<'c>,
) -> Result<RemovedOrganization, StoreError> {
    // Lock OIDC providers before any deeper lock so concurrent token issuances holding
    // `Provider(Share)` commit before session deletion and token revocation, and later
    // issuances block until the organization (and its providers) are deleted.
    let mut providers_sql = scope.sql("SELECT id FROM oidc_providers WHERE org_id = ");
    providers_sql.bind(scope.org()?).push(" ORDER BY id");
    let _providers: Vec<String> = scope
        .all_held(LockRank::Provider, providers_sql, RowLock::Update)
        .await?;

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
    let mut sql = scope.sql("DELETE FROM sessions WHERE login_org_id = ");
    sql.bind(scope.org()?).push(" RETURNING id");
    let sessions: Vec<String> = scope.all(sql).await?;
    crate::api_tokens::revoke_of_organization_providers(scope).await?;
    crate::dav::revoke_of_organization_providers(scope).await?;
    let org_blobs = crate::dav::tree::doom_blobs_of_organization_in_tx(scope).await?;
    removed.zeroed_blob_paths.extend(org_blobs);
    removed.zeroed_blob_paths.sort_unstable();
    removed.zeroed_blob_paths.dedup();
    for table in ["notification_outbox", "notifications"] {
        let mut del = scope.sql(["DELETE FROM ", table, " WHERE org_id = "]);
        del.bind(scope.org()?);
        scope.execute(del).await?;
    }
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
