//! Card property definitions (`cardProperties`) and per-card property values
//! (`fields.properties`: text, list of texts, date, relation links, or `null`).
//! Anything else is refused before it is stored so one member cannot break a board.

mod error;
mod one_value;
mod options;
mod pairing;
mod people;
mod property_type;
mod text_checks;

pub use error::CardPropertyError;
pub(crate) use one_value::check_value_of;
pub use options::{ParsePropertyColorError, PropertyColor, PropertyOption};
pub(crate) use pairing::hide_cross_board_pairings;
pub use people::{PersonProperties, assigned_users};
pub(crate) use text_checks::is_email_entry;

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use one_value::check_value_kind;
pub use property_type::{ParsePropertyTypeError, PropertyType};

use crate::block::CARD_VALUES_FIELD;
use crate::computed::{ComputedPlan, MAX_COMPUTED_PROPERTIES, RollupSettings};
use crate::date_value::check_date_value;
use crate::json_types::PropertyValueRef;
use crate::refusal::{RefusalReason, Refusals};
use crate::relation::parse_relation_link;
use crate::scheduling::deadline::DeadlineTzMode;
use crate::{JsonMap, JsonMapMut, JsonMapRef};

/// The `type` of a property definition whose values are date values.
pub const DATE_PROPERTY_TYPE: &str = "date";
/// Maximum characters of a board card property or imported column name.
pub const PROPERTY_NAME_MAX_CHARS: usize = 200;

/// A property definition of a board's cards (`Container::card_properties`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardPropertyDefinition {
    /// The property's identifier on its board; non-empty and unique on the board.
    #[serde(default)]
    pub id: String,
    /// Property display name (at most 200 characters); empty when omitted.
    #[serde(default)]
    #[schema(max_length = 200)]
    pub name: String,
    /// Kind of values cards hold (`text` when omitted).
    #[serde(default, rename = "type")]
    pub property_type: PropertyType,
    /// Selectable options for `select` / `multiSelect` (empty when omitted).
    #[serde(default)]
    pub options: Vec<PropertyOption>,
    /// Target board ID for a cross-board or two-way `relation` property.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub paired_board_id: Option<String>,
    /// Reciprocal `relation` property ID on `pairedBoardId` when two-way sync is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub paired_property_id: Option<String>,
    /// Computed expression (`prop("Budget") - prop("Spent")`); only on `formula` properties.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub formula: Option<String>,
    /// Rollup configuration; only on `rollup` properties.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub rollup: Option<RollupSettings>,
    /// Deadline time zone mode (`local`, `utc`, `aoe`); only on `date` properties.
    #[serde(default, skip_serializing_if = "DeadlineTzMode::is_local")]
    pub deadline_tz_mode: DeadlineTzMode,
}

impl CardPropertyDefinition {
    /// Constructs a [`CardPropertyDefinition`] with no options.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        property_type: PropertyType,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            property_type,
            ..Self::default()
        }
    }

    /// Whether any string of the definition or its options contains `U+0000`.
    #[must_use]
    pub(crate) fn holds_nul(&self) -> bool {
        self.id.contains('\0')
            || self.name.contains('\0')
            || self.options.iter().any(PropertyOption::holds_nul)
            || self
                .formula
                .as_ref()
                .is_some_and(|text| text.contains('\0'))
            || pairing::holds_nul(self)
            || self.rollup.as_ref().is_some_and(|rollup| {
                rollup
                    .property_id
                    .as_ref()
                    .is_some_and(|id| id.contains('\0'))
            })
    }

    /// The member of the definition its kind has none of, if it has one: a formula of
    /// any but a `formula` property, a rollup of any but a `rollup` one, and a deadline
    /// time zone of any but a `date` one.
    fn member_of_another_kind(&self) -> Option<&'static str> {
        let kind = self.property_type;
        if self.formula.is_some() && kind != PropertyType::Formula {
            Some("formula")
        } else if self.rollup.is_some() && kind != PropertyType::Rollup {
            Some("rollup")
        } else if !self.deadline_tz_mode.is_local() && kind != PropertyType::Date {
            Some("deadlineTzMode")
        } else {
            None
        }
    }
}

/// Checks the property values of a card: each is a string, a list of strings, a date
/// value, a list of relation links, or `null`. Whether a date or relation value belongs
/// to a property of that kind is for [`validate_card_property_kinds`], which needs the
/// board's definitions.
///
/// # Errors
///
/// Returns [`CardPropertyError::InvalidValue`] for the first value of another shape,
/// [`CardPropertyError::InvalidDateValue`] for an object that is no date value, and
/// [`CardPropertyError::InvalidRelationLink`] for an invalid relation link object.
pub fn validate_card_property_values<'v>(
    values: impl Into<JsonMapRef<'v>>,
) -> Result<(), CardPropertyError> {
    let mut members = values.into().0.iter();
    members.try_for_each(|(id, value)| check_property_value(id, value))
}

/// Checks the value of one property of a card.
fn check_property_value(id: &str, value: &Value) -> Result<(), CardPropertyError> {
    match value {
        Value::Null | Value::String(_) => Ok(()),
        Value::Array(items) if items.iter().all(Value::is_string) => Ok(()),
        Value::Array(items) if items.iter().all(Value::is_object) => {
            for item in items {
                parse_relation_link(item).map_err(|reason| {
                    CardPropertyError::InvalidRelationLink {
                        id: id.to_owned(),
                        reason,
                    }
                })?;
            }
            Ok(())
        }
        Value::Object(date) => {
            check_date_value(date).map_err(|reason| CardPropertyError::InvalidDateValue {
                id: id.to_owned(),
                reason,
            })
        }
        _ => Err(CardPropertyError::InvalidValue { id: id.to_owned() }),
    }
}

/// Checks the property values a request carries as its member `member` (`properties`
/// of a card, `updatedProperties` of a patch), as [`validate_card_property_values`]
/// does, and tells of every value that is refused, not the first alone.
///
/// # Errors
///
/// Returns every value of another shape, each at `/<member>/<property>`.
pub(crate) fn check_card_property_values(values: &JsonMap, member: &str) -> Result<(), Refusals> {
    check_card_property_values_except(values, &[], member)
}

pub(crate) fn check_card_property_values_except(
    values: &JsonMap,
    skipped: &[String],
    member: &str,
) -> Result<(), Refusals> {
    let mut refused = Refusals::new();
    for (id, value) in values.iter().filter(|(id, _)| !skipped.contains(id)) {
        if let Err(error) = check_property_value(id, value) {
            refused.refuse_within(member, id, RefusalReason::Invalid, error.to_string());
        }
    }
    refused.into_result()
}

/// Checks that the date values of a card are the values of its board's date properties,
/// that a date property has a date value or `null`, and that a list of relation link
/// objects is only the value of a relation property. A value of a property the board
/// does not define is neither a date value nor a relation link list.
///
/// # Errors
///
/// Returns [`CardPropertyError::NotADateValue`],
/// [`CardPropertyError::DateValueOfOtherProperty`], or
/// [`CardPropertyError::RelationValueOfOtherProperty`] for the first value in the wrong
/// place.
pub fn validate_card_property_kinds<'v>(
    values: impl Into<JsonMapRef<'v>>,
    definitions: &[CardPropertyDefinition],
) -> Result<(), CardPropertyError> {
    values.into().0.iter().try_for_each(|(id, value)| {
        let definition = definitions.iter().find(|def| def.id == *id);
        check_value_kind(id, PropertyValueRef(value), definition)
    })
}

fn check_typed_property_value(
    definition: &CardPropertyDefinition,
    value: &Value,
) -> Result<(), CardPropertyError> {
    if value.is_null() {
        return Ok(());
    }
    if definition.property_type.is_computed() {
        return Err(CardPropertyError::ComputedValue {
            id: definition.id.clone(),
        });
    }
    let bad = |expected: &'static str| {
        Err(CardPropertyError::InvalidTypedValue {
            id: definition.id.clone(),
            expected,
        })
    };
    match definition.property_type {
        PropertyType::Number => match value.as_str() {
            Some(text) if text_checks::is_number_entry(text) => Ok(()),
            _ => bad("a number text or empty string"),
        },
        PropertyType::Email => match value.as_str() {
            Some(text) if is_email_entry(text) => Ok(()),
            _ => bad("an email address or empty string"),
        },
        PropertyType::Url => match value.as_str() {
            Some(text) if text_checks::is_url_entry(text) => Ok(()),
            _ => bad("a URL without whitespace or empty string"),
        },
        PropertyType::Checkbox => match value.as_str() {
            Some("" | "true" | "false") => Ok(()),
            _ => bad("\"true\", \"false\" or empty string"),
        },
        PropertyType::Select => match value.as_str() {
            Some(text)
                if text.is_empty() || definition.options.iter().any(|opt| opt.id == text) =>
            {
                Ok(())
            }
            _ => bad("one of the property's option IDs or empty string"),
        },
        PropertyType::MultiSelect => match value {
            Value::String(text) if text.is_empty() => Ok(()),
            Value::Array(items)
                if items.iter().all(|item| {
                    item.as_str().is_some_and(|text| {
                        text.is_empty() || definition.options.iter().any(|opt| opt.id == text)
                    })
                }) =>
            {
                Ok(())
            }
            _ => bad("a list of the property's option IDs"),
        },
        PropertyType::Person => match value.as_str() {
            Some(_) => Ok(()),
            None => bad("a user ID or empty string"),
        },
        PropertyType::MultiPerson => match value {
            Value::String(text) if text.is_empty() => Ok(()),
            Value::Array(items) if items.iter().all(Value::is_string) => Ok(()),
            _ => bad("a list of user IDs"),
        },
        PropertyType::Date
        | PropertyType::Relation
        | PropertyType::Text
        | PropertyType::Phone
        | PropertyType::File
        | PropertyType::CreatedTime
        | PropertyType::CreatedBy
        | PropertyType::UpdatedTime
        | PropertyType::UpdatedBy
        | PropertyType::Formula
        | PropertyType::Rollup => Ok(()),
    }
}

/// Whether a value is a non-empty list of relation link objects.
fn is_relation_links_array(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|items| !items.is_empty() && items.iter().all(Value::is_object))
}

/// Sets to `null` the values that no longer fit the kind of their property: those of a
/// property that became or stopped being a date, stopped being a relation, or that the
/// board no longer defines while holding a date or relation link value. For what is
/// copied from stored cards, which may be older than a change of the definitions.
/// Returns how many were cleared.
pub fn clear_values_of_another_kind<'v>(
    values: impl Into<JsonMapMut<'v>>,
    definitions: &[CardPropertyDefinition],
) -> usize {
    let mut cleared = 0;
    for (id, value) in values.into().0 {
        let definition = definitions.iter().find(|def| def.id == *id);
        let is_date = definition.is_some_and(|def| def.property_type == PropertyType::Date);
        let is_computed = definition.is_some_and(|def| def.property_type.is_computed());
        // A value of another kind; a malformed one is left to be refused.
        let mut other_kind = is_computed && !value.is_null();
        other_kind |= match value {
            Value::Object(_) => !is_date,
            Value::String(_) => is_date,
            Value::Array(_) => {
                is_date
                    || (is_relation_links_array(value)
                        && !definition
                            .is_some_and(|def| def.property_type == PropertyType::Relation))
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => false,
        };
        if !other_kind
            && let Some(def) = definition
            && !matches!(
                def.property_type,
                PropertyType::Date | PropertyType::Relation
            )
            && check_property_value(id, value).is_ok()
        {
            if def.property_type == PropertyType::MultiSelect
                && let Value::Array(items) = value
            {
                let before = items.len();
                items.retain(|item| {
                    item.as_str()
                        .is_some_and(|opt_id| def.options.iter().any(|opt| opt.id == opt_id))
                });
                if items.len() != before {
                    cleared += 1;
                }
            } else if check_typed_property_value(def, value).is_err() {
                other_kind = true;
            }
        }
        if other_kind {
            *value = Value::Null;
            cleared += 1;
        }
    }
    cleared
}

/// Checks the `properties` among a block's fields, if there are any: a JSON object of
/// valid property values.
///
/// # Errors
///
/// Returns [`CardPropertyError::ValuesNotObject`] if `properties` is there and is not an
/// object, or the error of [`validate_card_property_values`].
pub fn validate_block_properties(fields: &JsonMap) -> Result<(), CardPropertyError> {
    match fields.0.get(CARD_VALUES_FIELD) {
        None => Ok(()),
        Some(Value::Object(values)) => validate_card_property_values(values),
        Some(_) => Err(CardPropertyError::ValuesNotObject),
    }
}

/// Checks the card property definitions of a board: each is well-formed
/// ([`validate_card_property_shapes`]), and its formulas and rollups read what is there
/// without a circle ([`ComputedPlan::of`]).
///
/// # Errors
///
/// Returns the error of [`validate_card_property_shapes`] or of [`ComputedPlan::of`].
pub fn validate_card_property_definitions(
    definitions: &[CardPropertyDefinition],
) -> Result<(), CardPropertyError> {
    validate_card_property_shapes(definitions)?;
    ComputedPlan::of(definitions).map(drop)
}

/// Checks each card property definition of a list on its own: each has a non-empty `id`
/// that no earlier one of the list has, each option within a definition a non-empty `id`
/// unique within it, and no definition a member its kind has none of. What a formula or a
/// rollup reads is the whole board's to say ([`validate_card_property_definitions`]).
///
/// # Errors
///
/// Returns [`CardPropertyError::MissingId`], [`CardPropertyError::DuplicateId`],
/// [`CardPropertyError::NameTooLong`], [`CardPropertyError::MissingOptionId`],
/// [`CardPropertyError::DuplicateOptionId`] or [`CardPropertyError::MemberOfAnotherKind`]
/// for the first offending definition or option.
pub fn validate_card_property_shapes(
    definitions: &[CardPropertyDefinition],
) -> Result<(), CardPropertyError> {
    let mut seen = HashSet::with_capacity(definitions.len());
    let mut computed_count = 0_usize;
    for (index, definition) in definitions.iter().enumerate() {
        if definition.id.is_empty() {
            return Err(CardPropertyError::MissingId {
                position: index + 1,
            });
        }
        if !seen.insert(definition.id.as_str()) {
            return Err(CardPropertyError::DuplicateId {
                id: definition.id.clone(),
            });
        }
        if definition.name.chars().count() > PROPERTY_NAME_MAX_CHARS {
            return Err(CardPropertyError::NameTooLong {
                id: definition.id.clone(),
                index,
                limit: PROPERTY_NAME_MAX_CHARS,
            });
        }
        pairing::check_definition_pairing(definition)?;
        if definition.property_type.is_computed() {
            computed_count += 1;
            if computed_count > MAX_COMPUTED_PROPERTIES {
                return Err(CardPropertyError::TooManyComputedProperties {
                    limit: MAX_COMPUTED_PROPERTIES,
                });
            }
        }
        if let Some(member) = definition.member_of_another_kind() {
            return Err(CardPropertyError::MemberOfAnotherKind {
                id: definition.id.clone(),
                kind: definition.property_type,
                member,
            });
        }
        let mut seen_options = HashSet::with_capacity(definition.options.len());
        for (opt_idx, option) in definition.options.iter().enumerate() {
            if option.id.is_empty() {
                return Err(CardPropertyError::MissingOptionId {
                    id: definition.id.clone(),
                    position: opt_idx + 1,
                });
            }
            if !seen_options.insert(option.id.as_str()) {
                return Err(CardPropertyError::DuplicateOptionId {
                    id: definition.id.clone(),
                    option_id: option.id.clone(),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
