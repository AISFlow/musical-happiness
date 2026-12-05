//! A dry run of a board's rules on one of its cards: which would run, and what they
//! would do, read in one snapshot that writes nothing.

use fvoci_model::{
    AUTOMATION_ACTIONS_PER_WRITE, AutomationDryRun, AutomationDryRunRequest, AutomationEvent,
    Block, BlockFields, BlockType, CARD_VALUES_FIELD, ContainerKind, DryRunRule, DryRunVerdict,
    JsonMap, PlanRefusal, plan_automation,
};
use serde_json::Value;

use super::owner::{all_people_of, standing};
use super::rows::{RULE_COLUMNS, automation_of};
use crate::Store;
use crate::blocks;
use crate::containers;
use crate::db::Id;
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
            let (now, definitions) = (scope.now_millis(), &board.card_properties);
            let mut current = after.clone();
            let mut budget = AUTOMATION_ACTIONS_PER_WRITE;
            let mut rules = Vec::with_capacity(rows.len());
            for row in &rows {
                let automation = automation_of(row)?;
                let settings = &automation.settings;
                let fired_by = AutomationEvent::Written {
                    before: Some(&card),
                    from_form: false,
                };
                let mut effects = Vec::new();
                let verdict = if !settings.enabled {
                    DryRunVerdict::Disabled
                } else if automation.paused.is_some() {
                    DryRunVerdict::Paused
                } else if request.properties.is_some()
                    && !settings.trigger.fires_on(fired_by, &after, definitions)
                {
                    DryRunVerdict::NotTriggered
                } else if !settings.conditions_hold(&after, definitions) {
                    DryRunVerdict::ConditionsUnmet
                } else if !match standing(scope, &automation.owner_id, &board).await? {
                    Some(standing) => gate.is_some_and(|gate| gate(&standing)),
                    None => false,
                } {
                    DryRunVerdict::Paused
                } else {
                    match plan_automation(settings, &current, &board, now) {
                        Err(PlanRefusal::Stale) => DryRunVerdict::Paused,
                        Err(PlanRefusal::CompletesRepeating) => DryRunVerdict::CompletesRepeating,
                        Ok(_) if settings.actions.len() > budget => DryRunVerdict::ActionCap,
                        // Whom it would give the card to left the workspace: it would pause.
                        Ok(_)
                            if !all_people_of(
                                scope,
                                &board.workspace_id,
                                &settings.users_given_cards(),
                            )
                            .await? =>
                        {
                            DryRunVerdict::Paused
                        }
                        Ok(plan) => {
                            budget -= settings.actions.len();
                            current = with_values(&current, &plan.values);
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
            Ok(AutomationDryRun {
                card_id: card.id,
                rules,
            })
        })
        .await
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
