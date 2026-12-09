//! Goals as one reader is shown them: key results with live values where the reader
//! reads their source, the weighted progress, the latest check-in.

use std::collections::HashMap;

use fvoci_model::goal::{
    Goal, GoalCheckin, GoalView, KeyResult, KeyResultView, goal_percent, key_result_percent,
};

use super::GoalReader;
use super::decode::{CHECKIN_COLUMNS, KEY_RESULT_COLUMNS};
use super::rollup::Sources;
use crate::db::{Id, Scope};
use crate::error::StoreError;

/// The views of `goals`, in their order, for `reader` at `now`.
pub(super) async fn view_goals(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    goals: Vec<Goal>,
    reader: &GoalReader,
    now: i64,
) -> Result<Vec<GoalView>, StoreError> {
    if goals.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&str> = goals.iter().map(|goal| goal.id.as_str()).collect();
    let krs = key_results_of(scope, &ids).await?;
    let mut latest = latest_checkins(scope, &ids).await?;
    let by_id: HashMap<String, Goal> = goals
        .iter()
        .map(|goal| (goal.id.clone(), goal.clone()))
        .collect();
    let sources = Sources::read(scope, workspace_id, &by_id, &krs, reader).await?;
    let mut krs_of: HashMap<String, Vec<KeyResultView>> = HashMap::new();
    for kr in &krs {
        if let Some(goal) = by_id.get(&kr.goal_id) {
            krs_of
                .entry(kr.goal_id.clone())
                .or_default()
                .push(key_result_view(goal, kr, reader, &sources));
        }
    }
    Ok(goals
        .into_iter()
        .map(|goal| {
            let key_results = krs_of.remove(&goal.id).unwrap_or_default();
            let latest_checkin = latest.remove(&goal.id);
            assemble(goal, key_results, latest_checkin, now)
        })
        .collect())
}

/// A goal's view from its parts.
pub(super) fn assemble(
    goal: Goal,
    key_results: Vec<KeyResultView>,
    latest_checkin: Option<GoalCheckin>,
    now: i64,
) -> GoalView {
    let fallback = latest_checkin
        .as_ref()
        .map_or(0, |checkin| checkin.progress_percent);
    GoalView {
        progress_percent: goal_percent(&key_results, fallback),
        needs_checkin: goal.needs_checkin(latest_checkin.as_ref().map(|c| c.created_at), now),
        goal,
        key_results,
        latest_checkin,
    }
}

/// `kr` of `goal` as `reader` is shown it.
pub(super) fn key_result_view(
    goal: &Goal,
    kr: &KeyResult,
    reader: &GoalReader,
    sources: &Sources,
) -> KeyResultView {
    let live = sources.live_value(goal, kr, reader);
    let current_value = live.unwrap_or(kr.current_value);
    let shown_container = kr
        .source_container_id
        .as_deref()
        .filter(|container| reader.reads(container));
    KeyResultView {
        id: kr.id.clone(),
        goal_id: kr.goal_id.clone(),
        title: kr.title.clone(),
        unit: kr.unit.clone(),
        start_value: kr.start_value,
        current_value,
        target_value: kr.target_value,
        weight: kr.weight,
        source_kind: kr.source,
        source_container_id: shown_container.map(str::to_owned),
        source_title: shown_container
            .and_then(|container| reader.title_of(container))
            .map(str::to_owned),
        source_readable: !kr.source.is_live() || live.is_some(),
        live: live.is_some(),
        synced_at: kr.synced_at,
        progress_percent: key_result_percent(kr.start_value, current_value, kr.target_value),
        sort_order: kr.sort_order,
        created_at: kr.created_at,
        updated_at: kr.updated_at,
    }
}

/// The key results of the goals `ids`, each goal's in their order.
pub(super) async fn key_results_of(
    scope: &mut Scope<'_>,
    ids: &[&str],
) -> Result<Vec<KeyResult>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        KEY_RESULT_COLUMNS,
        " FROM goal_key_results AS k WHERE k.org_id = ",
    ]);
    sql.bind(scope.org()?)
        .push(" AND k.goal_id IN (")
        .bind_list(ids.iter().map(|id| Id(id)))
        .push(") ORDER BY k.goal_id, k.sort_order, k.created_at, k.id");
    scope.all(sql).await
}

/// The latest check-in of each of the goals `ids` that has one.
async fn latest_checkins(
    scope: &mut Scope<'_>,
    ids: &[&str],
) -> Result<HashMap<String, GoalCheckin>, StoreError> {
    let mut sql = scope.sql([
        "SELECT DISTINCT ON (c.goal_id) ",
        CHECKIN_COLUMNS,
        " FROM goal_checkins AS c WHERE c.org_id = ",
    ]);
    sql.bind(scope.org()?)
        .push(" AND c.goal_id IN (")
        .bind_list(ids.iter().map(|id| Id(id)))
        .push(") ORDER BY c.goal_id, c.created_at DESC, c.id DESC");
    let checkins: Vec<GoalCheckin> = scope.all(sql).await?;
    Ok(checkins
        .into_iter()
        .map(|checkin| (checkin.goal_id.clone(), checkin))
        .collect())
}
