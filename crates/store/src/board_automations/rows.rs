//! The rows of the rules and of their runs, as the store writes and reads them.

use std::collections::BTreeSet;
use std::str::FromStr;

use fvoci_model::{
    AUTOMATION_RUNS_KEPT, Automation, AutomationEffect, AutomationPause, AutomationRun,
    AutomationRunOutcome, AutomationRunReason, AutomationSettings, ParseAutomationWordError,
    TimeZone,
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

/// The member of a closed set that the word `word` of `column` names.
fn word_of<T: FromStr<Err = ParseAutomationWordError>>(
    word: &str,
    column: &'static str,
) -> Result<T, StoreError> {
    word.parse()
        .map_err(|error: ParseAutomationWordError| StoreError::Corrupt {
            column,
            reason: error.to_string(),
        })
}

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

/// A rule as the admins read it, with whether its stored time zone is no longer known
/// to the server's time zone database (`unknown_time_zone`: shown as `auto` and paused
/// until an admin saves a known zone).
pub(super) struct StoredRule {
    pub(super) rule: Automation,
    pub(super) unknown_time_zone: bool,
}

/// Reads a rule as [`RULE_COLUMNS`] has it, tolerating a stored time zone the time zone
/// database no longer knows so admins can still list, disable, or repair it.
pub(super) fn stored_rule_of(row: &Row) -> Result<StoredRule, StoreError> {
    let (time_zone, unknown_time_zone) = match row.text(7)?.parse::<TimeZone>() {
        Ok(zone) => (zone, false),
        Err(_) => (TimeZone::default(), true),
    };
    let enabled = row.bool(3)?;
    let paused = row
        .opt_text(9)?
        .map(|word| word_of(&word, "board_automations.paused_reason"))
        .transpose()?
        .or_else(|| (enabled && unknown_time_zone).then_some(AutomationPause::StaleSettings));
    Ok(StoredRule {
        rule: Automation {
            id: row.id(0)?,
            board_id: row.id(1)?,
            settings: AutomationSettings {
                name: row.text(2)?,
                enabled,
                trigger: parsed(row, 4, "board_automations.trigger")?,
                conditions: parsed(row, 5, "board_automations.conditions")?,
                actions: parsed(row, 6, "board_automations.actions")?,
                time_zone,
            },
            owner_id: row.opt_id(8)?.unwrap_or_default(),
            paused,
            created_by: row.opt_id(10)?.unwrap_or_default(),
            created_at: row.time(11)?,
            updated_at: row.time(12)?,
        },
        unknown_time_zone,
    })
}

/// Reads a rule as [`RULE_COLUMNS`] has it, refusing a zone the time zone database no
/// longer knows: the rule pauses as one whose settings no longer fit.
pub(super) fn automation_of(row: &Row) -> Result<Automation, StoreError> {
    let stored = stored_rule_of(row)?;
    if stored.unknown_time_zone {
        return Err(StoreError::Corrupt {
            column: "board_automations.time_zone",
            reason: "no time zone the server knows".to_owned(),
        });
    }
    Ok(stored.rule)
}

/// Reads a run as [`RUN_COLUMNS`] has it.
pub(super) fn run_of(row: &Row) -> Result<AutomationRun, StoreError> {
    let outcome = row.text(3)?;
    Ok(AutomationRun {
        id: row.id(0)?,
        automation_id: row.id(1)?,
        card_id: row.id(2)?,
        outcome: word_of(&outcome, "board_automation_runs.outcome")?,
        reason: row
            .opt_text(4)?
            .map(|word| word_of(&word, "board_automation_runs.reason"))
            .transpose()?,
        effects: parsed(row, 5, "board_automation_runs.effects")?,
        created_at: row.time(6)?,
    })
}

/// The rule `automation_id` of the board `board_id`, if it has it, tolerating an
/// unrecognized stored time zone for admin reads and repairs.
pub(super) async fn find_stored_rule(
    scope: &mut Scope<'_>,
    board_id: &str,
    automation_id: &str,
) -> Result<Option<StoredRule>, StoreError> {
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
        .map(stored_rule_of)
        .transpose()
}

/// The rules of the board `board_id` that run, in their order: the one query of rules a
/// write of a card of the board asks, by the board's index.
pub(super) async fn rules_running(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<Vec<Row>, StoreError> {
    let sql = rules_running_sql(scope, board_id);
    scope.fetch_all(sql).await
}

/// The query of [`rules_running`].
pub(crate) fn rules_running_sql(scope: &Scope<'_>, board_id: &str) -> Sql {
    let mut sql = scope.sql(["SELECT ", RULE_COLUMNS, " FROM board_automations WHERE "]);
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

/// Writes the settings of a rule, making `owner` its owner and running it again if it
/// was paused.
pub(super) async fn write_rule(
    scope: &mut Scope<'_>,
    automation_id: &str,
    settings: &AutomationSettings,
    owner: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE board_automations SET name = ");
    sql.changing_no_access()
        .bind(settings.name.as_str())
        .push_bind(", enabled = ", settings.enabled)
        .push_bind(", trigger = ", Param::jsonb(&settings.trigger)?)
        .push_bind(", conditions = ", Param::jsonb(&settings.conditions)?)
        .push_bind(", actions = ", Param::jsonb(&settings.actions)?)
        .push_bind(", time_zone = ", settings.time_zone.as_str())
        .push_bind(", updated_at = ", Time(scope.now_millis()))
        .push_bind(", owner_id = ", OptId(owner))
        .push(", paused_reason = NULL")
        .push_bind(" WHERE id = ", Id(automation_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Turns a rule off without altering its owner, pause state, or stored settings (so an
/// unrecognized time zone stays flagged until an admin saves a valid one).
pub(super) async fn disable_rule(
    scope: &mut Scope<'_>,
    automation_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE board_automations SET enabled = false, updated_at = ");
    sql.changing_no_access()
        .bind(Time(scope.now_millis()))
        .push_bind(" WHERE id = ", Id(automation_id));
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
pub(super) struct RunLine {
    pub(super) id: String,
    pub(super) automation_id: String,
    pub(super) card_id: String,
    pub(super) outcome: AutomationRunOutcome,
    pub(super) reason: Option<AutomationRunReason>,
    pub(super) effects: Vec<AutomationEffect>,
}

/// How many runs one statement writes: seven values a line, well within what
/// PostgreSQL binds in one.
const RUNS_PER_STATEMENT: usize = 1000;

/// Writes the runs `lines` of a settling, [`RUNS_PER_STATEMENT`] in a statement, and
/// then takes away the runs of their rules past the [`AUTOMATION_RUNS_KEPT`] newest,
/// in one statement for all of them.
pub(super) async fn log_runs(scope: &mut Scope<'_>, lines: &[RunLine]) -> Result<(), StoreError> {
    if lines.is_empty() {
        return Ok(());
    }
    let now = scope.now_millis();
    for chunk in lines.chunks(RUNS_PER_STATEMENT) {
        let mut sql = scope.sql([
            "INSERT INTO board_automation_runs (",
            RUN_COLUMNS,
            ") VALUES ",
        ]);
        sql.changing_no_access();
        for (n, run) in chunk.iter().enumerate() {
            let reason = run.reason.map(|reason| reason.as_str().to_owned());
            sql.push(if n == 0 { "(" } else { ", (" })
                .bind(Id(&run.id))
                .push_bind(", ", Id(&run.automation_id))
                .push_bind(", ", Id(&run.card_id))
                .push_bind(", ", run.outcome.as_str())
                .push_bind(", ", Param::OptText(reason))
                .push_bind(", ", Param::jsonb(&run.effects)?)
                .push_bind(", ", Time(now))
                .push(")");
        }
        scope.execute(sql).await?;
    }
    let rules: BTreeSet<&str> = lines.iter().map(|run| run.automation_id.as_str()).collect();
    trim_runs(scope, &rules).await
}

/// Takes away the runs of each rule of `rules` past its [`AUTOMATION_RUNS_KEPT`]
/// newest, in one statement: the oldest run each keeps is found by the rule's index of
/// runs, newest first, and every run of the rule before it goes.
async fn trim_runs(scope: &mut Scope<'_>, rules: &BTreeSet<&str>) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "DELETE FROM board_automation_runs AS r USING (SELECT a.id, kept.created_at, \
         kept.id AS run_id FROM board_automations AS a CROSS JOIN LATERAL (SELECT \
         created_at, id FROM board_automation_runs WHERE automation_id = a.id \
         ORDER BY created_at DESC, id DESC OFFSET ",
    );
    sql.changing_no_access()
        .bind(AUTOMATION_RUNS_KEPT - 1)
        .push(" LIMIT 1) AS kept WHERE a.id IN (")
        .bind_list(rules.iter().map(|rule| Id(rule)))
        .push(
            ")) AS edge WHERE r.automation_id = edge.id \
             AND (r.created_at, r.id) < (edge.created_at, edge.run_id)",
        );
    scope.execute(sql).await?;
    Ok(())
}
