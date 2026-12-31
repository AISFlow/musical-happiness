//! A dry run of a board's rules on one of its cards: which would run, and what they
//! would do, read in one snapshot that writes nothing.

use fvoci_model::{
    AUTOMATION_ACTIONS_PER_CARD, AutomationDryRun, AutomationDryRunRequest, AutomationEvent,
    AutomationSettings, AutomationTrigger, Block, BlockType, Container, ContainerKind, DryRunRule,
    DryRunVerdict, TimeZone,
};

use super::apply;
use super::decide::{Ask, Decision, Skip, Standings, Tellings, decide, told};
use super::due::{Due, still_due};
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
    /// planned on the card as those before it leave it, they share the actions a card
    /// has, and a person several of them tell is told by the last. With `properties`
    /// that is every rule the write fires. Without, it is the rules of the same trigger,
    /// which what fires one fires too. Of a deadline they are those of the same time
    /// zone as well, where the card's deadline is a day or it has none: a day begins
    /// in each zone at its own time, and a deadline with a time comes at once in all.
    /// Any other rule starts from the card as it is stored, with all its actions, and
    /// tells its people for itself.
    ///
    /// Zones are told apart by their names, not by the sweep that settles the deadline.
    /// One sweep runs the rules of two zones together where the day begins in both at
    /// the same instant (`Europe/Paris` and `Europe/Berlin`), or had begun in both
    /// before a sweep could take it (a deadline of yesterday, a rule just made). Here
    /// they are asked apart all the same, so each is answered with all the card's
    /// actions and tells its people for itself, where the sweep lets them share both.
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
            let due = match fired_by {
                Some(_) => None,
                None => still_due(scope, &board.id, &card.id).await?,
            };
            let asking = Asking {
                board: &board,
                after: &after,
                fired_by,
                due,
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
    /// The deadline of the card as it is stored, if it has one and is not done: asked
    /// for where each rule is asked as if what fires it happened.
    due: Option<Due>,
    now: i64,
}

/// What sets a rule off. The rules of one are asked together, as what runs them
/// together does: a write of the card, or a sweep of the deadlines.
#[derive(PartialEq, Eq)]
enum Occasion {
    /// The write the request describes, which every rule is asked of.
    Written,
    /// What fires the rule, where each rule is asked as if its own had happened: its
    /// trigger, and of a deadline that is a day the rule's time zone, where the day
    /// begins. What fires one rule of these fires the others. Another's may not: a
    /// value changes to one option or to another in a write, not to both, and the
    /// rules of two zones are asked apart, told by the names of the zones, though a
    /// day may begin in both at one instant ([`Store::dry_run_board_automations`]).
    Of(AutomationTrigger, Option<TimeZone>),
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

impl Occasioned {
    /// Where the rules stand before the first of them: at `card`, with all its actions.
    fn at(card: &Block) -> Self {
        Self {
            current: card.clone(),
            budget: AUTOMATION_ACTIONS_PER_CARD,
            tellings: Tellings::new(),
        }
    }
}

impl Asking<'_> {
    /// What sets off the rule of `settings`.
    fn occasion(&self, settings: &AutomationSettings) -> Occasion {
        if self.fired_by.is_some() {
            return Occasion::Written;
        }
        // A deadline with a time comes in every zone at once. A day is asked of the
        // rules of one zone, told by its name: the sweep may take two zones together.
        let at_a_time = self.due.as_ref().is_some_and(|due| due.at.is_some());
        let of_a_day = settings.trigger == AutomationTrigger::DueReached && !at_a_time;
        Occasion::Of(
            settings.trigger.clone(),
            of_a_day.then(|| settings.time_zone.clone()),
        )
    }

    /// What each rule of `rows` would do, in their order, each on the card as those
    /// before it that are set off with it would leave it.
    async fn rules(
        &self,
        scope: &mut Scope<'_>,
        rows: &[Row],
        mut standings: Standings,
    ) -> Result<Vec<DryRunRule>, StoreError> {
        let mut occasions: Vec<(Occasion, Occasioned)> = Vec::new();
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
                let occasion = self.occasion(&automation.settings);
                let known = occasions.iter().position(|(of, _)| *of == occasion);
                let place = known.unwrap_or_else(|| {
                    occasions.push((occasion, Occasioned::at(self.after)));
                    occasions.len() - 1
                });
                let on = &mut occasions[place].1;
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
        // A person several rules that are set off together tell is told once, by the
        // last of them, as the log of a run says it.
        for (_, on) in occasions {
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
