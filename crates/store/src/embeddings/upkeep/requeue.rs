//! Queuing again the sources that came back and have no vector of the active model:
//! those of a workspace that was restored, of an organization whose deletion was
//! cancelled, and the library pages of a WebDAV subtree that was restored.

use super::{QUEUE_BLOCKS, QUEUE_FILES, QUEUE_PAGES, UPSERT_JOB};
use crate::db::{Id, Scope, Sql};
use crate::error::StoreError;

const BLOCK_NO_VEC: &str = " AND NOT EXISTS (SELECT 1 FROM block_vectors AS v \
     WHERE v.org_id = s.org_id AND v.block_id = s.block_id \
     AND (v.provider, v.model, v.dimensions) = (";
const FILE_NO_VEC: &str = " AND NOT EXISTS (SELECT 1 FROM file_vectors AS v \
     WHERE v.org_id = f.org_id AND v.file_id = f.id \
     AND (v.provider, v.model, v.dimensions) = (";
const PAGE_NO_VEC: &str = " AND NOT EXISTS (SELECT 1 FROM page_vectors AS v \
     WHERE v.org_id = p.org_id AND v.dav_node_id = p.dav_node_id \
     AND v.page_number = p.page_number AND (v.provider, v.model, v.dimensions) = (";

/// Active embedding model columns of a live shared organization.
struct ActiveSharedOrg {
    org_id: String,
    provider: String,
    model: String,
    dimensions: i64,
}

fn push_missing_vector(sql: &mut Sql, exists_prefix: &'static str, active: &ActiveSharedOrg) {
    sql.push(exists_prefix)
        .bind(&active.provider)
        .push_bind(", ", &active.model)
        .push_bind(", ", active.dimensions)
        .push("::smallint))");
}

/// Acquires the shared `org_embeddings_active` advisory lock (serializing with
/// `activate_embeddings`) and returns the scope's org ID and active model tuple if it is
/// a live shared org with an active embedding model.
async fn active_shared_org(scope: &mut Scope<'_>) -> Result<Option<ActiveSharedOrg>, StoreError> {
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    let mut gate = scope
        .sql("SELECT pg_advisory_xact_lock_shared(hashtext('org_embeddings_active'), hashtext(");
    gate.bind(&org_id).push("))");
    scope.fetch_optional(gate).await?;
    let mut check = scope.sql(
        "SELECT e.active_provider, e.active_model, e.active_dimensions::bigint \
         FROM org_embeddings AS e JOIN organizations AS o ON o.id = e.org_id \
         WHERE e.org_id = ",
    );
    check
        .bind(Id(&org_id))
        .push(" AND e.active_model IS NOT NULL AND o.kind = 'shared' AND o.deleted_at IS NULL");
    let Some(row) = scope.fetch_optional(check).await? else {
        return Ok(None);
    };
    Ok(Some(ActiveSharedOrg {
        org_id,
        provider: row.text(0)?,
        model: row.text(1)?,
        dimensions: row.int(2)?,
    }))
}

async fn requeue_blocks_files_pages(
    scope: &mut Scope<'_>,
    workspace_id: Option<&str>,
) -> Result<(), StoreError> {
    let Some(active) = active_shared_org(scope).await? else {
        return Ok(());
    };
    for (select, ws_filter, no_vec, order) in [
        (
            QUEUE_BLOCKS,
            " AND c.workspace_id = ",
            BLOCK_NO_VEC,
            " ORDER BY s.block_id",
        ),
        (
            QUEUE_FILES,
            " AND c.workspace_id = ",
            FILE_NO_VEC,
            " ORDER BY f.id",
        ),
        (
            QUEUE_PAGES,
            " AND dn.root_kind = 'workspace' AND dn.workspace_id = ",
            PAGE_NO_VEC,
            " ORDER BY p.dav_node_id, p.page_number",
        ),
    ] {
        let mut sql = scope.sql(select);
        sql.changing_no_access().bind(Id(&active.org_id));
        if let Some(ws) = workspace_id {
            sql.push_bind(ws_filter, Id(ws));
        }
        push_missing_vector(&mut sql, no_vec, &active);
        sql.push(order).push(UPSERT_JOB);
        scope.execute(sql).await?;
    }
    Ok(())
}

/// Re-enqueues eligible blocks, files, and workspace DAV library pages lacking vectors
/// for the active model after restoring a soft-deleted workspace.
pub(crate) async fn requeue_workspace_sources(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<(), StoreError> {
    requeue_blocks_files_pages(scope, Some(workspace_id)).await
}

/// Re-enqueues eligible blocks, files, and library pages lacking vectors for the active
/// model across the organization after cancelling a scheduled organization deletion.
pub(crate) async fn requeue_org_sources(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    requeue_blocks_files_pages(scope, None).await
}

/// Re-enqueues eligible library pages lacking vectors for the active model in the
/// restored live WebDAV subtree rooted at `root_node_id`.
pub(crate) async fn requeue_dav_subtree_pages(
    scope: &mut Scope<'_>,
    root_node_id: &str,
) -> Result<(), StoreError> {
    let Some(active) = active_shared_org(scope).await? else {
        return Ok(());
    };
    let mut sql = crate::dav::tree::live_subtree_sql(scope, &[root_node_id], QUEUE_PAGES);
    sql.changing_no_access()
        .bind(Id(&active.org_id))
        .push(" AND p.dav_node_id IN (SELECT id FROM tree WHERE NOT in_cycle)");
    push_missing_vector(&mut sql, PAGE_NO_VEC, &active);
    sql.push(" ORDER BY p.dav_node_id, p.page_number")
        .push(UPSERT_JOB);
    scope.execute(sql).await?;
    Ok(())
}
