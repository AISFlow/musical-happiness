//! Validation for cross-board and two-way `relation` property pairing metadata.

use super::{CardPropertyDefinition, CardPropertyError, PropertyType};
use crate::computed::RollupSource;

/// Maximum character length for a paired property identifier.
const MAX_PAIRED_PROPERTY_ID_CHARS: usize = 128;

/// Checks that `paired_board_id` and `paired_property_id` are present only on `relation`
/// properties and are well-formed.
pub(super) fn check_definition_pairing(
    definition: &CardPropertyDefinition,
) -> Result<(), CardPropertyError> {
    let invalid = |detail: &'static str| {
        Err(CardPropertyError::InvalidRelationPairing {
            id: definition.id.clone(),
            detail,
        })
    };
    if definition.property_type != PropertyType::Relation {
        if definition.paired_board_id.is_some() || definition.paired_property_id.is_some() {
            return invalid(
                "pairedBoardId and pairedPropertyId are only allowed on relation properties",
            );
        }
        return Ok(());
    }
    if let Some(board_id) = &definition.paired_board_id
        && !crate::is_id(board_id)
    {
        return invalid("pairedBoardId must be a valid board identifier");
    }
    if let Some(prop_id) = &definition.paired_property_id {
        if definition.paired_board_id.is_none() {
            return invalid("pairedPropertyId requires pairedBoardId");
        }
        if prop_id.is_empty()
            || prop_id.contains('\0')
            || prop_id.chars().count() > MAX_PAIRED_PROPERTY_ID_CHARS
        {
            return invalid("pairedPropertyId must be a non-empty identifier");
        }
    }
    Ok(())
}

/// Whether the pairing identifiers of `definition` contain `U+0000`.
pub(super) fn holds_nul(definition: &CardPropertyDefinition) -> bool {
    [&definition.paired_board_id, &definition.paired_property_id]
        .into_iter()
        .flatten()
        .any(|id| id.contains('\0'))
}

/// Clears what `properties`, those of the container `container_id`, name of other boards,
/// before it goes over a public link or becomes a copy: the board and the property a
/// relation is paired with, and the property of its cards that a rollup by it reads. Such
/// a rollup comes to nothing and is of the type it was, so that what is left may be
/// stored.
pub(crate) fn hide_cross_board_pairings(
    properties: &mut [CardPropertyDefinition],
    container_id: &str,
) {
    let paired: Vec<String> = properties
        .iter()
        .filter(|prop| {
            prop.paired_board_id
                .as_deref()
                .is_some_and(|id| id != container_id)
        })
        .map(|prop| prop.id.clone())
        .collect();
    for prop in properties {
        if let Some(rollup) = &mut prop.rollup
            && rollup.source == RollupSource::Relation
            && rollup
                .relation_property_id
                .as_ref()
                .is_some_and(|relation| paired.contains(relation))
        {
            rollup.property_id = None;
        }
        if paired.contains(&prop.id) {
            prop.paired_board_id = None;
            prop.paired_property_id = None;
        }
    }
}
