//! Which organizations the embedding job serves: those to resolve again
//! ([`Store::embedding_orgs_to_resolve`]), and those with something to do, the one served
//! the longest ago first ([`Store::embedding_orgs_due`]); and what the job notes of one,
//! served or left alone for a while.

use fvoci_model::search::embedding::ModelId;

use super::{COLUMNS, OrgEmbeddings};
use crate::Store;
use crate::db::{Id, Param, RowLock, Time};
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

/// Whether the organization of the settings `e` is shared and in use.
const SHARED: &str = "EXISTS (SELECT 1 FROM organizations AS o \
     WHERE o.id = e.org_id AND o.kind = 'shared' AND o.deleted_at IS NULL)";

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

    /// Up to `limit` shared organizations whose embeddings the job is to resolve again:
    /// never resolved (no row of theirs in `org_embeddings`) first, then those resolved
    /// before `stale_before` or never since their plan was written, the longest ago
    /// first. A space of a person is none of them: it is never resolved, and sends
    /// nothing out.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn embedding_orgs_to_resolve(
        &self,
        stale_before: i64,
        limit: i64,
    ) -> Result<Vec<String>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT o.id FROM organizations AS o \
                 LEFT JOIN org_embeddings AS e ON e.org_id = o.id \
                 WHERE o.kind = 'shared' AND NOT o.is_system AND o.deleted_at IS NULL \
                 AND (e.org_id IS NULL OR e.resolved_at IS NULL OR e.resolved_at < ",
            );
            sql.bind(Time(stale_before)).push_bind(
                ") ORDER BY e.org_id IS NOT NULL, e.resolved_at NULLS FIRST, o.id LIMIT ",
                limit,
            );
            let rows = scope.fetch_all(sql).await?;
            rows.iter().map(|row| row.id(0)).collect()
        })
        .await
    }

    /// Notes that the job resolved the embeddings of the handle's organization at `now`,
    /// provided its settings/plan revision is still `expected_revision` (preserving a
    /// concurrent `resolved_at = NULL` reset).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the statement fails.
    pub async fn note_embeddings_resolved(
        &self,
        expected_revision: i64,
        now: i64,
    ) -> Result<(), StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE org_embeddings SET resolved_at = ");
            sql.changing_no_access()
                .bind(Time(now))
                .push_bind(" WHERE org_id = ", scope.org()?)
                .push_bind(" AND revision = ", expected_revision);
            scope.execute(sql).await.map(drop)
        })
        .await
    }

    /// Notes that the job served `org_id` at `now`: the others come before it next.
    /// Does not touch `resolved_at`, which is stamped only after the fresh row is resolved.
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
    /// `reason` (at most 200 characters are kept), if its settings revision is still
    /// `expected_revision`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn pause_embedding_org(
        &self,
        org_id: &str,
        expected_revision: i64,
        until: i64,
        reason: &str,
    ) -> Result<(), StoreError> {
        let reason: String = reason.chars().take(200).collect();
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql("UPDATE org_embeddings SET paused_until = ");
            sql.changing_no_access()
                .bind(Time(until))
                .push_bind(", pause_reason = ", reason)
                .push_bind(" WHERE org_id = ", Id(org_id))
                .push_bind(" AND revision = ", expected_revision);
            scope.execute(sql).await.map(drop)
        })
        .await
    }

    /// Clears any recorded pause on `org_id` once its provider answers again at
    /// `expected_revision`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn clear_embedding_pause(
        &self,
        org_id: &str,
        expected_revision: i64,
    ) -> Result<(), StoreError> {
        self.with_write_conn(async |scope| {
            let mut sql = scope.sql(
                "UPDATE org_embeddings SET paused_until = NULL, pause_reason = NULL \
                 WHERE org_id = ",
            );
            sql.changing_no_access()
                .bind(Id(org_id))
                .push_bind(" AND revision = ", expected_revision)
                .push(" AND paused_until IS NOT NULL");
            scope.execute(sql).await.map(drop)
        })
        .await
    }

    /// Makes `active` the model of the handle's organization's vectors, as the server
    /// resolved it at `expected_revision`; `None` for none. Refuses a stale revision or
    /// activating a model while an endpoint-change full purge (`active_model IS NULL` and
    /// `purge_pending`) is still pending. Serializes with source-write triggers so no
    /// uncommitted write can miss both its trigger and the first backfill.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn activate_embeddings(
        &self,
        active: Option<&ModelId>,
        expected_revision: i64,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            // Exclusive lock pairs with triggers' shared lock so uncommitted writes
            // finish before activation commits and starts backfill.
            let mut gate = scope
                .sql("SELECT pg_advisory_xact_lock(hashtext('org_embeddings_active'), hashtext(");
            gate.bind(&org_id).push("))");
            scope.fetch_optional(gate).await?;
            let now = scope.now_millis();
            let (provider, model, dimensions) = active_columns(active);
            let stage = active.map(|_| "blocks".to_owned());
            if expected_revision == 0 {
                let mut ins = scope.sql(
                    "INSERT INTO org_embeddings (org_id, active_provider, active_model, \
                     active_dimensions, activated_at, purge_pending, backfill_stage) VALUES (",
                );
                ins.changing_no_access()
                    .bind(scope.org()?)
                    .push_bind(", ", Param::OptText(provider.clone()))
                    .push_bind(", ", Param::OptText(model.clone()))
                    .push_bind(", ", Param::OptInt(dimensions))
                    .push_bind(", ", Time(now))
                    .push(", true")
                    .push_bind(", ", Param::OptText(stage.clone()))
                    .push(") ON CONFLICT (org_id) DO NOTHING");
                if scope.execute(ins).await? > 0 {
                    return Ok(true);
                }
            }
            let lock = scope.skipping_held(RowLock::NoKeyUpdate);
            let mut check = scope.sql(["SELECT ", COLUMNS, " FROM org_embeddings WHERE org_id = "]);
            check.bind(scope.org()?).push_lock(lock);
            let Some(stored): Option<OrgEmbeddings> = scope.first(check).await? else {
                return Ok(false);
            };
            if stored.revision != expected_revision
                || stored.active.as_ref() == active
                || (stored.active.is_none() && stored.purge_pending && active.is_some())
            {
                return Ok(false);
            }
            let mut upd = scope.sql("UPDATE org_embeddings SET active_provider = ");
            upd.changing_no_access()
                .bind(Param::OptText(provider))
                .push_bind(", active_model = ", Param::OptText(model))
                .push_bind(", active_dimensions = ", Param::OptInt(dimensions))
                .push_bind(", activated_at = ", Time(now))
                .push(", purge_pending = true")
                .push_bind(", backfill_stage = ", Param::OptText(stage))
                .push(", backfill_after = NULL, backfill_page = NULL WHERE org_id = ")
                .bind(scope.org()?)
                .push_bind(" AND revision = ", expected_revision);
            Ok(scope.execute(upd).await? > 0)
        })
        .await
    }
}

/// The three stored columns of an active model, all or none.
fn active_columns(active: Option<&ModelId>) -> (Option<String>, Option<String>, Option<i64>) {
    match active {
        Some(model) => (
            Some(model.provider.as_str().to_owned()),
            Some(model.model.as_str().to_owned()),
            Some(i64::from(model.dimensions())),
        ),
        None => (None, None, None),
    }
}
