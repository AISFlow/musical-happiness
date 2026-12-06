//! Cached plain-text storage (`search_text`) and lazy backfill for file versions.

use std::fmt;

use super::{Head, KeptFileVersion, no_file};
use crate::Store;
use crate::db::{Id, OptId, Scope, Time};
use crate::error::StoreError;
use crate::loose_objects;

/// Maximum UTF-8 bytes of `search_text` stored per file version (128 KiB).
pub const MAX_VERSION_SEARCH_TEXT_BYTES: usize = 128 * 1024;

/// Extracted plain text and truncation state for a file version.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct VersionSearchText<'a> {
    /// Normalized UTF-8 plain text (`""` for confirmed empty, unsupported, or unreadable files).
    pub text: &'a str,
    /// Whether extraction or storage byte caps truncated `text`.
    pub truncated: bool,
}

impl VersionSearchText<'_> {
    /// Truncates `self.text` to at most [`MAX_VERSION_SEARCH_TEXT_BYTES`] on a UTF-8
    /// character boundary, preserving or setting `truncated`.
    pub(super) fn bounded(self) -> Self {
        if self.text.len() <= MAX_VERSION_SEARCH_TEXT_BYTES {
            return self;
        }
        Self {
            text: &self.text[..self.text.floor_char_boundary(MAX_VERSION_SEARCH_TEXT_BYTES)],
            truncated: true,
        }
    }
}

impl fmt::Debug for VersionSearchText<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VersionSearchText")
            .field("text_bytes", &self.text.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

/// A kept version of a file together with its cached plain text (`search_text`).
#[derive(Clone, PartialEq, Eq)]
pub struct FileVersionText {
    /// Metadata and object path of this version.
    pub version: KeptFileVersion,
    /// Extracted plain text cached for this version; `None` when not yet extracted and
    /// `Some("")` when confirmed empty, unsupported, encrypted, or corrupt.
    pub search_text: Option<String>,
    /// Whether extraction or storage byte caps truncated `search_text`.
    pub search_text_truncated: bool,
}

impl fmt::Debug for FileVersionText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FileVersionText")
            .field("version", &self.version)
            .field("text_bytes", &self.search_text.as_deref().map(str::len))
            .field("search_text_truncated", &self.search_text_truncated)
            .finish()
    }
}

/// Two kept versions of a file requested for comparison, with the file's extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileVersionPair {
    /// Lower-cased extension of the file with its leading dot (for example `.docx`).
    pub extension: String,
    /// Base version being compared from.
    pub from: FileVersionText,
    /// Target version being compared to.
    pub to: FileVersionText,
}

/// Extracted text columns read from `files` only on the narrow paths that need them.
pub(super) struct StoredFileText {
    pub(super) search_text: Option<String>,
    pub(super) search_text_truncated: bool,
}

impl StoredFileText {
    pub(super) fn as_version_text(&self) -> Option<VersionSearchText<'_>> {
        self.search_text.as_deref().map(|text| VersionSearchText {
            text,
            truncated: self.search_text_truncated,
        })
    }
}

/// Reads `search_text`, `search_text_extracted`, and `search_text_truncated` for one
/// `files` row without loading TOAST payloads into general [`Head`] reads.
pub(super) async fn read_file_search_text(
    scope: &mut Scope<'_>,
    file_id: &str,
) -> Result<StoredFileText, StoreError> {
    let mut sql = scope.sql(
        "SELECT search_text, search_text_extracted, search_text_truncated \
         FROM files WHERE id = ",
    );
    sql.bind(Id(file_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(StoredFileText {
            search_text: None,
            search_text_truncated: false,
        });
    };
    let text = row.text(0)?;
    let extracted = row.bool(1)? || !text.is_empty();
    let truncated = row.bool(2)?;
    Ok(StoredFileText {
        search_text: extracted.then_some(text),
        search_text_truncated: truncated,
    })
}

/// The highest version number recorded in `file_versions` for `file_id`, or `None` while
/// the file has no rows there.
async fn newest_version(scope: &mut Scope<'_>, file_id: &str) -> Result<Option<i64>, StoreError> {
    let same_org = scope.same_organization(&[("fv", "f")]);
    let mut sql = scope.sql(
        "SELECT fv.version FROM file_versions AS fv \
         JOIN files AS f ON f.id = fv.file_id",
    );
    sql.push(&same_org)
        .push_bind(" WHERE f.id = ", Id(file_id))
        .push(" ORDER BY fv.version DESC LIMIT 1");
    scope
        .fetch_optional(sql)
        .await?
        .map(|row| row.int(0))
        .transpose()
}

impl Store {
    /// Reads two kept versions of a file together with their cached `search_text`.
    ///
    /// `from_version` and `to_version` may be equal. While a file has never been given a
    /// second version (`file_versions` has no rows for it), its `files` record supplies
    /// version 1 and its `search_text`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board has no file of that stored name or
    /// either version is missing (or no longer kept), and [`StoreError::Database`] if a
    /// query fails.
    pub async fn file_version_pair(
        &self,
        container_id: &str,
        stored_name: &str,
        from_version: i64,
        to_version: i64,
    ) -> Result<FileVersionPair, StoreError> {
        self.with_conn(async |scope| {
            let file = Head::read(scope, container_id, stored_name)
                .await?
                .ok_or_else(no_file)?;
            if from_version <= 0 || to_version <= 0 {
                return Err(StoreError::not_found("version"));
            }
            let Some(newest) = newest_version(scope, &file.id).await? else {
                if from_version == file.version && to_version == file.version {
                    let stored = read_file_search_text(scope, &file.id).await?;
                    let only = FileVersionText {
                        version: KeptFileVersion {
                            version: file.version,
                            path: file.path,
                            size: file.size,
                            created_at: file.created_at,
                            created_by: file.created_by,
                            restored_from: None,
                            is_current: true,
                            blob_id: file.blob_id,
                        },
                        search_text: stored.search_text,
                        search_text_truncated: stored.search_text_truncated,
                    };
                    return Ok(FileVersionPair {
                        extension: file.extension,
                        from: only.clone(),
                        to: only,
                    });
                }
                return Err(StoreError::not_found("version"));
            };
            let wanted: &[i64] = if from_version == to_version {
                &[from_version]
            } else {
                &[from_version, to_version]
            };
            let same_org = scope.same_organization(&[("fv", "f")]);
            let mut sql = scope.sql(
                "SELECT fv.version, fv.path, fv.size, fv.created_at, fv.created_by, \
                 fv.restored_from, fv.search_text, fv.search_text_truncated, fv.blob_id \
                 FROM file_versions AS fv \
                 JOIN files AS f ON f.id = fv.file_id",
            );
            sql.push(&same_org)
                .push_bind(" WHERE f.id = ", Id(&file.id))
                .push_bind(" AND f.container_id = ", Id(container_id))
                .push(" AND fv.version IN (")
                .bind_list(wanted.iter().copied())
                .push(")");
            let rows = scope.fetch_all(sql).await?;
            let mut from_found = None;
            let mut to_found = None;
            for row in &rows {
                let version = row.int(0)?;
                let entry = FileVersionText {
                    version: KeptFileVersion {
                        version,
                        path: row.text(1)?,
                        size: row.int(2)?,
                        created_at: row.time(3)?,
                        created_by: row.id(4)?,
                        restored_from: row.opt_int(5)?,
                        is_current: version == newest,
                        blob_id: row.opt_id(8)?,
                    },
                    search_text: row.opt_text(6)?,
                    search_text_truncated: row.bool(7)?,
                };
                if version == from_version && version == to_version {
                    from_found = Some(entry.clone());
                    to_found = Some(entry);
                } else if version == from_version {
                    from_found = Some(entry);
                } else if version == to_version {
                    to_found = Some(entry);
                }
            }
            let (Some(from), Some(to)) = (from_found, to_found) else {
                return Err(StoreError::not_found("version"));
            };
            Ok(FileVersionPair {
                extension: file.extension,
                from,
                to,
            })
        })
        .await
    }

    /// Persists lazily extracted `search_text` (including confirmed empty results) for a
    /// version whose cached text is still unextracted (`NULL`).
    ///
    /// Matches `(file_id, version, path)` and updates `files` before `file_versions` to
    /// match the lock order of version writes (`files -> file_versions`) and avoid
    /// PostgreSQL deadlocks. Marks both updates with `changing_no_access` so organization
    /// visibility caches are not invalidated.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails. Missing files or versions
    /// are ignored.
    pub async fn backfill_file_version_search_text(
        &self,
        container_id: &str,
        stored_name: &str,
        version: i64,
        path: &str,
        extracted: VersionSearchText<'_>,
    ) -> Result<(), StoreError> {
        if version <= 0 {
            return Ok(());
        }
        let bounded = extracted.bounded();
        self.transaction(async |scope| {
            let Some(file) = Head::read(scope, container_id, stored_name).await? else {
                return Ok(());
            };
            let mut update_file = scope.sql("UPDATE files SET search_text = ");
            update_file
                .changing_no_access()
                .bind(bounded.text)
                .push_bind(", search_text_extracted = ", true)
                .push_bind(", search_text_truncated = ", bounded.truncated)
                .push_bind(" WHERE id = ", Id(&file.id))
                .push_bind(" AND version = ", version)
                .push_bind(" AND path = ", path)
                .push_bind(" AND search_text_extracted = ", false)
                .push(" AND search_text = ''");
            scope.execute(update_file).await?;

            let mut update_version = scope.sql("UPDATE file_versions SET search_text = ");
            update_version
                .changing_no_access()
                .bind(bounded.text)
                .push_bind(", search_text_truncated = ", bounded.truncated)
                .push_bind(" WHERE file_id = ", Id(&file.id))
                .push_bind(" AND version = ", version)
                .push_bind(" AND path = ", path)
                .push(" AND search_text IS NULL");
            scope.execute(update_version).await?;
            Ok(())
        })
        .await
    }
}

/// Deletes versions `<= cutoff` of `file_id`, dooming legacy objects and recording `-1`
/// blob reference deltas into `blob_deltas`, returning the pruned byte total.
pub(super) async fn prune_old_versions(
    scope: &mut Scope<'_>,
    file_id: &str,
    org_id: Option<&str>,
    cutoff: i64,
    blob_deltas: &mut Vec<(String, Option<String>, i64)>,
) -> Result<i64, StoreError> {
    let mut sql = scope.sql("DELETE FROM file_versions WHERE file_id = ");
    sql.bind(Id(file_id))
        .push_bind(" AND version <= ", cutoff)
        .push(" RETURNING path, size, blob_id");
    let mut doomed = Vec::new();
    let mut pruned_bytes = 0_i64;
    for row in scope.fetch_all(sql).await? {
        pruned_bytes = pruned_bytes.saturating_add(row.int(1)?);
        let row_org = org_id.map(str::to_owned);
        if let Some(blob_id) = row.opt_id(2)? {
            blob_deltas.push((blob_id, row_org, -1));
        } else {
            doomed.push((row.text(0)?, row_org));
        }
    }
    loose_objects::doom(scope, &doomed).await?;
    Ok(pruned_bytes)
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal files head-version update"
)]
pub(super) async fn update_file_head(
    scope: &mut Scope<'_>,
    file_id: &str,
    prev_version: i64,
    next_version: i64,
    path: &str,
    size: i64,
    updated_at: i64,
    (text, extracted, truncated): (&str, bool, bool),
    blob_id: Option<&str>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE files SET version = ");
    sql.bind(next_version)
        .push_bind(", path = ", path)
        .push_bind(", size = ", size)
        .push_bind(", updated_at = ", Time(updated_at))
        .push_bind(", search_text = ", text)
        .push_bind(", search_text_extracted = ", extracted)
        .push_bind(", search_text_truncated = ", truncated)
        .push_bind(", blob_id = ", OptId(blob_id.unwrap_or_default()))
        .push_bind(" WHERE id = ", Id(file_id))
        .push_bind(" AND version = ", prev_version);
    if scope.execute(sql).await? != 1 {
        return Err(StoreError::Corrupt {
            column: "version",
            reason: format!("the record of file {file_id} changed while it was held"),
        });
    }
    Ok(())
}
