//! Validation for cross-board and two-way `relation` property pairing metadata.

use super::{CardPropertyDefinition, CardPropertyError, PropertyType};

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

/// Clears cross-board relation pairing identifiers before sending a container over a public link.
pub(crate) fn hide_cross_board_pairings(
    properties: &mut [CardPropertyDefinition],
    container_id: &str,
) {
    for prop in properties {
        if prop
            .paired_board_id
            .as_deref()
            .is_some_and(|id| id != container_id)
        {
            prop.paired_board_id = None;
            prop.paired_property_id = None;
        }
    }
}
