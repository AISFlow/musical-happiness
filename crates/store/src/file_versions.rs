//! The versions of a file (`file_versions`): the bytes it had before it was written
//! anew, kept to be read and gone back to.
//!
//! A file's record names its newest version: where its bytes are, their size, and the
//! number of the version, from 1. A file that was never written anew has no row here:
//! its record is its only version. The write that gives it a second one puts down a
//! row for the first too, and from then on the file has a row per version kept, the
//! newest among them. The store keeps the newest ([`Store::set_file_versions_kept`]);
//! the row of an older one goes, and its object is doomed in the same transaction.
//!
//! A new version is written against the one it was made from: a write that names
//! another version than the file's newest changes nothing
//! ([`VersionAdded::Stale`], [`VersionRestored::Stale`]). Of two writes made from the
//! same version, the board's lock lets one in first, and the other finds a newer
//! version.
//!
//! The rows have no key to the record. A board in the trash keeps its file records
//! with it (`deleted_containers.files`) and the rows stay here meanwhile; they go when
//! the record goes for good ([`forget`]): with its board out of the trash, or as a file
//! that no block shows any more.

use std::fmt;
use std::sync::atomic::Ordering;

use fvoci_model::{BlockType, SearchKind};

use crate::Store;
use crate::containers;
use crate::db::{Id, LockRank, OptId, Row, RowLock, Scope, SqlFragment, Time};
use crate::error::StoreError;
use crate::files::check_new_path;
use crate::loose_objects::{self, LooseState};

/// How many versions of a file the store keeps unless told otherwise.
pub const DEFAULT_FILE_VERSIONS_KEPT: u32 = 50;

/// Maximum UTF-8 bytes of `search_text` stored per file version (128 KiB).
pub const MAX_VERSION_SEARCH_TEXT_BYTES: usize = 128 * 1024;

/// How many records one statement of [`forget`] names.
const FORGET_BATCH: usize = 300;

/// A version of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptFileVersion {
    /// Its number among the file's, from 1; versions no longer kept leave the lowest
    /// numbers out.
    pub version: i64,
    /// Where its bytes are in the file storage.
    pub path: String,
    /// Their size.
    pub size: i64,
    /// When it was written, in milliseconds since the epoch.
    pub created_at: i64,
    /// Who wrote it; empty where nobody is known to have.
    pub created_by: String,
    /// The version whose bytes it took, if it was made by going back to one.
    pub restored_from: Option<i64>,
    /// Whether it is the file's newest: what the file is read as.
    pub is_current: bool,
}

/// A kept version of a file together with its cached plain text (`search_text`).
#[derive(Clone, PartialEq, Eq)]
pub struct FileVersionText {
    /// Metadata and object path of this version.
    pub version: KeptFileVersion,
    /// Extracted plain text cached for this version; empty when none was stored.
    pub search_text: String,
}

impl fmt::Debug for FileVersionText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FileVersionText")
            .field("version", &self.version)
            .field("text_bytes", &self.search_text.len())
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

/// Why an uploaded file cannot become a version of another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnusableUpload {
    /// The board has no file of that name.
    Missing,
    /// It is the file it was to become a version of.
    SameFile,
    /// Its name ends in another extension than the file's.
    OtherExtension,
    /// A block shows it, or a kept version of a body or a comment does.
    Shown,
    /// It has versions of its own.
    HasVersions,
}

/// What became of an uploaded file that was to become a file's new version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionAdded {
    /// It is the file's newest version, and no file of its own any more.
    Written(KeptFileVersion),
    /// The file's newest version is `current`, not the one the write was made from.
    /// Nothing changed: the upload is the file it was.
    Stale {
        /// The number of the file's newest version.
        current: i64,
    },
    /// The upload cannot become a version. Nothing changed.
    Unusable(UnusableUpload),
}

/// What became of a copy of an older version's bytes that was to become the file's
/// new version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionRestored {
    /// The copy is the file's newest version.
    Written(KeptFileVersion),
    /// The file's newest version is `current`, not the one the write was made from.
    /// Nothing changed, and the copy is still marked as being written.
    Stale {
        /// The number of the file's newest version.
        current: i64,
    },
    /// The copy was given up while it was written: nothing changed, and it is doomed.
    GivenUp,
}

/// An older version's bytes, copied to a place marked as being written
/// ([`Store::mark_writing`]), to become a file's new version.
#[derive(Debug, Clone, Copy)]
pub struct RestoredCopy<'a> {
    /// The version the bytes were copied from.
    pub from: i64,
    /// Where the copy is.
    pub path: &'a str,
    /// Who goes back to the version.
    pub by: &'a str,
    /// Extracted searchable plain text of the restored version; empty when none.
    pub search_text: &'a str,
}

impl Store {
    /// Sets how many versions of a file are kept, the newest. At least one. Counts for
    /// the versions written after.
    pub fn set_file_versions_kept(&self, kept: u32) {
        self.inner
            .file_versions_kept
            .store(kept.max(1), Ordering::Relaxed);
    }

    fn file_versions_kept(&self) -> i64 {
        i64::from(self.inner.file_versions_kept.load(Ordering::Relaxed))
    }

    /// The versions kept of a file of a board, the newest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board has no file of that stored name,
    /// and [`StoreError::Database`] if a query fails.
    pub async fn file_versions(
        &self,
        container_id: &str,
        stored_name: &str,
    ) -> Result<Vec<KeptFileVersion>, StoreError> {
        self.with_conn(async |scope| {
            let file = Head::read(scope, container_id, stored_name)
                .await?
                .ok_or_else(no_file)?;
            versions_of(scope, &file).await
        })
        .await
    }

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
                    let only = FileVersionText {
                        version: KeptFileVersion {
                            version: file.version,
                            path: file.path,
                            size: file.size,
                            created_at: file.created_at,
                            created_by: file.created_by,
                            restored_from: None,
                            is_current: true,
                        },
                        search_text: file.search_text,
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
                 fv.restored_from, fv.search_text \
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
                    },
                    search_text: row.text(6)?,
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

    /// Persists lazily extracted `search_text` for a version whose cached text is still
    /// empty.
    ///
    /// Matches `(file_id, version, path)` and writes only when `search_text = ''`, so
    /// concurrent updates or already-populated rows are never overwritten.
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
        search_text: &str,
    ) -> Result<(), StoreError> {
        let bounded = truncate_utf8(search_text, MAX_VERSION_SEARCH_TEXT_BYTES);
        if bounded.is_empty() || version <= 0 {
            return Ok(());
        }
        self.transaction(async |scope| {
            let Some(file) = Head::read(scope, container_id, stored_name).await? else {
                return Ok(());
            };
            let mut update_version = scope.sql("UPDATE file_versions SET search_text = ");
            update_version
                .bind(bounded)
                .push_bind(" WHERE file_id = ", Id(&file.id))
                .push_bind(" AND version = ", version)
                .push_bind(" AND path = ", path)
                .push(" AND search_text = ''");
            scope.execute(update_version).await?;

            let mut update_file = scope.sql("UPDATE files SET search_text = ");
            update_file
                .bind(bounded)
                .push_bind(" WHERE id = ", Id(&file.id))
                .push_bind(" AND version = ", version)
                .push_bind(" AND path = ", path)
                .push(" AND search_text = ''");
            scope.execute(update_file).await?;
            Ok(())
        })
        .await
    }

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
                search_text: &source.search_text,
            };
            write(scope, container_id, stored_name, &file, bytes, kept)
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
            let mut sql = scope.sql("DELETE FROM loose_objects WHERE path = ");
            sql.bind(copy.path)
                .push_bind(" AND state = ", LooseState::Writing.as_str());
            if scope.execute(sql).await? == 0 {
                // Doomed while it was copied, and perhaps removed since.
                loose_objects::doom(scope, &[(copy.path.to_owned(), file.org_id.clone())]).await?;
                return Ok(VersionRestored::GivenUp);
            }
            let bytes = NewBytes {
                path: copy.path,
                size: source.size,
                by: copy.by,
                restored_from: Some(copy.from),
                search_text: copy.search_text,
            };
            write(scope, container_id, stored_name, &file, bytes, kept)
                .await
                .map(VersionRestored::Written)
        })
        .await
    }
}

/// The record of a file, as far as its versions go.
#[derive(Debug, Clone)]
struct Head {
    id: String,
    version: i64,
    path: String,
    size: i64,
    created_at: i64,
    created_by: String,
    extension: String,
    search_text: String,
    /// The organization of the record, where the rows this handle writes must name it
    /// ([`loose_objects::org_column`]).
    org_id: Option<String>,
}

impl Head {
    const COLUMNS: &'static str =
        "name, id, version, path, size, created_at, created_by, extension, search_text";
    /// Where the organization's column is read, when it is: after [`Self::COLUMNS`].
    const ORG_COLUMN: usize = 9;

    async fn read(
        scope: &mut Scope<'_>,
        container_id: &str,
        stored_name: &str,
    ) -> Result<Option<Self>, StoreError> {
        // Nothing is held: a reader takes the record as it is.
        let sql = Self::select(scope, container_id, &[stored_name]);
        match scope.fetch_optional(sql).await? {
            Some(row) => Ok(Some(Self::from_row(&row, scope)?.1)),
            None => Ok(None),
        }
    }

    fn select(scope: &Scope<'_>, container_id: &str, names: &[&str]) -> crate::db::Sql {
        let mut head = SqlFragment::of(&["SELECT ", Self::COLUMNS]);
        if let Some(org) = loose_objects::org_column(scope) {
            head.push(", ").push(org);
        }
        head.push(" FROM files WHERE container_id = ");
        let mut sql = scope.sql(&head);
        sql.bind(Id(container_id))
            .push(" AND name IN (")
            .bind_list(names.iter().copied())
            .push(")");
        sql
    }

    /// The stored name of the row's record, and the record.
    fn from_row(row: &Row, scope: &Scope<'_>) -> Result<(String, Self), StoreError> {
        let org_id = loose_objects::org_column(scope)
            .map(|_| row.id(Self::ORG_COLUMN))
            .transpose()?;
        Ok((
            row.text(0)?,
            Self {
                id: row.id(1)?,
                version: row.int(2)?,
                path: row.text(3)?,
                size: row.int(4)?,
                created_at: row.time(5)?,
                created_by: row.id(6)?,
                extension: row.text(7)?,
                search_text: row.text(8)?,
                org_id,
            },
        ))
    }
}

fn no_file() -> StoreError {
    StoreError::not_found("file")
}

/// Holds a file of a board for a write of its versions, and with it the upload that is
/// to become one, if any: the board first, as every write of what is on it does, so
/// that the writes of a file's versions queue up and what is read here stays so until
/// the transaction ends; then the records, in the order of their identifiers, which
/// the collection of the files no block shows skips while they are held
/// ([`Store::collect_unreferenced_files`]).
async fn hold(
    scope: &mut Scope<'_>,
    container_id: &str,
    stored_name: &str,
    upload: Option<&str>,
) -> Result<(Head, Option<Head>), StoreError> {
    if !containers::lock_container(scope, container_id).await? {
        return Err(no_file());
    }
    let names: Vec<&str> = std::iter::once(stored_name).chain(upload).collect();
    let mut sql = Head::select(scope, container_id, &names);
    sql.push(" ORDER BY id").push_lock(scope.row_lock(
        LockRank::Container,
        container_id,
        RowLock::Update,
    ));
    let (mut file, mut source) = (None, None);
    for row in scope.fetch_all(sql).await? {
        let (name, head) = Head::from_row(&row, scope)?;
        if name == stored_name {
            file = Some(head);
        } else {
            source = Some(head);
        }
    }
    Ok((file.ok_or_else(no_file)?, source))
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

/// Truncates `text` to at most `max_bytes` bytes on a UTF-8 character boundary.
fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    &text[..text.floor_char_boundary(max_bytes)]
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

/// Whether a file has a row of `version`, or of any version for `None`.
async fn has_row(
    scope: &mut Scope<'_>,
    file_id: &str,
    version: Option<i64>,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM file_versions WHERE file_id = ");
    sql.bind(Id(file_id));
    if let Some(version) = version {
        sql.push_bind(" AND version = ", version);
    }
    sql.push(" LIMIT 1");
    scope.exists(sql).await
}

/// The versions kept of a file, the newest first: its rows, or its record alone while
/// it has none.
async fn versions_of(
    scope: &mut Scope<'_>,
    file: &Head,
) -> Result<Vec<KeptFileVersion>, StoreError> {
    let mut sql = scope.sql(
        "SELECT version, path, size, created_at, created_by, restored_from \
         FROM file_versions WHERE file_id = ",
    );
    sql.bind(Id(&file.id)).push(" ORDER BY version DESC");
    let rows = scope.fetch_all(sql).await?;
    if rows.is_empty() {
        return Ok(vec![KeptFileVersion {
            version: file.version,
            path: file.path.clone(),
            size: file.size,
            created_at: file.created_at,
            created_by: file.created_by.clone(),
            restored_from: None,
            is_current: true,
        }]);
    }
    // The newest row is the file's version, whatever the record said when it was
    // read: a version written since is in the rows.
    let newest = rows.first().map(|row| row.int(0)).transpose()?;
    rows.iter()
        .map(|row| {
            let version = row.int(0)?;
            Ok(KeptFileVersion {
                version,
                path: row.text(1)?,
                size: row.int(2)?,
                created_at: row.time(3)?,
                created_by: row.id(4)?,
                restored_from: row.opt_int(5)?,
                is_current: Some(version) == newest,
            })
        })
        .collect()
}

/// The bytes of a new version.
#[derive(Debug, Clone, Copy)]
struct NewBytes<'a> {
    path: &'a str,
    size: i64,
    by: &'a str,
    restored_from: Option<i64>,
    search_text: &'a str,
}

/// One row of `file_versions` to put down.
#[derive(Debug, Clone, Copy)]
struct NewRow<'a> {
    version: i64,
    path: &'a str,
    size: i64,
    created_at: i64,
    created_by: &'a str,
    restored_from: Option<i64>,
    search_text: &'a str,
}

async fn insert_row(scope: &mut Scope<'_>, file: &Head, row: NewRow<'_>) -> Result<(), StoreError> {
    let bounded_text = truncate_utf8(row.search_text, MAX_VERSION_SEARCH_TEXT_BYTES);
    let mut sql = scope.sql(
        "INSERT INTO file_versions \
         (file_id, version, path, size, created_at, created_by, restored_from, search_text",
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
    sql.push_bind(", ", bounded_text);
    if let Some(org_id) = &file.org_id {
        sql.push_bind(", ", Id(org_id));
    }
    sql.push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// Writes `bytes` as the new version of a held file ([`hold`]), forgets the versions past
/// the `kept` newest, and enqueues every searchable parent block showing the file in
/// `search_outbox` in the same transaction.
async fn write(
    scope: &mut Scope<'_>,
    container_id: &str,
    stored_name: &str,
    file: &Head,
    bytes: NewBytes<'_>,
    kept: i64,
) -> Result<KeptFileVersion, StoreError> {
    // The bytes the record names are a version from now on: its row, if this is the
    // first write of the file.
    if !has_row(scope, &file.id, Some(file.version)).await? {
        let first = NewRow {
            version: file.version,
            path: &file.path,
            size: file.size,
            created_at: file.created_at,
            created_by: &file.created_by,
            restored_from: None,
            search_text: &file.search_text,
        };
        insert_row(scope, file, first).await?;
    }
    let version = file.version + 1;
    let created_at = scope.now_millis();
    let bounded_text = truncate_utf8(bytes.search_text, MAX_VERSION_SEARCH_TEXT_BYTES);
    let row = NewRow {
        version,
        path: bytes.path,
        size: bytes.size,
        created_at,
        created_by: bytes.by,
        restored_from: bytes.restored_from,
        search_text: bounded_text,
    };
    insert_row(scope, file, row).await?;
    let mut sql = scope.sql("UPDATE files SET version = ");
    sql.bind(version)
        .push_bind(", path = ", bytes.path)
        .push_bind(", size = ", bytes.size)
        .push_bind(", updated_at = ", Time(created_at))
        .push_bind(", search_text = ", bounded_text)
        .push_bind(" WHERE id = ", Id(&file.id))
        .push_bind(" AND version = ", file.version);
    if scope.execute(sql).await? != 1 {
        // The record is held, and was read at that version.
        return Err(StoreError::Corrupt {
            column: "version",
            reason: format!("the record of file {} changed while it was held", file.id),
        });
    }
    note_referencing_blocks(scope, container_id, stored_name).await?;
    let mut sql = scope.sql("DELETE FROM file_versions WHERE file_id = ");
    sql.bind(Id(&file.id))
        .push_bind(" AND version <= ", version.saturating_sub(kept))
        .push(" RETURNING path");
    let doomed: Vec<(String, Option<String>)> = scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| Ok((row.text(0)?, file.org_id.clone())))
        .collect::<Result<_, StoreError>>()?;
    loose_objects::doom(scope, &doomed).await?;
    Ok(KeptFileVersion {
        version,
        path: bytes.path.to_owned(),
        size: bytes.size,
        created_at,
        created_by: bytes.by.to_owned(),
        restored_from: bytes.restored_from,
        is_current: true,
    })
}

/// Notes every live searchable block currently showing `(container_id, stored_name)`
/// (`in_block = true`), either directly in its body or through a child attachment block,
/// in `search_outbox` within the caller's transaction.
async fn note_referencing_blocks(
    scope: &mut Scope<'_>,
    container_id: &str,
    stored_name: &str,
) -> Result<(), StoreError> {
    if !scope.keeps_search_outbox() {
        return Ok(());
    }
    let no_template_b = scope.json_is_not_true("b.fields", fvoci_model::TEMPLATE_FIELD);
    let no_template_p = scope.json_is_not_true("p.fields", fvoci_model::TEMPLATE_FIELD);
    let kinds = || {
        SearchKind::ALL
            .iter()
            .map(|kind| kind.block_type().as_str().to_owned())
    };
    let mut sql = scope.sql(
        "SELECT b.id FROM file_refs AS r \
         JOIN blocks AS b ON b.id = r.block_id AND b.container_id = r.container_id",
    );
    sql.push(&scope.same_organization(&[("b", "r")]))
        .push(" JOIN containers AS bo ON bo.id = b.container_id")
        .push(&scope.same_organization(&[("bo", "b")]))
        .push_bind(" WHERE r.container_id = ", Id(container_id))
        .push_bind(" AND r.name = ", stored_name)
        .push_bind(" AND r.in_block = ", true)
        .push(" AND bo.is_template = false AND bo.is_builtin = false AND ")
        .push(&no_template_b)
        .push(" AND b.type IN (")
        .bind_list(kinds())
        .push(
            ") UNION \
             SELECT p.id FROM file_refs AS r \
             JOIN blocks AS att ON att.id = r.block_id AND att.container_id = r.container_id",
        )
        .push(&scope.same_organization(&[("att", "r")]))
        .push(" JOIN blocks AS p ON p.id = att.parent_id AND p.container_id = att.container_id")
        .push(&scope.same_organization(&[("p", "att")]))
        .push(" JOIN containers AS bo ON bo.id = p.container_id")
        .push(&scope.same_organization(&[("bo", "p")]))
        .push_bind(" WHERE r.container_id = ", Id(container_id))
        .push_bind(" AND r.name = ", stored_name)
        .push_bind(" AND r.in_block = ", true)
        .push_bind(" AND att.type = ", BlockType::Attachment.as_str())
        .push(" AND bo.is_template = false AND bo.is_builtin = false AND ")
        .push(&no_template_p)
        .push(" AND p.type IN (")
        .bind_list(kinds())
        .push(") ORDER BY 1");
    let block_ids: Vec<String> = scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| row.id(0))
        .collect::<Result<_, _>>()?;
    if !block_ids.is_empty() {
        let refs: Vec<&str> = block_ids.iter().map(String::as_str).collect();
        crate::search_outbox::note_blocks(scope, &refs).await?;
    }
    Ok(())
}

/// Forgets the versions of files whose records go for good, and dooms their objects,
/// in the transaction that removes the records: nothing else says where the bytes of
/// an older version are.
pub(crate) async fn forget(scope: &mut Scope<'_>, file_ids: &[&str]) -> Result<(), StoreError> {
    let org = loose_objects::org_column(scope);
    for batch in file_ids.chunks(FORGET_BATCH) {
        let mut sql = scope.sql("DELETE FROM file_versions WHERE file_id IN (");
        sql.bind_list(batch.iter().map(|id| Id(id)))
            .push(") RETURNING path");
        if let Some(column) = org {
            sql.push([", ", column]);
        }
        let doomed: Vec<(String, Option<String>)> = scope
            .fetch_all(sql)
            .await?
            .iter()
            .map(|row| Ok((row.text(0)?, org.map(|_| row.id(1)).transpose()?)))
            .collect::<Result<_, StoreError>>()?;
        loose_objects::doom(scope, &doomed).await?;
    }
    Ok(())
}

/// The SQL condition that the user `users.id` uploaded a file of the board `b`, or
/// wrote a version of one: `OR EXISTS (…)`, for who is named as an author
/// (`crate::directory`).
pub(crate) fn or_wrote_file_of_container(scope: &Scope<'_>) -> SqlFragment {
    let mut frag =
        SqlFragment::of(&[" OR EXISTS (SELECT 1 FROM files f WHERE f.container_id = b.id"]);
    frag.push_fragment(&scope.same_organization(&[("f", "b")]))
        .push(
            " AND (f.created_by = users.id OR EXISTS (SELECT 1 FROM file_versions fv \
             WHERE fv.file_id = f.id AND fv.created_by = users.id",
        )
        .push_fragment(&scope.same_organization(&[("fv", "f")]))
        .push(")))");
    frag
}
