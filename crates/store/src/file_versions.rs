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

mod diff_text;
mod head;
#[cfg(test)]
mod tests;
mod write;

use std::sync::atomic::Ordering;

pub use self::diff_text::{
    FileVersionPair, FileVersionText, MAX_VERSION_SEARCH_TEXT_BYTES, VersionSearchText,
};
pub(crate) use self::head::forget;
use crate::Store;
use crate::containers;
use crate::db::{Id, LockRank, Row, RowLock, Scope, SqlFragment};
use crate::error::StoreError;
use crate::loose_objects::{self};

/// How many versions of a file the store keeps unless told otherwise.
pub const DEFAULT_FILE_VERSIONS_KEPT: u32 = 50;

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
    /// Content-addressed blob ID when backed by `blobs`, or `None` for direct `FileKey` objects.
    pub blob_id: Option<String>,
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
    /// Extracted plain text and truncation state of the restored version; `None` when
    /// extraction could not complete and should be retried lazily later.
    pub search_text: Option<VersionSearchText<'a>>,
    /// Blob identifier when restoring a same-org deduplicated blob without copying bytes.
    pub blob_id: Option<&'a str>,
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
}

/// The record of a file, as far as its versions go (without reading TOAST `search_text`).
#[derive(Debug, Clone)]
struct Head {
    id: String,
    version: i64,
    path: String,
    size: i64,
    created_at: i64,
    created_by: String,
    extension: String,
    blob_id: Option<String>,
    org_id: Option<String>,
}

impl Head {
    const COLUMNS: &'static str =
        "name, id, version, path, size, created_at, created_by, extension, blob_id";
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
                blob_id: row.opt_id(8)?,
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
        "SELECT version, path, size, created_at, created_by, restored_from, blob_id \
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
            blob_id: file.blob_id.clone(),
        }]);
    }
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
                blob_id: row.opt_id(6)?,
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
    search_text: Option<VersionSearchText<'a>>,
    blob_id: Option<&'a str>,
    from_deleted_upload: bool,
    settlement: Option<crate::SettleReservation<'a>>,
}

#[derive(Debug, Clone, Copy)]
struct NewRow<'a> {
    version: i64,
    path: &'a str,
    size: i64,
    created_at: i64,
    created_by: &'a str,
    restored_from: Option<i64>,
    search_text: Option<VersionSearchText<'a>>,
    blob_id: Option<&'a str>,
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
