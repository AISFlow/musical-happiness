//! Objects of the file storage that may have no record: those being written, whose
//! record is not there yet, and those whose record went, which are to be removed.
//!
//! A file's object is in the file storage and its record in the database, and no
//! transaction holds both. So an object is listed here before it is written, and the
//! transaction that records it takes it off; and the transaction that removes a record
//! lists its object as doomed. The server's housekeeping removes the doomed objects,
//! trying again after a failure, and dooms the objects whose writing has gone on for
//! longer than any write takes. Whatever stops in between, the list says what is left
//! to do.

mod doomed;

use fvoci_model::FileRecord;

pub(crate) use doomed::doom;

use crate::Store;
use crate::db::{FromRow, Row, Scope, Time};
use crate::error::StoreError;
use crate::files;

/// What a listed object is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LooseState {
    /// It is being written, and its record is not there yet.
    Writing,
    /// Its record went, or it never had one: it is to be removed.
    Doomed,
}

impl LooseState {
    /// The value of the `state` column.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Writing => "writing",
            Self::Doomed => "doomed",
        }
    }

    fn parse(text: &str) -> Result<Self, StoreError> {
        match text {
            "writing" => Ok(Self::Writing),
            "doomed" => Ok(Self::Doomed),
            other => Err(StoreError::Corrupt {
                column: "state",
                reason: format!("unknown state {other:?}"),
            }),
        }
    }
}

/// An object of the file storage that is listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LooseObject {
    /// Its place in the file storage.
    pub path: String,
    /// What it is waiting for.
    pub state: LooseState,
    /// When it was listed, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When the housekeeping next looks at it.
    pub retry_at: i64,
    /// How many of its removals failed.
    pub attempts: i64,
    /// When its last removal was tried; `None` before the first.
    pub last_attempt_at: Option<i64>,
    /// The kind of the error of its last removal; empty before the first failure.
    pub last_error: String,
}

/// How many objects are listed: places, of whichever organizations listed them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LooseCounts {
    /// Being written.
    pub writing: i64,
    /// Doomed: their records went, and they are to be removed.
    pub doomed: i64,
    /// The doomed ones whose removal failed again when it was tried again (twice or
    /// more), by the kind of the error of the last failure, in the order of the kinds.
    pub failing: Vec<(String, i64)>,
}

const LOOSE_COLUMNS: &str =
    "path, state, created_at, retry_at, attempts, last_attempt_at, last_error";

impl Store {
    /// Lists the object about to be written at `path`, with its record not there yet.
    /// From `doom_at` on, the housekeeping takes the object for one whose writing
    /// stopped, and dooms it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidPath`] for a place spelled otherwise than the one way,
    /// and [`StoreError::Database`] if the statement fails, as it does when the
    /// organization lists the path already. Another organization's row of the same path
    /// is no hindrance.
    pub async fn mark_writing(&self, path: &str, doom_at: i64) -> Result<(), StoreError> {
        if !fvoci_model::is_storage_path(path) {
            return Err(StoreError::InvalidPath(path.to_owned()));
        }
        self.with_write_conn(async |scope| {
            let mut sql =
                scope.sql("INSERT INTO loose_objects (path, state, created_at, retry_at) VALUES (");
            sql.bind(path)
                .push_bind(", ", LooseState::Writing.as_str())
                .push_bind(", ", Time(scope.now_millis()))
                .push_bind(", ", Time(doom_at))
                .push(")");
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Records a file whose object was written at the place it names, taking the mark
    /// of [`Store::mark_writing`] away, in one transaction. Returns whether it was
    /// recorded: if the place was no longer marked, as when the housekeeping doomed it
    /// and may have removed what was there then, nothing is recorded and the object is
    /// doomed (again), for the housekeeping to remove.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::save_file_record`]; nothing is recorded or doomed then.
    pub async fn record_written_file(&self, file: &FileRecord) -> Result<bool, StoreError> {
        files::check_new_path(&file.path)?;
        self.transaction(async |scope| {
            if let Some(blob_id) = file.blob_id.as_deref() {
                if !crate::blobs::inc_refs_in_tx(scope, &[blob_id]).await? {
                    return Ok(false);
                }
            } else {
                let mut sql = scope.sql("DELETE FROM loose_objects WHERE path = ");
                sql.bind(&file.path)
                    .push_bind(" AND state = ", LooseState::Writing.as_str());
                if scope.execute(sql).await? == 0 {
                    doom(scope, &[(file.path.clone(), None)]).await?;
                    return Ok(false);
                }
            }
            files::save_file_record(scope, file).await?;
            crate::storage_quota::adjust_used_bytes_in_tx(scope, None, file.size).await?;
            Ok(true)
        })
        .await
    }

    /// Dooms the object being written at `path`, for the writer that gave it up, to be
    /// removed from `remove_at` on. Returns whether it was being written: if it was not,
    /// it was recorded or doomed already, and is none of the writer's.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn doom_writing(&self, path: &str, remove_at: i64) -> Result<bool, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE loose_objects SET state = ");
            sql.bind(LooseState::Doomed.as_str())
                .push_bind(", retry_at = ", Time(remove_at))
                .push_bind(" WHERE path = ", path)
                .push_bind(" AND state = ", LooseState::Writing.as_str());
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Dooms the objects whose writing was to be over by `now`, and returns how many.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn doom_stale_writing(&self, now: i64) -> Result<u64, StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE loose_objects SET state = ");
            sql.bind(LooseState::Doomed.as_str())
                .push_bind(" WHERE state = ", LooseState::Writing.as_str())
                .push_bind(" AND retry_at <= ", Time(now));
            scope.execute(sql).await
        })
        .await
    }

    /// Returns up to `limit` doomed objects whose removal is due at `now`, those due
    /// the longest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn due_doomed_objects(
        &self,
        now: i64,
        limit: i64,
    ) -> Result<Vec<LooseObject>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                LOOSE_COLUMNS,
                " FROM loose_objects WHERE state = ",
            ]);
            sql.bind(LooseState::Doomed.as_str())
                .push_bind(" AND retry_at <= ", Time(now))
                .push_bind(" ORDER BY retry_at, path LIMIT ", limit);
            scope.all(sql).await
        })
        .await
    }

    /// Returns every listed object, by path.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn loose_objects(&self) -> Result<Vec<LooseObject>, StoreError> {
        self.with_conn(async |scope| {
            let sql = scope.sql([
                "SELECT ",
                LOOSE_COLUMNS,
                " FROM loose_objects ORDER BY path",
            ]);
            scope.all(sql).await
        })
        .await
    }

    /// Takes a doomed object off the list once it is removed, or found gone, by a run
    /// that read it due at `due_by`. One that is not listed, not doomed, or doomed to
    /// be removed after `due_by` (doomed again meanwhile, as by a writer that wrote at
    /// last) is left as it is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn forget_doomed_object(&self, path: &str, due_by: i64) -> Result<(), StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("DELETE FROM loose_objects WHERE path = ");
            sql.bind(path)
                .push_bind(" AND state = ", LooseState::Doomed.as_str())
                .push_bind(" AND retry_at <= ", Time(due_by));
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Notes a failed removal of a doomed object at `now`, with the kind of its error,
    /// and when to try again.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn doomed_object_failed(
        &self,
        path: &str,
        now: i64,
        error_kind: &str,
        retry_at: i64,
    ) -> Result<(), StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE loose_objects SET attempts = attempts + 1, ");
            sql.push_bind("last_attempt_at = ", Time(now))
                .push_bind(", last_error = ", error_kind)
                .push_bind(", retry_at = ", Time(retry_at))
                .push_bind(" WHERE path = ", path)
                .push_bind(" AND state = ", LooseState::Doomed.as_str());
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Counts the listed objects.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn loose_object_counts(&self) -> Result<LooseCounts, StoreError> {
        self.with_conn(async |scope| {
            let sql = scope.sql(
                "SELECT state, CASE WHEN attempts > 1 THEN last_error ELSE '' END, \
                 CAST(COUNT(DISTINCT path) AS BIGINT) FROM loose_objects GROUP BY 1, 2 \
                 ORDER BY 1, 2",
            );
            let mut counts = LooseCounts::default();
            for row in scope.fetch_all(sql).await? {
                let state = LooseState::parse(&row.text(0)?)?;
                let error = row.text(1)?;
                let count = row.int(2)?;
                match state {
                    LooseState::Writing => counts.writing += count,
                    LooseState::Doomed => {
                        counts.doomed += count;
                        if !error.is_empty() {
                            counts.failing.push((error, count));
                        }
                    }
                }
            }
            Ok(counts)
        })
        .await
    }
}

/// Stages `files` rows without acquiring `LockRank::Blob` locks yet: clears `writing`
/// marks for non-blob objects and inserts `files` rows with `blob_id = NULL` so block
/// reference checks (`NewBodyFiles::Recorded`) see them before [`commit_written_files`]
/// runs its single sorted `LockRank::Blob` pass at the end of the transaction.
pub(crate) async fn stage_written_files(
    scope: &mut Scope<'_>,
    files: &[FileRecord],
    label: &str,
) -> Result<(), StoreError> {
    for file in files {
        if file.blob_id.is_none() {
            let mut sql = scope.sql("DELETE FROM loose_objects WHERE path = ");
            sql.bind(&file.path)
                .push_bind(" AND state = ", LooseState::Writing.as_str());
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::NotFound(format!(
                    "mark of the {label} file {}",
                    file.path
                )));
            }
        }
        files::save_file_record_with_blob(scope, file, None).await?;
    }
    Ok(())
}

/// Whether staged file blobs need fresh ref-count and storage quota accounting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlobAccounting {
    /// Blobs have not been accounted for yet; increment `ref_count` and settle quota.
    IncrementNew,
    /// Blobs were already ref-counted and quota-settled by `StreamingBlobSink`.
    AlreadyCommitted,
    /// As [`Self::AlreadyCommitted`], for an import: each reference listed for its file
    /// (`staged_blob_refs`), which the file takes, and must find.
    Staged,
}

/// Completes a batch staged with [`stage_written_files`] at the end of the transaction:
/// takes one sorted `LockRank::Blob` pass, attaches `files.blob_id`, and settles quota.
pub(crate) async fn commit_written_files(
    scope: &mut Scope<'_>,
    files: &[FileRecord],
    settlement: Option<crate::storage_quota::SettleReservation<'_>>,
    accounting: BlobAccounting,
) -> Result<(), StoreError> {
    crate::blobs::attach_staged_files_in_tx(scope, files, settlement, accounting).await
}

/// The organization of the rows a statement returns, where they carry it: the column
/// to read after the others, by a handle that reaches every organization.
pub(crate) fn org_column(scope: &Scope<'_>) -> Option<&'static str> {
    (!scope.has_org()).then_some("org_id")
}

impl FromRow for LooseObject {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(LooseObject {
            path: row.text(0)?,
            state: LooseState::parse(&row.text(1)?)?,
            created_at: row.time(2)?,
            retry_at: row.time(3)?,
            attempts: row.int(4)?,
            last_attempt_at: row.opt_time(5)?,
            last_error: row.text(6)?,
        })
    }
}
