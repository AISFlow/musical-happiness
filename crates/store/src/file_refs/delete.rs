//! Explicit deletion of a single container file when no live block, trash item,
//! version history entry, trip expense, synced block, or wiki revision seal references it.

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
    /// The file's current version no longer matches the conditional request's expected version.
    VersionMismatch,
    /// At least one block, trash item, version history entry, trip expense, synced block,
    /// or revision seal still references this file; nothing was deleted.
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
    /// Pins a standalone WebDAV-uploaded attachment to its container in `file_refs`
    /// (`block_id = container_id`, `in_block = false`) and clears `files.unreferenced_at`
    /// so [`Store::collect_unreferenced_files`] does not garbage-collect unlinked vault files.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `container_id` is malformed,
    /// [`StoreError::NotFound`] if the container or file record is absent, or
    /// [`StoreError::Database`] if any statement fails.
    pub async fn pin_vault_attachment(
        &self,
        container_id: &str,
        stored_name: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            if !crate::containers::lock_container(scope, container_id).await? {
                return Err(StoreError::not_found(format_args!(
                    "container ID={container_id}"
                )));
            }
            let mut exists = scope.sql("SELECT 1 FROM files WHERE container_id = ");
            exists
                .bind(Id(container_id))
                .push_bind(" AND name = ", stored_name)
                .push(" LIMIT 1");
            if !scope.exists(exists).await? {
                return Err(StoreError::not_found(format_args!(
                    "file {stored_name} in container ID={container_id}"
                )));
            }
            let mut insert = scope
                .sql("INSERT INTO file_refs (block_id, container_id, name, in_block) VALUES (");
            insert
                .bind(Id(container_id))
                .push_bind(", ", Id(container_id))
                .push_bind(", ", stored_name)
                .push_bind(", ", false)
                .push(") ON CONFLICT (block_id, org_id, name) DO NOTHING");
            scope.execute(insert).await?;
            crate::file_refs::mark(scope, Some((container_id, &[stored_name.to_owned()]))).await
        })
        .await
    }

    /// Atomically deletes the file `stored_name` of `container_id` if and only if:
    /// - when `expected_version` is `Some(v)`, the locked row's `version` equals `v`
    ///   (otherwise returns [`DeleteFileOutcome::VersionMismatch`]), and
    /// - zero `file_refs` rows (live blocks, trash, version history, trip expenses, synced
    ///   blocks) and zero `wiki_revision_seal_files` rows reference it.
    ///
    /// Acquires the container lock (`containers::lock_container`) before locking the
    /// `files` row (`LockRank::Container`, `FOR UPDATE`), matching `wiki_seals` and
    /// `file_versions` so concurrent ELN revision sealing and attachment writes serialize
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
        expected_version: Option<i64>,
    ) -> Result<DeleteFileOutcome, StoreError> {
        self.transaction(async |scope| {
            if !crate::containers::lock_container(scope, container_id).await? {
                return Ok(DeleteFileOutcome::NotFound);
            }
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
            if let Some(expected) = expected_version
                && file.version != expected
            {
                return Ok(DeleteFileOutcome::VersionMismatch);
            }
            let org_id = org_col.map(|_| row.id(FILE_COLUMN_COUNT)).transpose()?;

            if has_any_reference(
                scope,
                container_id,
                stored_name,
                &file.id,
                org_id.as_deref(),
            )
            .await?
            {
                return Ok(DeleteFileOutcome::Referenced);
            }

            let mut delete_pin = scope.sql("DELETE FROM file_refs WHERE block_id = ");
            delete_pin
                .bind(Id(container_id))
                .push_bind(" AND container_id = ", Id(container_id))
                .push_bind(" AND name = ", stored_name);
            if let Some(org) = org_id.as_deref() {
                delete_pin.push_bind(" AND org_id = ", Id(org));
            }
            scope.execute(delete_pin).await?;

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

/// Whether ANY row in `file_refs` for `(container_id, stored_name)` (live blocks, trash,
/// version history, trip expenses, or synced blocks) or ANY row in
/// `wiki_revision_seal_files` for `file_id` references this file within the same org.
async fn has_any_reference(
    scope: &mut Scope<'_>,
    container_id: &str,
    stored_name: &str,
    file_id: &str,
    org_id: Option<&str>,
) -> Result<bool, StoreError> {
    let mut ref_sql = scope.sql("SELECT 1 FROM file_refs WHERE container_id = ");
    ref_sql
        .bind(Id(container_id))
        .push_bind(" AND name = ", stored_name)
        .push_bind(" AND block_id <> ", Id(container_id));
    if let Some(org) = org_id {
        ref_sql.push_bind(" AND org_id = ", Id(org));
    }
    ref_sql.push(" LIMIT 1");
    if scope.exists(ref_sql).await? {
        return Ok(true);
    }

    let mut seal_sql = scope.sql("SELECT 1 FROM wiki_revision_seal_files WHERE ");
    if let Some(org) = org_id {
        seal_sql.push_bind("org_id = ", Id(org)).push(" AND ");
    } else if let Some(org) = scope.named_org() {
        seal_sql.push_bind("org_id = ", org).push(" AND ");
    }
    seal_sql
        .push_bind("file_id = ", Id(file_id))
        .push(" LIMIT 1");
    scope.exists(seal_sql).await
}
