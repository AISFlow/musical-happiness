//! Whether a rule fires on what happened to a card, and what it would do to the card:
//! planned without the database, the same for a run and for a dry run.

use std::collections::HashMap;

use serde_json::Value;

use super::{
    AutomationAction, AutomationCondition, AutomationEffect, AutomationSettings, AutomationTrigger,
    AutomationValue, CreatedFrom, values_of,
};
use crate::{
    Block, CardPropertyDefinition, Container, JsonMap, JsonMapRef, PropertyType, RECURRENCE_FIELD,
    TimeZone, add_days, assigned_users, day_at, is_card_done, is_id,
};

/// What happened to a card, that a rule may fire on.
#[derive(Debug, Clone, Copy)]
pub enum AutomationEvent<'a> {
    /// The card was written: made (no `before`) or changed, by a person, an agent or,
    /// with `from_form`, through an intake form.
    Written {
        /// The card as it was; `None` for a card made by the write.
        before: Option<&'a Block>,
        /// Whether the card came through an intake form.
        from_form: bool,
    },
    /// Somebody commented on the card.
    Commented,
    /// The card's due date was reached.
    DueReached,
}

/// Why a rule that fires does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanRefusal {
    /// Its settings no longer fit the board: it pauses.
    Stale,
    /// It would complete a card that repeats: its next card is made by a person's write.
    CompletesRepeating,
}

/// What a rule does to a card: the values it sets (`null` takes one away), the comments
/// it writes and the people it tells, with how each changes the card.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AutomationPlan {
    /// The values to set, by property: those that change alone.
    pub values: JsonMap,
    /// The comments to write, in order.
    pub comments: Vec<String>,
    /// The people to tell, each once.
    pub notify: Vec<String>,
    /// What the card is told of, in the order of the rule's actions.
    pub effects: Vec<AutomationEffect>,
}

impl AutomationPlan {
    /// Whether the plan does nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty() && self.comments.is_empty() && self.notify.is_empty()
    }
}

impl AutomationSettings {
    /// Whether the rule fires on `event` of `card`, as the write left it: its trigger
    /// happened and every condition holds. A template of the board's cards fires
    /// nothing.
    #[must_use]
    pub fn fires(
        &self,
        event: AutomationEvent<'_>,
        card: &Block,
        definitions: &[CardPropertyDefinition],
    ) -> bool {
        !card.is_template()
            && self.trigger.fires_on(event, card, definitions)
            && self.conditions_hold(card, definitions)
    }

    /// Whether every condition of the rule holds of `card`.
    #[must_use]
    pub fn conditions_hold(&self, card: &Block, definitions: &[CardPropertyDefinition]) -> bool {
        self.conditions
            .iter()
            .all(|condition| condition.holds(card, definitions))
    }
}

impl AutomationTrigger {
    /// Whether `event` of `card`, as the write left it, is what fires this trigger.
    #[must_use]
    pub fn fires_on(
        &self,
        event: AutomationEvent<'_>,
        card: &Block,
        definitions: &[CardPropertyDefinition],
    ) -> bool {
        match (self, event) {
            (Self::CardCreated { from }, AutomationEvent::Written { before, from_form }) => {
                before.is_none() && (*from == CreatedFrom::Anywhere || from_form)
            }
            (
                Self::PropertyChanged { property_id, to },
                AutomationEvent::Written { before, .. },
            ) => before.is_some_and(|before| {
                let kind = property_type(definitions, property_id);
                changed_to((before, card), property_id, to.as_deref(), kind)
            }),
            (Self::Assigned { property_id }, AutomationEvent::Written { before, .. }) => {
                person_properties(property_id.as_deref(), definitions).any(|id| {
                    let had = before.map_or_default(|before| users_of(values_of(before).0.get(id)));
                    users_of(values_of(card).0.get(id))
                        .iter()
                        .any(|user| !had.contains(user))
                })
            }
            (Self::Unassigned { property_id }, AutomationEvent::Written { before, .. }) => before
                .is_some_and(|before| {
                    person_properties(property_id.as_deref(), definitions).any(|id| {
                        let has = users_of(values_of(card).0.get(id));
                        users_of(values_of(before).0.get(id))
                            .iter()
                            .any(|user| !has.contains(user))
                    })
                }),
            (Self::DueReached, AutomationEvent::DueReached)
            | (Self::CommentAdded, AutomationEvent::Commented) => true,
            _ => false,
        }
    }
}

impl AutomationCondition {
    /// Whether the condition holds of `card`.
    #[must_use]
    pub fn holds(&self, card: &Block, definitions: &[CardPropertyDefinition]) -> bool {
        let values = values_of(card).0;
        match self {
            Self::PropertyEquals { property_id, value } => is_value(
                values.get(property_id),
                value,
                property_type(definitions, property_id),
            ),
            Self::PropertyEmpty { property_id } => is_empty(values.get(property_id)),
            Self::PropertyNotEmpty { property_id } => !is_empty(values.get(property_id)),
            Self::AssigneeIncludes {
                property_id,
                user_id,
            } => people(card, property_id.as_deref(), definitions).contains(&user_id.as_str()),
            Self::IsTopLevel => card.parent_id.is_empty(),
            Self::IsChild => !card.parent_id.is_empty(),
        }
    }
}

/// Whether the value of `property_id`, of the type `kind`, changed from `before` to
/// `after`: to anything, or newly to `to`.
fn changed_to(
    (before, after): (&Block, &Block),
    property_id: &str,
    to: Option<&str>,
    kind: Option<PropertyType>,
) -> bool {
    let (was, is) = (
        values_of(before).0.get(property_id),
        values_of(after).0.get(property_id),
    );
    if is_empty(was) && is_empty(is) || was == is {
        return false;
    }
    to.is_none_or(|to| is_value(is, to, kind) && !is_value(was, to, kind))
}

/// The type of the property `property_id` of the board, if it has one.
fn property_type(
    definitions: &[CardPropertyDefinition],
    property_id: &str,
) -> Option<PropertyType> {
    definitions
        .iter()
        .find(|definition| definition.id == property_id)
        .map(|definition| definition.property_type)
}

/// Whether a value is none: absent, `null`, an empty text or an empty list.
fn is_empty(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.is_empty(),
        Some(Value::Array(items)) => items.is_empty(),
        Some(_) => false,
    }
}

/// Whether a value of a property of the type `kind` is `wanted`: the text, or one of a
/// list's. Of a `checkbox`, `"false"` is any value but `"true"`, none among them; of any
/// other property, a text is only itself.
fn is_value(value: Option<&Value>, wanted: &str, kind: Option<PropertyType>) -> bool {
    let unchecked = kind == Some(PropertyType::Checkbox) && wanted == "false";
    match value {
        Some(Value::String(text)) => text == wanted || (unchecked && text != "true"),
        Some(Value::Array(items)) => items.iter().any(|item| item.as_str() == Some(wanted)),
        None | Some(Value::Null) => unchecked,
        Some(_) => false,
    }
}

/// The identifiers of the person property `property_id`, or of every person property
/// of `definitions` when `property_id` is `None`.
fn person_properties<'a>(
    property_id: Option<&'a str>,
    definitions: &'a [CardPropertyDefinition],
) -> impl Iterator<Item = &'a str> {
    definitions
        .iter()
        .filter(move |definition| match property_id {
            Some(id) => definition.id == id,
            None => definition.property_type.is_assigned_person(),
        })
        .map(|definition| definition.id.as_str())
}

/// The users a person property of `card` holds (`property_id`), or all its person
/// properties do (`None`).
fn people<'c>(
    card: &'c Block,
    property_id: Option<&str>,
    definitions: &[CardPropertyDefinition],
) -> Vec<&'c str> {
    let values = values_of(card).0;
    match property_id {
        None => assigned_users(JsonMapRef(values), definitions),
        Some(property_id) => users_of(values.get(property_id)),
    }
}

/// The valid user identifiers a value of a person property names.
fn users_of(value: Option<&Value>) -> Vec<&str> {
    match value {
        Some(Value::String(user)) if is_id(user) => vec![user.as_str()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .filter(|user| is_id(user))
            .collect(),
        _ => Vec::new(),
    }
}

/// Plans what `settings` do to `card`, of `board`, at `now` (milliseconds since the Unix
/// epoch): each action on the card as the actions before it left it.
///
/// # Errors
///
/// Returns [`PlanRefusal::Stale`] where the settings no longer fit the board, and
/// [`PlanRefusal::CompletesRepeating`] where they would make a card that repeats, and
/// is not done, done by the board's rule of done: another value of that property, or
/// a card already done, is no completion.
pub fn plan(
    settings: &AutomationSettings,
    card: &Block,
    board: &Container,
    now: i64,
) -> Result<AutomationPlan, PlanRefusal> {
    settings.check(board).map_err(|_| PlanRefusal::Stale)?;
    let definitions = &board.card_properties;
    let zone = &settings.time_zone;
    let before = values_of(card);
    let mut values = JsonMap::from(before);
    let mut plan = AutomationPlan::default();
    for action in &settings.actions {
        match action {
            AutomationAction::AddComment { text } => plan.comments.push(text.clone()),
            AutomationAction::NotifyUsers {
                user_ids,
                assignees,
            } => {
                let mut told: Vec<&str> = user_ids.iter().map(String::as_str).collect();
                if *assignees {
                    told.extend(assigned_users((&values).into(), definitions));
                }
                for user in told {
                    if !plan.notify.iter().any(|named| named == user) {
                        plan.notify.push(user.to_owned());
                    }
                }
            }
            _ => set_value(action, &mut values, definitions, (now, zone))?,
        }
    }
    let done = |values: JsonMapRef<'_>| is_card_done(values, definitions, board.done_when.as_ref());
    if card.fields.contains_key(RECURRENCE_FIELD) && !done(before) && done((&values).into()) {
        return Err(PlanRefusal::CompletesRepeating);
    }
    let mut changed: HashMap<String, (Value, Value)> = values
        .iter()
        .filter(|(property_id, value)| before.0.get(*property_id).unwrap_or(&Value::Null) != *value)
        .map(|(property_id, value)| {
            let was = before.0.get(property_id).cloned().unwrap_or(Value::Null);
            plan.values.insert(property_id.clone(), value.clone());
            (property_id.clone(), (was, value.clone()))
        })
        .collect();
    let mut notified = false;
    for action in &settings.actions {
        match action {
            AutomationAction::SetProperty { property_id, .. }
            | AutomationAction::ClearProperty { property_id }
            | AutomationAction::AddAssignee { property_id, .. }
            | AutomationAction::RemoveAssignee { property_id, .. }
            | AutomationAction::MoveToColumn { property_id, .. } => {
                if let Some((was, after)) = changed.remove(property_id) {
                    plan.effects.push(AutomationEffect::Set {
                        property_id: property_id.clone(),
                        before: crate::PropertyValue(was),
                        after: crate::PropertyValue(after),
                    });
                }
            }
            AutomationAction::AddComment { text } => {
                plan.effects
                    .push(AutomationEffect::Commented { text: text.clone() });
            }
            AutomationAction::NotifyUsers { .. } => {
                if !notified && !plan.notify.is_empty() {
                    notified = true;
                    plan.effects.push(AutomationEffect::Notified {
                        user_ids: plan.notify.clone(),
                    });
                }
            }
        }
    }
    Ok(plan)
}

/// Sets in `values` what an action that changes a value of the card sets, at the time
/// and in the zone of `when`.
fn set_value(
    action: &AutomationAction,
    values: &mut JsonMap,
    definitions: &[CardPropertyDefinition],
    (now, zone): (i64, &TimeZone),
) -> Result<(), PlanRefusal> {
    let kind_of = |property_id: &str| {
        definitions
            .iter()
            .find(|definition| definition.id == property_id)
            .map(|definition| definition.property_type)
            .ok_or(PlanRefusal::Stale)
    };
    match action {
        AutomationAction::SetProperty { property_id, value } => {
            let new = match value {
                AutomationValue::Text { text } => Value::from(text.as_str()),
                AutomationValue::Option { option_id }
                    if kind_of(property_id)? == PropertyType::MultiSelect =>
                {
                    with_item(values.0.get(property_id), option_id)
                }
                AutomationValue::Option { option_id } => Value::from(option_id.as_str()),
                AutomationValue::Now => serde_json::json!({ "from": now }),
                AutomationValue::Today { days } => {
                    let today = day_at(now, zone).ok_or(PlanRefusal::Stale)?;
                    let day = add_days(&today, i64::from(*days)).ok_or(PlanRefusal::Stale)?;
                    serde_json::json!({ "from": day })
                }
            };
            values.insert(property_id.clone(), new);
        }
        AutomationAction::ClearProperty { property_id } => {
            values.insert(property_id.clone(), Value::Null);
        }
        AutomationAction::AddAssignee {
            property_id,
            user_id,
        } => {
            let new = if kind_of(property_id)? == PropertyType::MultiPerson {
                with_item(values.0.get(property_id), user_id)
            } else {
                Value::from(user_id.as_str())
            };
            values.insert(property_id.clone(), new);
        }
        AutomationAction::RemoveAssignee {
            property_id,
            user_id,
        } => {
            let new = match values.0.get(property_id) {
                Some(Value::String(user)) if user == user_id => Value::Null,
                Some(Value::Array(items)) => Value::Array(
                    items
                        .iter()
                        .filter(|item| item.as_str() != Some(user_id))
                        .cloned()
                        .collect(),
                ),
                _ => return Ok(()),
            };
            values.insert(property_id.clone(), new);
        }
        AutomationAction::MoveToColumn {
            property_id,
            option_id,
        } => {
            values.insert(property_id.clone(), Value::from(option_id.as_str()));
        }
        AutomationAction::AddComment { .. } | AutomationAction::NotifyUsers { .. } => {}
    }
    Ok(())
}

/// A list value with `item` among its items, added last where it was not.
fn with_item(value: Option<&Value>, item: &str) -> Value {
    let mut items: Vec<Value> = match value {
        Some(Value::Array(items)) => items.clone(),
        Some(Value::String(text)) if !text.is_empty() => vec![Value::from(text.as_str())],
        _ => Vec::new(),
    };
    if !items.iter().any(|existing| existing.as_str() == Some(item)) {
        items.push(Value::from(item));
    }
    Value::Array(items)
}
