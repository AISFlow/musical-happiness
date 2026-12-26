//! The board's done rule as an import writes it: a card done in its export is given the
//! value the rule reads as done, whether the rule is on a select, a multi-select or a
//! checkbox, and a card open in its export is never given one.

use fvoci_model::{CardPropertyDefinition, DoneWhen, JsonMap, PropertyType};
use serde_json::Value;

/// The board's done rule, with the type of the property it reads (`is_card_done`).
pub(super) struct DoneRule {
    property_id: String,
    property_type: PropertyType,
    option_ids: Vec<String>,
}

impl DoneRule {
    /// The rule of a new board: its status select's done option.
    pub(super) fn select(property_id: &str, option: &str) -> Self {
        Self {
            property_id: property_id.to_owned(),
            property_type: PropertyType::Select,
            option_ids: vec![option.to_owned()],
        }
    }

    pub(super) fn of(rule: Option<&DoneWhen>, props: &[CardPropertyDefinition]) -> Option<Self> {
        let rule = rule?;
        let def = props.iter().find(|def| def.id == rule.property_id)?;
        Some(Self {
            property_id: rule.property_id.clone(),
            property_type: def.property_type,
            option_ids: rule.option_ids.clone(),
        })
    }

    /// Gives a card done in its source the value this rule reads as done.
    pub(super) fn mark(&self, vals: &mut JsonMap) {
        let first = self.option_ids.first().map(|id| Value::String(id.clone()));
        match (self.property_type, first) {
            (PropertyType::Checkbox, _) => {
                vals.insert(self.property_id.clone(), Value::String("true".to_owned()));
            }
            (PropertyType::Select, Some(option)) => {
                vals.insert(self.property_id.clone(), option);
            }
            (PropertyType::MultiSelect, Some(option)) => {
                let chosen = vals
                    .0
                    .entry(self.property_id.clone())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(items) = chosen
                    && !items.contains(&option)
                {
                    items.push(option);
                }
            }
            _ => {}
        }
    }

    /// Takes from a card open in its source the values this rule reads as done (a column
    /// or tag of the done option's name): whether it took any.
    pub(super) fn unmark(&self, vals: &mut JsonMap) -> bool {
        let is_done = |value: &Value| {
            value
                .as_str()
                .is_some_and(|id| self.option_ids.iter().any(|done| done == id))
        };
        let Some(value) = vals.0.get_mut(&self.property_id) else {
            return false;
        };
        let (took, emptied) = match value {
            Value::Array(items) => {
                let before = items.len();
                items.retain(|item| !is_done(item));
                (items.len() < before, items.is_empty())
            }
            other => (is_done(other), true),
        };
        if took && emptied {
            vals.remove(&self.property_id);
        }
        took
    }
}
