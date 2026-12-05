//! The rows of the rules and of their runs, as the store writes and reads them.

use fvoci_model::{
    AUTOMATION_RUNS_KEPT, Automation, AutomationEffect, AutomationPause, AutomationRun,
    AutomationRunOutcome, AutomationRunReason, AutomationSettings,
};
use serde::de::DeserializeOwned;

use crate::db::{Id, OptId, Param, Row, Scope, Sql, Time};
use crate::error::StoreError;

/// The columns of a rule as [`automation_of`] reads them.
pub(super) const RULE_COLUMNS: &str = "id, container_id, name, enabled, trigger, conditions, \
     actions, time_zone, owner_id, paused_reason, created_by, created_at, updated_at";

/// The columns of a run as [`run_of`] reads them.
pub(super) const RUN_COLUMNS: &str =
    "id, automation_id, card_id, outcome, reason, effects, created_at";

/// What a JSON column holds, read as `T`.
fn parsed<T: DeserializeOwned>(
    row: &Row,
    index: usize,
    column: &'static str,
) -> Result<T, StoreError> {
    serde_json::from_value(row.json(index, column)?).map_err(|error| StoreError::Corrupt {
        column,
        reason: error.to_string(),
    })
}

/// Reads a rule as [`RULE_COLUMNS`] has it.
pub(super) fn automation_of(row: &Row) -> Result<Automation, StoreError> {
    let paused = match row.opt_text(9)? {
        None => None,
        Some(word) => Some(
            AutomationPause::of_word(&word).ok_or_else(|| StoreError::Corrupt {
                column: "board_automations.paused_reason",
                reason: format!("`{word}` is no pause"),
            })?,
        ),
    };
    Ok(Automation {
        id: row.id(0)?,
        board_id: row.id(1)?,
        settings: AutomationSettings {
            name: row.text(2)?,
            enabled: row.bool(3)?,
            trigger: parsed(row, 4, "board_automations.trigger")?,
            conditions: parsed(row, 5, "board_automations.conditions")?,
            actions: parsed(row, 6, "board_automations.actions")?,
            time_zone: row.text(7)?,
        },
        owner_id: row.opt_id(8)?.unwrap_or_default(),
        paused,
        created_by: row.opt_id(10)?.unwrap_or_default(),
        created_at: row.time(11)?,
        updated_at: row.time(12)?,
    })
}

/// Reads a run as [`RUN_COLUMNS`] has it.
pub(super) fn run_of(row: &Row) -> Result<AutomationRun, StoreError> {
    let outcome = row.text(3)?;
    Ok(AutomationRun {
        id: row.id(0)?,
        automation_id: row.id(1)?,
        card_id: row.id(2)?,
        outcome: AutomationRunOutcome::of_word(&outcome).ok_or_else(|| StoreError::Corrupt {
            column: "board_automation_runs.outcome",
            reason: format!("`{outcome}` is no outcome"),
        })?,
        reason: row
            .opt_text(4)?
            .map(|word| {
                AutomationRunReason::of_word(&word).ok_or_else(|| StoreError::Corrupt {
                    column: "board_automation_runs.reason",
                    reason: format!("`{word}` is no reason"),
                })
            })
            .transpose()?,
        effects: parsed(row, 5, "board_automation_runs.effects")?,
        created_at: row.time(6)?,
    })
}

/// The rule `automation_id` of the board `board_id`, if it has it.
pub(super) async fn find_rule(
    scope: &mut Scope<'_>,
    board_id: &str,
    automation_id: &str,
) -> Result<Option<Automation>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        RULE_COLUMNS,
        " FROM board_automations WHERE id = ",
    ]);
    sql.bind(Id(automation_id))
        .push_bind(" AND container_id = ", Id(board_id));
    scope
        .fetch_optional(sql)
        .await?
        .as_ref()
        .map(automation_of)
        .transpose()
}

/// The rules of the board `board_id` that run, in their order: the one query of rules a
/// write of a card of the board asks, by the board's index.
pub(super) async fn rules_running(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<Vec<Row>, StoreError> {
    let sql = rules_running_sql(scope, "", board_id);
    scope.fetch_all(sql).await
}

/// The query of [`rules_running`], after `prefix` (`EXPLAIN ` for the test of its plan).
pub(crate) fn rules_running_sql(scope: &Scope<'_>, prefix: &'static str, board_id: &str) -> Sql {
    let mut sql = scope.sql([
        prefix,
        "SELECT ",
        RULE_COLUMNS,
        " FROM board_automations WHERE ",
    ]);
    sql.push_bind("container_id = ", Id(board_id))
        .push(" AND enabled AND paused_reason IS NULL ORDER BY created_at, id");
    sql
}

/// Stores a new rule of the board `board_id`, made by `owner_id` and run with their
/// rights.
pub(super) async fn insert_rule(
    scope: &mut Scope<'_>,
    board_id: &str,
    id: &str,
    settings: &AutomationSettings,
    owner_id: &str,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let mut sql = scope.sql(
        "INSERT INTO board_automations (id, container_id, name, enabled, trigger, conditions, \
         actions, time_zone, owner_id, created_by, created_at, updated_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(id))
        .push_bind(", ", Id(board_id))
        .push_bind(", ", settings.name.as_str())
        .push_bind(", ", settings.enabled)
        .push_bind(", ", Param::jsonb(&settings.trigger)?)
        .push_bind(", ", Param::jsonb(&settings.conditions)?)
        .push_bind(", ", Param::jsonb(&settings.actions)?)
        .push_bind(", ", settings.time_zone.as_str())
        .push_bind(", ", OptId(owner_id))
        .push_bind(", ", OptId(owner_id))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// Writes the settings of a rule; with `owner`, makes them its owner and runs it again
/// if it was paused.
pub(super) async fn write_rule(
    scope: &mut Scope<'_>,
    automation_id: &str,
    settings: &AutomationSettings,
    owner: Option<&str>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE board_automations SET name = ");
    sql.changing_no_access()
        .bind(settings.name.as_str())
        .push_bind(", enabled = ", settings.enabled)
        .push_bind(", trigger = ", Param::jsonb(&settings.trigger)?)
        .push_bind(", conditions = ", Param::jsonb(&settings.conditions)?)
        .push_bind(", actions = ", Param::jsonb(&settings.actions)?)
        .push_bind(", time_zone = ", settings.time_zone.as_str())
        .push_bind(", updated_at = ", Time(scope.now_millis()));
    if let Some(owner) = owner {
        sql.push_bind(", owner_id = ", OptId(owner))
            .push(", paused_reason = NULL");
    }
    sql.push_bind(" WHERE id = ", Id(automation_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Pauses a rule for `pause`: it runs again once an admin saves it or turns it on.
pub(super) async fn pause_rule(
    scope: &mut Scope<'_>,
    automation_id: &str,
    pause: AutomationPause,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE board_automations SET paused_reason = ");
    sql.changing_no_access()
        .bind(pause.as_str())
        .push_bind(" WHERE id = ", Id(automation_id));
    scope.execute(sql).await?;
    Ok(())
}

/// A run of a rule, as its log keeps it.
pub(super) struct RunLine<'a> {
    pub(super) automation_id: &'a str,
    pub(super) card_id: &'a str,
    pub(super) outcome: AutomationRunOutcome,
    pub(super) reason: Option<AutomationRunReason>,
    pub(super) effects: &'a [AutomationEffect],
}

/// Writes a run of a rule as `id`, and takes away the runs of the rule past the
/// [`AUTOMATION_RUNS_KEPT`] newest.
pub(super) async fn log_run(
    scope: &mut Scope<'_>,
    id: &str,
    run: &RunLine<'_>,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let mut sql = scope.sql([
        "INSERT INTO board_automation_runs (",
        RUN_COLUMNS,
        ") VALUES (",
    ]);
    sql.changing_no_access()
        .bind(Id(id))
        .push_bind(", ", Id(run.automation_id))
        .push_bind(", ", Id(run.card_id))
        .push_bind(", ", run.outcome.as_str())
        .push_bind(
            ", ",
            Param::OptText(run.reason.map(|reason| reason.as_str().to_owned())),
        )
        .push_bind(", ", Param::jsonb(&run.effects)?)
        .push_bind(", ", Time(now))
        .push(")");
    scope.execute(sql).await?;
    let mut sql =
        scope.sql("SELECT created_at, id FROM board_automation_runs WHERE automation_id = ");
    sql.bind(Id(run.automation_id))
        .push(" ORDER BY created_at DESC, id DESC LIMIT 1 OFFSET ")
        .bind(AUTOMATION_RUNS_KEPT);
    let Some(first_gone) = scope.fetch_optional(sql).await? else {
        return Ok(());
    };
    let (at, gone) = (first_gone.time(0)?, first_gone.id(1)?);
    let mut sql = scope.sql("DELETE FROM board_automation_runs WHERE automation_id = ");
    sql.changing_no_access()
        .bind(Id(run.automation_id))
        .push_bind(" AND (created_at < ", Time(at))
        .push_bind(" OR (created_at = ", Time(at))
        .push_bind(" AND id <= ", Id(&gone))
        .push("))");
    scope.execute(sql).await?;
    Ok(())
}
