//! What a rule does on a card when something happens to it: the one ladder the writes
//! of cards and the dry run both climb, so that a dry run says what a write would do.
//!
//! In order: what fires it, its conditions (both asked of the card as the write left
//! it), whether its owner may still run it, its plan (made on the card as the rules
//! before it left it), the actions the card has left, and whether whom it gives the
//! card to are still people of the workspace. Whom it tells are those of the people it
//! names who read the board (the server's gate says), as a notice reaches only them.

use std::collections::HashMap;

use fvoci_model::{
    Automation, AutomationEffect, AutomationEvent, AutomationPause, AutomationPlan,
    AutomationRunReason, Block, Container, PlanRefusal, plan_automation,
};

use super::apply;
use super::owner::{AutomationGate, all_people_of, muting, standing};
use crate::blocks;
use crate::card_values;
use crate::db::Scope;
use crate::error::StoreError;

/// What a rule does on a card.
#[derive(Debug)]
pub(super) enum Decision {
    /// What fires it did not happen.
    NotTriggered,
    /// A condition of it does not hold.
    Unmet,
    /// It runs, and writes what the plan says, which leaves the card as `card` is.
    Fires {
        plan: AutomationPlan,
        card: Box<Block>,
    },
    /// It does nothing this once, for the reason.
    Skips(Skip),
    /// It stops running until an admin saves it or turns it on again, for the reason.
    Pauses(AutomationPause),
}

/// Why a rule does nothing this once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Skip {
    /// The actions the card has left are too few.
    ActionCap,
    /// It would complete a card that repeats.
    CompletesRepeating,
    /// The card would not take what it writes.
    CardRefused,
}

impl From<Skip> for AutomationRunReason {
    fn from(skip: Skip) -> Self {
        match skip {
            Skip::ActionCap => Self::ActionCap,
            Skip::CompletesRepeating => Self::CompletesRepeating,
            Skip::CardRefused => Self::CardRefused,
        }
    }
}

/// What a rule is asked of.
pub(super) struct Ask<'a> {
    /// The card's board, as it is stored.
    pub(super) board: &'a Container,
    /// The card as the write left it: what fires the rule, and its conditions, are
    /// asked of it.
    pub(super) after: &'a Block,
    /// What happened to the card; `None` to ask a rule as if what fires it happened.
    pub(super) fired_by: Option<AutomationEvent<'a>>,
    /// The card as the rules before this one left it: what the rule does is planned on
    /// it.
    pub(super) current: &'a Block,
    /// How many actions the rules may still run on the card.
    pub(super) budget: usize,
    /// The time of the write, in milliseconds since the Unix epoch.
    pub(super) now: i64,
}

/// What the server's gate says of people where rules run: whether the owner of a rule
/// may run it, and whether one it tells reads the board; asked once for each person,
/// board and question.
pub(super) struct Standings {
    /// The gate; `None` where the store runs no rule (no gate was set): nobody may run
    /// one, and nobody is told.
    gate: Option<AutomationGate>,
    known: HashMap<(String, String, Asked), bool>,
    /// Whether each user has switched off `notify_automations`, read once per settling.
    muted: HashMap<String, bool>,
}

/// What the gate is asked of a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Asked {
    /// Whether they may run the rules of the board ([`AutomationGate::may_run`]).
    MayRun,
    /// Whether they read the board ([`AutomationGate::reads`]).
    Reads,
}

impl Standings {
    pub(super) fn new(gate: Option<AutomationGate>) -> Self {
        Self {
            gate,
            known: HashMap::new(),
            muted: HashMap::new(),
        }
    }

    /// What the gate says of `user_id` where the rules of `board` run, as `asked`.
    async fn says(
        &mut self,
        scope: &mut Scope<'_>,
        user_id: &str,
        board: &Container,
        asked: Asked,
    ) -> Result<bool, StoreError> {
        let key = (user_id.to_owned(), board.id.clone(), asked);
        if let Some(says) = self.known.get(&key) {
            return Ok(*says);
        }
        let says = match (self.gate, standing(scope, user_id, board).await?) {
            (Some(gate), Some(standing)) => match asked {
                Asked::MayRun => (gate.may_run)(&standing),
                Asked::Reads => (gate.reads)(&standing),
            },
            _ => false,
        };
        self.known.insert(key, says);
        Ok(says)
    }

    /// Those of `users` who read the board now and are told what its rules do (they did
    /// not switch it off): whom a notice of it reaches.
    async fn readers(
        &mut self,
        scope: &mut Scope<'_>,
        users: &[String],
        board: &Container,
    ) -> Result<Vec<String>, StoreError> {
        let mut readers = Vec::with_capacity(users.len());
        let mut unchecked = Vec::new();
        for user in users {
            if self.says(scope, user, board, Asked::Reads).await? {
                if !self.muted.contains_key(user) && !unchecked.contains(user) {
                    unchecked.push(user.clone());
                }
                readers.push(user.clone());
            }
        }
        if !unchecked.is_empty() {
            let muted = muting(scope, &unchecked).await?;
            for user in unchecked {
                self.muted.insert(user, false);
            }
            for user in muted {
                self.muted.insert(user, true);
            }
        }
        readers.retain(|user| !self.muted.get(user).copied().unwrap_or(false));
        Ok(readers)
    }
}

/// Whom the rules that fire on one event of a card tell, each person once: by the last
/// rule that names them, as the list of notifications keeps one row of a person and a
/// card, which names the rule that noted it last. A write and a dry run both say so.
#[derive(Debug)]
pub(super) struct Tellings<R> {
    /// The rules that tell somebody, in the order they fired.
    rules: Vec<R>,
    /// Each person told, with the place among `rules` of the last that names them.
    last: HashMap<String, usize>,
}

impl<R> Tellings<R> {
    pub(super) fn new() -> Self {
        Self {
            rules: Vec::new(),
            last: HashMap::new(),
        }
    }

    /// Notes that `rule`, which fired after those noted before, tells `people`: those a
    /// rule before it tells too are its to tell.
    pub(super) fn record(&mut self, rule: R, people: Vec<String>) {
        let place = self.rules.len();
        self.rules.push(rule);
        for person in people {
            self.last.insert(person, place);
        }
    }

    /// Each rule noted, in their order, with the people it is the last to name, in the
    /// order of their identifiers: nobody, where a later rule names all of its people.
    pub(super) fn into_each(self) -> Vec<(R, Vec<String>)> {
        let mut each: Vec<(R, Vec<String>)> = self
            .rules
            .into_iter()
            .map(|rule| (rule, Vec::new()))
            .collect();
        for (person, place) in self.last {
            each[place].1.push(person);
        }
        for (_, people) in &mut each {
            people.sort();
        }
        each
    }
}

/// `effects` with whom a rule told being `told`: none where it told nobody.
pub(super) fn told(effects: Vec<AutomationEffect>, told: &[String]) -> Vec<AutomationEffect> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            AutomationEffect::Notified { .. } if told.is_empty() => None,
            AutomationEffect::Notified { .. } => Some(AutomationEffect::Notified {
                user_ids: told.to_vec(),
            }),
            effect => Some(effect),
        })
        .collect()
}

/// What `automation` does as `ask` asks it.
///
/// # Errors
///
/// Returns the store's error.
pub(super) async fn decide(
    scope: &mut Scope<'_>,
    standings: &mut Standings,
    automation: &Automation,
    ask: &Ask<'_>,
) -> Result<Decision, StoreError> {
    let settings = &automation.settings;
    let definitions = &ask.board.card_properties;
    if ask
        .fired_by
        .is_some_and(|event| !settings.trigger.fires_on(event, ask.after, definitions))
    {
        return Ok(Decision::NotTriggered);
    }
    if settings.check(ask.board).is_err() {
        return Ok(Decision::Pauses(AutomationPause::StaleSettings));
    }
    if !settings.conditions_hold(ask.after, definitions) {
        return Ok(Decision::Unmet);
    }
    if !standings
        .says(scope, &automation.owner_id, ask.board, Asked::MayRun)
        .await?
    {
        return Ok(Decision::Pauses(AutomationPause::OwnerLostAccess));
    }
    let mut plan = match plan_automation(settings, ask.current, ask.board, ask.now) {
        Ok(plan) => plan,
        Err(PlanRefusal::Stale) => return Ok(Decision::Pauses(AutomationPause::StaleSettings)),
        Err(PlanRefusal::CompletesRepeating) => {
            return Ok(Decision::Skips(Skip::CompletesRepeating));
        }
    };
    if settings.actions.len() > ask.budget {
        return Ok(Decision::Skips(Skip::ActionCap));
    }
    // Whom it gives the card to left the workspace: its settings no longer fit.
    let given = settings.users_given_cards();
    if !all_people_of(scope, &ask.board.workspace_id, &given).await? {
        return Ok(Decision::Pauses(AutomationPause::StaleSettings));
    }
    // A card that would not take what it writes, as a write of it checks: the rule is
    // skipped, and the write that fired it stands.
    let left = left_by(ask.current, &plan, ask.board);
    if left.is_ok() && !plan.notify.is_empty() {
        plan.notify = standings.readers(scope, &plan.notify, ask.board).await?;
        plan.effects = told(plan.effects, &plan.notify);
    }
    match left {
        Ok(card) => Ok(Decision::Fires {
            plan,
            card: Box::new(card),
        }),
        Err(StoreError::InvalidBlock { .. }) => Ok(Decision::Skips(Skip::CardRefused)),
        Err(error) => Err(error),
    }
}

/// `card` as `plan` leaves it, checked as the write of it checks what it holds: as a
/// whole ([`blocks::patched`]) and the values it changes against the properties of
/// `board` ([`card_values::check_values`]).
fn left_by(card: &Block, plan: &AutomationPlan, board: &Container) -> Result<Block, StoreError> {
    if plan.values.is_empty() {
        return Ok(card.clone());
    }
    let left = blocks::patched(card, &apply::values_patch(&plan.values))?;
    card_values::check_values(&left, Some(card), &board.card_properties)?;
    Ok(left)
}
