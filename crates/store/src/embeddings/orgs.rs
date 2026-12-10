//! Which organizations the embedding job serves: those never resolved
//! ([`Store::embedding_orgs_unresolved`]), and those with something to do, the one served
//! the longest ago first ([`Store::embedding_orgs_due`]); and what the job notes of one,
//! served or left alone for a while.

use super::{COLUMNS, OrgEmbeddings};
use crate::Store;
use crate::db::{Id, Time};
use crate::error::StoreError;

/// An organization the job has something to do for, with its settings.
#[derive(Debug, Clone)]
pub struct EmbeddingOrg {
    /// The organization.
    pub org_id: String,
    /// Whether it is shared: a space of a person sends nothing out.
    pub shared: bool,
    /// Its embeddings: whose model, whose key, which model is active.
    pub settings: OrgEmbeddings,
}

/// Whether the organization of the settings `e` is shared.
const SHARED: &str =
    "EXISTS (SELECT 1 FROM organizations AS o WHERE o.id = e.org_id AND o.kind = 'shared')";

impl Store {
    /// Up to `limit` organizations the job has something to do for at `now`, the one it
    /// served the longest ago first: the vectors of a former model to delete, text to
    /// queue again, or a source owed now; none the job leaves alone. Read from the
    /// settings, one a few organizations, and an index probe of the queue each: what is
    /// owed is never read whole to find them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn embedding_orgs_due(
        &self,
        now: i64,
        limit: i64,
    ) -> Result<Vec<EmbeddingOrg>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT e.org_id, ", SHARED, ", ", COLUMNS]);
            sql.push(
                " FROM org_embeddings AS e WHERE (e.paused_until IS NULL OR e.paused_until <= ",
            )
            .bind(Time(now))
            .push(
                ") AND (e.purge_pending OR (e.active_model IS NOT NULL \
                 AND (e.backfill_stage IS NOT NULL \
                 OR EXISTS (SELECT 1 FROM embedding_jobs AS j WHERE j.org_id = e.org_id \
                   AND j.dead_at IS NULL AND j.due_at IS NULL) \
                 OR EXISTS (SELECT 1 FROM embedding_jobs AS j WHERE j.org_id = e.org_id \
                   AND j.dead_at IS NULL AND j.due_at <= ",
            )
            .bind(Time(now))
            .push_bind(
                ")))) ORDER BY e.served_at NULLS FIRST, e.org_id LIMIT ",
                limit,
            );
            let rows = scope.fetch_all(sql).await?;
            rows.iter()
                .map(|row| {
                    Ok(EmbeddingOrg {
                        org_id: row.id(0)?,
                        shared: row.bool(1)?,
                        settings: OrgEmbeddings::from_row_at(row, 2)?,
                    })
                })
                .collect()
        })
        .await
    }

    /// Up to `limit` shared organizations whose embeddings were never resolved (no row
    /// of theirs in `org_embeddings`), by identifier: the job resolves them once, and
    /// from then on as their settings, their plan or their searches ask. A space of a
    /// person is none of them: it is never resolved, and sends nothing out.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn embedding_orgs_unresolved(&self, limit: i64) -> Result<Vec<String>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT o.id FROM organizations AS o WHERE o.kind = 'shared' \
                 AND NOT o.is_system AND NOT EXISTS \
                 (SELECT 1 FROM org_embeddings AS e WHERE e.org_id = o.id) ORDER BY o.id LIMIT ",
            );
            sql.bind(limit);
            let rows = scope.fetch_all(sql).await?;
            rows.iter().map(|row| row.id(0)).collect()
        })
        .await
    }

    /// Notes that the job served `org_id` at `now`: the others come before it next.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn serve_embedding_org(&self, org_id: &str, now: i64) -> Result<(), StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE org_embeddings SET served_at = ");
            sql.changing_no_access()
                .bind(Time(now))
                .push_bind(" WHERE org_id = ", Id(org_id));
            scope.execute(sql).await.map(drop)
        })
        .await
    }

    /// Leaves `org_id` alone until `until`, its provider having refused or failed for
    /// `reason` (at most 200 characters are kept).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn pause_embedding_org(
        &self,
        org_id: &str,
        until: i64,
        reason: &str,
    ) -> Result<(), StoreError> {
        let reason: String = reason.chars().take(200).collect();
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE org_embeddings SET paused_until = ");
            sql.changing_no_access()
                .bind(Time(until))
                .push_bind(", pause_reason = ", reason)
                .push_bind(" WHERE org_id = ", Id(org_id));
            scope.execute(sql).await.map(drop)
        })
        .await
    }
}
