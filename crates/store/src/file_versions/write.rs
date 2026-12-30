//! A new version of a file: an upload that becomes one, or an older version gone back
//! to, written against the version it was made from.

use super::diff_text::read_file_search_text;
use super::{
    Head, KeptFileVersion, NewBytes, NewRow, RestoredCopy, UnusableUpload, VersionAdded,
    VersionRestored, VersionSearchText, diff_text, has_row, head, hold, versions_of,
};
use crate::Store;
use crate::db::{Id, OptId, Param, Scope, Time};
use crate::error::StoreError;
use crate::files::check_new_path;
use crate::loose_objects::{self, LooseState};

impl Store {
    /// Makes the uploaded file `upload` of a board the new version of its file
    /// `stored_name`, written by `user_id` from the version `base`: the upload's
    /// object becomes the version's, and its record goes, so that it is no file of its
    /// own any more. Versions past those kept go, the oldest first, and their objects
    /// are doomed.
    ///
    /// The upload is one that nothing shows yet and that has the file's extension. The
    /// file keeps the name it was uploaded with.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board is not there or has no file of
    /// the stored name, and [`StoreError::Database`] if a statement fails; nothing
    /// changed then.
    pub async fn add_file_version(
        &self,
        container_id: &str,
        stored_name: &str,
        base: i64,
        upload: &str,
        user_id: &str,
    ) -> Result<VersionAdded, StoreError> {
        let kept = self.file_versions_kept();
        self.transaction(async |scope| {
            let (file, source) = hold(scope, container_id, stored_name, Some(upload)).await?;
            if file.version != base {
                return Ok(VersionAdded::Stale {
                    current: file.version,
                });
            }
            if upload == stored_name {
                return Ok(VersionAdded::Unusable(UnusableUpload::SameFile));
            }
            let Some(source) = source else {
                return Ok(VersionAdded::Unusable(UnusableUpload::Missing));
            };
            if let Some(why) = unusable(scope, container_id, upload, &file, &source).await? {
                return Ok(VersionAdded::Unusable(why));
            }
            // Read the upload's extracted text before its row is removed from `files`.
            let source_text = read_file_search_text(scope, &source.id).await?;
            // The upload's record goes, and its object is the version's: one record
            // names the place again once the file's does.
            let mut sql = scope.sql("DELETE FROM files WHERE id = ");
            sql.bind(Id(&source.id));
            scope.execute(sql).await?;
            let bytes = NewBytes {
                path: &source.path,
                size: source.size,
                by: user_id,
                restored_from: None,
                search_text: source_text.as_version_text(),
                blob_id: source.blob_id.as_deref(),
                from_deleted_upload: true,
                settlement: None,
            };
            write(scope, &file, bytes, kept)
                .await
                .map(VersionAdded::Written)
        })
        .await
    }

    /// Makes a copy of the bytes of an older version of a file the file's new version,
    /// written from the version `base`, and takes the copy's mark of writing away in
    /// the same transaction. Versions past those kept go, the oldest first, and their
    /// objects are doomed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidPath`] for a place spelled otherwise than the one
    /// way, [`StoreError::NotFound`] if the board is not there, has no file of the
    /// stored name, or the file has the version copied no more, and
    /// [`StoreError::Database`] if a statement fails. Nothing changed then, and the
    /// copy is still marked as being written.
    pub async fn restore_file_version(
        &self,
        container_id: &str,
        stored_name: &str,
        base: i64,
        copy: RestoredCopy<'_>,
        settlement: Option<crate::SettleReservation<'_>>,
    ) -> Result<VersionRestored, StoreError> {
        check_new_path(copy.path)?;
        let kept = self.file_versions_kept();
        self.transaction(async |scope| {
            let (file, _) = hold(scope, container_id, stored_name, None).await?;
            if file.version != base {
                return Ok(VersionRestored::Stale {
                    current: file.version,
                });
            }
            let source = versions_of(scope, &file)
                .await?
                .into_iter()
                .find(|kept| kept.version == copy.from)
                .ok_or_else(|| StoreError::not_found("version"))?;
            if copy.blob_id.is_none() {
                let mut sql = scope.sql("DELETE FROM loose_objects WHERE path = ");
                sql.bind(copy.path)
                    .push_bind(" AND state = ", LooseState::Writing.as_str());
                if scope.execute(sql).await? == 0 {
                    loose_objects::doom(scope, &[(copy.path.to_owned(), file.org_id.clone())])
                        .await?;
                    return Ok(VersionRestored::GivenUp);
                }
            }
            let bytes = NewBytes {
                path: copy.path,
                size: source.size,
                by: copy.by,
                restored_from: Some(copy.from),
                search_text: copy.search_text,
                blob_id: copy.blob_id,
                from_deleted_upload: false,
                settlement,
            };
            write(scope, &file, bytes, kept)
                .await
                .map(VersionRestored::Written)
        })
        .await
    }
}

/// Why the upload `source` cannot become a version of `file`, if it cannot.
async fn unusable(
    scope: &mut Scope<'_>,
    container_id: &str,
    upload: &str,
    file: &Head,
    source: &Head,
) -> Result<Option<UnusableUpload>, StoreError> {
    if source.extension != file.extension {
        return Ok(Some(UnusableUpload::OtherExtension));
    }
    let mut sql = scope.sql("SELECT 1 FROM file_refs WHERE container_id = ");
    sql.bind(Id(container_id))
        .push_bind(" AND name = ", upload)
        .push(" LIMIT 1");
    if scope.exists(sql).await? {
        return Ok(Some(UnusableUpload::Shown));
    }
    if source.version != 1 || has_row(scope, &source.id, None).await? {
        return Ok(Some(UnusableUpload::HasVersions));
    }
    Ok(None)
}

async fn insert_row(scope: &mut Scope<'_>, file: &Head, row: NewRow<'_>) -> Result<(), StoreError> {
    let (bounded_text, truncated) = match row.search_text.map(VersionSearchText::bounded) {
        Some(bounded) => (Some(bounded.text.to_owned()), bounded.truncated),
        None => (None, false),
    };
    let mut sql = scope.sql(
        "INSERT INTO file_versions \
         (file_id, version, path, size, created_at, created_by, restored_from, search_text, search_text_truncated, blob_id",
    );
    sql.push(if file.org_id.is_some() {
        ", org_id) VALUES ("
    } else {
        ") VALUES ("
    })
    .bind(Id(&file.id))
    .push_bind(", ", row.version)
    .push_bind(", ", row.path)
    .push_bind(", ", row.size)
    .push_bind(", ", Time(row.created_at))
    .push_bind(", ", OptId(row.created_by));
    match row.restored_from {
        Some(from) => sql.push_bind(", ", from),
        None => sql.push(", NULL"),
    };
    sql.push_bind(", ", Param::OptText(bounded_text))
        .push_bind(", ", truncated)
        .push_bind(", ", OptId(row.blob_id.unwrap_or_default()));
    if let Some(org_id) = &file.org_id {
        sql.push_bind(", ", Id(org_id));
    }
    sql.push(")");
    scope.execute(sql).await?;
    Ok(())
}

async fn seed_first_version_deltas(
    scope: &mut Scope<'_>,
    file: &Head,
    bytes: NewBytes<'_>,
    first_text: Option<diff_text::StoredFileText>,
) -> Result<Vec<(String, Option<String>, i64)>, StoreError> {
    let mut deltas: Vec<(String, Option<String>, i64)> = Vec::new();
    if let Some(first_text) = first_text {
        insert_row(
            scope,
            file,
            NewRow {
                version: file.version,
                path: &file.path,
                size: file.size,
                created_at: file.created_at,
                created_by: &file.created_by,
                restored_from: None,
                search_text: first_text.as_version_text(),
                blob_id: file.blob_id.as_deref(),
            },
        )
        .await?;
    } else if let Some(old_blob) = &file.blob_id {
        deltas.push((old_blob.clone(), file.org_id.clone(), -1));
    }
    if let Some(new_blob) = bytes.blob_id {
        let inc = if bytes.from_deleted_upload { 1 } else { 2 };
        deltas.push((new_blob.to_owned(), file.org_id.clone(), inc));
    }
    Ok(deltas)
}

/// Writes `bytes` as the new version of a held file ([`hold`]) and forgets the versions
/// past the `kept` newest. Its new text marks the file for the index job
/// (`files_search_is_stale`): the blocks that show it find it once that has run.
async fn write(
    scope: &mut Scope<'_>,
    file: &Head,
    bytes: NewBytes<'_>,
    kept: i64,
) -> Result<KeptFileVersion, StoreError> {
    let version = file.version + 1;
    let cutoff = version.saturating_sub(kept);
    let first_text = if has_row(scope, &file.id, Some(file.version)).await? {
        None
    } else {
        Some(read_file_search_text(scope, &file.id).await?)
    };
    let locked = head::lock_version_blobs(
        scope,
        &file.id,
        file.blob_id.as_deref(),
        bytes.blob_id,
        cutoff,
    )
    .await?;
    let mut blob_deltas = seed_first_version_deltas(scope, file, bytes, first_text).await?;
    let created_at = scope.now_millis();
    let (file_text, file_extracted, file_truncated) =
        match bytes.search_text.map(VersionSearchText::bounded) {
            Some(bounded) => (bounded.text, true, bounded.truncated),
            None => ("", false, false),
        };
    insert_row(
        scope,
        file,
        NewRow {
            version,
            path: bytes.path,
            size: bytes.size,
            created_at,
            created_by: bytes.by,
            restored_from: bytes.restored_from,
            search_text: file_extracted.then_some(VersionSearchText {
                text: file_text,
                truncated: file_truncated,
            }),
            blob_id: bytes.blob_id,
        },
    )
    .await?;
    head::update_file_head(
        scope,
        &head::HeadUpdate {
            file_id: &file.id,
            prev_version: file.version,
            next_version: version,
            path: bytes.path,
            size: bytes.size,
            updated_at: created_at,
            search_text: file_text,
            search_text_extracted: file_extracted,
            search_text_truncated: file_truncated,
            blob_id: bytes.blob_id,
        },
    )
    .await?;
    let pruned_bytes = head::prune_old_versions(
        scope,
        &file.id,
        file.org_id.as_deref(),
        cutoff,
        &mut blob_deltas,
    )
    .await?;
    head::finish_version_accounting(
        scope,
        &locked,
        &blob_deltas,
        head::VersionAccounting {
            org_id: file.org_id.as_deref(),
            added_bytes: if bytes.from_deleted_upload {
                0
            } else {
                bytes.size
            },
            pruned_bytes,
            settlement: bytes.settlement,
        },
    )
    .await?;
    Ok(KeptFileVersion {
        version,
        path: bytes.path.to_owned(),
        size: bytes.size,
        created_at,
        created_by: bytes.by.to_owned(),
        restored_from: bytes.restored_from,
        is_current: true,
        blob_id: bytes.blob_id.map(str::to_owned),
    })
}
