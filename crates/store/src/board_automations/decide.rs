//! What a rule does on a card when something happens to it: the one ladder the writes
//! of cards and the dry run both climb, so that a dry run says what a write would do.
//!
//! In order: what fires it, its conditions (both asked of the card as the write left
//! it), whether its owner may still run it, its plan (made on the card as the rules
//! before it left it), the actions the card has left, and whether whom it gives the
//! card to are still people of the workspace.

use std::collections::HashMap;

use fvoci_model::{
    Automation, AutomationEvent, AutomationPause, AutomationPlan, AutomationRunReason, Block,
    Container, PlanRefusal, plan_automation,
};

use super::apply;
use super::owner::{AutomationGate, all_people_of, standing};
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

/// Whether the owners of rules may run them, as the server's gate says: asked once for
/// each owner and board.
pub(super) struct Owners {
    /// The gate; `None` where the store runs no rule (no gate was set), and nobody may.
    gate: Option<AutomationGate>,
    known: HashMap<(String, String), bool>,
}

impl Owners {
    pub(super) fn new(gate: Option<AutomationGate>) -> Self {
        Self {
            gate,
            known: HashMap::new(),
        }
    }

    /// Whether `owner_id` may run the rules of `board` now.
    async fn may(
        &mut self,
        scope: &mut Scope<'_>,
        owner_id: &str,
        board: &Container,
    ) -> Result<bool, StoreError> {
        let key = (owner_id.to_owned(), board.id.clone());
        if let Some(may) = self.known.get(&key) {
            return Ok(*may);
        }
        let may = match (self.gate, standing(scope, owner_id, board).await?) {
            (Some(gate), Some(standing)) => gate(&standing),
            _ => false,
        };
        self.known.insert(key, may);
        Ok(may)
    }
}

/// What `automation` does as `ask` asks it.
///
/// # Errors
///
/// Returns the store's error.
pub(super) async fn decide(
    scope: &mut Scope<'_>,
    owners: &mut Owners,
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
    if !settings.conditions_hold(ask.after, definitions) {
        return Ok(Decision::Unmet);
    }
    if !owners.may(scope, &automation.owner_id, ask.board).await? {
        return Ok(Decision::Pauses(AutomationPause::OwnerLostAccess));
    }
    let plan = match plan_automation(settings, ask.current, ask.board, ask.now) {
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
    match left_by(ask.current, &plan, ask.board) {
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
