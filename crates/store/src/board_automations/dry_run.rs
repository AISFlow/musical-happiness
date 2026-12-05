//! A dry run of a board's rules on one of its cards: which would run, and what they
//! would do, read in one snapshot that writes nothing.

use fvoci_model::{
    AUTOMATION_ACTIONS_PER_CARD, AutomationDryRun, AutomationDryRunRequest, AutomationEvent,
    AutomationRunReason, Block, BlockFields, BlockType, CARD_VALUES_FIELD, Container,
    ContainerKind, DryRunRule, DryRunVerdict, JsonMap,
};
use serde_json::Value;

use super::decide::{Ask, Decision, Owners, decide};
use super::rows::{RULE_COLUMNS, automation_of};
use crate::Store;
use crate::blocks;
use crate::containers;
use crate::db::{Id, Row, Scope};
use crate::error::StoreError;

impl Store {
    /// Which rules of the board `board_id` a write of a card would run, and what they
    /// would do, in their order: with `properties`, a write that sets those values (what
    /// fires each rule is asked of it); without, each rule as if what fires it happened.
    /// Every rule is answered, those that are off or paused too. Nothing is written.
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
                Some(values) => with_values(&card, values),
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
            let rules = asking.rules(scope, &rows, Owners::new(gate)).await?;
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

impl Asking<'_> {
    /// What each rule of `rows` would do, in their order, each on the card as those
    /// before it would leave it.
    async fn rules(
        &self,
        scope: &mut Scope<'_>,
        rows: &[Row],
        mut owners: Owners,
    ) -> Result<Vec<DryRunRule>, StoreError> {
        let mut current = self.after.clone();
        let mut budget = AUTOMATION_ACTIONS_PER_CARD;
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
                let ask = Ask {
                    board: self.board,
                    after: self.after,
                    fired_by: self.fired_by,
                    current: &current,
                    budget,
                    now: self.now,
                };
                match decide(scope, &mut owners, &automation, &ask).await? {
                    Decision::NotTriggered => DryRunVerdict::NotTriggered,
                    Decision::Unmet => DryRunVerdict::ConditionsUnmet,
                    Decision::Pauses(_) => DryRunVerdict::Paused,
                    Decision::Skips(reason) => verdict_of(reason),
                    Decision::Fires { plan, card } => {
                        budget -= automation.settings.actions.len();
                        current = *card;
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
        Ok(rules)
    }
}

/// What a dry run says of a rule that would do nothing this once for `reason`.
const fn verdict_of(reason: AutomationRunReason) -> DryRunVerdict {
    match reason {
        AutomationRunReason::ActionCap => DryRunVerdict::ActionCap,
        AutomationRunReason::CompletesRepeating => DryRunVerdict::CompletesRepeating,
        AutomationRunReason::CardRefused => DryRunVerdict::CardRefused,
        AutomationRunReason::OwnerLostAccess | AutomationRunReason::StaleSettings => {
            DryRunVerdict::Paused
        }
    }
}

/// `card` with `values` set among the values of its properties, `null` taking one away.
fn with_values(card: &Block, values: &JsonMap) -> Block {
    let mut card = card.clone();
    if card.fields.card_values().is_none() {
        card.fields
            .insert(CARD_VALUES_FIELD.to_owned(), Value::Object(JsonMap::new()));
    }
    if let Some(held) = card.fields.card_values_mut() {
        for (property_id, value) in values {
            if value.is_null() {
                held.remove(property_id);
            } else {
                held.insert(property_id.clone(), value.clone());
            }
        }
    }
    card
}
