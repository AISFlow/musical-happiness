//! Page-level NFC text and `tsvector` persistence (`library_pages`) and bounded page reads.

use fvoci_model::dav::{DavNode, DavNodeKind, DavRootKind};
use fvoci_model::new_id;
use fvoci_model::paper::{PAPER_READ_MAX_BYTES, PageRange, PaperPageView};
use unicode_normalization::UnicodeNormalization as _;

use crate::Store;
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::nodes::find_child_in_tx;
use crate::db::{Id, LockRank, OptId, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::paper::{MAX_ANALYZED_INPUT_BYTES, MAX_LEXEMES_BYTES, truncate_lexemes, truncate_utf8};

/// Maximum NFC UTF-8 bytes kept in `library_pages.content_text` per page.
const MAX_STORED_PAGE_BYTES: usize = 256 * 1024;

/// A single page pre-normalized to NFC and pre-analyzed outside any database transaction.
#[derive(Debug, Clone)]
pub struct PreparedPage {
    /// 1-based page number (`1..=100_000`).
    pub page_number: u32,
    /// Original NFC text stored verbatim for snippets and `paper_read_pages`.
    pub content_text: String,
    /// Best-reading lexemes weighted `'B'`.
    pub best_lexemes: String,
    /// Next-reading added noun lexemes weighted `'D'`.
    pub added_lexemes: String,
    /// Analyzer version that produced the lexemes.
    pub analyzer_version: i32,
}

/// Bounded read result from [`Store::read_library_pages`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadPagesResult {
    /// Pages returned in ascending page-number order within the 32 KiB UTF-8 ceiling.
    pub pages: Vec<PaperPageView>,
    /// Total indexed pages stored for this WebDAV node.
    pub total_pages: u32,
    /// `true` when output stopped early or truncated the last page at 32 KiB.
    pub truncated: bool,
}

/// A WebDAV node whose indexed pages or item search rows were built with an older
/// `ANALYZER_VERSION` and need reindexing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleAnalyzerNode {
    /// Owning organization UUID.
    pub org_id: String,
    /// WebDAV node UUID.
    pub dav_node_id: String,
    /// Current `dav_nodes.etag`.
    pub node_etag: String,
}

/// Normalizes `(page_number, raw_text)` pairs to NFC and computes `fvoci_analyzer` lexemes
/// for each page. Call on a blocking thread BEFORE opening a database transaction.
#[must_use]
pub fn prepare_pages_for_storage(raw_pages: &[(u32, String)]) -> Vec<PreparedPage> {
    let mut out = Vec::with_capacity(raw_pages.len());
    for (page_number, raw) in raw_pages {
        if *page_number == 0 || *page_number > fvoci_model::paper::PAPER_MAX_PAGE_NUMBER {
            continue;
        }
        let nfc: String = raw.nfc().collect();
        let content_text = truncate_utf8(&nfc, MAX_STORED_PAGE_BYTES).to_owned();
        let analyzed =
            fvoci_analyzer::analyze(truncate_utf8(&content_text, MAX_ANALYZED_INPUT_BYTES));
        out.push(PreparedPage {
            page_number: *page_number,
            content_text,
            best_lexemes: truncate_lexemes(analyzed.best.as_str(), MAX_LEXEMES_BYTES),
            added_lexemes: truncate_lexemes(analyzed.added.as_str(), MAX_LEXEMES_BYTES),
            analyzer_version: fvoci_analyzer::ANALYZER_VERSION,
        });
    }
    out
}

/// Inserts a batch of [`PreparedPage`] rows for `dav_node_id` in one statement.
async fn insert_pages_chunk_in_tx(
    scope: &mut Scope<'_>,
    dav_node_id: &str,
    source_etag: &str,
    pages: &[PreparedPage],
    now: i64,
) -> Result<(), StoreError> {
    if pages.is_empty() {
        return Ok(());
    }
    let mut sql = scope.sql(
        "INSERT INTO library_pages \
         (dav_node_id, page_number, content_text, search_vector, analyzer_version, source_etag, updated_at) \
         VALUES ",
    );
    for (idx, page) in pages.iter().enumerate() {
        if idx > 0 {
            sql.push(", ");
        }
        sql.push("(")
            .bind(Id(dav_node_id))
            .push_bind(", ", i64::from(page.page_number))
            .push_bind(", ", &page.content_text)
            .push_bind(", setweight(to_tsvector('simple', ", &page.best_lexemes)
            .push_bind(
                "), 'B') || setweight(to_tsvector('simple', ",
                &page.added_lexemes,
            )
            .push_bind("), 'D'), ", i64::from(page.analyzer_version))
            .push_bind(", ", source_etag)
            .push_bind(", ", Time(now))
            .push(")");
    }
    scope.execute(sql).await?;
    Ok(())
}

/// Applies the 32 KiB per-call byte ceiling across ascending pages without splitting UTF-8
/// characters.
fn enforce_byte_budget(rows: Vec<(u32, String)>, total_pages: u32) -> ReadPagesResult {
    let mut pages = Vec::with_capacity(rows.len());
    let mut used = 0_usize;
    let mut truncated = false;
    for (page_number, text) in rows {
        let remaining = PAPER_READ_MAX_BYTES.saturating_sub(used);
        if remaining == 0 {
            truncated = true;
            break;
        }
        if text.len() <= remaining {
            used += text.len();
            pages.push(PaperPageView { page_number, text });
        } else {
            let cut = truncate_utf8(&text, remaining).to_owned();
            pages.push(PaperPageView {
                page_number,
                text: cut,
            });
            truncated = true;
            break;
        }
    }
    ReadPagesResult {
        pages,
        total_pages,
        truncated,
    }
}

impl Store {
    /// Atomically replaces all `library_pages` for `dav_node_id` ONLY IF `dav_nodes.etag`
    /// still matches `expected_etag` (preventing a slow worker from writing pages for an
    /// overwritten or deleted file). Returns `Ok(true)` if written, `Ok(false)` if stale.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn replace_library_pages(
        &self,
        dav_node_id: &str,
        expected_etag: &str,
        pages: &[PreparedPage],
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let mut check = scope.sql("SELECT etag FROM dav_nodes WHERE id = ");
            check
                .bind(Id(dav_node_id))
                .push(" AND kind = 'resource' AND NOT is_metadata_hidden")
                .push_lock(scope.row_lock(LockRank::DavNode, dav_node_id, RowLock::Share));
            let current_etag: Option<String> = scope.first(check).await?;
            if current_etag.as_deref() != Some(expected_etag) {
                return Ok(false);
            }
            let mut del = scope.sql("DELETE FROM library_pages WHERE dav_node_id = ");
            del.bind(Id(dav_node_id));
            scope.execute(del).await?;
            let now = scope.now_millis();
            for chunk in pages.chunks(50) {
                insert_pages_chunk_in_tx(scope, dav_node_id, expected_etag, chunk, now).await?;
            }
            Ok(true)
        })
        .await
    }

    /// Reads an inclusive [`PageRange`] (`<= 10` pages, `<= 32 KiB`) from `library_pages`
    /// for `dav_node_id`, enforcing that the node belongs to the caller's personal space or
    /// to `workspace_id`. Returns `Ok(None)` when the node does not exist or is invisible.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn read_library_pages(
        &self,
        caller_id: &str,
        workspace_id: &str,
        dav_node_id: &str,
        range: PageRange,
    ) -> Result<Option<ReadPagesResult>, StoreError> {
        self.with_conn(async |scope| {
            let mut visible =
                scope.sql("SELECT 1 FROM dav_nodes WHERE deleted_at IS NULL AND id = ");
            visible
                .bind(Id(dav_node_id))
                .push(" AND kind = 'resource' AND NOT is_metadata_hidden AND (")
                .push_bind("(root_kind = 'personal' AND owner_id = ", Id(caller_id))
                .push_bind(
                    ") OR (root_kind = 'workspace' AND workspace_id = ",
                    Id(workspace_id),
                )
                .push("))");
            if !scope.exists(visible).await? {
                return Ok(None);
            }
            let mut count_sql =
                scope.sql("SELECT count(*)::bigint FROM library_pages WHERE dav_node_id = ");
            count_sql.bind(Id(dav_node_id));
            let total_i64: i64 = scope.first(count_sql).await?.unwrap_or(0);
            let total_pages = u32::try_from(total_i64.max(0)).unwrap_or(u32::MAX);

            let mut page_sql = scope.sql(
                "SELECT page_number::bigint, content_text FROM library_pages \
                 WHERE dav_node_id = ",
            );
            page_sql
                .bind(Id(dav_node_id))
                .push_bind(" AND page_number >= ", i64::from(range.from_page()))
                .push_bind(" AND page_number <= ", i64::from(range.to_page()))
                .push(" ORDER BY page_number ASC");
            let rows: Vec<(u32, String)> = scope
                .fetch_all(page_sql)
                .await?
                .iter()
                .map(|r| {
                    let pn = u32::try_from(r.int(0)?).map_err(|_| StoreError::Corrupt {
                        column: "page_number",
                        reason: "page_number out of u32 range".to_owned(),
                    })?;
                    Ok((pn, r.text(1)?))
                })
                .collect::<Result<_, StoreError>>()?;
            Ok(Some(enforce_byte_budget(rows, total_pages)))
        })
        .await
    }

    /// Reads the stored NFC pages of `dav_node_id` (used by analyzer-version reindexing
    /// without re-running PDF extraction).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn load_stored_pages_for_reindex(
        &self,
        dav_node_id: &str,
    ) -> Result<Vec<(u32, String)>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT page_number::bigint, content_text FROM library_pages \
                 WHERE dav_node_id = ",
            );
            sql.bind(Id(dav_node_id)).push(" ORDER BY page_number ASC");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|r| {
                    let pn = u32::try_from(r.int(0)?).map_err(|_| StoreError::Corrupt {
                        column: "page_number",
                        reason: "page_number out of u32 range".to_owned(),
                    })?;
                    Ok((pn, r.text(1)?))
                })
                .collect()
        })
        .await
    }

    /// Returns up to `limit` WebDAV nodes whose `library_pages` have an `analyzer_version`
    /// older than `current_version` and do not already have a pending/running reindex job.
    /// Runs on the caller's tenant scope (`Tenant::System` from housekeeping or one org).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn find_stale_analyzer_nodes(
        &self,
        current_version: i32,
        limit: i64,
    ) -> Result<Vec<StaleAnalyzerNode>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT DISTINCT p.org_id, p.dav_node_id, n.etag \
                 FROM library_pages AS p \
                 JOIN dav_nodes AS n ON n.org_id = p.org_id AND n.id = p.dav_node_id \
                 LEFT JOIN library_ingest_jobs AS j \
                   ON j.org_id = p.org_id AND j.dav_node_id = p.dav_node_id \
                 WHERE p.analyzer_version < ",
            );
            sql.bind(i64::from(current_version))
                .push(" AND (j.id IS NULL OR j.status NOT IN ('pending', 'running'))")
                .push_bind(" LIMIT ", limit.clamp(1, 200));
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|r| {
                    Ok(StaleAnalyzerNode {
                        org_id: r.id(0)?,
                        dav_node_id: r.id(1)?,
                        node_etag: r.text(2)?,
                    })
                })
                .collect()
        })
        .await
    }
}

pub(super) async fn find_root_in_tx(
    scope: &mut Scope<'_>,
    root_kind: DavRootKind,
    owner_or_ws_id: &str,
) -> Result<Option<DavNode>, StoreError> {
    let col = match root_kind {
        DavRootKind::Personal => "owner_id",
        DavRootKind::Workspace => "workspace_id",
    };
    let mut sel = scope.sql([
        "SELECT ",
        DAV_NODE_COLUMNS,
        " FROM dav_nodes WHERE parent_id IS NULL AND root_kind = ",
    ]);
    sel.bind(root_kind.as_str())
        .push(" AND ")
        .push(col)
        .push_bind(" = ", Id(owner_or_ws_id));
    scope.first(sel).await
}

async fn insert_collection_in_tx(
    scope: &mut Scope<'_>,
    root_kind: DavRootKind,
    owner_id: Option<&str>,
    workspace_id: Option<&str>,
    parent_id: Option<&str>,
    name: &str,
    actor_id: &str,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let (id, etag) = (new_id(), new_id());
    let mut ins = scope.sql(
        "INSERT INTO dav_nodes \
         (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, size, etag, \
          content_type, is_metadata_hidden, created_by, created_at, updated_at) VALUES (",
    );
    ins.bind(Id(&id))
        .push_bind(", ", root_kind.as_str())
        .push_bind(", ", OptId(owner_id.unwrap_or_default()))
        .push_bind(", ", OptId(workspace_id.unwrap_or_default()))
        .push_bind(", ", OptId(parent_id.unwrap_or_default()))
        .push_bind(", ", name)
        .push(", 'collection', NULL, 0")
        .push_bind(", ", &etag)
        .push(", 'httpd/unix-directory', false")
        .push_bind(", ", OptId(actor_id))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(") ON CONFLICT DO NOTHING");
    scope
        .execute(ins)
        .await
        .map_err(|e| e.missing_reference("workspace"))?;
    Ok(())
}

pub(super) async fn ensure_personal_root_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
) -> Result<DavNode, StoreError> {
    if let Some(root) = find_root_in_tx(scope, DavRootKind::Personal, owner_id).await? {
        return Ok(root);
    }
    let mut member = scope.sql("SELECT 1 FROM organization_members WHERE org_id = ");
    member
        .bind(scope.org()?)
        .push_bind(" AND user_id = ", Id(owner_id));
    if !crate::users::hold_in_use(scope, owner_id).await? || !scope.exists(member).await? {
        return Err(StoreError::not_found("organization_member"));
    }
    insert_collection_in_tx(
        scope,
        DavRootKind::Personal,
        Some(owner_id),
        None,
        None,
        "",
        owner_id,
    )
    .await?;
    find_root_in_tx(scope, DavRootKind::Personal, owner_id)
        .await?
        .ok_or(StoreError::NoRows)
}

pub(super) async fn ensure_workspace_root_in_tx(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    actor_id: &str,
) -> Result<DavNode, StoreError> {
    if let Some(root) = find_root_in_tx(scope, DavRootKind::Workspace, workspace_id).await? {
        return Ok(root);
    }
    insert_collection_in_tx(
        scope,
        DavRootKind::Workspace,
        None,
        Some(workspace_id),
        None,
        "",
        actor_id,
    )
    .await?;
    find_root_in_tx(scope, DavRootKind::Workspace, workspace_id)
        .await?
        .ok_or(StoreError::NoRows)
}

pub(super) async fn ensure_managed_collection_in_tx(
    scope: &mut Scope<'_>,
    root: &DavNode,
    name: &str,
    actor_id: &str,
) -> Result<DavNode, StoreError> {
    if let Some(existing) = find_child_in_tx(scope, &root.id, name).await? {
        return if existing.kind == DavNodeKind::Collection {
            Ok(existing)
        } else {
            Err(StoreError::InvalidInput(
                "a file has the name of the library's folder",
            ))
        };
    }
    insert_collection_in_tx(
        scope,
        root.root_kind,
        root.owner_id.as_deref(),
        root.workspace_id.as_deref(),
        Some(&root.id),
        name,
        actor_id,
    )
    .await?;
    find_child_in_tx(scope, &root.id, name)
        .await?
        .ok_or(StoreError::NoRows)
}

pub(super) async fn copy_pages_and_job_in_tx(
    scope: &mut Scope<'_>,
    src_id: &str,
    dst_id: &str,
    dst_etag: &str,
    now: i64,
) -> Result<(), StoreError> {
    let mut cp_pages = scope.sql(
        "INSERT INTO library_pages \
         (dav_node_id, page_number, content_text, search_vector, analyzer_version, source_etag, updated_at) \
         SELECT ",
    );
    cp_pages
        .bind(Id(dst_id))
        .push(", page_number, content_text, search_vector, analyzer_version, ")
        .bind(dst_etag)
        .push_bind(", ", Time(now))
        .push_bind(" FROM library_pages WHERE dav_node_id = ", Id(src_id));
    scope.execute(cp_pages).await?;
    let mut cp_job = scope.sql(
        "INSERT INTO library_ingest_jobs \
         (id, dav_node_id, node_etag, job_kind, status, attempts, max_attempts, next_attempt_at, \
          leased_until, skip_reason, dead_letter_reason, page_count, created_at, updated_at) \
         SELECT ",
    );
    cp_job
        .bind(Id(&new_id()))
        .push_bind(", ", Id(dst_id))
        .push_bind(", ", dst_etag)
        .push(
            ", job_kind, CASE WHEN status = 'running' THEN 'pending' ELSE status END, \
             0, max_attempts, ",
        )
        .bind(Time(now))
        .push(", NULL, skip_reason, dead_letter_reason, page_count, ")
        .bind(Time(now))
        .push_bind(", ", Time(now))
        .push_bind(" FROM library_ingest_jobs WHERE dav_node_id = ", Id(src_id));
    scope.execute(cp_job).await?;
    Ok(())
}
