//! The dates of the units of a course: the shared ones a redistribution assigns in the
//! order of the outline, and the planned dates each learner keeps for themselves.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    Block, BlockType, DiaryDate, RedistributeScheduleRequest, StudyDays, UNIT_SCHEDULED_DATE_FIELD,
    UnitNode, UnitProgress, UnitWeight, distribute_units, is_id, outline_units,
};
use serde_json::Value;

use crate::Store;
use crate::db::{FromRow, Id, LockRank, OptId, OptTime, Param, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::unit_progress::require_live_unit;

use super::{
    NodeRow, fetch_course_schedule, lock_active_learner, lock_live_course_for_learner,
    require_live_course_locked,
};

/// Maximum rows written per batched statement during schedule redistribution.
const REDISTRIBUTE_BATCH_SIZE: usize = 100;

impl Store {
    /// Manually redistributes the shared `scheduledDate` of all live units in `course_id`,
    /// resolving any omitted request fields against the course's saved schedule inside
    /// the write transaction, and returns the IDs of modified units. Never reads any
    /// user's personal progress.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if `course_id` is not a live course,
    /// [`StoreError::Refused`] if the resolved redistribution window is missing or
    /// invalid, and [`StoreError::Database`] if a statement fails.
    pub async fn redistribute_course_schedule(
        &self,
        course_id: &str,
        request: &RedistributeScheduleRequest,
        today: DiaryDate,
        user_id: &str,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_course_locked(scope, course_id, org.clone()).await?;
            let saved = fetch_course_schedule(scope, course_id, org).await?;
            let plan = request.resolve(today, saved.as_ref())?;
            assign_shared_unit_dates(
                scope,
                course_id,
                plan.from_date,
                plan.target_date,
                plan.study_days,
                user_id,
            )
            .await
        })
        .await
    }

    /// Sets or clears (`None`) the calling learner's personal `planned_date` on a live
    /// unit of `course_id`, preserving `completed_at` and `last_position`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `user_id` is not an identifier,
    /// [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if `unit_id` is not a live unit of live course
    /// `course_id` or `user_id` is not an active member of its workspace, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn set_unit_planned_date(
        &self,
        course_id: &str,
        unit_id: &str,
        user_id: &str,
        planned_date: Option<DiaryDate>,
    ) -> Result<UnitProgress, StoreError> {
        if !is_id(user_id) {
            return Err(StoreError::InvalidId(user_id.to_owned()));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            require_live_unit(scope, course_id, unit_id, user_id, org.clone()).await?;
            let now = scope.now_millis();
            upsert_planned_date_row(
                scope,
                course_id,
                unit_id,
                user_id,
                org,
                planned_date.map(|d| d.to_string()),
                now,
            )
            .await
        })
        .await
    }

    /// Manually redistributes only the calling learner's incomplete live units in
    /// `course_id`, resolving any omitted request fields against the course's saved
    /// schedule inside the same transaction and updating only the caller's
    /// `unit_progress.planned_date` rows. Completed units (including those completed
    /// concurrently) and other learners' rows are never modified.
    ///
    /// Locks are acquired in the global lock order (`containers` -> `blocks` ->
    /// `workspace_members` -> `users` -> `unit_progress` ordered by `unit_id`) to prevent
    /// deadlocks and orphan writes on PostgreSQL.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `user_id` is not an identifier,
    /// [`StoreError::NoOrganization`] if the handle names no organization,
    /// [`StoreError::NotFound`] if `course_id` is not a live course or `user_id` is not
    /// an active member of its workspace, [`StoreError::Refused`] if the resolved
    /// redistribution window is missing or invalid, and [`StoreError::Database`] if a
    /// statement fails.
    pub async fn redistribute_personal_schedule(
        &self,
        course_id: &str,
        user_id: &str,
        request: &RedistributeScheduleRequest,
        today: DiaryDate,
    ) -> Result<(), StoreError> {
        if !is_id(user_id) {
            return Err(StoreError::InvalidId(user_id.to_owned()));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let workspace_id = lock_live_course_for_learner(scope, course_id, org.clone()).await?;
            let nodes = fetch_course_nodes_locked(scope, course_id).await?;
            lock_active_learner(scope, course_id, &workspace_id, user_id, org.clone()).await?;

            let saved = fetch_course_schedule(scope, course_id, org.clone()).await?;
            let plan = request.resolve(today, saved.as_ref())?;

            let completed =
                fetch_completed_unit_ids(scope, course_id, user_id, org.clone()).await?;
            let incomplete: Vec<&UnitNode> = outline_units(&nodes)
                .into_iter()
                .filter(|unit| !completed.contains(unit.id.as_str()))
                .collect();
            let weights: Vec<UnitWeight<'_>> = incomplete
                .iter()
                .map(|unit| UnitWeight {
                    unit_id: unit.id.as_str(),
                    amount: unit.amount,
                })
                .collect();
            let mut assignments =
                distribute_units(&weights, plan.from_date, plan.target_date, plan.study_days);
            assignments.sort_by(|a, b| a.0.cmp(&b.0));

            let now = scope.now_millis();
            upsert_personal_planned_dates_if_incomplete(
                scope,
                course_id,
                user_id,
                org,
                &assignments,
                now,
            )
            .await?;
            Ok(())
        })
        .await
    }
}

/// Assigns shared `scheduledDate` values on live units of `course_id` in outline order
/// under the caller's container lock, reading only block metadata (never `body`), and
/// returns the identifiers of modified unit blocks.
pub(super) async fn assign_shared_unit_dates(
    scope: &mut Scope<'_>,
    course_id: &str,
    start: DiaryDate,
    target: DiaryDate,
    study_days: StudyDays,
    user_id: &str,
) -> Result<Vec<String>, StoreError> {
    let node_rows = fetch_course_node_rows(scope, course_id).await?;
    let nodes: Vec<UnitNode> = node_rows.iter().map(|r| r.node.clone()).collect();
    let ordered = outline_units(&nodes);
    if ordered.is_empty() {
        return Ok(Vec::new());
    }
    let weights: Vec<UnitWeight<'_>> = ordered
        .iter()
        .map(|unit| UnitWeight {
            unit_id: unit.id.as_str(),
            amount: unit.amount,
        })
        .collect();
    let assignments = distribute_units(&weights, start, target, study_days);
    let mut rows_by_id: HashMap<String, NodeRow> = node_rows
        .into_iter()
        .map(|r| (r.node.id.clone(), r))
        .collect();

    let now = scope.now_millis();
    let mut updates: Vec<(String, String, i64)> = Vec::new();
    for (unit_id, date) in assignments {
        let Some(mut row) = rows_by_id.remove(&unit_id) else {
            continue;
        };
        let new_date = date.to_string();
        let same = row.fields.get_str(UNIT_SCHEDULED_DATE_FIELD) == Some(new_date.as_str());
        if same {
            continue;
        }
        row.fields.insert(
            UNIT_SCHEDULED_DATE_FIELD.to_owned(),
            Value::from(new_date.as_str()),
        );
        let check = Block {
            id: row.node.id.clone(),
            container_id: course_id.to_owned(),
            parent_id: row.node.parent_id,
            block_type: BlockType::Unit,
            title: row.node.title,
            fields: row.fields,
            ..Block::default()
        };
        check
            .validate()
            .map_err(|source| StoreError::InvalidBlock {
                id: check.id.clone(),
                source,
            })?;
        let updated_at = now.max(row.node.updated_at.saturating_add(1));
        updates.push((check.id, new_date, updated_at));
    }

    for batch in updates.chunks(REDISTRIBUTE_BATCH_SIZE) {
        execute_scheduled_date_batch(scope, course_id, user_id, batch).await?;
    }

    Ok(updates.into_iter().map(|(id, _, _)| id).collect())
}

async fn execute_scheduled_date_batch(
    scope: &mut Scope<'_>,
    course_id: &str,
    user_id: &str,
    batch: &[(String, String, i64)],
) -> Result<(), StoreError> {
    let set = scope.json_text_set("fields", UNIT_SCHEDULED_DATE_FIELD);
    let mut sql = scope.sql("UPDATE blocks SET fields = ");
    sql.changing_no_access().push(&set.open).push("(CASE id");
    for (id, new_date, _) in batch {
        sql.push_bind(" WHEN ", Id(id))
            .push_bind(" THEN ", new_date.as_str());
    }
    sql.push(" END)").push(&set.close);
    sql.push_bind(", modified_by = ", OptId(user_id))
        .push(", updated_at = CASE id");
    for (id, _, updated_at) in batch {
        sql.push_bind(" WHEN ", Id(id))
            .push_bind(" THEN ", Time(*updated_at));
    }
    sql.push(" ELSE updated_at END WHERE container_id = ")
        .bind(Id(course_id))
        .push(" AND id IN (")
        .bind_list(batch.iter().map(|(id, _, _)| Id(id)))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

async fn upsert_planned_date_row(
    scope: &mut Scope<'_>,
    course_id: &str,
    unit_id: &str,
    user_id: &str,
    org: Param,
    planned_date: Option<String>,
    now: i64,
) -> Result<UnitProgress, StoreError> {
    let conflict_target = scope.tenant_conflict(&["unit_id", "user_id"]);
    let updated_expr = scope.greatest_of("unit_progress.updated_at", "excluded.updated_at");
    let mut sql = scope.sql(
        "INSERT INTO unit_progress \
         (unit_id, container_id, user_id, completed_at, planned_date, last_position, \
          updated_at, org_id) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(unit_id))
        .push_bind(", ", Id(course_id))
        .push_bind(", ", Id(user_id))
        .push_bind(", ", OptTime(None))
        .push_bind(", ", Param::OptText(planned_date))
        .push_bind(", ", Param::OptText(None))
        .push_bind(", ", Time(now))
        .push_bind(", ", org)
        .push(") ON CONFLICT ")
        .push(&conflict_target)
        .push(
            " DO UPDATE SET container_id = excluded.container_id, \
             planned_date = excluded.planned_date, \
             updated_at = ",
        )
        .push(&updated_expr)
        .push(" RETURNING unit_id, completed_at, planned_date, last_position, updated_at");
    scope.first(sql).await?.ok_or(StoreError::NoRows)
}

/// Inserts or updates personal `planned_date` rows in batches during personal
/// redistribution, leaving rows that were concurrently marked completed untouched
/// (`WHERE completed_at IS NULL`).
async fn upsert_personal_planned_dates_if_incomplete(
    scope: &mut Scope<'_>,
    course_id: &str,
    user_id: &str,
    org: Param,
    assignments: &[(String, DiaryDate)],
    now: i64,
) -> Result<(), StoreError> {
    if assignments.is_empty() {
        return Ok(());
    }
    let conflict_target = scope.tenant_conflict(&["unit_id", "user_id"]);
    let updated_expr = scope.greatest_of("unit_progress.updated_at", "excluded.updated_at");
    for batch in assignments.chunks(REDISTRIBUTE_BATCH_SIZE) {
        let mut sql = scope.sql(
            "INSERT INTO unit_progress \
             (unit_id, container_id, user_id, completed_at, planned_date, last_position, \
              updated_at, org_id) VALUES ",
        );
        sql.changing_no_access();
        for (idx, (unit_id, date)) in batch.iter().enumerate() {
            if idx > 0 {
                sql.push(", ");
            }
            sql.push("(")
                .bind(Id(unit_id))
                .push_bind(", ", Id(course_id))
                .push_bind(", ", Id(user_id))
                .push_bind(", ", OptTime(None))
                .push_bind(", ", date.to_string())
                .push_bind(", ", Param::OptText(None))
                .push_bind(", ", Time(now))
                .push_bind(", ", org.clone())
                .push(")");
        }
        sql.push(" ON CONFLICT ")
            .push(&conflict_target)
            .push(
                " DO UPDATE SET container_id = excluded.container_id, \
                 planned_date = excluded.planned_date, \
                 updated_at = ",
            )
            .push(&updated_expr)
            .push(
                " WHERE unit_progress.completed_at IS NULL \
                 AND unit_progress.org_id = excluded.org_id",
            );
        scope.execute(sql).await?;
    }
    Ok(())
}

async fn fetch_course_node_rows(
    scope: &mut Scope<'_>,
    course_id: &str,
) -> Result<Vec<NodeRow>, StoreError> {
    let mut sql = scope.sql(
        "SELECT id, parent_id, type, title, fields, created_at, updated_at FROM blocks \
         WHERE container_id = ",
    );
    sql.bind(Id(course_id))
        .push(" AND type IN (")
        .bind_list([BlockType::Unit.as_str(), BlockType::Chapter.as_str()])
        .push(")");
    scope.all(sql).await
}

/// Fetches live units and chapters of `course_id`, locking them in deterministic `id`
/// order (`FOR KEY SHARE` on PostgreSQL) so concurrent deletions/purges cannot race
/// against personal `unit_progress` writes.
async fn fetch_course_nodes_locked(
    scope: &mut Scope<'_>,
    course_id: &str,
) -> Result<Vec<UnitNode>, StoreError> {
    let mut sql = scope.sql(
        "SELECT id, parent_id, type, title, fields, created_at, updated_at FROM blocks \
         WHERE container_id = ",
    );
    sql.bind(Id(course_id))
        .push(" AND type IN (")
        .bind_list([BlockType::Unit.as_str(), BlockType::Chapter.as_str()])
        .push(") ORDER BY id");
    sql.push_lock(scope.row_lock(LockRank::Block, course_id, RowLock::KeyShare));
    let rows = scope.fetch_all(sql).await?;
    rows.iter()
        .map(|row| Ok(NodeRow::from_row(row)?.node))
        .collect()
}

async fn fetch_completed_unit_ids(
    scope: &mut Scope<'_>,
    course_id: &str,
    user_id: &str,
    org: Param,
) -> Result<HashSet<String>, StoreError> {
    let mut sql = scope.sql("SELECT unit_id FROM unit_progress WHERE container_id = ");
    sql.bind(Id(course_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_bind(" AND org_id = ", org)
        .push(" AND completed_at IS NOT NULL");
    scope.all(sql).await
}
