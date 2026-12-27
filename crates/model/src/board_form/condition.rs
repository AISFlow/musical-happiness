//! When a question of a form is shown: the rules it waits on, each of the answer of an
//! earlier question ([`FieldCondition`]), all of them or any ([`ConditionMode`]).
//!
//! A question that is hidden answers nothing: no rule on it holds, whatever the rule
//! asks, so that a question waiting on it is hidden too. The web app reads the rules the
//! same way (`apps/web/src/lib/logic/intake-form.ts`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::settings_check::{asked_definition, is_value_of};
use super::{FormField, is_asked_type};
use crate::json_types::PropertyValueRef;
use crate::{CardPropertyDefinition, PropertyType};

/// The most rules a field waits on, `showWhen` among them.
pub const FIELD_CONDITIONS_MAX: usize = 5;

/// What a [`FieldCondition`] asks of the earlier answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum ConditionOperator {
    /// It is the value: an option of a `select`, or a state of a `checkbox`.
    #[default]
    Equals,
    /// It is not the value, which no answer at all is not either. Of an option the
    /// question no longer has it holds whenever the question is shown.
    NotEquals,
    /// The value is one of the choices of a `multiSelect`.
    Includes,
    /// There is no answer. Asked of every kind but a `checkbox`, which is always one of
    /// its two states.
    IsEmpty,
    /// There is an answer. Asked of the kinds `isEmpty` is.
    IsNotEmpty,
}

impl ConditionOperator {
    /// Whether it compares the answer with a value.
    #[must_use]
    pub const fn takes_value(self) -> bool {
        matches!(self, Self::Equals | Self::NotEquals | Self::Includes)
    }

    /// Whether it may be asked of the answer to a question of this kind.
    #[must_use]
    pub fn is_asked_of(self, kind: PropertyType) -> bool {
        match self {
            Self::Equals | Self::NotEquals => {
                matches!(kind, PropertyType::Select | PropertyType::Checkbox)
            }
            Self::Includes => kind == PropertyType::MultiSelect,
            Self::IsEmpty | Self::IsNotEmpty => {
                is_asked_type(kind) && kind != PropertyType::Checkbox
            }
        }
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's skip_serializing_if passes the field by reference"
    )]
    fn is_equals(&self) -> bool {
        *self == Self::Equals
    }
}

/// How the rules of a field are taken together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum ConditionMode {
    /// The field is shown while every one of them holds.
    #[default]
    All,
    /// The field is shown while at least one of them holds.
    Any,
}

impl ConditionMode {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's skip_serializing_if passes the field by reference"
    )]
    pub(super) fn is_all(&self) -> bool {
        *self == Self::All
    }

    /// Whether a field that waits on `rules` is shown, `holds` telling of each whether it
    /// holds. One that waits on none always is.
    pub(super) fn shows<'r>(
        self,
        rules: impl Iterator<Item = &'r FieldCondition>,
        holds: impl Fn(&FieldCondition) -> bool,
    ) -> bool {
        let mut rules = rules.peekable();
        rules.peek().is_none()
            || match self {
                Self::All => rules.all(holds),
                Self::Any => rules.any(holds),
            }
    }
}

/// A rule a field is shown by: what the answer to an earlier field of the form, itself
/// shown, has to be.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldCondition {
    /// The property of the earlier field.
    pub property_id: String,
    /// The value `operator` compares with: an option of a `select` or a `multiSelect`, or
    /// `"true"` (checked) or `"false"` (not checked) for a `checkbox`. Empty for `isEmpty`
    /// and `isNotEmpty`.
    #[serde(default)]
    pub equals_option_id: String,
    /// What is asked of the answer. Left out, `equals`.
    #[serde(default, skip_serializing_if = "ConditionOperator::is_equals")]
    pub operator: ConditionOperator,
}

impl FieldCondition {
    /// Whether `answer`, the one given to the earlier field, of the kind `kind`, is what
    /// the rule waits for. A checkbox not answered is not checked.
    pub(super) fn holds(&self, kind: PropertyType, answer: Option<PropertyValueRef<'_>>) -> bool {
        let wanted = self.equals_option_id.as_str();
        let is_the_value = || {
            let text = answer.and_then(|answer| answer.0.as_str()).unwrap_or("");
            match (kind, wanted) {
                (PropertyType::Checkbox, "false") => text != "true",
                _ => text == wanted,
            }
        };
        let is_empty = || answer.is_none_or(|answer| is_blank(kind, answer));
        match self.operator {
            ConditionOperator::Equals => is_the_value(),
            ConditionOperator::NotEquals => !is_the_value(),
            ConditionOperator::Includes => answer
                .and_then(|answer| answer.0.as_array())
                .is_some_and(|choices| choices.iter().any(|choice| choice == wanted)),
            ConditionOperator::IsEmpty => is_empty(),
            ConditionOperator::IsNotEmpty => !is_empty(),
        }
    }

    /// What has become of the rule as the board's properties are `definitions`, `asked`
    /// telling how an earlier field asks for a property, if one does.
    pub(super) fn standing(
        &self,
        asked: impl Fn(&str) -> Option<Asked>,
        definitions: &[CardPropertyDefinition],
    ) -> Standing {
        let source = asked_definition(definitions, &self.property_id)
            .filter(|source| self.operator.is_asked_of(source.property_type))
            .zip(asked(&self.property_id));
        let Some((source, asked)) = source else {
            return Standing::Never;
        };
        let names_a_value = if self.operator.takes_value() {
            is_value_of(source, &self.equals_option_id)
        } else {
            self.equals_option_id.is_empty()
        };
        match self.operator {
            _ if names_a_value => Standing::Live,
            // No value is no option that went: a question without an answer has it.
            ConditionOperator::NotEquals if !self.equals_option_id.is_empty() => match asked {
                Asked::Always => Standing::Always,
                Asked::AtTimes => Standing::WhileShown,
            },
            _ => Standing::Never,
        }
    }
}

/// How a field asks for its property, as far as a rule on it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Asked {
    /// The field is always shown.
    Always,
    /// The field has rules of its own: at times it is hidden, and no rule on it holds.
    AtTimes,
}

impl Asked {
    /// How a field shown by `rules` asks.
    pub(super) fn by<'r>(mut rules: impl Iterator<Item = &'r FieldCondition>) -> Self {
        if rules.next().is_none() {
            Self::Always
        } else {
            Self::AtTimes
        }
    }
}

/// What a rule says once the board's properties changed after it was set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    /// What it said: it names an earlier field and a value of it.
    Live,
    /// That the answer is not an option which is gone, of a field that is always shown: it
    /// never is.
    Always,
    /// The same of a field that is hidden at times: that the field is shown, which is what
    /// the rule asks as it is.
    WhileShown,
    /// Something no answer can be any more.
    Never,
}

/// Whether an answer says nothing: `null`, an empty text, a `multiSelect` with no choice,
/// or a checkbox that is not checked. A list is the answer of a `multiSelect` alone: an
/// empty one to a question of another kind is no answer of its kind, and is refused
/// ([`check_value`](super::settings_check::check_value)) rather than taken as none.
pub(super) fn is_blank(kind: PropertyType, value: PropertyValueRef<'_>) -> bool {
    match value.0 {
        Value::Null => true,
        Value::String(text) => {
            text.trim().is_empty() || (kind == PropertyType::Checkbox && text == "false")
        }
        Value::Array(items) => kind == PropertyType::MultiSelect && items.is_empty(),
        _ => false,
    }
}

impl FormField {
    /// The rules it is shown by, `showWhen` first; none for a field always shown.
    pub(super) fn rules(&self) -> impl Iterator<Item = &FieldCondition> {
        self.show_when.iter().chain(&self.conditions)
    }

    /// The field with only the rules that still say something as the board's properties are
    /// `definitions`, `asked` telling how an earlier field asks for a property, if one does;
    /// `None` for one that no answer can show any more. A rule that always holds goes, and
    /// where any rule is enough takes the others with it; one that never holds hides the
    /// field where all must, and goes where any is enough while another is left. The web
    /// app's editor settles the rules alike (`form-rules.ts`).
    pub(super) fn as_the_board_is(
        &self,
        asked: impl Fn(&str) -> Option<Asked>,
        definitions: &[CardPropertyDefinition],
    ) -> Option<Self> {
        let standing = |rule: &FieldCondition| rule.standing(&asked, definitions);
        let some = |wanted: Standing| self.rules().any(|rule| standing(rule) == wanted);
        let always = self.condition_mode == ConditionMode::Any && some(Standing::Always);
        let says =
            |rule: &FieldCondition| matches!(standing(rule), Standing::Live | Standing::WhileShown);
        let can_be_shown = match self.condition_mode {
            ConditionMode::All => !some(Standing::Never),
            ConditionMode::Any => always || self.rules().any(says) || self.rules().next().is_none(),
        };
        if !can_be_shown {
            return None;
        }
        let keeps = |rule: &FieldCondition| !always && says(rule);
        Some(Self {
            show_when: self.show_when.clone().filter(|rule| keeps(rule)),
            conditions: self
                .conditions
                .iter()
                .filter(|rule| keeps(rule))
                .cloned()
                .collect(),
            ..self.clone()
        })
    }
}

#[cfg(test)]
mod tests;
