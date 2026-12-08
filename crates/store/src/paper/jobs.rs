//! Durable PostgreSQL extraction & reindex job queue (`library_ingest_jobs`) plus atomic
//! WebDAV `PUT` / `MOVE` / `COPY` page-purge and enqueue hooks.

use fvoci_model::dav::library_item::ZoteroItemKey;
use fvoci_model::dav::{DavNode, DavNodeKind, is_finder_metadata_chatter};
use fvoci_model::new_id;
use fvoci_model::paper::{IngestStatus, SkipReason, is_os_junk_filename};

use crate::Store;
use crate::db::{FromRow, Id, OptTime, Param, Row, RowLock, Scope, Time};
use crate::error::StoreError;

/// Default maximum attempts before dead-lettering a failing extraction job.
pub const DEFAULT_INGEST_MAX_ATTEMPTS: i32 = 5;

/// Job kind stored in `library_ingest_jobs.job_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngestJobKind {
    /// Extract PDF or Zotero `.zip` attachment and analyze pages.
    Extract,
    /// Re-run `fvoci_analyzer::analyze` over existing `library_pages` after a version bump.
    Reindex,
}

impl IngestJobKind {
    /// Canonical database text representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Extract => "extract",
            Self::Reindex => "reindex",
        }
    }
}

/// One job row leased by [`Store::claim_library_ingest_jobs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedIngestJob {
    /// Job UUID.
    pub id: String,
    /// Owning organization UUID.
    pub org_id: String,
    /// Target WebDAV node UUID.
    pub dav_node_id: String,
    /// `dav_nodes.etag` when the job was queued.
    pub node_etag: String,
    /// `extract` or `reindex`.
    pub job_kind: IngestJobKind,
    /// Attempt count after incrementing for this claim (`1` on first run).
    pub attempts: i32,
    /// Configured maximum retry count.
    pub max_attempts: i32,
}

impl FromRow for ClaimedIngestJob {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let kind_str = row.text(4)?;
        let job_kind = match kind_str.as_str() {
            "extract" => IngestJobKind::Extract,
            "reindex" => IngestJobKind::Reindex,
            other => {
                return Err(StoreError::Corrupt {
                    column: "job_kind",
                    reason: format!("unknown job_kind {other:?}"),
                });
            }
        };
        let attempts = i32::try_from(row.int(5)?).map_err(|_| StoreError::Corrupt {
            column: "attempts",
            reason: "attempts out of i32 range".to_owned(),
        })?;
        let max_attempts = i32::try_from(row.int(6)?).map_err(|_| StoreError::Corrupt {
            column: "max_attempts",
            reason: "max_attempts out of i32 range".to_owned(),
        })?;
        Ok(Self {
            id: row.id(0)?,
            org_id: row.id(1)?,
            dav_node_id: row.id(2)?,
            node_etag: row.text(3)?,
            job_kind,
            attempts,
            max_attempts,
        })
    }
}

/// Summary of extraction state for a WebDAV node, joined into [`fvoci_model::paper::LibraryItemView`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NodeIngestInfo {
    /// Current job status.
    pub status: IngestStatus,
    /// Optional skip reason.
    pub skip_reason: Option<SkipReason>,
    /// Number of indexed pages (`0` if not yet extracted).
    pub page_count: u32,
}

/// Returns `true` if `name` / `content_type` is an extractable PDF or Zotero `<KEY>.zip`
/// attachment (and is NOT Finder metadata chatter or OS junk).
#[must_use]
pub fn is_extractable_dav_resource(name: &str, content_type: &str) -> bool {
    if is_finder_metadata_chatter(name) || is_os_junk_filename(name) {
        return false;
    }
    if std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        || content_type.eq_ignore_ascii_case("application/pdf")
    {
        return true;
    }
    if let Some(stem) = name
        .strip_suffix(".zip")
        .or_else(|| name.strip_suffix(".ZIP"))
    {
        return ZoteroItemKey::parse(&stem.to_ascii_uppercase()).is_ok();
    }
    false
}

/// Whether a failed ingest job should retry at a future timestamp or dead-letter permanently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngestFailure {
    /// Retry transiently at the given Unix millisecond timestamp.
    RetryAt(i64),
    /// Move directly to `dead_letter` with timestamp.
    DeadLetter(i64),
}

/// Atomic hook called from `dav::put::swap_in_blob_in_tx` whenever a WebDAV resource is
/// created or overwritten (`previous.is_some()`).
///
/// # Errors
///
/// Returns [`StoreError::Database`] on failure.
pub(crate) async fn on_dav_resource_written_in_tx(
    scope: &mut Scope<'_>,
    node: &DavNode,
    previous: Option<&DavNode>,
) -> Result<(), StoreError> {
    let replaced = previous.is_some();
    if replaced {
        let mut del_pages = scope.sql("DELETE FROM library_pages WHERE dav_node_id = ");
        del_pages.bind(Id(&node.id));
        scope.execute(del_pages).await?;
    }
    if node.kind != DavNodeKind::Resource {
        return Ok(());
    }
    if !is_extractable_dav_resource(&node.name, &node.content_type) {
        if replaced {
            let mut del_job = scope.sql("DELETE FROM library_ingest_jobs WHERE dav_node_id = ");
            del_job.bind(Id(&node.id));
            scope.execute(del_job).await?;
        }
        return Ok(());
    }
    let now = scope.now_millis();
    let (status, skip_reason) = if node.size == 0 {
        (IngestStatus::Skipped, Some(SkipReason::EmptyFile))
    } else {
        (IngestStatus::Pending, None)
    };
    upsert_job_in_tx(
        scope,
        &node.id,
        &node.etag,
        IngestJobKind::Extract,
        status,
        skip_reason,
        now,
    )
    .await
}

/// Atomic hook called from `dav::copy_move::rebind_moved_in_tx` after a WebDAV `MOVE`.
///
/// - If the destination name is Finder metadata chatter, OS junk, or non-extractable (for
///   a moved resource), purges its `library_pages` and `library_ingest_jobs` immediately.
/// - Otherwise updates `library_pages.source_etag` and any pending job's `node_etag` to
///   `new_etag` so the moved resource stays consistent without stale etags.
///
/// # Errors
///
/// Returns [`StoreError::Database`] on failure.
pub(crate) async fn on_dav_moved_in_tx(
    scope: &mut Scope<'_>,
    source: &DavNode,
    dest_name: &str,
    new_etag: &str,
) -> Result<(), StoreError> {
    if source.kind != DavNodeKind::Resource {
        return Ok(());
    }
    if !is_extractable_dav_resource(dest_name, &source.content_type) {
        let mut del_pages = scope.sql("DELETE FROM library_pages WHERE dav_node_id = ");
        del_pages.bind(Id(&source.id));
        scope.execute(del_pages).await?;
        let mut del_job = scope.sql("DELETE FROM library_ingest_jobs WHERE dav_node_id = ");
        del_job.bind(Id(&source.id));
        scope.execute(del_job).await?;
        return Ok(());
    }
    let now = scope.now_millis();
    let mut upd_pages = scope.sql("UPDATE library_pages SET source_etag = ");
    upd_pages
        .bind(new_etag)
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE dav_node_id = ", Id(&source.id));
    scope.execute(upd_pages).await?;
    let mut upd_job = scope.sql("UPDATE library_ingest_jobs SET node_etag = ");
    upd_job
        .bind(new_etag)
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE dav_node_id = ", Id(&source.id))
        .push(" AND status = 'pending'");
    scope.execute(upd_job).await?;
    Ok(())
}

/// Upserts one `library_ingest_jobs` row keyed by `(org_id, dav_node_id)`.
pub(crate) async fn upsert_job_in_tx(
    scope: &mut Scope<'_>,
    dav_node_id: &str,
    node_etag: &str,
    kind: IngestJobKind,
    status: IngestStatus,
    skip_reason: Option<SkipReason>,
    now: i64,
) -> Result<(), StoreError> {
    let id = new_id();
    let mut sql = scope.sql(
        "INSERT INTO library_ingest_jobs \
         (id, dav_node_id, node_etag, job_kind, status, attempts, max_attempts, \
          next_attempt_at, leased_until, skip_reason, dead_letter_reason, page_count, \
          created_at, updated_at) VALUES (",
    );
    sql.bind(Id(&id))
        .push_bind(", ", Id(dav_node_id))
        .push_bind(", ", node_etag)
        .push_bind(", ", kind.as_str())
        .push_bind(", ", status.as_str())
        .push_bind(", 0, ", i64::from(DEFAULT_INGEST_MAX_ATTEMPTS))
        .push_bind(", ", Time(now))
        .push_bind(", ", OptTime(None))
        .push_bind(
            ", ",
            Param::OptText(skip_reason.map(|r| r.as_str().to_owned())),
        )
        .push_bind(", ", Param::OptText(None))
        .push_bind(", ", Param::OptInt(None))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(
            ") ON CONFLICT (org_id, dav_node_id) DO UPDATE SET \
             node_etag = EXCLUDED.node_etag, \
             job_kind = EXCLUDED.job_kind, \
             status = EXCLUDED.status, \
             attempts = 0, \
             max_attempts = EXCLUDED.max_attempts, \
             next_attempt_at = EXCLUDED.next_attempt_at, \
             leased_until = NULL, \
             skip_reason = EXCLUDED.skip_reason, \
             dead_letter_reason = NULL, \
             page_count = NULL, \
             updated_at = EXCLUDED.updated_at",
        );
    scope.execute(sql).await?;
    Ok(())
}

impl Store {
    /// Explicitly enqueues an extraction or reindex job for `dav_node_id` in the handle's
    /// scoped organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn enqueue_library_ingest_job(
        &self,
        dav_node_id: &str,
        node_etag: &str,
        kind: IngestJobKind,
    ) -> Result<(), StoreError> {
        self.with_write_conn(async |scope| {
            let now = scope.now_millis();
            upsert_job_in_tx(
                scope,
                dav_node_id,
                node_etag,
                kind,
                IngestStatus::Pending,
                None,
                now,
            )
            .await
        })
        .await
    }

    /// Claims up to `batch_size` due jobs (`pending` with `next_attempt_at <= now`, or
    /// `running` whose lease expired) using `FOR UPDATE SKIP LOCKED`, leasing each until
    /// `lease_until` and incrementing `attempts`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn claim_library_ingest_jobs(
        &self,
        now: i64,
        lease_until: i64,
        batch_size: i64,
    ) -> Result<Vec<ClaimedIngestJob>, StoreError> {
        self.transaction(async |scope| {
            let skip_locked = scope.skipping_held(RowLock::Update.of("q"));
            let mut sql = scope.sql(
                "WITH picked AS (\
                 SELECT q.org_id, q.id FROM library_ingest_jobs AS q \
                 WHERE ((q.status = 'pending' AND q.next_attempt_at <= ",
            );
            sql.bind(Time(now))
                .push_bind(
                    ") OR (q.status = 'running' AND q.leased_until IS NOT NULL AND q.leased_until <= ",
                    Time(now),
                )
                .push_bind(
                    ")) AND q.attempts < q.max_attempts \
                     ORDER BY q.next_attempt_at ASC, q.id ASC LIMIT ",
                    batch_size.clamp(1, 64),
                )
                .push_lock(skip_locked)
                .push(
                    ") UPDATE library_ingest_jobs AS j SET \
                     status = 'running', \
                     attempts = j.attempts + 1, \
                     leased_until = ",
                )
                .bind(Time(lease_until))
                .push_bind(", updated_at = ", Time(now))
                .push(
                    " FROM picked WHERE j.org_id = picked.org_id AND j.id = picked.id \
                     RETURNING j.id, j.org_id, j.dav_node_id, j.node_etag, j.job_kind, \
                     j.attempts::bigint, j.max_attempts::bigint",
                );
            scope.all(sql).await
        })
        .await
    }

    /// Marks `job_id` as completed (`status = 'done'`) if it still matches `expected_etag`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn complete_library_ingest_job(
        &self,
        job_id: &str,
        expected_etag: &str,
        page_count: u32,
    ) -> Result<bool, StoreError> {
        self.with_write_conn(async |scope| {
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "UPDATE library_ingest_jobs SET status = 'done', leased_until = NULL, \
                 skip_reason = NULL, dead_letter_reason = NULL, page_count = ",
            );
            sql.bind(i64::from(page_count))
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(job_id))
                .push_bind(" AND node_etag = ", expected_etag);
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Marks `job_id` as intentionally skipped with `reason` (`encrypted`, `scanned_no_text`,
    /// `over_size`, `unsupported_format`, `os_junk`, `empty_file`, `not_a_pdf`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn skip_library_ingest_job(
        &self,
        job_id: &str,
        expected_etag: &str,
        reason: SkipReason,
    ) -> Result<bool, StoreError> {
        self.with_write_conn(async |scope| {
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "UPDATE library_ingest_jobs SET status = 'skipped', leased_until = NULL, \
                 skip_reason = ",
            );
            sql.bind(reason.as_str())
                .push_bind(
                    ", dead_letter_reason = NULL, page_count = 0, updated_at = ",
                    Time(now),
                )
                .push_bind(" WHERE id = ", Id(job_id))
                .push_bind(" AND node_etag = ", expected_etag);
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Retries `job_id` transiently or dead-letters it permanently with a bounded `reason`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn fail_library_ingest_job(
        &self,
        job_id: &str,
        expected_etag: &str,
        failure: IngestFailure,
        reason: &str,
    ) -> Result<bool, StoreError> {
        let (permanent, next_attempt_at) = match failure {
            IngestFailure::RetryAt(at) => (false, at),
            IngestFailure::DeadLetter(at) => (true, at),
        };
        let bounded: String = reason.chars().take(1_000).collect();
        self.with_write_conn(async |scope| {
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "UPDATE library_ingest_jobs SET \
                 status = CASE WHEN ",
            );
            sql.bind(permanent)
                .push(" OR attempts >= max_attempts THEN 'dead_letter' ELSE 'pending' END, ")
                .push_bind(
                    "leased_until = NULL, next_attempt_at = ",
                    Time(next_attempt_at),
                )
                .push_bind(", dead_letter_reason = ", &bounded)
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(job_id))
                .push_bind(" AND node_etag = ", expected_etag);
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Reads the ingest status row of `dav_node_id`, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn get_library_ingest_info(
        &self,
        dav_node_id: &str,
    ) -> Result<NodeIngestInfo, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT status, skip_reason, COALESCE(page_count, 0)::bigint \
                 FROM library_ingest_jobs WHERE dav_node_id = ",
            );
            sql.bind(Id(dav_node_id));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(NodeIngestInfo::default());
            };
            let status: IngestStatus = row.text(0)?.parse().map_err(|_| StoreError::Corrupt {
                column: "status",
                reason: "unknown ingest status".to_owned(),
            })?;
            let skip_reason = row
                .opt_text(1)?
                .map(|s| {
                    s.parse::<SkipReason>().map_err(|_| StoreError::Corrupt {
                        column: "skip_reason",
                        reason: format!("unknown skip_reason {s:?}"),
                    })
                })
                .transpose()?;
            let page_count = u32::try_from(row.int(2)?.max(0)).unwrap_or(u32::MAX);
            Ok(NodeIngestInfo {
                status,
                skip_reason,
                page_count,
            })
        })
        .await
    }
}
