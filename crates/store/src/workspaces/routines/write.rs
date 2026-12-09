//! Writes of routines and of a member's days of them.
//!
//! Locks are taken in [`LockRank`] order: the workspace's row, the member's, the user's.
//! A routine is made, changed or taken away under the workspace's row held `FOR NO KEY
//! UPDATE`, so two members never pass the workspace's cap together. A day is written
//! under the workspace held `FOR KEY SHARE`, the member's row and the user's: a member who
//! leaves, or an account erased, meanwhile takes their days with them after the write,
//! never before it. A routine taken away meanwhile answers the write 404 (its key is
//! gone); one archived meanwhile keeps the day, hidden with its others until it is back.

use fvoci_model::routine::{
    NewRoutine, ROUTINES_MAX_ACTIVE, ROUTINES_MAX_TOTAL, Routine, RoutineChange, RoutineDay,
    RoutineEditing, RoutineLogWrite, RoutineWrite,
};
use fvoci_model::{RefusalReason, Refusals, is_id, new_id};

use super::fetch_routine;
use crate::Store;
use crate::db::{Id, LockRank, Param, RowLock, Scope, Time};
use crate::error::StoreError;

impl Store {
    /// Makes a routine in `workspace_id` for `user_id`, last of the workspace's.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Refused`] when the workspace has [`ROUTINES_MAX_ACTIVE`]
    /// routines not archived or [`ROUTINES_MAX_TOTAL`] in all, and
    /// [`StoreError::NotFound`] when the workspace or the membership is gone.
    pub async fn create_routine(
        &self,
        workspace_id: &str,
        user_id: &str,
        new: &NewRoutine,
        now_ms: i64,
    ) -> Result<Routine, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) {
            return Err(StoreError::not_found("workspace"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            hold_live_member(
                scope,
                workspace_id,
                user_id,
                org.clone(),
                RowLock::NoKeyUpdate,
            )
            .await?;
            check_caps(scope, workspace_id, org.clone(), Cap::Made).await?;
            let id = new_id();
            let mut sql = scope.sql(
                "INSERT INTO routines (id, org_id, workspace_id, created_by, title, icon, color, \
                 kind, unit, target_value, target_days_per_week, sort_order, created_at, \
                 updated_at) SELECT ",
            );
            sql.changing_no_access()
                .bind(Id(&id))
                .push_bind(", ", org.clone())
                .push_bind(", ", Id(workspace_id))
                .push_bind(", ", Id(user_id))
                .push_bind(", ", new.title.as_str())
                .push_bind(", ", new.icon.as_str())
                .push_bind(", ", new.color.as_str())
                .push_bind(", ", new.kind.as_str())
                .push_bind(", ", new.unit.as_str())
                .push_bind(", ", new.target_value)
                .push_bind(", ", i64::from(new.target_days_per_week))
                .push(", LEAST(COALESCE(MAX(sort_order)::bigint + 1, 0), 2147483647)::integer")
                .push_bind(", ", Time(now_ms))
                .push_bind(", ", Time(now_ms))
                .push_bind(" FROM routines WHERE org_id = ", org.clone())
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            scope.execute(sql).await?;
            fetch_routine(scope, workspace_id, &id, org).await
        })
        .await
    }

    /// Changes a routine of `workspace_id`, as `user_id`; one brought back from the
    /// archive counts toward the cap again. Re-checks under the member's row lock that
    /// `user_id` is the routine's maker, a workspace admin, or the space's owner.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] when the workspace has no such routine and
    /// [`StoreError::Refused`] when bringing one back passes the cap.
    pub async fn patch_routine(
        &self,
        workspace_id: &str,
        user_id: &str,
        routine_id: &str,
        change: &RoutineChange,
        now_ms: i64,
    ) -> Result<RoutineWrite<Routine>, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) || !is_id(routine_id) {
            return Err(StoreError::not_found("routine"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let editing = hold_live_member(
                scope,
                workspace_id,
                user_id,
                org.clone(),
                RowLock::NoKeyUpdate,
            )
            .await?;
            let current = fetch_routine(scope, workspace_id, routine_id, org.clone()).await?;
            if !editing.allows(&current, user_id) {
                return Ok(RoutineWrite::Forbidden);
            }
            if change.archived == Some(false) && current.archived_at.is_some() {
                check_caps(scope, workspace_id, org.clone(), Cap::BroughtBack).await?;
            }
            let mut sql = scope.sql("UPDATE routines SET updated_at = ");
            sql.changing_no_access().bind(Time(now_ms));
            if let Some(title) = &change.title {
                sql.push_bind(", title = ", title.as_str());
            }
            if let Some(icon) = &change.icon {
                sql.push_bind(", icon = ", icon.as_str());
            }
            if let Some(color) = change.color {
                sql.push_bind(", color = ", color.as_str());
            }
            if let Some(unit) = &change.unit {
                sql.push_bind(", unit = ", unit.as_str());
            }
            if let Some(target) = change.target_value {
                sql.push_bind(", target_value = ", target);
            }
            if let Some(days) = change.target_days_per_week {
                sql.push_bind(", target_days_per_week = ", i64::from(days));
            }
            if let Some(order) = change.sort_order {
                sql.push_bind(", sort_order = ", i64::from(order));
            }
            match change.archived {
                Some(true) if current.archived_at.is_none() => {
                    sql.push_bind(", archived_at = ", Time(now_ms));
                }
                Some(false) => {
                    sql.push(", archived_at = NULL");
                }
                _ => {}
            }
            sql.push_bind(" WHERE org_id = ", org.clone())
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND id = ", Id(routine_id));
            scope.execute(sql).await?;
            fetch_routine(scope, workspace_id, routine_id, org)
                .await
                .map(RoutineWrite::Applied)
        })
        .await
    }

    /// Takes a routine of `workspace_id` away, every member's days of it with it, once
    /// the member's row lock confirms `user_id` may change it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] when the workspace has no such routine.
    pub async fn delete_routine(
        &self,
        workspace_id: &str,
        user_id: &str,
        routine_id: &str,
    ) -> Result<RoutineWrite<()>, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) || !is_id(routine_id) {
            return Err(StoreError::not_found("routine"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let editing = hold_live_member(
                scope,
                workspace_id,
                user_id,
                org.clone(),
                RowLock::NoKeyUpdate,
            )
            .await?;
            let current = fetch_routine(scope, workspace_id, routine_id, org.clone()).await?;
            if !editing.allows(&current, user_id) {
                return Ok(RoutineWrite::Forbidden);
            }
            let mut sql = scope.sql("DELETE FROM routines WHERE org_id = ");
            sql.changing_no_access()
                .bind(org)
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND id = ", Id(routine_id));
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("routine"));
            }
            Ok(RoutineWrite::Applied(()))
        })
        .await
    }

    /// Writes `user_id`'s day `date` of a routine of `workspace_id` that is not archived:
    /// `write`, or none to take the day away. Answers the day as it is now.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] when the workspace has no such routine, or it is
    /// archived, and when the membership is gone.
    pub async fn put_routine_day(
        &self,
        workspace_id: &str,
        user_id: &str,
        routine_id: &str,
        date: &str,
        write: Option<&RoutineLogWrite>,
        now_ms: i64,
    ) -> Result<Option<RoutineDay>, StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) || !is_id(routine_id) {
            return Err(StoreError::not_found("routine"));
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            hold_live_member(scope, workspace_id, user_id, org.clone(), RowLock::KeyShare).await?;
            let routine = fetch_routine(scope, workspace_id, routine_id, org.clone()).await?;
            if routine.archived_at.is_some() {
                return Err(StoreError::not_found("routine"));
            }
            let Some(write) = write else {
                let mut sql = scope.sql("DELETE FROM routine_logs WHERE org_id = ");
                sql.changing_no_access()
                    .bind(org)
                    .push_bind(" AND routine_id = ", Id(routine_id))
                    .push_bind(" AND user_id = ", Id(user_id))
                    .push_bind(" AND log_date = ", date);
                scope.execute(sql).await?;
                return Ok(None);
            };
            let mut sql = scope.sql(
                "INSERT INTO routine_logs (org_id, routine_id, workspace_id, user_id, log_date, \
                 value, note, updated_at) VALUES (",
            );
            sql.changing_no_access()
                .bind(org)
                .push_bind(", ", Id(routine_id))
                .push_bind(", ", Id(workspace_id))
                .push_bind(", ", Id(user_id))
                .push_bind(", ", date)
                .push_bind(", ", write.value)
                .push_bind(", ", write.note.as_deref().unwrap_or(""))
                .push_bind(", ", Time(now_ms))
                .push(
                    ") ON CONFLICT (org_id, routine_id, user_id, log_date) DO UPDATE SET \
                     value = EXCLUDED.value, ",
                );
            if write.note.is_some() {
                sql.push("note = EXCLUDED.note, ");
            }
            sql.push(
                "updated_at = EXCLUDED.updated_at \
                 RETURNING routine_id, user_id, log_date, value, note",
            );
            // A routine taken away meanwhile fails the key its day refers to.
            scope
                .first(sql)
                .await
                .map_err(|error| error.missing_reference("routine"))
        })
        .await
    }
}

/// Holds the workspace's row in `workspace_lock`, the member's and the user's, for
/// `user_id` who is a member of `workspace_id` and no guest, or the owner of the space,
/// and returns which routines the locked membership allows them to change.
async fn hold_live_member(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    org: Param,
    workspace_lock: RowLock,
) -> Result<RoutineEditing, StoreError> {
    let lock = scope.row_lock(LockRank::Workspace, workspace_id, workspace_lock.of("w"));
    let mut workspace_sql = scope.sql("SELECT o.kind = 'personal' AND o.owner_id = ");
    workspace_sql
        .bind(Id(user_id))
        .push(" FROM workspaces AS w JOIN organizations AS o ON o.id = w.org_id WHERE w.id = ")
        .bind(Id(workspace_id))
        .push_bind(" AND w.org_id = ", org.clone())
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
        .push_lock(lock);
    let Some(own_space) = scope.first::<bool>(workspace_sql).await? else {
        return Err(StoreError::not_found("workspace"));
    };
    let member_key = format!("{workspace_id}:{user_id}");
    let member_lock = scope.row_lock(LockRank::WorkspaceMembers, &member_key, RowLock::KeyShare);
    let mut member_sql = scope.sql("SELECT role FROM workspace_members WHERE workspace_id = ");
    member_sql
        .bind(Id(workspace_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_bind(" AND org_id = ", org)
        .push_lock(member_lock);
    let role = scope.first::<String>(member_sql).await?;
    let works_here = role.as_deref().is_some_and(|role| role != "guest");
    if !works_here && !own_space {
        return Err(StoreError::not_found("workspace member"));
    }
    let editing = if own_space || role.as_deref() == Some("admin") {
        RoutineEditing::Any
    } else {
        RoutineEditing::Own
    };
    let user_lock = scope.row_lock(LockRank::Users, user_id, RowLock::NoKeyUpdate);
    let mut user_sql = scope.sql("SELECT id FROM users WHERE id = ");
    user_sql
        .bind(Id(user_id))
        .push(" AND deleted_at IS NULL AND erased_at IS NULL")
        .push_lock(user_lock);
    if scope.fetch_optional(user_sql).await?.is_none() {
        return Err(StoreError::not_found("user"));
    }
    Ok(editing)
}

/// What one more routine not archived is: one made, counted against both caps, or one
/// brought back from the archive, already counted in all.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cap {
    Made,
    BroughtBack,
}

/// Refuses one more routine in `workspace_id` past its caps: of those not archived, and
/// (for a routine made, not one brought back) of all.
async fn check_caps(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    org: Param,
    one_more: Cap,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "SELECT COUNT(*) FILTER (WHERE archived_at IS NULL)::BIGINT, COUNT(*)::BIGINT \
         FROM routines WHERE org_id = ",
    );
    sql.bind(org)
        .push_bind(" AND workspace_id = ", Id(workspace_id));
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("routine counts"))?;
    let active = u64::try_from(row.int(0)?).unwrap_or(u64::MAX);
    let total = u64::try_from(row.int(1)?).unwrap_or(u64::MAX);
    let mut refused = Refusals::new();
    if active >= ROUTINES_MAX_ACTIVE {
        refused.refuse(
            "routines",
            RefusalReason::TooLong,
            format!("a workspace has at most {ROUTINES_MAX_ACTIVE} routines that are not archived"),
        );
    } else if one_more == Cap::Made && total >= ROUTINES_MAX_TOTAL {
        refused.refuse(
            "routines",
            RefusalReason::TooLong,
            format!(
                "a workspace has at most {ROUTINES_MAX_TOTAL} routines, archived ones included"
            ),
        );
    }
    refused.into_result().map_err(StoreError::Refused)
}

/// Deletes the days `user_id` logged of the handle's organization's routines: of
/// `workspace_id` alone, or of every workspace of it.
pub(crate) async fn forget_routine_logs(
    scope: &mut Scope<'_>,
    user_id: &str,
    workspace_id: Option<&str>,
) -> Result<(), StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql("DELETE FROM routine_logs WHERE user_id = ");
    sql.changing_no_access()
        .bind(Id(user_id))
        .push_bind(" AND org_id = ", org);
    if let Some(workspace_id) = workspace_id {
        sql.push_bind(" AND workspace_id = ", Id(workspace_id));
    }
    scope.execute(sql).await?;
    Ok(())
}
