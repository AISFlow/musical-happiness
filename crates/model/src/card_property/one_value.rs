//! What a value has to be for the property it is the value of, asked of one value where
//! it lies: nothing is copied before it is known to be kept.

use serde_json::Value;

use super::{
    CardPropertyDefinition, CardPropertyError, PropertyType, check_property_value,
    check_typed_property_value, is_relation_links_array,
};
use crate::json_types::PropertyValueRef;

/// Checks one value as the value of `definition`: its shape, as
/// [`super::validate_card_property_values`] does, and its kind, as
/// [`super::validate_card_property_kinds`] does.
///
/// # Errors
///
/// Returns the error those two give for a card with this value alone.
pub(crate) fn check_value_of(
    definition: &CardPropertyDefinition,
    value: PropertyValueRef<'_>,
) -> Result<(), CardPropertyError> {
    check_property_value(&definition.id, value.0)?;
    check_value_kind(&definition.id, value, Some(definition))
}

/// [`super::validate_card_property_kinds`] for the value of the property `id`, which is
/// `definition` where the board defines it.
pub(super) fn check_value_kind(
    id: &str,
    PropertyValueRef(value): PropertyValueRef<'_>,
    definition: Option<&CardPropertyDefinition>,
) -> Result<(), CardPropertyError> {
    let is_of = |kind| definition.is_some_and(|def| def.property_type == kind);
    if is_of(PropertyType::Date) {
        return match value {
            Value::Null | Value::Object(_) => Ok(()),
            _ => Err(CardPropertyError::NotADateValue { id: id.to_owned() }),
        };
    }
    if value.is_object() {
        return Err(CardPropertyError::DateValueOfOtherProperty { id: id.to_owned() });
    }
    if is_relation_links_array(value) && !is_of(PropertyType::Relation) {
        return Err(CardPropertyError::RelationValueOfOtherProperty { id: id.to_owned() });
    }
    definition.map_or(Ok(()), |def| check_typed_property_value(def, value))
}
