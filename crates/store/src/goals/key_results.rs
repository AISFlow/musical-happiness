//! Adding, changing and removing the key results of a goal. A key result that reads a
//! board is let name only a board of the goal's workspace that the writer reads; the
//! value it reads live is synced into it as it is written.

use std::collections::HashMap;

use fvoci_model::goal::{
    Goal, KEY_RESULTS_PER_GOAL, KeyResult, KeyResultChange, KeyResultView, NewKeyResult,
};
use fvoci_model::{RefusalReason, Refusals, is_id, new_id};

use super::decode::KEY_RESULT_COLUMNS;
use super::rollup::Sources;
use super::views::key_result_view;
use super::write::hold_workspace;
use super::{GoalReader, find_goal};
use crate::Store;
use crate::db::{Id, OptId, OptTime, Scope, Time};
use crate::error::StoreError;

impl Store {
    /// Adds the key result `new` to the goal `goal_id` of `workspace_id`, last, as
    /// `writer` writes it: a board it reads is one of the workspace's that `writer`
    /// reads, and its live value is synced into it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such goal,
    /// [`StoreError::Refused`] if the goal has its key results' fill or the board is
    /// none `writer` reads, and [`StoreError::Database`] if a statement fails.
    pub async fn create_key_result(
        &self,
        workspace_id: &str,
        goal_id: &str,
        new: &NewKeyResult,
        writer: &GoalReader,
    ) -> Result<KeyResultView, StoreError> {
        if !is_id(workspace_id) || !is_id(goal_id) {
            return Err(StoreError::not_found("goal"));
        }
        self.transaction(async |scope| {
            hold_workspace(scope, workspace_id).await?;
            let goal = find_goal(scope, workspace_id, goal_id).await?;
            let mut sql = scope.sql(
                "SELECT count(*), COALESCE(max(sort_order), -1) FROM goal_key_results \
                 WHERE org_id = ",
            );
            sql.bind(scope.org()?)
                .push_bind(" AND goal_id = ", Id(goal_id));
            let (count, last): (i64, i64) = scope.first(sql).await?.unwrap_or((0, -1));
            let order = last.saturating_add(1);
            if usize::try_from(count).unwrap_or(usize::MAX) >= KEY_RESULTS_PER_GOAL {
                let mut refused = Refusals::new();
                refused.refuse_at(
                    "",
                    RefusalReason::Invalid,
                    format!("a goal has at most {KEY_RESULTS_PER_GOAL} key results"),
                );
                return Err(StoreError::Refused(refused));
            }
            check_board(new, writer)?;
            let now = scope.now_millis();
            let kr = KeyResult {
                id: new_id(),
                goal_id: goal_id.to_owned(),
                title: new.title.clone(),
                unit: new.unit.clone(),
                start_value: new.start_value,
                current_value: new.current_value,
                target_value: new.target_value,
                weight: new.weight,
                source: new.source,
                source_container_id: new.source_container_id.clone(),
                whole_workspace: new.whole_workspace,
                synced_at: None,
                sort_order: order,
                created_at: now,
                updated_at: now,
            };
            insert(scope, workspace_id, &kr).await?;
            synced_view(scope, workspace_id, &goal, kr, writer).await
        })
        .await
    }

    /// Changes the key result `key_result_id` of `workspace_id` as `change` says, as
    /// `writer` writes it: a board it comes to read is one `writer` reads.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such key result,
    /// [`StoreError::Refused`] for a target equal to the start, a board missing or
    /// none `writer` reads, and [`StoreError::Database`] if a statement fails.
    pub async fn update_key_result(
        &self,
        workspace_id: &str,
        goal_id: &str,
        key_result_id: &str,
        change: &KeyResultChange,
        writer: &GoalReader,
    ) -> Result<KeyResultView, StoreError> {
        if !is_id(workspace_id) || !is_id(goal_id) || !is_id(key_result_id) {
            return Err(StoreError::not_found("key result"));
        }
        self.transaction(async |scope| {
            hold_workspace(scope, workspace_id).await?;
            let current = find(scope, workspace_id, goal_id, key_result_id).await?;
            let next = change.apply(&current)?;
            if change.moves_source() {
                check_board(&next, writer)?;
            }
            let goal = find_goal(scope, workspace_id, &current.goal_id).await?;
            let kr = changed(current, next, change, scope.now_millis());
            save(scope, workspace_id, &kr).await?;
            synced_view(scope, workspace_id, &goal, kr, writer).await
        })
        .await
    }

    /// Removes the key result `key_result_id` of `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such key result, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn delete_key_result(
        &self,
        workspace_id: &str,
        goal_id: &str,
        key_result_id: &str,
    ) -> Result<(), StoreError> {
        if !is_id(workspace_id) || !is_id(goal_id) || !is_id(key_result_id) {
            return Err(StoreError::not_found("key result"));
        }
        self.transaction(async |scope| {
            hold_workspace(scope, workspace_id).await?;
            let mut sql = scope.sql("DELETE FROM goal_key_results WHERE org_id = ");
            sql.changing_no_access()
                .bind(scope.org()?)
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND goal_id = ", Id(goal_id))
                .push_bind(" AND id = ", Id(key_result_id));
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("key result"));
            }
            Ok(())
        })
        .await
    }
}

/// `current` as `next`, which `change` makes of it, at `now`.
fn changed(
    current: KeyResult,
    next: NewKeyResult,
    change: &KeyResultChange,
    now: i64,
) -> KeyResult {
    let reads_another = next.reads_another_source_than(&current);
    KeyResult {
        title: next.title,
        unit: next.unit,
        start_value: next.start_value,
        current_value: next.current_value,
        target_value: next.target_value,
        weight: next.weight,
        source: next.source,
        source_container_id: next.source_container_id,
        whole_workspace: next.whole_workspace,
        synced_at: if reads_another {
            None
        } else {
            current.synced_at
        },
        sort_order: change.sort_order.unwrap_or(current.sort_order),
        updated_at: now,
        ..current
    }
}

/// Changes a key result of the goal within a transaction that holds the workspace's row
/// ([`hold_workspace`]): for a check-in that sets one first. `change` moves no source.
pub(super) async fn change_held(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    (goal_id, key_result_id): (&str, &str),
    change: &KeyResultChange,
) -> Result<(), StoreError> {
    if !is_id(key_result_id) {
        return Err(StoreError::not_found("key result"));
    }
    let current = find(scope, workspace_id, goal_id, key_result_id).await?;
    let next = change.apply(&current)?;
    let kr = changed(current, next, change, scope.now_millis());
    save(scope, workspace_id, &kr).await
}

/// Refuses a board that `writer` does not read as a board of the workspace: one that is
/// not there, is another workspace's, is no board, or is hidden from them, alike.
fn check_board(kr: &NewKeyResult, writer: &GoalReader) -> Result<(), StoreError> {
    match kr.source_container_id.as_deref() {
        Some(board) if kr.source.needs_board() && !writer.reads_board(board) => {}
        Some(container) if !kr.source.needs_board() && !writer.reads(container) => {}
        _ => return Ok(()),
    }
    let mut refused = Refusals::new();
    refused.refuse(
        "sourceContainerId",
        RefusalReason::Invalid,
        "no board of the workspace that you can read",
    );
    Err(StoreError::Refused(refused))
}

/// Syncs the live value of `kr` as `reader` reads it into its row, and shows it.
pub(super) async fn synced_view(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    goal: &Goal,
    mut kr: KeyResult,
    reader: &GoalReader,
) -> Result<KeyResultView, StoreError> {
    let goals = HashMap::from([(goal.id.clone(), goal.clone())]);
    let krs = vec![kr.clone()];
    let sources = Sources::read(scope, workspace_id, &goals, &krs, reader).await?;
    if let Some(live) = sources.live_value(goal, &kr, reader) {
        kr.current_value = live;
        kr.synced_at = Some(scope.now_millis());
        sync(scope, workspace_id, &kr).await?;
    }
    Ok(key_result_view(goal, &kr, reader, &sources))
}

/// Writes the value of `kr` read live, and when.
pub(super) async fn sync(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    kr: &KeyResult,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE goal_key_results SET current_value = ");
    sql.changing_no_access()
        .bind(kr.current_value)
        .push_bind(", synced_at = ", OptTime(kr.synced_at))
        .push_bind(" WHERE org_id = ", scope.org()?)
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push_bind(" AND id = ", Id(&kr.id));
    scope.execute(sql).await?;
    Ok(())
}

/// The key result `id` of the goal `goal_id` of `workspace_id`.
async fn find(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    goal_id: &str,
    id: &str,
) -> Result<KeyResult, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        KEY_RESULT_COLUMNS,
        " FROM goal_key_results AS k WHERE k.org_id = ",
    ]);
    sql.bind(scope.org()?)
        .push_bind(" AND k.workspace_id = ", Id(workspace_id))
        .push_bind(" AND k.goal_id = ", Id(goal_id))
        .push_bind(" AND k.id = ", Id(id));
    scope
        .first(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("key result"))
}

async fn insert(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    kr: &KeyResult,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO goal_key_results (id, org_id, workspace_id, goal_id, title, unit, \
         start_value, current_value, target_value, weight, source_kind, source_container_id, \
         synced_at, sort_order, created_at, updated_at, source_whole_workspace) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(&kr.id))
        .push_bind(", ", scope.org()?)
        .push_bind(", ", Id(workspace_id))
        .push_bind(", ", Id(&kr.goal_id))
        .push_bind(", ", kr.title.as_str())
        .push_bind(", ", kr.unit.as_str())
        .push_bind(", ", kr.start_value)
        .push_bind(", ", kr.current_value)
        .push_bind(", ", kr.target_value)
        .push_bind(", ", kr.weight)
        .push_bind(", ", kr.source.as_str())
        .push_bind(", ", OptId(kr.source_container_id.as_deref().unwrap_or("")))
        .push_bind(", ", OptTime(kr.synced_at))
        .push_bind(", ", kr.sort_order)
        .push_bind(", ", Time(kr.created_at))
        .push_bind(", ", Time(kr.updated_at))
        .push_bind(", ", kr.whole_workspace)
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

async fn save(scope: &mut Scope<'_>, workspace_id: &str, kr: &KeyResult) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE goal_key_results SET title = ");
    sql.changing_no_access()
        .bind(kr.title.as_str())
        .push_bind(", unit = ", kr.unit.as_str())
        .push_bind(", start_value = ", kr.start_value)
        .push_bind(", current_value = ", kr.current_value)
        .push_bind(", target_value = ", kr.target_value)
        .push_bind(", weight = ", kr.weight)
        .push_bind(", source_kind = ", kr.source.as_str())
        .push_bind(
            ", source_container_id = ",
            OptId(kr.source_container_id.as_deref().unwrap_or("")),
        )
        .push_bind(", source_whole_workspace = ", kr.whole_workspace)
        .push_bind(", synced_at = ", OptTime(kr.synced_at))
        .push_bind(", sort_order = ", kr.sort_order)
        .push_bind(", updated_at = ", Time(kr.updated_at))
        .push_bind(" WHERE org_id = ", scope.org()?)
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push_bind(" AND id = ", Id(&kr.id));
    scope.execute(sql).await?;
    Ok(())
}
