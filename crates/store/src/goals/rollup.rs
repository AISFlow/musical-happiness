//! The live values of key results: the cards of a board, and the hours of the goal
//! owner's time entries, read only where the reader of the goals may read them.

use std::collections::HashMap;

use fvoci_model::TEMPLATE_FIELD;
use fvoci_model::goal::{Goal, KeyResult, KeyResultSource, utc_day_start};

use super::GoalReader;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

/// The hundredths an hour is rounded to.
const HOUR_HUNDREDTHS: f64 = 100.0;
/// Milliseconds in a day.
const DAY_MILLIS: i64 = 86_400_000;

/// The hours of one key result's span: from its goal's first day (UTC) to the end of its
/// due day, on one container or the whole workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct HoursSpan {
    from: Option<i64>,
    until: Option<i64>,
    container: Option<String>,
}

/// What the live values of a set of key results are read from, read once.
#[derive(Debug, Default)]
pub(super) struct Sources {
    /// The cards of each readable board named, its templates left out: done, and all.
    boards: HashMap<String, (i64, i64)>,
    /// The hours of each span asked for.
    hours: HashMap<HoursSpan, f64>,
}

impl Sources {
    /// Reads what the key results `krs` of `goals` need, as `reader` may read it.
    pub(super) async fn read(
        scope: &mut Scope<'_>,
        workspace_id: &str,
        goals: &HashMap<String, Goal>,
        krs: &[KeyResult],
        reader: &GoalReader,
    ) -> Result<Self, StoreError> {
        let mut sources = Self::default();
        let mut boards: Vec<&str> = krs
            .iter()
            .filter(|kr| kr.source.needs_board())
            .filter_map(|kr| kr.source_container_id.as_deref())
            .filter(|board| reader.reads_board(board))
            .collect();
        boards.sort_unstable();
        boards.dedup();
        if !boards.is_empty() {
            sources.boards = count_cards(scope, &boards).await?;
        }
        for kr in krs {
            let Some(span) = goals
                .get(&kr.goal_id)
                .and_then(|goal| hours_span(goal, kr, reader))
            else {
                continue;
            };
            if sources.hours.contains_key(&span) {
                continue;
            }
            let hours = owner_hours(scope, workspace_id, reader, &span).await?;
            sources.hours.insert(span, hours);
        }
        Ok(sources)
    }

    /// The value of `kr` of `goal` live, if `reader` may read its source.
    pub(super) fn live_value(
        &self,
        goal: &Goal,
        kr: &KeyResult,
        reader: &GoalReader,
    ) -> Option<f64> {
        match kr.source {
            KeyResultSource::Manual => None,
            KeyResultSource::BoardCardsDone | KeyResultSource::BoardCardsPercent => {
                let board = kr.source_container_id.as_deref()?;
                let &(done, all) = self.boards.get(board)?;
                Some(if kr.source == KeyResultSource::BoardCardsDone {
                    count_as_value(done)
                } else if all == 0 {
                    0.0
                } else {
                    count_as_value(done) / count_as_value(all) * 100.0
                })
            }
            KeyResultSource::TimeHours => {
                let span = hours_span(goal, kr, reader)?;
                self.hours.get(&span).copied()
            }
        }
    }
}

/// A count of cards as a value: a board's cards are far fewer than `u32` counts.
fn count_as_value(count: i64) -> f64 {
    u32::try_from(count).map_or(f64::from(u32::MAX), f64::from)
}

/// The span of `kr`'s hours, if it reads hours and `reader` is the goal's owner, who
/// alone reads their own time, and reads the container it is on. A key result whose board
/// went (to the trash, or for good) reads no hours: its scope was that board, never the
/// whole workspace, and it keeps the value last read.
fn hours_span(goal: &Goal, kr: &KeyResult, reader: &GoalReader) -> Option<HoursSpan> {
    if kr.source != KeyResultSource::TimeHours || goal.owner_user_id != reader.user_id {
        return None;
    }
    match kr.source_container_id.as_deref() {
        Some(container) if !reader.reads(container) => return None,
        None if !kr.whole_workspace => return None,
        _ => {}
    }
    Some(HoursSpan {
        from: goal.start_date.as_deref().and_then(utc_day_start),
        until: goal
            .due_date
            .as_deref()
            .and_then(utc_day_start)
            .map(|start| start.saturating_add(DAY_MILLIS)),
        container: kr.source_container_id.clone(),
    })
}

/// The cards of each of `boards`, done and all, without its card templates: a template
/// is never done, so counting it would keep a board's share below 100%.
async fn count_cards(
    scope: &mut Scope<'_>,
    boards: &[&str],
) -> Result<HashMap<String, (i64, i64)>, StoreError> {
    let mut sql = scope.sql(
        "SELECT b.container_id, count(*) FILTER (WHERE b.is_done), count(*) \
         FROM blocks AS b WHERE b.org_id = ",
    );
    sql.bind(scope.org()?)
        .push(" AND b.type = 'card' AND ")
        .push(&scope.json_is_not_true("b.fields", TEMPLATE_FIELD))
        .push(" AND b.container_id IN (")
        .bind_list(boards.iter().map(|board| Id(board)))
        .push(") GROUP BY b.container_id");
    let counted: Vec<(String, i64, i64)> = scope.all(sql).await?;
    // A board without cards has no row: it counts none.
    let mut cards: HashMap<String, (i64, i64)> = boards
        .iter()
        .map(|board| ((*board).to_owned(), (0, 0)))
        .collect();
    cards.extend(
        counted
            .into_iter()
            .map(|(board, done, all)| (board, (done, all))),
    );
    Ok(cards)
}

/// The hours of the reader's finished time entries in the workspace over `span`: on its
/// container, or on no container and on those the reader reads.
async fn owner_hours(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    reader: &GoalReader,
    span: &HoursSpan,
) -> Result<f64, StoreError> {
    let mut sql = scope.sql(
        "SELECT CAST(t.container_id AS TEXT), \
         COALESCE(sum(EXTRACT(EPOCH FROM (t.ended_at - t.started_at))), 0)::float8 \
         FROM time_entries AS t WHERE t.org_id = ",
    );
    sql.bind(scope.org()?)
        .push_bind(" AND t.user_id = ", Id(&reader.user_id))
        .push_bind(" AND t.workspace_id = ", Id(workspace_id))
        .push(" AND t.ended_at IS NOT NULL");
    if let Some(from) = span.from {
        sql.push_bind(" AND t.started_at >= ", Time(from));
    }
    if let Some(until) = span.until {
        sql.push_bind(" AND t.started_at < ", Time(until));
    }
    if let Some(container) = span.container.as_deref() {
        sql.push_bind(" AND t.container_id = ", Id(container));
    }
    sql.push(" GROUP BY t.container_id");
    let grouped: Vec<(String, f64)> = scope.all(sql).await?;
    let seconds: f64 = grouped
        .into_iter()
        .filter(|(container, _)| container.is_empty() || reader.reads(container))
        .map(|(_, seconds)| seconds)
        .sum();
    Ok((seconds / 3_600.0 * HOUR_HUNDREDTHS).round() / HOUR_HUNDREDTHS)
}
