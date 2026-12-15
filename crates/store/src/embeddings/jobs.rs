//! The embedding job's work in the store: which organizations have something to do, the
//! one served the longest ago first ([`Store::embedding_orgs_due`]); a few of one's owed
//! sources taken with their text ([`Store::take_embedding_jobs`]); their vectors written
//! only as the text was read ([`Store::write_embeddings`]); and a failure recorded
//! ([`Store::fail_embedding_job`]), later each time and given up past the most.
//!
//! What is read to be sent is read with its exclusions in the statement that reads it:
//! the organization shared, the container no diary. A source that is excluded, or gone,
//! is owed nothing, and its row goes.

use fvoci_model::search::embedding::{Embedding, ModelId};

use crate::Store;
use crate::db::{FromRow, Id, Row, RowLock, Scope, Time};
use crate::error::StoreError;

/// The most bytes of a source's text read to be embedded: more than the chunks of one
/// take (`fvoci_model::search::embedding::MAX_CHUNKS` of about 500 characters).
const READ_TEXT_CHARS: i64 = 32 * 1024;

/// A source of text that is owed an embedding.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EmbeddingSource {
    /// A card, a page, an entry or a unit: its row of the search.
    Block(String),
    /// A file: its name and its text.
    File(String),
    /// A page of the library.
    Page {
        /// The file of the library.
        dav_node_id: String,
        /// The page, from 1.
        page_number: i64,
    },
}

impl EmbeddingSource {
    /// The table of its vectors and the columns that name it there.
    const fn vectors(&self) -> (&'static str, &'static str) {
        match self {
            Self::Block(_) => ("block_vectors", "block_id"),
            Self::File(_) => ("file_vectors", "file_id"),
            Self::Page { .. } => ("page_vectors", "dav_node_id"),
        }
    }

    /// Adds ` AND <column> = <its key>` for a row of its vectors or of the queue.
    fn push_key(&self, sql: &mut crate::db::Sql) {
        match self {
            Self::Block(id) => sql.push_bind(" AND block_id = ", Id(id)),
            Self::File(id) => sql.push_bind(" AND file_id = ", Id(id)),
            Self::Page {
                dav_node_id,
                page_number,
            } => sql
                .push_bind(" AND dav_node_id = ", Id(dav_node_id))
                .push_bind(" AND page_number = ", *page_number),
        };
    }
}

/// A source taken from the queue to be embedded now, with its text as it was read.
#[derive(Debug, Clone)]
pub struct TakenJob {
    /// What it is.
    pub source: EmbeddingSource,
    /// The write of the source it was owed by: a later one makes the vectors stale.
    pub generation: i64,
    /// Unique token issued for this lease claim; prevents an expired lease from
    /// modifying or completing a job reclaimed by another worker.
    pub claim_token: i64,
    /// How many times it was taken, this time included.
    pub attempts: i64,
    /// The text to embed: a block's title and body, a file's name and text, a page's.
    pub text: String,
}

/// What became of the vectors of a taken source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// They are its vectors now, and it is owed nothing.
    Written,
    /// Nothing was written: the source was written again since or is being written
    /// (owed anew), it is gone, or the organization's model changed.
    Stale,
}

/// A row of the queue as it is claimed.
struct Claimed {
    source: EmbeddingSource,
    generation: i64,
    claim_token: i64,
    attempts: i64,
}

impl FromRow for Claimed {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let source = match (row.opt_id(0)?, row.opt_id(1)?, row.opt_id(2)?) {
            (Some(block), None, None) => EmbeddingSource::Block(block),
            (None, Some(file), None) => EmbeddingSource::File(file),
            (None, None, Some(dav_node_id)) => EmbeddingSource::Page {
                dav_node_id,
                page_number: row.int(3)?,
            },
            _ => {
                return Err(StoreError::Corrupt {
                    column: "embedding_jobs",
                    reason: "a row of the queue names one source".to_owned(),
                });
            }
        };
        Ok(Self {
            source,
            generation: row.int(4)?,
            claim_token: row.int(5)?,
            attempts: row.int(6)?,
        })
    }
}

impl Store {
    /// Takes up to `limit` of the sources `org_id` owes now, the oldest owed first, each
    /// held until `lease_until` and counted as an attempt, with the text of each as it is
    /// now. One whose source is gone, or is no more to be embedded (a diary, or a space
    /// of a person), is owed nothing, and its row goes. Rows a write holds are passed
    /// over.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn take_embedding_jobs(
        &self,
        org_id: &str,
        now: i64,
        lease_until: i64,
        limit: i64,
    ) -> Result<Vec<TakenJob>, StoreError> {
        self.transaction(async |scope| {
            let claimed = claim(scope, org_id, now, lease_until, limit).await?;
            let mut taken = Vec::with_capacity(claimed.len());
            for job in claimed {
                match source_text(scope, org_id, &job.source).await? {
                    Some(text) => taken.push(TakenJob {
                        source: job.source,
                        generation: job.generation,
                        claim_token: job.claim_token,
                        attempts: job.attempts,
                        text,
                    }),
                    None => delete_job(scope, org_id, &job.source).await?,
                }
            }
            Ok(taken)
        })
        .await
    }

    /// Writes `vectors`, the chunks of `job`'s text in order, made by `model`, as the
    /// vectors of its source, and removes it from the queue, if it is still owed by the
    /// write and lease it was taken for and `model` is still the organization's at
    /// `expected_revision`: otherwise nothing is written ([`Written::Stale`]). The source
    /// is held first, then its row of the queue, the order its deletion takes them in: a
    /// source being deleted is not waited for (its vectors are not written), and the two
    /// never wait on each other.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn write_embeddings(
        &self,
        org_id: &str,
        job: &TakenJob,
        model: &ModelId,
        expected_revision: i64,
        vectors: &[Embedding],
    ) -> Result<Written, StoreError> {
        self.transaction(async |scope| {
            if !hold_source(scope, org_id, &job.source).await? {
                return Ok(Written::Stale);
            }
            let held = held_claim(scope, org_id, &job.source).await?;
            if held != Some((job.generation, job.claim_token))
                || !is_active(scope, org_id, model, expected_revision).await?
            {
                return Ok(Written::Stale);
            }
            let (table, column) = job.source.vectors();
            let mut sql = scope.sql(["DELETE FROM ", table, " WHERE org_id = "]);
            sql.changing_no_access().bind(Id(org_id));
            job.source.push_key(&mut sql);
            scope.execute(sql).await?;
            for (chunk, vector) in vectors.iter().enumerate() {
                insert_vector(
                    scope,
                    org_id,
                    &job.source,
                    (table, column),
                    chunk,
                    model,
                    vector,
                )
                .await?;
            }
            delete_job(scope, org_id, &job.source).await?;
            Ok(Written::Written)
        })
        .await
    }

    /// Gives `jobs`, taken from `org_id`'s queue, back to it unembedded, owed again at
    /// `due_at` and their take not counted as an attempt: their provider failed, not
    /// their text, and an outage of it gives up on no source. Nothing is given back of a
    /// source written again or reclaimed since it was taken.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn release_embedding_jobs(
        &self,
        org_id: &str,
        jobs: &[TakenJob],
        due_at: i64,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            for job in jobs {
                let mut sql = scope.sql(
                    "UPDATE embedding_jobs SET attempts = greatest(attempts - 1, 0), due_at = ",
                );
                sql.changing_no_access()
                    .bind(Time(due_at))
                    .push_bind(" WHERE org_id = ", Id(org_id))
                    .push_bind(" AND generation = ", job.generation)
                    .push_bind(" AND claim_token = ", job.claim_token);
                job.source.push_key(&mut sql);
                scope.execute(sql).await?;
            }
            Ok(())
        })
        .await
    }

    /// Records that embedding `job` failed for `failure` (a word, at most 200 characters
    /// kept) at `now`: owed again at `retry_at`, or given up for good (`None`, the dead
    /// letter). Nothing is recorded of a source written again or reclaimed since it was
    /// taken.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn fail_embedding_job(
        &self,
        org_id: &str,
        job: &TakenJob,
        failure: &str,
        retry_at: Option<i64>,
        now: i64,
    ) -> Result<(), StoreError> {
        let failure: String = failure.chars().take(200).collect();
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE embedding_jobs SET failure = ");
            sql.changing_no_access().bind(failure);
            match retry_at {
                Some(at) => sql.push_bind(", due_at = ", Time(at)),
                None => sql.push_bind(", dead_at = ", Time(now)),
            };
            sql.push_bind(" WHERE org_id = ", Id(org_id))
                .push_bind(" AND generation = ", job.generation)
                .push_bind(" AND claim_token = ", job.claim_token);
            job.source.push_key(&mut sql);
            scope.execute(sql).await.map(drop)
        })
        .await
    }
}

/// Claims up to `limit` rows of `org_id`'s queue owed at `now`, as the module says.
async fn claim(
    scope: &mut Scope<'_>,
    org_id: &str,
    now: i64,
    lease_until: i64,
    limit: i64,
) -> Result<Vec<Claimed>, StoreError> {
    let skipping = scope.skipping_held(RowLock::Update.of("q"));
    let mut sql = scope.sql(
        "WITH picked AS (SELECT q.org_id, q.source_id, q.page FROM embedding_jobs AS q \
         WHERE q.org_id = ",
    );
    sql.bind(Id(org_id))
        .push_bind(
            " AND q.dead_at IS NULL AND (q.due_at IS NULL OR q.due_at <= ",
            Time(now),
        )
        .push_bind(
            ") ORDER BY q.due_at, q.source_id, q.page LIMIT ",
            limit.clamp(1, 64),
        )
        .push_lock(skipping)
        .push(
            ") UPDATE embedding_jobs AS j SET attempts = least(j.attempts + 1, 100), \
             claim_token = nextval('embedding_job_generations'), due_at = ",
        )
        .bind(Time(lease_until))
        .push(
            " FROM picked WHERE j.org_id = picked.org_id AND j.source_id = picked.source_id \
             AND j.page = picked.page RETURNING j.block_id, j.file_id, j.dav_node_id, \
             j.page_number::bigint, j.generation, j.claim_token, j.attempts::bigint",
        );
    scope.all(sql).await
}

/// The text of `source` of `org_id` to embed, read with the exclusions of what is sent
/// out: `None` for one that is gone or excluded.
async fn source_text(
    scope: &mut Scope<'_>,
    org_id: &str,
    source: &EmbeddingSource,
) -> Result<Option<String>, StoreError> {
    let mut sql = match source {
        EmbeddingSource::Block(id) => {
            let mut sql = scope.sql("SELECT s.title || E'\\n' || left(s.body, ");
            sql.bind(READ_TEXT_CHARS).push(
                "::integer) FROM search_blocks AS s \
                 JOIN blocks AS b ON b.org_id = s.org_id AND b.id = s.block_id \
                 JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id \
                 JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id \
                 JOIN organizations AS o ON o.id = s.org_id \
                 WHERE o.kind = 'shared' AND o.deleted_at IS NULL AND w.deleted_at IS NULL \
                 AND NOT c.is_template AND NOT c.is_builtin \
                 AND c.kind <> 'diary' AND c.kind <> 'trip' AND s.org_id = ",
            );
            sql.bind(Id(org_id)).push_bind(" AND s.block_id = ", Id(id));
            sql
        }
        EmbeddingSource::File(id) => {
            let mut sql = scope.sql("SELECT f.original_name || E'\\n' || left(f.search_text, ");
            sql.bind(READ_TEXT_CHARS).push(
                "::integer) FROM files AS f \
                 JOIN containers AS c ON c.org_id = f.org_id AND c.id = f.container_id \
                 JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id \
                 JOIN organizations AS o ON o.id = f.org_id \
                 WHERE o.kind = 'shared' AND o.deleted_at IS NULL AND w.deleted_at IS NULL \
                 AND NOT c.is_template AND NOT c.is_builtin \
                 AND c.kind <> 'diary' AND c.kind <> 'trip' AND f.org_id = ",
            );
            sql.bind(Id(org_id)).push_bind(" AND f.id = ", Id(id));
            sql
        }
        EmbeddingSource::Page {
            dav_node_id,
            page_number,
        } => {
            let mut sql = scope.sql("SELECT left(p.content_text, ");
            sql.bind(READ_TEXT_CHARS).push(
                "::integer) FROM library_pages AS p \
                 JOIN dav_nodes AS dn ON dn.org_id = p.org_id AND dn.id = p.dav_node_id \
                 LEFT JOIN workspaces AS w ON w.org_id = dn.org_id AND w.id = dn.workspace_id \
                 JOIN organizations AS o ON o.id = p.org_id \
                 WHERE o.kind = 'shared' AND o.deleted_at IS NULL AND dn.deleted_at IS NULL \
                 AND (dn.root_kind <> 'workspace' OR w.deleted_at IS NULL) AND p.org_id = ",
            );
            sql.bind(Id(org_id))
                .push_bind(" AND p.dav_node_id = ", Id(dav_node_id))
                .push_bind(" AND p.page_number = ", *page_number);
            sql
        }
    };
    sql.push(" LIMIT 1");
    scope.first(sql).await
}

/// Whether `source` (its row of the search, its file, its page of the library) is
/// there, held against its deletion until the transaction ends as the foreign key of
/// its vectors would hold it; no if a deletion holds it already.
async fn hold_source(
    scope: &mut Scope<'_>,
    org_id: &str,
    source: &EmbeddingSource,
) -> Result<bool, StoreError> {
    let lock = scope.skipping_held(RowLock::KeyShare);
    let mut sql = match source {
        EmbeddingSource::Block(id) => {
            let mut sql = scope.sql("SELECT 1 FROM search_blocks WHERE org_id = ");
            sql.bind(Id(org_id)).push_bind(" AND block_id = ", Id(id));
            sql
        }
        EmbeddingSource::File(id) => {
            let mut sql = scope.sql("SELECT 1 FROM files WHERE org_id = ");
            sql.bind(Id(org_id)).push_bind(" AND id = ", Id(id));
            sql
        }
        EmbeddingSource::Page {
            dav_node_id,
            page_number,
        } => {
            let mut sql = scope.sql("SELECT 1 FROM library_pages WHERE org_id = ");
            sql.bind(Id(org_id))
                .push_bind(" AND dav_node_id = ", Id(dav_node_id))
                .push_bind(" AND page_number = ", *page_number);
            sql
        }
    };
    sql.push_lock(lock);
    Ok(scope.fetch_optional(sql).await?.is_some())
}

/// The generation and claim token of `source`'s row of the queue, held against any write
/// until the transaction ends; `None` if it has none, or a write of the source holds it.
async fn held_claim(
    scope: &mut Scope<'_>,
    org_id: &str,
    source: &EmbeddingSource,
) -> Result<Option<(i64, i64)>, StoreError> {
    let lock = scope.skipping_held(RowLock::Update);
    let mut sql = scope.sql("SELECT generation, claim_token FROM embedding_jobs WHERE org_id = ");
    sql.bind(Id(org_id));
    source.push_key(&mut sql);
    sql.push_lock(lock);
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    Ok(Some((row.int(0)?, row.int(1)?)))
}

/// Whether `model` is `org_id`'s active model at `expected_revision`, its settings held
/// against a change until the transaction ends.
async fn is_active(
    scope: &mut Scope<'_>,
    org_id: &str,
    model: &ModelId,
    expected_revision: i64,
) -> Result<bool, StoreError> {
    let lock = scope.skipping_held(RowLock::Share);
    let mut sql = scope.sql("SELECT 1 FROM org_embeddings WHERE org_id = ");
    sql.bind(Id(org_id))
        .push_bind(" AND revision = ", expected_revision)
        .push_bind(" AND active_provider = ", model.provider.as_str())
        .push_bind(" AND active_model = ", model.model.as_str())
        .push_bind(" AND active_dimensions = ", i64::from(model.dimensions()))
        .push_lock(lock);
    Ok(scope.fetch_optional(sql).await?.is_some())
}

/// Inserts the vector of chunk `chunk` of `source` into its table.
async fn insert_vector(
    scope: &mut Scope<'_>,
    org_id: &str,
    source: &EmbeddingSource,
    (table, column): (&'static str, &'static str),
    chunk: usize,
    model: &ModelId,
    vector: &Embedding,
) -> Result<(), StoreError> {
    let chunk = i64::try_from(chunk).map_err(|_| StoreError::InvalidInput("a chunk's number"))?;
    let mut sql = scope.sql(["INSERT INTO ", table, " (org_id, ", column]);
    if matches!(source, EmbeddingSource::Page { .. }) {
        sql.push(", page_number");
    }
    sql.push(", chunk, provider, model, dimensions, embedding) VALUES (")
        .changing_no_access()
        .bind(Id(org_id));
    match source {
        EmbeddingSource::Block(id) | EmbeddingSource::File(id) => sql.push_bind(", ", Id(id)),
        EmbeddingSource::Page {
            dav_node_id,
            page_number,
        } => sql
            .push_bind(", ", Id(dav_node_id))
            .push_bind(", ", *page_number),
    };
    sql.push_bind(", ", chunk)
        .push_bind(", ", model.provider.as_str())
        .push_bind(", ", model.model.as_str())
        .push_bind(", ", i64::from(model.dimensions()))
        .push_bind(", ", vector.to_sql_text())
        .push("::halfvec(1024))");
    scope.execute(sql).await.map(drop)
}

/// Removes `source`'s row of the queue.
async fn delete_job(
    scope: &mut Scope<'_>,
    org_id: &str,
    source: &EmbeddingSource,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM embedding_jobs WHERE org_id = ");
    sql.changing_no_access().bind(Id(org_id));
    source.push_key(&mut sql);
    scope.execute(sql).await.map(drop)
}
