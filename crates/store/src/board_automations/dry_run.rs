//! A dry run of a board's rules on one of its cards: which would run, and what they
//! would do, read in one snapshot that writes nothing.

use std::collections::HashMap;

use fvoci_model::{
    AUTOMATION_ACTIONS_PER_CARD, AutomationDryRun, AutomationDryRunRequest, AutomationEvent,
    AutomationTrigger, Block, BlockType, Container, ContainerKind, DryRunRule, DryRunVerdict,
};

use super::apply;
use super::decide::{Ask, Decision, Skip, Standings, Tellings, decide, told};
use super::rows::{RULE_COLUMNS, automation_of};
use crate::Store;
use crate::blocks;
use crate::card_values;
use crate::containers;
use crate::db::{Id, Row, Scope};
use crate::error::StoreError;

impl Store {
    /// Which rules of the board `board_id` a write of a card would run, and what they
    /// would do, in their order: with `properties`, a write that sets those values (what
    /// fires each rule is asked of it); without, each rule as if what fires it happened.
    /// Every rule is answered, those that are off or paused too. Nothing is written.
    ///
    /// The rules one event sets off are asked together, as a write runs them: each is
    /// planned on the card as those before it leave it, they
    /// share the actions a card has, and a person several of them tell is told by the
    /// last. Without `properties` the rules of another event start from the card as it
    /// is stored, with all its actions.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such board that is no template,
    /// or no such card of it, and the store's error.
    pub async fn dry_run_board_automations(
        &self,
        board_id: &str,
        request: &AutomationDryRunRequest,
    ) -> Result<AutomationDryRun, StoreError> {
        let gate = self.inner.automation_gate.get().copied();
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let not_found = || StoreError::not_found(format_args!("board ID={board_id}"));
            let board = containers::find_container(scope, board_id)
                .await?
                .filter(|board| board.kind == ContainerKind::Board && !board.is_template)
                .ok_or_else(not_found)?;
            let card = blocks::find_block(scope, &request.card_id)
                .await?
                .filter(|card| {
                    card.block_type == BlockType::Card
                        && card.container_id == board.id
                        && !card.is_template()
                })
                .ok_or_else(|| {
                    StoreError::not_found(format_args!("card ID={}", request.card_id))
                })?;
            let after = match &request.properties {
                Some(values) => {
                    let patched = blocks::patched(&card, &apply::values_patch(values))?;
                    card_values::check_values(&patched, Some(&card), &board.card_properties)?;
                    patched
                }
                None => card.clone(),
            };
            let mut sql = scope.sql(["SELECT ", RULE_COLUMNS, " FROM board_automations WHERE "]);
            sql.push_bind("container_id = ", Id(board_id))
                .push(" ORDER BY created_at, id");
            let rows = scope.fetch_all(sql).await?;
            let fired_by = request
                .properties
                .is_some()
                .then_some(AutomationEvent::Written {
                    before: Some(&card),
                    from_form: false,
                });
            let asking = Asking {
                board: &board,
                after: &after,
                fired_by,
                now: scope.now_millis(),
            };
            let rules = asking.rules(scope, &rows, Standings::new(gate)).await?;
            Ok(AutomationDryRun {
                card_id: card.id,
                rules,
            })
        })
        .await
    }
}

/// What a dry run asks every rule of a board of.
struct Asking<'a> {
    board: &'a Container,
    /// The card as the write would leave it.
    after: &'a Block,
    fired_by: Option<AutomationEvent<'a>>,
    now: i64,
}

/// The event a rule is asked of: the rules of one are those a write runs together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Occasion {
    /// The write the request describes, which every rule is asked of.
    Written,
    /// A card was made.
    Made,
    /// The card was changed: a value of it, or whom it is given to. A card may be given
    /// as it is made too; a rule of that is asked with the changes, where a card is
    /// given more often.
    Changed,
    /// Somebody commented on the card.
    Commented,
    /// The card's deadline was reached.
    DueReached,
}

impl Occasion {
    /// The event that fires `trigger`, where every rule is asked as if its own happened.
    const fn of(trigger: &AutomationTrigger) -> Self {
        match trigger {
            AutomationTrigger::CardCreated { .. } => Self::Made,
            AutomationTrigger::PropertyChanged { .. }
            | AutomationTrigger::Assigned { .. }
            | AutomationTrigger::Unassigned { .. } => Self::Changed,
            AutomationTrigger::CommentAdded => Self::Commented,
            AutomationTrigger::DueReached => Self::DueReached,
        }
    }
}

/// Where the rules of one event stand, as a write keeps it of the event's card.
struct Occasioned {
    /// The card as the rules before left it.
    current: Block,
    /// How many actions the rules may still run on the card.
    budget: usize,
    /// Whom the rules tell, by the place of each among the rules answered.
    tellings: Tellings<usize>,
}

impl Asking<'_> {
    /// What each rule of `rows` would do, in their order, each on the card as those
    /// before it that the same event sets off would leave it.
    async fn rules(
        &self,
        scope: &mut Scope<'_>,
        rows: &[Row],
        mut standings: Standings,
    ) -> Result<Vec<DryRunRule>, StoreError> {
        let mut occasions: HashMap<Occasion, Occasioned> = HashMap::new();
        let mut rules = Vec::with_capacity(rows.len());
        for row in rows {
            // A rule that cannot be read pauses where it would run.
            let automation = match automation_of(row) {
                Ok(automation) => automation,
                Err(error) => {
                    tracing::warn!(%error, "a rule of a board cannot be read");
                    rules.push(DryRunRule {
                        automation_id: row.id(0)?,
                        name: row.text(2)?,
                        verdict: DryRunVerdict::Paused,
                        effects: Vec::new(),
                    });
                    continue;
                }
            };
            let mut effects = Vec::new();
            let verdict = if !automation.settings.enabled {
                DryRunVerdict::Disabled
            } else if automation.paused.is_some() {
                DryRunVerdict::Paused
            } else {
                let occasion = match self.fired_by {
                    Some(_) => Occasion::Written,
                    None => Occasion::of(&automation.settings.trigger),
                };
                let on = occasions.entry(occasion).or_insert_with(|| Occasioned {
                    current: self.after.clone(),
                    budget: AUTOMATION_ACTIONS_PER_CARD,
                    tellings: Tellings::new(),
                });
                let ask = Ask {
                    board: self.board,
                    after: self.after,
                    fired_by: self.fired_by,
                    current: &on.current,
                    budget: on.budget,
                    now: self.now,
                };
                match decide(scope, &mut standings, &automation, &ask).await? {
                    Decision::NotTriggered => DryRunVerdict::NotTriggered,
                    Decision::Unmet => DryRunVerdict::ConditionsUnmet,
                    Decision::Pauses(_) => DryRunVerdict::Paused,
                    Decision::Skips(reason) => verdict_of(reason),
                    Decision::Fires { plan, card } => {
                        on.budget -= automation.settings.actions.len();
                        on.current = *card;
                        if !plan.notify.is_empty() {
                            on.tellings.record(rules.len(), plan.notify);
                        }
                        effects = plan.effects;
                        DryRunVerdict::Fires
                    }
                }
            };
            rules.push(DryRunRule {
                automation_id: automation.id,
                name: automation.settings.name,
                verdict,
                effects,
            });
        }
        // A person the rules of one event tell is told once, by the last of them: the
        // others say so, as their lines in the log of a run do.
        for on in occasions.into_values() {
            for (place, people) in on.tellings.into_each() {
                let effects = std::mem::take(&mut rules[place].effects);
                rules[place].effects = told(effects, &people);
            }
        }
        Ok(rules)
    }
}

/// What a dry run says of a rule that would do nothing this once, for `skip`.
const fn verdict_of(skip: Skip) -> DryRunVerdict {
    match skip {
        Skip::ActionCap => DryRunVerdict::ActionCap,
        Skip::CompletesRepeating => DryRunVerdict::CompletesRepeating,
        Skip::CardRefused => DryRunVerdict::CardRefused,
    }
}
