//! What a write of cards leaves to the rules of their boards, and how the rules run on
//! it: once the write is stored, in its transaction, each event of the write in its
//! order and each rule of the board in its own.
//!
//! What fires a rule and whether its conditions hold is asked of the card as the write
//! left it; what it does is planned on the card as the rules before it left it. While
//! the rules write, the scope notes nothing, so what they write fires nothing: the
//! loop stops at one step. A non-matching write asks one query of rules, by the board's
//! index, and reads its board only where a rule runs at all.

use std::collections::{BTreeSet, HashMap};

use fvoci_model::{
    AUTOMATION_ACTIONS_PER_WRITE, Automation, AutomationEvent, AutomationPause,
    AutomationRunOutcome, AutomationRunReason, Block, BlockType, Container, ContainerKind,
    PlanRefusal, new_id, plan_automation,
};

use super::apply;
use super::due::{self, Due};
use super::owner::{AutomationGate, all_people_of, standing};
use super::rows::{self, RunLine};
use crate::blocks;
use crate::containers;
use crate::db::{Id, Scope};
use crate::error::StoreError;
use crate::notification_noting::Telling;

/// The rule whose writes a scope's are, while it writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActingRule {
    pub(crate) id: String,
    pub(crate) name: String,
}

/// What the writes of a scope left to the rules of their boards.
#[derive(Debug)]
pub(crate) struct Automating {
    gate: AutomationGate,
    events: Vec<Event>,
    /// Whether the cards written from here on came through an intake form.
    from_form: bool,
}

impl Automating {
    pub(crate) fn new(gate: AutomationGate) -> Self {
        Self {
            gate,
            events: Vec::new(),
            from_form: false,
        }
    }
}

/// What happened to a card.
#[derive(Debug)]
enum Happened {
    Written {
        before: Option<Box<Block>>,
        from_form: bool,
    },
    Commented,
    DueReached(Due),
}

#[derive(Debug)]
struct Event {
    board_id: String,
    card_id: String,
    /// The card as the write left it; `None` where it is read when the rules run.
    after: Option<Block>,
    happened: Happened,
}

/// Notes what a write of `after`, which was `before`, did to a card for the rules of its
/// board, if the scope automates and the write tells people: a card made or changed,
/// or a comment made on a card. A template is no card here.
pub(crate) fn note_written(
    scope: &mut Scope<'_>,
    kind: ContainerKind,
    before: Option<&Block>,
    after: &Block,
    telling: Telling,
) {
    if kind != ContainerKind::Board || !matches!(telling, Telling::Written | Telling::Typed { .. })
    {
        return;
    }
    let Some(automating) = scope.automating_mut() else {
        return;
    };
    match after.block_type {
        BlockType::Card if !after.is_template() => {
            let pending = automating.events.iter_mut().find(|event| {
                event.card_id == after.id && matches!(event.happened, Happened::Written { .. })
            });
            if let Some(event) = pending {
                event.after = Some(after.clone());
                return;
            }
            let before = before
                .filter(|before| !before.is_template())
                .map(|before| Box::new(before.clone()));
            let from_form = automating.from_form;
            automating.events.push(Event {
                board_id: after.container_id.clone(),
                card_id: after.id.clone(),
                after: Some(after.clone()),
                happened: Happened::Written { before, from_form },
            });
        }
        BlockType::Comment if before.is_none() && !after.parent_id.is_empty() => {
            automating.events.push(Event {
                board_id: after.container_id.clone(),
                card_id: after.parent_id.clone(),
                after: None,
                happened: Happened::Commented,
            });
        }
        _ => {}
    }
}

/// Notes that the cards the scope writes from here on come through an intake form.
pub(crate) fn mark_from_form(scope: &mut Scope<'_>) {
    if let Some(automating) = scope.automating_mut() {
        automating.from_form = true;
    }
}

/// Notes that the deadline `due` of the card `card_id` of the board `board_id` may have
/// been reached.
pub(super) fn note_due(scope: &mut Scope<'_>, board_id: &str, card_id: &str, due: Due) {
    if let Some(automating) = scope.automating_mut() {
        automating.events.push(Event {
            board_id: board_id.to_owned(),
            card_id: card_id.to_owned(),
            after: None,
            happened: Happened::DueReached(due),
        });
    }
}

/// What the rules a scope ran changed: the cards they wrote, and the comments they made.
#[derive(Debug, Default)]
pub(super) struct Settled {
    pub(super) changed: BTreeSet<String>,
    pub(super) made: Vec<String>,
}

/// Runs the rules on what the writes of the scope left them, and forgets it: the scope
/// automates its next writes again.
pub(super) async fn settle(scope: &mut Scope<'_>) -> Result<Settled, StoreError> {
    let Some(mut automating) = scope.take_automating() else {
        return Ok(Settled::default());
    };
    let events = std::mem::take(&mut automating.events);
    let result = if events.is_empty() {
        Ok(Settled::default())
    } else {
        let mut run = Run {
            gate: automating.gate,
            budget: AUTOMATION_ACTIONS_PER_WRITE,
            now: scope.now_millis(),
            boards: HashMap::new(),
            owners: HashMap::new(),
            settled: Settled::default(),
        };
        let mut result = Ok(());
        for event in events {
            // Boxed: the writes of the rules are a large future, which every write that
            // settles them would hold inline.
            result = Box::pin(run.event(scope, event)).await;
            if result.is_err() {
                break;
            }
        }
        result.map(|()| run.settled)
    };
    automating.from_form = false;
    scope.restore_automating(automating);
    result
}

/// Settles what the writes of the scope left the rules ([`settle`]) and answers with
/// what they changed: the blocks of `written` they changed are read again in place,
/// and the others they changed or made are returned, as they are stored.
///
/// # Errors
///
/// Returns the store's error.
pub(crate) async fn settle_written(
    scope: &mut Scope<'_>,
    written: &mut [Block],
) -> Result<Vec<Block>, StoreError> {
    let settled = settle(scope).await?;
    let ids: Vec<&String> = settled.changed.iter().chain(&settled.made).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = blocks::select_blocks(scope);
    sql.push(" WHERE id IN (")
        .bind_list(ids.iter().map(|id| Id(id)))
        .push(") ORDER BY created_at, id");
    let mut others = Vec::new();
    for block in blocks::fetch_blocks(scope, sql).await? {
        match written.iter_mut().find(|known| known.id == block.id) {
            Some(known) => *known = block,
            None => others.push(block),
        }
    }
    Ok(others)
}

/// Settles what a write left unsettled before its transaction commits: written all the
/// same, but answered by nobody, so its watchers hear of it when they read again. Every
/// write a person makes settles its rules itself and tells what they did; under test, a
/// write that leaves the rules something to change panics, so that a way of writing
/// that does not is found.
///
/// # Errors
///
/// Returns the store's error.
pub(crate) async fn settle_left(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let settled = settle(scope).await?;
    if !settled.changed.is_empty() || !settled.made.is_empty() {
        untold(&settled);
    }
    Ok(())
}

/// What the rules changed on a write that does not tell of it, under test: a way of
/// writing to settle the rules on.
#[cfg(feature = "test-util")]
fn untold(settled: &Settled) {
    panic!(
        "automations changed {:?} and made {:?} on a write that does not tell of it",
        settled.changed, settled.made
    );
}

/// What the rules changed on a write that does not tell of it: logged.
#[cfg(not(feature = "test-util"))]
fn untold(settled: &Settled) {
    tracing::warn!(
        changed = settled.changed.len(),
        made = settled.made.len(),
        "automations ran on a write that does not answer with what they changed"
    );
}

/// The rules of a board that run, and the board, read once a settling.
struct Board {
    board: Container,
    rules: Vec<Rule>,
}

struct Rule {
    id: String,
    /// The rule; `None` for one that cannot be read, which pauses.
    automation: Option<Automation>,
    /// Whether it paused in this settling.
    paused: bool,
}

/// One settling of what a write left the rules.
struct Run {
    gate: AutomationGate,
    /// How many actions the rules may still run.
    budget: usize,
    now: i64,
    /// The boards read, `None` for one that has no rule that runs.
    boards: HashMap<String, Option<Board>>,
    /// Whether an owner may run the rules of a board, by owner and board.
    owners: HashMap<(String, String), bool>,
    settled: Settled,
}

impl Run {
    async fn event(&mut self, scope: &mut Scope<'_>, event: Event) -> Result<(), StoreError> {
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
            None => match self.card(scope, &board.board, &event.card_id).await? {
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
        let definitions = board.board.card_properties.clone();
        for index in 0..board.rules.len() {
            let rule = &board.rules[index];
            let Some(automation) = rule.automation.clone().filter(|_| !rule.paused) else {
                if !rule.paused {
                    let id = rule.id.clone();
                    rows::pause_rule(scope, &id, AutomationPause::StaleSettings).await?;
                    board.rules[index].paused = true;
                }
                continue;
            };
            // A deadline is taken by the rule once it is reached, before its conditions
            // are asked: a card not as they ask is not asked of again.
            if let Happened::DueReached(due) = &event.happened
                && (!automation
                    .settings
                    .trigger
                    .fires_on(fired_by, &after, &definitions)
                    || !due::claim(scope, self.now, &automation, &after.id, due).await?)
            {
                continue;
            }
            if !automation.settings.fires(fired_by, &after, &definitions) {
                continue;
            }
            if self.fire(scope, &board.board, &automation, &after).await? {
                board.rules[index].paused = true;
            }
        }
        Ok(())
    }

    /// The card `card_id` of `board` as it is stored now, if it is a live card of it.
    async fn card(
        &self,
        scope: &mut Scope<'_>,
        board: &Container,
        card_id: &str,
    ) -> Result<Option<Block>, StoreError> {
        Ok(blocks::find_block(scope, card_id).await?.filter(|card| {
            card.block_type == BlockType::Card
                && card.container_id == board.id
                && !card.is_template()
        }))
    }

    /// Runs a rule that fired on `after`: what it does, or why it does nothing, with a
    /// line in its log. Whether it paused.
    async fn fire(
        &mut self,
        scope: &mut Scope<'_>,
        board: &Container,
        automation: &Automation,
        after: &Block,
    ) -> Result<bool, StoreError> {
        let mut line = RunLine {
            automation_id: &automation.id,
            card_id: &after.id,
            outcome: AutomationRunOutcome::Paused,
            reason: None,
            effects: &[],
        };
        if !self.owner_may(scope, &automation.owner_id, board).await? {
            rows::pause_rule(scope, &automation.id, AutomationPause::OwnerLostAccess).await?;
            line.reason = Some(AutomationRunReason::OwnerLostAccess);
            rows::log_run(scope, &new_id(), &line).await?;
            return Ok(true);
        }
        let card = if self.settled.changed.contains(&after.id) {
            self.card(scope, board, &after.id).await?
        } else {
            Some(after.clone())
        };
        let Some(card) = card else {
            return Ok(false);
        };
        let plan = match plan_automation(&automation.settings, &card, board, self.now) {
            Ok(plan) => plan,
            Err(refusal) => return self.refused(scope, automation, line, refusal).await,
        };
        let cost = automation.settings.actions.len();
        if cost > self.budget {
            line.outcome = AutomationRunOutcome::Skipped;
            line.reason = Some(AutomationRunReason::ActionCap);
            rows::log_run(scope, &new_id(), &line).await?;
            return Ok(false);
        }
        let given = automation.settings.users_given_cards();
        if !all_people_of(scope, &board.workspace_id, &given).await? {
            return self
                .refused(scope, automation, line, PlanRefusal::Stale)
                .await;
        }
        self.budget -= cost;
        let run_id = new_id();
        let acting = super::ActingRule {
            id: automation.id.clone(),
            name: automation.settings.name.clone(),
        };
        let made = apply::apply(scope, &acting, &card, &plan).await?;
        if !plan.values.is_empty() {
            self.settled.changed.insert(card.id.clone());
        }
        self.settled.made.extend(made);
        line.outcome = AutomationRunOutcome::Applied;
        line.effects = &plan.effects;
        rows::log_run(scope, &run_id, &line).await?;
        Ok(false)
    }

    /// Logs a rule that does nothing for `refusal`, pausing one that is stale. Whether it
    /// paused.
    async fn refused(
        &self,
        scope: &mut Scope<'_>,
        automation: &Automation,
        mut line: RunLine<'_>,
        refusal: PlanRefusal,
    ) -> Result<bool, StoreError> {
        let paused = refusal == PlanRefusal::Stale;
        if paused {
            rows::pause_rule(scope, &automation.id, AutomationPause::StaleSettings).await?;
            line.reason = Some(AutomationRunReason::StaleSettings);
        } else {
            line.outcome = AutomationRunOutcome::Skipped;
            line.reason = Some(AutomationRunReason::CompletesRepeating);
        }
        rows::log_run(scope, &new_id(), &line).await?;
        Ok(paused)
    }

    /// Whether `owner_id` may run the rules of `board` now, as the gate says: asked once
    /// a settling for each owner and board.
    async fn owner_may(
        &mut self,
        scope: &mut Scope<'_>,
        owner_id: &str,
        board: &Container,
    ) -> Result<bool, StoreError> {
        let key = (owner_id.to_owned(), board.id.clone());
        if let Some(may) = self.owners.get(&key) {
            return Ok(*may);
        }
        let may = match standing(scope, owner_id, board).await? {
            Some(standing) => (self.gate)(&standing),
            None => false,
        };
        self.owners.insert(key, may);
        Ok(may)
    }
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
        rules.push(Rule {
            id: row.id(0)?,
            automation: rows::automation_of(row).ok(),
            paused: false,
        });
    }
    Ok(Some(Board { board, rules }))
}
