//! What the embedding job does of an organization besides embedding: deleting the
//! vectors of a former model, a batch at a time ([`Store::purge_embeddings`]); queuing
//! its text again from the start after a change of model, a batch at a time from where
//! the last ended ([`Store::backfill_embeddings`]); and how far it has come
//! ([`Store::embedding_progress`]).
//!
//! The backfill reads the sources with the exclusions of what is sent out, as the job
//! does: the organization shared, the container no diary.

use fvoci_model::search::embedding::ModelId;

use crate::Store;
use crate::db::{Id, Param, Scope, Sql};
use crate::error::StoreError;

/// The most rows counted of each kind in [`EmbeddingProgress`]: past it, "at least".
pub const PROGRESS_COUNT_CAP: i64 = 100_000;

/// The tables of the vectors, each with the columns of its key.
const VECTOR_TABLES: [(&str, &str); 3] = [
    ("block_vectors", "block_id, chunk"),
    ("file_vectors", "file_id, chunk"),
    ("page_vectors", "dav_node_id, page_number, chunk"),
];

const QUEUE_BLOCKS: &str = "INSERT INTO embedding_jobs (org_id, block_id) \
     SELECT s.org_id, s.block_id FROM search_blocks AS s \
     JOIN blocks AS b ON b.org_id = s.org_id AND b.id = s.block_id \
     JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id \
     JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id \
     JOIN organizations AS o ON o.id = s.org_id \
     WHERE o.kind = 'shared' AND o.deleted_at IS NULL AND w.deleted_at IS NULL \
     AND NOT c.is_template AND NOT c.is_builtin \
     AND c.kind <> 'diary' AND c.kind <> 'trip' AND s.org_id = ";

const QUEUE_FILES: &str = "INSERT INTO embedding_jobs (org_id, file_id) \
     SELECT f.org_id, f.id FROM files AS f \
     JOIN containers AS c ON c.org_id = f.org_id AND c.id = f.container_id \
     JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id \
     JOIN organizations AS o ON o.id = f.org_id \
     WHERE o.kind = 'shared' AND o.deleted_at IS NULL AND w.deleted_at IS NULL \
     AND NOT c.is_template AND NOT c.is_builtin \
     AND c.kind <> 'diary' AND c.kind <> 'trip' AND f.org_id = ";

const QUEUE_PAGES: &str = "INSERT INTO embedding_jobs (org_id, dav_node_id, page_number) \
     SELECT p.org_id, p.dav_node_id, p.page_number FROM library_pages AS p \
     JOIN dav_nodes AS dn ON dn.org_id = p.org_id AND dn.id = p.dav_node_id \
     LEFT JOIN workspaces AS w ON w.org_id = dn.org_id AND w.id = dn.workspace_id \
     JOIN organizations AS o ON o.id = p.org_id \
     WHERE o.kind = 'shared' AND o.deleted_at IS NULL AND dn.deleted_at IS NULL \
     AND (dn.root_kind <> 'workspace' OR w.deleted_at IS NULL) AND p.org_id = ";

const UPSERT_JOB: &str = " ON CONFLICT (org_id, source_id, page) DO UPDATE SET \
     generation = nextval('embedding_job_generations'), attempts = 0, due_at = NULL, \
     failure = NULL, dead_at = NULL";

/// How far an organization's embeddings have come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EmbeddingProgress {
    /// Chunks embedded by the active model, up to [`PROGRESS_COUNT_CAP`] of each kind.
    pub embedded_chunks: i64,
    /// Sources owed an embedding, up to the cap.
    pub owed: i64,
    /// Sources given up on (the dead letter), up to the cap.
    pub failed: i64,
    /// Whether its text is still being queued again after a change of model.
    pub backfilling: bool,
}

/// A stage of the backfill: what kind of source it queues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Blocks,
    Files,
    Pages,
}

impl Stage {
    fn parse(text: &str) -> Result<Self, StoreError> {
        match text {
            "blocks" => Ok(Self::Blocks),
            "files" => Ok(Self::Files),
            "pages" => Ok(Self::Pages),
            other => Err(StoreError::Corrupt {
                column: "backfill_stage",
                reason: format!("{other:?} is no stage"),
            }),
        }
    }

    const fn next(self) -> Option<&'static str> {
        match self {
            Self::Blocks => Some("files"),
            Self::Files => Some("pages"),
            Self::Pages => None,
        }
    }
}

/// Where the backfill of an organization stands.
struct Cursor {
    stage: Stage,
    after: Option<String>,
    page: Option<i64>,
}

impl Store {
    /// Deletes up to `limit` of `org_id`'s vectors of each table that are not of
    /// `active` (all of them for none), and, for none, up to `limit` of its queue, if
    /// `org_embeddings` still matches `expected_revision` and `active`. Where nothing was
    /// left to delete (with a positive `limit`), clears `purge_pending`. Returns how many
    /// rows went.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn purge_embeddings(
        &self,
        org_id: &str,
        active: Option<&ModelId>,
        expected_revision: i64,
        limit: i64,
    ) -> Result<u64, StoreError> {
        if limit <= 0 {
            return Ok(0);
        }
        self.transaction(async |scope| {
            if !hold_for_purge(scope, org_id, active, expected_revision).await? {
                return Ok(0);
            }
            let mut deleted = 0;
            for (table, key) in VECTOR_TABLES {
                let mut sql = scope.sql(["DELETE FROM ", table, " WHERE (org_id, ", key]);
                sql.changing_no_access()
                    .push([
                        ") IN (SELECT org_id, ",
                        key,
                        " FROM ",
                        table,
                        " WHERE org_id = ",
                    ])
                    .bind(Id(org_id));
                if let Some(model) = active {
                    // Two ranges of the index of the models, around the active one.
                    sql.push(" AND ((provider, model, dimensions) < (");
                    push_model(&mut sql, model);
                    sql.push(") OR (provider, model, dimensions) > (");
                    push_model(&mut sql, model);
                    sql.push("))");
                }
                sql.push_bind(" LIMIT ", limit).push(")");
                deleted += scope.execute(sql).await?;
            }
            if active.is_none() {
                let mut sql = scope.sql(
                    "DELETE FROM embedding_jobs WHERE (org_id, source_id, page) IN \
                     (SELECT org_id, source_id, page FROM embedding_jobs WHERE org_id = ",
                );
                sql.changing_no_access()
                    .bind(Id(org_id))
                    .push_bind(" LIMIT ", limit)
                    .push(")");
                deleted += scope.execute(sql).await?;
            }
            if deleted == 0 {
                let mut sql =
                    scope.sql("UPDATE org_embeddings SET purge_pending = false WHERE org_id = ");
                sql.changing_no_access().bind(Id(org_id));
                scope.execute(sql).await?;
            }
            Ok(deleted)
        })
        .await
    }

    /// Queues up to `limit` more of `org_id`'s sources, from where its backfill stands:
    /// its blocks, then its files, then the pages of its library, each in the order of
    /// its key, those of a diary or of a space of a person never. Where a stage has no
    /// more, the next begins; after the pages the backfill is over. How many it queued;
    /// `None` where there is no backfill to go on with (none, or another job holds it).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn backfill_embeddings(
        &self,
        org_id: &str,
        limit: i64,
    ) -> Result<Option<u64>, StoreError> {
        if limit <= 0 {
            return Ok(None);
        }
        self.transaction(async |scope| {
            let Some(cursor) = cursor(scope, org_id).await? else {
                return Ok(None);
            };
            let queued = queue_after(scope, org_id, &cursor, limit).await?;
            let count = u64::try_from(queued.len()).unwrap_or(u64::MAX);
            let mut sql = scope.sql("UPDATE org_embeddings SET ");
            sql.changing_no_access();
            match queued.last() {
                Some((after, page)) if count >= u64::try_from(limit).unwrap_or(0) => sql
                    .push_bind("backfill_after = ", Id(after))
                    .push_bind(", backfill_page = ", Param::OptInt(*page)),
                _ => sql
                    .push_bind(
                        "backfill_stage = ",
                        Param::OptText(cursor.stage.next().map(str::to_owned)),
                    )
                    .push(", backfill_after = NULL, backfill_page = NULL"),
            };
            sql.push_bind(" WHERE org_id = ", Id(org_id));
            scope.execute(sql).await?;
            Ok(Some(count))
        })
        .await
    }

    /// How far the handle's organization's embeddings have come under `active`, each
    /// count bounded ([`PROGRESS_COUNT_CAP`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn embedding_progress(
        &self,
        active: Option<&ModelId>,
    ) -> Result<EmbeddingProgress, StoreError> {
        self.with_conn(async |scope| {
            let mut progress = EmbeddingProgress::default();
            if let Some(model) = active {
                for (table, _) in VECTOR_TABLES {
                    let mut sql = scope.sql(["SELECT count(*) FROM (SELECT 1 FROM ", table]);
                    sql.push_bind(" WHERE org_id = ", scope.org()?)
                        .push(" AND (provider, model, dimensions) = (");
                    push_model(&mut sql, model);
                    sql.push_bind(") LIMIT ", PROGRESS_COUNT_CAP)
                        .push(") AS counted");
                    progress.embedded_chunks += scope.first::<i64>(sql).await?.unwrap_or(0);
                }
            }
            for (dead, count) in [(false, &mut progress.owed), (true, &mut progress.failed)] {
                let mut sql =
                    scope.sql("SELECT count(*) FROM (SELECT 1 FROM embedding_jobs WHERE org_id = ");
                sql.bind(scope.org()?)
                    .push(if dead {
                        " AND dead_at IS NOT NULL"
                    } else {
                        " AND dead_at IS NULL"
                    })
                    .push_bind(" LIMIT ", PROGRESS_COUNT_CAP)
                    .push(") AS counted");
                *count = scope.first::<i64>(sql).await?.unwrap_or(0);
            }
            let mut sql =
                scope.sql("SELECT backfill_stage IS NOT NULL FROM org_embeddings WHERE org_id = ");
            sql.bind(scope.org()?);
            progress.backfilling = scope.first::<bool>(sql).await?.unwrap_or(false);
            Ok(progress)
        })
        .await
    }
}

/// Adds the three values of `model`, as `(provider, model, dimensions)` compares them.
fn push_model(sql: &mut Sql, model: &ModelId) {
    sql.bind(model.provider.as_str())
        .push_bind(", ", model.model.as_str())
        .push_bind(", ", i64::from(model.dimensions()))
        .push("::smallint");
}

/// Locks `org_embeddings` for `org_id` when its revision and active model still match the
/// purge request, preventing a stale purge from clearing `purge_pending` after an endpoint
/// or model change.
async fn hold_for_purge(
    scope: &mut Scope<'_>,
    org_id: &str,
    active: Option<&ModelId>,
    expected_revision: i64,
) -> Result<bool, StoreError> {
    let lock = scope.skipping_held(crate::db::RowLock::NoKeyUpdate);
    let mut sql = scope.sql("SELECT 1 FROM org_embeddings WHERE org_id = ");
    sql.bind(Id(org_id))
        .push_bind(" AND revision = ", expected_revision);
    match active {
        Some(model) => {
            sql.push_bind(" AND active_provider = ", model.provider.as_str())
                .push_bind(" AND active_model = ", model.model.as_str())
                .push_bind(" AND active_dimensions = ", i64::from(model.dimensions()));
        }
        None => {
            sql.push(
                " AND active_provider IS NULL AND active_model IS NULL \
                 AND active_dimensions IS NULL",
            );
        }
    }
    sql.push_lock(lock);
    Ok(scope.fetch_optional(sql).await?.is_some())
}

/// Where `org_id`'s backfill stands, its settings held until the transaction ends;
/// `None` where it has none.
async fn cursor(scope: &mut Scope<'_>, org_id: &str) -> Result<Option<Cursor>, StoreError> {
    let lock = scope.skipping_held(crate::db::RowLock::NoKeyUpdate);
    let mut sql = scope.sql(
        "SELECT backfill_stage, backfill_after, backfill_page::bigint FROM org_embeddings \
         WHERE active_model IS NOT NULL AND backfill_stage IS NOT NULL AND org_id = ",
    );
    sql.bind(Id(org_id)).push_lock(lock);
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    Ok(Some(Cursor {
        stage: Stage::parse(&row.text(0)?)?,
        after: row.opt_id(1)?,
        page: row.opt_int(2)?,
    }))
}

/// Queues up to `limit` sources of `cursor`'s stage past it, as the backfill does: the
/// key of each, in order.
async fn queue_after(
    scope: &mut Scope<'_>,
    org_id: &str,
    cursor: &Cursor,
    limit: i64,
) -> Result<Vec<(String, Option<i64>)>, StoreError> {
    let mut sql = match cursor.stage {
        Stage::Blocks => scope.sql(QUEUE_BLOCKS),
        Stage::Files => scope.sql(QUEUE_FILES),
        Stage::Pages => scope.sql(QUEUE_PAGES),
    };
    sql.changing_no_access().bind(Id(org_id));
    let (key, order) = match cursor.stage {
        Stage::Blocks => ("s.block_id", " ORDER BY s.block_id"),
        Stage::Files => ("f.id", " ORDER BY f.id"),
        Stage::Pages => (
            "(p.dav_node_id, p.page_number)",
            " ORDER BY p.dav_node_id, p.page_number",
        ),
    };
    if let Some(after) = &cursor.after {
        sql.push([" AND ", key, " > "]);
        if cursor.stage == Stage::Pages {
            sql.push_bind("(", Id(after))
                .push_bind(", ", cursor.page.unwrap_or(i64::MAX))
                .push("::integer)");
        } else {
            sql.bind(Id(after));
        }
    }
    sql.push(order)
        .push_bind(" LIMIT ", limit)
        .push(UPSERT_JOB)
        .push(" RETURNING source_id, page_number::bigint");
    let rows = scope.fetch_all(sql).await?;
    let mut queued: Vec<(String, Option<i64>)> = rows
        .iter()
        .map(|row| Ok((row.id(0)?, row.opt_int(1)?)))
        .collect::<Result<_, StoreError>>()?;
    // RETURNING keeps no order: the cursor is the greatest key queued.
    queued.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    Ok(queued)
}

const BLOCK_NO_VEC: &str = " AND NOT EXISTS (SELECT 1 FROM block_vectors AS v \
     WHERE v.org_id = s.org_id AND v.block_id = s.block_id \
     AND (v.provider, v.model, v.dimensions) = (";
const FILE_NO_VEC: &str = " AND NOT EXISTS (SELECT 1 FROM file_vectors AS v \
     WHERE v.org_id = f.org_id AND v.file_id = f.id \
     AND (v.provider, v.model, v.dimensions) = (";
const PAGE_NO_VEC: &str = " AND NOT EXISTS (SELECT 1 FROM page_vectors AS v \
     WHERE v.org_id = p.org_id AND v.dav_node_id = p.dav_node_id \
     AND v.page_number = p.page_number AND (v.provider, v.model, v.dimensions) = (";

/// Active embedding model columns of a live shared organization.
struct ActiveSharedOrg {
    org_id: String,
    provider: String,
    model: String,
    dimensions: i64,
}

fn push_missing_vector(sql: &mut Sql, exists_prefix: &'static str, active: &ActiveSharedOrg) {
    sql.push(exists_prefix)
        .bind(&active.provider)
        .push_bind(", ", &active.model)
        .push_bind(", ", active.dimensions)
        .push("::smallint))");
}

/// Acquires the shared `org_embeddings_active` advisory lock (serializing with
/// `activate_embeddings`) and returns the scope's org ID and active model tuple if it is
/// a live shared org with an active embedding model.
async fn active_shared_org(scope: &mut Scope<'_>) -> Result<Option<ActiveSharedOrg>, StoreError> {
    let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
    let mut gate = scope
        .sql("SELECT pg_advisory_xact_lock_shared(hashtext('org_embeddings_active'), hashtext(");
    gate.bind(&org_id).push("))");
    scope.fetch_optional(gate).await?;
    let mut check = scope.sql(
        "SELECT e.active_provider, e.active_model, e.active_dimensions::bigint \
         FROM org_embeddings AS e JOIN organizations AS o ON o.id = e.org_id \
         WHERE e.org_id = ",
    );
    check
        .bind(Id(&org_id))
        .push(" AND e.active_model IS NOT NULL AND o.kind = 'shared' AND o.deleted_at IS NULL");
    let Some(row) = scope.fetch_optional(check).await? else {
        return Ok(None);
    };
    Ok(Some(ActiveSharedOrg {
        org_id,
        provider: row.text(0)?,
        model: row.text(1)?,
        dimensions: row.int(2)?,
    }))
}

async fn requeue_blocks_files_pages(
    scope: &mut Scope<'_>,
    workspace_id: Option<&str>,
) -> Result<(), StoreError> {
    let Some(active) = active_shared_org(scope).await? else {
        return Ok(());
    };
    for (select, ws_filter, no_vec, order) in [
        (
            QUEUE_BLOCKS,
            " AND c.workspace_id = ",
            BLOCK_NO_VEC,
            " ORDER BY s.block_id",
        ),
        (
            QUEUE_FILES,
            " AND c.workspace_id = ",
            FILE_NO_VEC,
            " ORDER BY f.id",
        ),
        (
            QUEUE_PAGES,
            " AND dn.root_kind = 'workspace' AND dn.workspace_id = ",
            PAGE_NO_VEC,
            " ORDER BY p.dav_node_id, p.page_number",
        ),
    ] {
        let mut sql = scope.sql(select);
        sql.changing_no_access().bind(Id(&active.org_id));
        if let Some(ws) = workspace_id {
            sql.push_bind(ws_filter, Id(ws));
        }
        push_missing_vector(&mut sql, no_vec, &active);
        sql.push(order).push(UPSERT_JOB);
        scope.execute(sql).await?;
    }
    Ok(())
}

/// Re-enqueues eligible blocks, files, and workspace DAV library pages lacking vectors
/// for the active model after restoring a soft-deleted workspace.
pub(crate) async fn requeue_workspace_sources(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<(), StoreError> {
    requeue_blocks_files_pages(scope, Some(workspace_id)).await
}

/// Re-enqueues eligible blocks, files, and library pages lacking vectors for the active
/// model across the organization after cancelling a scheduled organization deletion.
pub(crate) async fn requeue_org_sources(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    requeue_blocks_files_pages(scope, None).await
}

/// Re-enqueues eligible library pages lacking vectors for the active model in the
/// restored live WebDAV subtree rooted at `root_node_id`.
pub(crate) async fn requeue_dav_subtree_pages(
    scope: &mut Scope<'_>,
    root_node_id: &str,
) -> Result<(), StoreError> {
    let Some(active) = active_shared_org(scope).await? else {
        return Ok(());
    };
    let mut sql = crate::dav::tree::live_subtree_sql(scope, &[root_node_id], QUEUE_PAGES);
    sql.changing_no_access()
        .bind(Id(&active.org_id))
        .push(" AND p.dav_node_id IN (SELECT id FROM tree WHERE NOT in_cycle)");
    push_missing_vector(&mut sql, PAGE_NO_VEC, &active);
    sql.push(" ORDER BY p.dav_node_id, p.page_number")
        .push(UPSERT_JOB);
    scope.execute(sql).await?;
    Ok(())
}
