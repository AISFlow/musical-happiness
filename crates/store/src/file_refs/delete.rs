//! Explicit deletion of a single container file when no live block, trip expense,
//! synced block, or wiki revision seal references it.

use fvoci_model::FileRecord;

use crate::Store;
use crate::db::{FromRow as _, Id, LockRank, RowLock, Scope};
use crate::error::StoreError;
use crate::files::{FILE_COLUMN_COUNT, FILE_COLUMNS};
use crate::loose_objects;

/// Outcome of attempting to delete a single container file via WebDAV.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteFileOutcome {
    /// No file with that stored name exists in the container.
    NotFound,
    /// At least one live block, trip expense, synced block, or revision seal still
    /// references this file; nothing was deleted.
    Referenced,
    /// The file record, its versions, and quota accounting were removed atomically.
    Deleted {
        /// The removed file record (for post-commit non-blob object cleanup).
        file: Box<FileRecord>,
        /// Content-addressed blob paths whose `ref_count` dropped to `0`.
        zeroed_blob_paths: Vec<String>,
    },
}

impl Store {
    /// Atomically deletes the file `stored_name` of `container_id` if no live block,
    /// trip expense, synced block, or wiki revision seal references it.
    ///
    /// Acquires `LockRank::Container` on the file record before checking references,
    /// forgetting `file_versions`, decrementing blob references (`LockRank::Blob`), and
    /// releasing `org_storage` bytes, so a concurrent write attaching the file serializes
    /// cleanly with deletion.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `container_id` is malformed or
    /// [`StoreError::Database`] if any statement fails.
    pub async fn delete_unreferenced_file(
        &self,
        container_id: &str,
        stored_name: &str,
    ) -> Result<DeleteFileOutcome, StoreError> {
        self.transaction(async |scope| {
            let org_col = loose_objects::org_column(scope);
            let mut sql = scope.sql(["SELECT ", FILE_COLUMNS]);
            if let Some(col) = org_col {
                sql.push([", ", col]);
            }
            sql.push(" FROM files WHERE container_id = ")
                .bind(Id(container_id))
                .push_bind(" AND name = ", stored_name)
                .push_lock(scope.row_lock(LockRank::Container, container_id, RowLock::Update));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(DeleteFileOutcome::NotFound);
            };
            let file = FileRecord::from_row(&row)?;
            let org_id = org_col.map(|_| row.id(FILE_COLUMN_COUNT)).transpose()?;

            if has_live_reference(scope, container_id, stored_name, &file.id).await? {
                return Ok(DeleteFileOutcome::Referenced);
            }

            let mut clear_refs = scope.sql("DELETE FROM file_refs WHERE container_id = ");
            clear_refs
                .bind(Id(container_id))
                .push_bind(" AND name = ", stored_name);
            scope.execute(clear_refs).await?;

            let mut delete_file = scope.sql("DELETE FROM files WHERE id = ");
            delete_file.bind(Id(&file.id));
            scope.execute(delete_file).await?;

            let mut doomed = Vec::new();
            let mut blob_refs = Vec::new();
            if let Some(blob_id) = &file.blob_id {
                blob_refs.push((blob_id.clone(), org_id.clone()));
            } else {
                doomed.push((file.path.clone(), org_id.clone()));
            }
            loose_objects::doom(scope, &doomed).await?;

            let forgotten = crate::file_versions::forget(scope, &[file.id.as_str()]).await?;
            blob_refs.extend(forgotten.blob_refs);
            let zeroed_blob_paths = crate::blobs::dec_refs_in_tx(scope, &blob_refs).await?;

            let freed_bytes = forgotten
                .bytes_by_file
                .get(&file.id)
                .copied()
                .unwrap_or(file.size);
            crate::storage_quota::adjust_used_bytes_in_tx(scope, org_id.as_deref(), -freed_bytes)
                .await?;

            Ok(DeleteFileOutcome::Deleted {
                file: Box::new(file),
                zeroed_blob_paths,
            })
        })
        .await
    }
}

/// Whether any live block, trip expense, synced block, or wiki revision seal references
/// `(container_id, stored_name)` / `file_id`.
async fn has_live_reference(
    scope: &mut Scope<'_>,
    container_id: &str,
    stored_name: &str,
    file_id: &str,
) -> Result<bool, StoreError> {
    let mut ref_sql = scope.sql("SELECT 1 FROM file_refs AS r WHERE r.container_id = ");
    ref_sql
        .bind(Id(container_id))
        .push_bind(" AND r.name = ", stored_name)
        .push_bind(" AND r.in_block = ", true)
        .push(" AND (EXISTS (SELECT 1 FROM blocks AS b WHERE b.id = r.block_id")
        .push(&scope.same_organization(&[("b", "r")]))
        .push(
            ") OR EXISTS (SELECT 1 FROM trip_expenses AS t WHERE t.id = r.block_id \
             AND t.container_id = r.container_id",
        )
        .push(&scope.same_organization(&[("t", "r")]))
        .push(
            ") OR EXISTS (SELECT 1 FROM synced_blocks AS s WHERE s.id = r.block_id \
             AND s.source_container_id = r.container_id",
        )
        .push(&scope.same_organization(&[("s", "r")]))
        .push(")) LIMIT 1");
    if scope.fetch_optional(ref_sql).await?.is_some() {
        return Ok(true);
    }

    let mut seal_sql = scope.sql("SELECT 1 FROM wiki_revision_seal_files WHERE file_id = ");
    seal_sql.bind(Id(file_id)).push(" LIMIT 1");
    Ok(scope.fetch_optional(seal_sql).await?.is_some())
}
