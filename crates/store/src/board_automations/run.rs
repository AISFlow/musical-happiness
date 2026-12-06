//! One settling of what the writes of a scope left the rules: each event in its order,
//! each rule of the card's board in its own, as [`decide`] says.

use std::collections::HashMap;
use std::sync::Arc;

use fvoci_model::{
    Automation, AutomationEvent, AutomationPause, AutomationRunOutcome, AutomationRunReason, Block,
    BlockType, Container, JsonMap, new_id,
};

use super::decide::{Ask, Decision, Standings, decide, told};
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
    /// have not run on has `action_cap`.
    budgets: HashMap<String, usize>,
    action_cap: usize,
    now: i64,
    /// The boards read, `None` for one that has no rule that runs.
    boards: HashMap<String, Option<Board>>,
    /// The card as the user's write left it, cached before any rule mutates it so
    /// multiple events on the same card in one transaction see the same `after`.
    initial_cards: HashMap<String, Option<Block>>,
    standings: Standings,
    /// The lines of the logs of the rules, written once every event is settled.
    lines: Vec<RunLine>,
    settled: Settled,
}

impl Run {
    pub(super) fn new(gate: AutomationGate, now: i64, action_cap: usize) -> Self {
        Self {
            budgets: HashMap::new(),
            action_cap,
            now,
            boards: HashMap::new(),
            initial_cards: HashMap::new(),
            standings: Standings::new(Some(gate)),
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

    async fn initial_card(
        &mut self,
        scope: &mut Scope<'_>,
        board: &Container,
        card_id: &str,
        after: Option<Block>,
    ) -> Result<Option<Block>, StoreError> {
        if let Some(cached) = self.initial_cards.get(card_id) {
            return Ok(cached.clone());
        }
        let fetched = match after {
            Some(after) if !after.is_template() => Some(after),
            Some(_) => None,
            None => card(scope, board, card_id).await?,
        };
        self.initial_cards
            .insert(card_id.to_owned(), fetched.clone());
        Ok(fetched)
    }

    async fn load_rule(
        scope: &mut Scope<'_>,
        rule: &mut Rule,
    ) -> Result<Option<Arc<Automation>>, StoreError> {
        match &rule.state {
            RuleState::Runs(automation) => Ok(Some(Arc::clone(automation))),
            RuleState::Paused => Ok(None),
            RuleState::Unreadable(error) => {
                tracing::warn!(
                    %error,
                    rule_id = %rule.id,
                    "a rule of a board cannot be read; it pauses"
                );
                rows::pause_rule(scope, &rule.id, AutomationPause::StaleSettings).await?;
                rule.state = RuleState::Paused;
                Ok(None)
            }
        }
    }

    async fn claim_due(
        &self,
        scope: &mut Scope<'_>,
        board: &Container,
        automation: &Automation,
        after: &Block,
        fired_by: AutomationEvent<'_>,
        due: &due::Due,
    ) -> Result<bool, StoreError> {
        if !automation
            .settings
            .trigger
            .fires_on(fired_by, after, &board.card_properties)
        {
            return Ok(false);
        }
        due::claim(
            scope,
            self.now,
            &automation.id,
            &automation.settings.time_zone,
            &after.id,
            due,
        )
        .await
    }

    async fn event_on(
        &mut self,
        scope: &mut Scope<'_>,
        board: &mut Board,
        event: Event,
    ) -> Result<(), StoreError> {
        let Some(after) = self
            .initial_card(scope, &board.board, &event.card_id, event.after)
            .await?
        else {
            return Ok(());
        };
        let fired_by = match &event.happened {
            Happened::Written { before, from_form } => AutomationEvent::Written {
                before: before.as_deref(),
                from_form: *from_form,
            },
            Happened::Commented => AutomationEvent::Commented,
            Happened::DueReached { .. } => AutomationEvent::DueReached,
        };
        // What the rules do is planned on the card as those before them left it: as it
        // is stored, where they changed it on an event before, and as the plans of the
        // rules before leave it, whose values are written together once every rule ran.
        let mut current = if self.settled.changed.contains(&after.id) {
            let Some(current) = card(scope, &board.board, &after.id).await? else {
                return Ok(());
            };
            current
        } else {
            after.clone()
        };
        let mut values = Values::default();
        let mut notifications = Notifications::default();
        for index in 0..board.rules.len() {
            if let Happened::DueReached {
                only_rule: Some(only),
                ..
            } = &event.happened
                && board.rules[index].id != *only
            {
                continue;
            }
            let Some(automation) = Self::load_rule(scope, &mut board.rules[index]).await? else {
                continue;
            };
            // A deadline is taken by the rule once it is reached, before its conditions
            // are asked: a card not as they ask is not asked of again.
            if let Happened::DueReached { due, .. } = &event.happened
                && !self
                    .claim_due(scope, &board.board, &automation, &after, fired_by, due)
                    .await?
            {
                continue;
            }
            let ask = Ask {
                board: &board.board,
                after: &after,
                fired_by: Some(fired_by),
                current: &current,
                budget: self.budget(&after.id),
                now: self.now,
            };
            let decision = decide(scope, &mut self.standings, &automation, &ask).await?;
            match self.act(scope, &automation, &current, decision).await? {
                Acted::Paused => board.rules[index].state = RuleState::Paused,
                Acted::Fired {
                    card,
                    set,
                    rule,
                    notify,
                } => {
                    values.set(set, &rule);
                    if let Some((line_idx, recipients)) = notify {
                        notifications.record(line_idx, &rule, recipients);
                    }
                    current = *card;
                }
                Acted::Nothing => {}
            }
        }
        if !values.values.is_empty() {
            apply::write_values(scope, &after.id, &values.values, values.rules).await?;
            self.settled.changed.insert(after.id.clone());
        }
        notifications.flush(scope, &after, &mut self.lines).await?;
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
                let spent = automation.settings.actions.len();
                let left_actions = self.budget(&card.id) - spent;
                self.budgets.insert(card.id.clone(), left_actions);
                self.settled.actions_spent += spent;
                let rule = super::ActingRule {
                    id: automation.id.clone(),
                    name: automation.settings.name.clone(),
                };
                let made = apply::write_comments(scope, &rule, card, &plan.comments).await?;
                self.settled.made.extend(made);
                let line_idx = self.lines.len();
                self.lines
                    .push(line(AutomationRunOutcome::Applied, None, plan.effects));
                let notify = (!plan.notify.is_empty()).then_some((line_idx, plan.notify));
                Ok(Acted::Fired {
                    card: left,
                    set: plan.values,
                    rule,
                    notify,
                })
            }
        }
    }

    /// How many actions the rules may still run on the card `card_id`.
    fn budget(&self, card_id: &str) -> usize {
        self.budgets
            .get(card_id)
            .copied()
            .unwrap_or(self.action_cap)
    }
}

/// What a rule did on a card.
enum Acted {
    Nothing,
    /// It ran: the card as it leaves it, the values it sets (written with those of the
    /// other rules that fire on the card), and any recipients to notify once every rule
    /// on the card has planned.
    Fired {
        card: Box<Block>,
        set: JsonMap,
        rule: ActingRule,
        notify: Option<(usize, Vec<String>)>,
    },
    Paused,
}

/// Notifications deferred until every rule for an event on one card has planned, so each
/// recipient's coalesced outbox row and the run log `Notified` effect are attributed to
/// the final rule whose `automation_name` remains on the row.
#[derive(Default)]
struct Notifications {
    by_rule: Vec<(usize, ActingRule)>,
    owner: HashMap<String, usize>,
}

impl Notifications {
    fn record(&mut self, line_idx: usize, rule: &ActingRule, recipients: Vec<String>) {
        let slot = self.by_rule.len();
        self.by_rule.push((line_idx, rule.clone()));
        for user in recipients {
            self.owner.insert(user, slot);
        }
    }

    async fn flush(
        self,
        scope: &mut Scope<'_>,
        card: &Block,
        lines: &mut [RunLine],
    ) -> Result<(), StoreError> {
        for (slot, (line_idx, rule)) in self.by_rule.into_iter().enumerate() {
            let mut users: Vec<String> = self
                .owner
                .iter()
                .filter(|&(_, winner)| *winner == slot)
                .map(|(user, _)| user.clone())
                .collect();
            users.sort();
            let notified = if users.is_empty() {
                Vec::new()
            } else {
                apply::notify(scope, &rule, card, &users).await?
            };
            let effects = std::mem::take(&mut lines[line_idx].effects);
            lines[line_idx].effects = told(effects, &notified);
        }
        Ok(())
    }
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
