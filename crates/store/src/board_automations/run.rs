//! One settling of what the writes of a scope left the rules: each event in its order,
//! each rule of the card's board in its own, as [`decide`] says.

use std::collections::HashMap;
use std::sync::Arc;

use fvoci_model::{
    AUTOMATION_ACTIONS_PER_CARD, Automation, AutomationEvent, AutomationPause,
    AutomationRunOutcome, AutomationRunReason, Block, BlockType, Container, JsonMap, new_id,
};

use super::decide::{Ask, Decision, Owners, decide};
use super::due;
use super::engine::{Event, Happened, Settled};
use super::owner::AutomationGate;
use super::rows::{self, RunLine};
use super::{ActingRule, apply};
use crate::blocks;
use crate::containers;
use crate::db::Scope;
use crate::error::StoreError;

/// The rules of a board that run, and the board, read once a settling.
struct Board {
    board: Container,
    rules: Vec<Rule>,
}

struct Rule {
    id: String,
    state: RuleState,
}

/// Where a rule of a settling stands.
enum RuleState {
    /// It runs.
    Runs(Arc<Automation>),
    /// Its row cannot be read, for the error (which names the column): it pauses where
    /// it is first asked of, as a rule whose settings no longer fit.
    Unreadable(StoreError),
    /// It paused in this settling.
    Paused,
}

/// One settling of what a write left the rules.
pub(super) struct Run {
    /// How many actions the rules may still run on each card they ran on; a card they
    /// have not run on has [`AUTOMATION_ACTIONS_PER_CARD`].
    budgets: HashMap<String, usize>,
    now: i64,
    /// The boards read, `None` for one that has no rule that runs.
    boards: HashMap<String, Option<Board>>,
    owners: Owners,
    /// The lines of the logs of the rules, written once every event is settled.
    lines: Vec<RunLine>,
    settled: Settled,
}

impl Run {
    pub(super) fn new(gate: AutomationGate, now: i64) -> Self {
        Self {
            budgets: HashMap::new(),
            now,
            boards: HashMap::new(),
            owners: Owners::new(Some(gate)),
            lines: Vec::new(),
            settled: Settled::default(),
        }
    }

    /// Writes the lines of the logs of the rules, and answers with what the rules
    /// changed.
    pub(super) async fn finish(self, scope: &mut Scope<'_>) -> Result<Settled, StoreError> {
        rows::log_runs(scope, &self.lines).await?;
        Ok(self.settled)
    }

    pub(super) async fn event(
        &mut self,
        scope: &mut Scope<'_>,
        event: Event,
    ) -> Result<(), StoreError> {
        if !self.boards.contains_key(&event.board_id) {
            let board = read_board(scope, &event.board_id).await?;
            self.boards.insert(event.board_id.clone(), board);
        }
        let Some(Some(mut board)) = self.boards.remove(&event.board_id) else {
            self.boards.insert(event.board_id.clone(), None);
            return Ok(());
        };
        let result = self.event_on(scope, &mut board, event).await;
        self.boards.insert(board.board.id.clone(), Some(board));
        result
    }

    async fn event_on(
        &mut self,
        scope: &mut Scope<'_>,
        board: &mut Board,
        event: Event,
    ) -> Result<(), StoreError> {
        let after = match event.after {
            Some(after) => after,
            None => match card(scope, &board.board, &event.card_id).await? {
                Some(card) => card,
                None => return Ok(()),
            },
        };
        let fired_by = match &event.happened {
            Happened::Written { before, from_form } => AutomationEvent::Written {
                before: before.as_deref(),
                from_form: *from_form,
            },
            Happened::Commented => AutomationEvent::Commented,
            Happened::DueReached(_) => AutomationEvent::DueReached,
        };
        // What the rules do is planned on the card as those before them left it: as it
        // is stored, where they changed it on an event before, and as the plans of the
        // rules before leave it, whose values are written together once every rule ran.
        let mut current = if self.settled.changed.contains(&after.id) {
            match card(scope, &board.board, &after.id).await? {
                Some(card) => card,
                None => return Ok(()),
            }
        } else {
            after.clone()
        };
        let mut values = Values::default();
        for index in 0..board.rules.len() {
            let rule = &board.rules[index];
            let automation = match &rule.state {
                RuleState::Runs(automation) => Arc::clone(automation),
                RuleState::Paused => continue,
                RuleState::Unreadable(error) => {
                    tracing::warn!(
                        %error,
                        rule_id = %rule.id,
                        "a rule of a board cannot be read; it pauses"
                    );
                    let id = rule.id.clone();
                    rows::pause_rule(scope, &id, AutomationPause::StaleSettings).await?;
                    board.rules[index].state = RuleState::Paused;
                    continue;
                }
            };
            // A deadline is taken by the rule once it is reached, before its conditions
            // are asked: a card not as they ask is not asked of again.
            if let Happened::DueReached(due) = &event.happened
                && (!automation.settings.trigger.fires_on(
                    fired_by,
                    &after,
                    &board.board.card_properties,
                ) || !due::claim(
                    scope,
                    self.now,
                    &automation.id,
                    &zone_of(&automation),
                    &after.id,
                    due,
                )
                .await?)
            {
                continue;
            }
            let decision = {
                let ask = Ask {
                    board: &board.board,
                    after: &after,
                    fired_by: Some(fired_by),
                    current: &current,
                    budget: self.budget(&after.id),
                    now: self.now,
                };
                decide(scope, &mut self.owners, &automation, &ask).await?
            };
            match self.act(scope, &automation, &current, decision).await? {
                Acted::Paused => board.rules[index].state = RuleState::Paused,
                Acted::Fired { card, set, rule } => {
                    values.set(set, &rule);
                    current = *card;
                }
                Acted::Nothing => {}
            }
        }
        if !values.values.is_empty() {
            apply::write_values(scope, &after.id, &values.values, values.rules).await?;
            self.settled.changed.insert(after.id.clone());
        }
        Ok(())
    }

    /// Does what `decision` says of `automation` on `card`, with a line in its log.
    async fn act(
        &mut self,
        scope: &mut Scope<'_>,
        automation: &Automation,
        card: &Block,
        decision: Decision,
    ) -> Result<Acted, StoreError> {
        let line = |outcome, reason, effects| RunLine {
            id: new_id(),
            automation_id: automation.id.clone(),
            card_id: card.id.clone(),
            outcome,
            reason,
            effects,
        };
        match decision {
            Decision::NotTriggered | Decision::Unmet => Ok(Acted::Nothing),
            Decision::Pauses(pause) => {
                rows::pause_rule(scope, &automation.id, pause).await?;
                let reason = AutomationRunReason::from(pause);
                let paused = line(AutomationRunOutcome::Paused, Some(reason), Vec::new());
                self.lines.push(paused);
                Ok(Acted::Paused)
            }
            Decision::Skips(reason) => {
                let reason = AutomationRunReason::from(reason);
                let skipped = line(AutomationRunOutcome::Skipped, Some(reason), Vec::new());
                self.lines.push(skipped);
                Ok(Acted::Nothing)
            }
            Decision::Fires { plan, card: left } => {
                let left_actions = self.budget(&card.id) - automation.settings.actions.len();
                self.budgets.insert(card.id.clone(), left_actions);
                // The line is the rule's at the time it ran, before what it writes.
                let applied = line(AutomationRunOutcome::Applied, None, plan.effects.clone());
                let rule = super::ActingRule {
                    id: automation.id.clone(),
                    name: automation.settings.name.clone(),
                };
                let made = apply::comment_and_tell(scope, &rule, card, &plan).await?;
                self.settled.made.extend(made);
                self.lines.push(applied);
                Ok(Acted::Fired {
                    card: left,
                    set: plan.values,
                    rule,
                })
            }
        }
    }

    /// How many actions the rules may still run on the card `card_id`.
    fn budget(&self, card_id: &str) -> usize {
        self.budgets
            .get(card_id)
            .copied()
            .unwrap_or(AUTOMATION_ACTIONS_PER_CARD)
    }
}

/// What a rule did on a card.
enum Acted {
    Nothing,
    /// It ran: the card as it leaves it, and the values it sets, which are written with
    /// those of the other rules that fire on the card.
    Fired {
        card: Box<Block>,
        set: JsonMap,
        rule: ActingRule,
    },
    Paused,
}

/// The values the rules that fired on a card set, to be written together, with the rule
/// that set each last.
#[derive(Default)]
struct Values {
    values: JsonMap,
    rules: Vec<(String, ActingRule)>,
}

impl Values {
    fn set(&mut self, set: JsonMap, rule: &ActingRule) {
        for (property_id, value) in set {
            match self.rules.iter_mut().find(|(set, _)| *set == property_id) {
                Some((_, last)) => last.clone_from(rule),
                None => self.rules.push((property_id.clone(), rule.clone())),
            }
            self.values.insert(property_id, value);
        }
    }
}

/// The zone of `automation`, in which its days begin.
fn zone_of(automation: &Automation) -> fvoci_model::TimeZone {
    automation.settings.time_zone.parse().unwrap_or_default()
}

/// The card `card_id` of `board` as it is stored now, if it is a live card of it.
async fn card(
    scope: &mut Scope<'_>,
    board: &Container,
    card_id: &str,
) -> Result<Option<Block>, StoreError> {
    Ok(blocks::find_block(scope, card_id).await?.filter(|card| {
        card.block_type == BlockType::Card && card.container_id == board.id && !card.is_template()
    }))
}

/// The rules of the board `board_id` that run, with the board, read where it has one.
async fn read_board(scope: &mut Scope<'_>, board_id: &str) -> Result<Option<Board>, StoreError> {
    let rows = rows::rules_running(scope, board_id).await?;
    if rows.is_empty() {
        return Ok(None);
    }
    // A template runs no rule, whatever came to be stored of it.
    let Some(board) = containers::find_container(scope, board_id)
        .await?
        .filter(|board| !board.is_template)
    else {
        return Ok(None);
    };
    let mut rules = Vec::with_capacity(rows.len());
    for row in &rows {
        let state = match rows::automation_of(row) {
            Ok(automation) => RuleState::Runs(Arc::new(automation)),
            Err(error) => RuleState::Unreadable(error),
        };
        rules.push(Rule {
            id: row.id(0)?,
            state,
        });
    }
    Ok(Some(Board { board, rules }))
}
