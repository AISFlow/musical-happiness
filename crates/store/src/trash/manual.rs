//! Manual permanent deletion from workspace Trash: single trashed container purge and
//! workspace Empty Trash (containers, blocks, and WebDAV files in one atomic transaction).

use fvoci_model::{ContainerKinds, ContainerRole};

use super::purge::{Purged, release_deleted_container_rows, remove_blocks, remove_what_they_left};
use crate::Store;
use crate::dav::trash::{DavTrashTarget, take_dav_trash_in_tx};
use crate::db::{Id, Param, Scope};
use crate::error::StoreError;
use crate::loose_objects;

/// Result of manually emptying workspace Trash.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EmptyWorkspaceTrash {
    /// Permanently deleted boards/wikis/courses/diaries/trips.
    pub purged_containers: u64,
    /// Permanently deleted standalone/orphan trashed blocks.
    pub purged_blocks: u64,
    /// Permanently deleted WebDAV file/folder nodes.
    pub purged_files: u64,
    /// Blob object paths whose `ref_count` dropped to `0` (delete post-commit).
    pub zeroed_blob_paths: Vec<String>,
}

fn push_admin_filter(
    sql: &mut crate::db::Sql,
    only_admin_of: Option<&str>,
) -> Result<(), StoreError> {
    if let Some(user_id) = only_admin_of {
        let needle =
            serde_json::json!([{"userId": user_id, "role": ContainerRole::Admin.as_str()}]);
        sql.push_bind(" AND members @> ", Param::jsonb(&needle)?);
    }
    Ok(())
}

fn push_kinds_filter(sql: &mut crate::db::Sql, kinds: ContainerKinds) {
    crate::container_kinds::push_kinds(sql, "container->>'kind'", kinds);
}

impl Store {
    /// Permanently deletes one container from workspace Trash, releasing its files,
    /// decrementing blob `ref_count` under `FOR UPDATE`, and updating `org_storage`.
    /// When `only_admin_of` is `Some(user_id)`, only containers where that user was an
    /// admin may be purged. Returns `None` if no matching trashed container exists.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn purge_deleted_container(
        &self,
        workspace_id: &str,
        container_id: &str,
        only_admin_of: Option<&str>,
        kinds: ContainerKinds,
    ) -> Result<Option<Purged>, StoreError> {
        if !fvoci_model::is_id(container_id) {
            return Ok(None);
        }
        self.transaction(async |scope| {
            let org = loose_objects::org_column(scope);
            let mut sql = scope.sql("DELETE FROM deleted_containers WHERE workspace_id = ");
            sql.bind(Id(workspace_id))
                .push_bind(" AND id = ", Id(container_id));
            push_admin_filter(&mut sql, only_admin_of)?;
            push_kinds_filter(&mut sql, kinds);
            sql.push(" RETURNING id, files");
            if let Some(column) = org {
                sql.push([", ", column]);
            }
            let containers = scope.fetch_all(sql).await?;
            if containers.is_empty() {
                return Ok(None);
            }
            let left = remove_what_they_left(scope).await?;
            // The covers of the container and of its pages go with them, as at a due
            // purge: taken once neither is left in the trash.
            let (covers, cover_bytes) = crate::appearances::take_orphaned_in_tx(scope).await?;
            let mut purged =
                release_deleted_container_rows(scope, &containers, org, covers, cover_bytes)
                    .await?;
            purged.records += left;
            Ok(Some(purged))
        })
        .await
    }

    /// Permanently empties workspace Trash in one atomic transaction: deletes all trashed
    /// containers of `workspace_id`, all standalone trashed blocks of containers in
    /// `workspace_id`, and (when `dav_target` is `Some`) all trashed WebDAV files,
    /// merging all blob refcount decrements into a single `Blob -> OrgStorage` pass.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn empty_workspace_trash(
        &self,
        workspace_id: &str,
        only_admin_of: Option<&str>,
        kinds: ContainerKinds,
        dav_target: Option<DavTrashTarget<'_>>,
    ) -> Result<EmptyWorkspaceTrash, StoreError> {
        self.transaction(async |scope| {
            let org = loose_objects::org_column(scope);
            let mut sql = scope.sql("DELETE FROM deleted_containers WHERE workspace_id = ");
            sql.bind(Id(workspace_id));
            push_admin_filter(&mut sql, only_admin_of)?;
            push_kinds_filter(&mut sql, kinds);
            sql.push(" RETURNING id, files");
            if let Some(column) = org {
                sql.push([", ", column]);
            }
            let containers = scope.fetch_all(sql).await?;
            let (purged_files, dav_deltas, dav_bytes) = match dav_target {
                Some(target) => take_dav_trash_in_tx(scope, target).await?,
                None => (0, Vec::new(), 0),
            };
            let mut purged_blocks = remove_what_they_left(scope).await?;
            if only_admin_of.is_none() {
                purged_blocks +=
                    delete_workspace_trashed_blocks(scope, workspace_id, kinds).await?;
                purged_blocks += remove_what_they_left(scope).await?;
            }
            // The covers of what went, taken once none of it is left in the trash.
            let (mut deltas, mut freed) = crate::appearances::take_orphaned_in_tx(scope).await?;
            deltas.extend(dav_deltas);
            freed.push((None, dav_bytes));
            let purged =
                release_deleted_container_rows(scope, &containers, org, deltas, freed).await?;
            Ok(EmptyWorkspaceTrash {
                purged_containers: purged.records,
                purged_blocks,
                purged_files,
                zeroed_blob_paths: purged.zeroed_blob_paths,
            })
        })
        .await
    }
}

async fn delete_workspace_trashed_blocks(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    kinds: ContainerKinds,
) -> Result<u64, StoreError> {
    let mut sql = scope.sql(
        "DELETE FROM deleted_blocks WHERE container_id IN \
         (SELECT id FROM containers WHERE workspace_id = ",
    );
    sql.bind(Id(workspace_id));
    crate::container_kinds::push_kinds(&mut sql, "kind", kinds);
    sql.push(") RETURNING id");
    remove_blocks(scope, sql).await
}
