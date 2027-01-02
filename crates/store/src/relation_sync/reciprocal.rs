//! The other half of a pair of relations: its name, and its writing on the board it is on.

use std::collections::BTreeMap;

use fvoci_model::{CardPropertyDefinition, Container, PropertyType};

use super::refusal;
use crate::error::StoreError;

/// Writes the half of `prop` (a property of `after`) on `target`, the property
/// `target_prop_id` names, and returns the identifier of that half. A pair made anew
/// whose half is not there takes, rather than a second property, the half a pairing
/// undone before left on `target` (a relation back to `after`, paired with nothing,
/// named as this half would be), and `prop` is paired with it.
pub(super) fn pair_with_board(
    target: &mut Container,
    after: &mut Container,
    prop: &CardPropertyDefinition,
    target_prop_id: &str,
    (name, kept): (&ReciprocalName, bool),
) -> Result<String, StoreError> {
    let mut paired = target_prop_id.to_owned();
    if !kept
        && !target.card_properties.iter().any(|p| p.id == paired)
        && let Some(left) = target.card_properties.iter().find(|p| {
            p.property_type == PropertyType::Relation
                && p.paired_board_id.as_deref() == Some(after.id.as_str())
                && p.paired_property_id.is_none()
                && p.name == name.as_str()
        })
    {
        left.id.clone_into(&mut paired);
        if let Some(own) = after.card_properties.iter_mut().find(|p| p.id == prop.id) {
            own.paired_property_id = Some(paired.clone());
        }
    }
    let source = (after.id.as_str(), prop.id.as_str());
    ensure_reciprocal_property(&mut target.card_properties, &paired, name, source)?;
    Ok(paired)
}

/// The name a reciprocal property is given: one asked for by name renames the property
/// where it is there already, and the default only names a new one.
pub(super) enum ReciprocalName {
    /// Named in `pairedPropertyNames`.
    Asked(String),
    /// The source board's title, else the source property's name.
    Default(String),
}

impl ReciprocalName {
    fn as_str(&self) -> &str {
        match self {
            Self::Asked(name) | Self::Default(name) => name,
        }
    }
}

/// The name `paired_names` gives the reciprocal property of `source_prop`, if it gives one.
pub(super) fn custom_reciprocal_name<'a>(
    source_prop: &CardPropertyDefinition,
    paired_names: &'a BTreeMap<String, String>,
) -> Option<&'a str> {
    paired_names
        .get(&source_prop.id)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.contains('\0'))
}

/// The name of a new reciprocal property that `pairedPropertyNames` does not name: the
/// source board's title, else the source property's name, clamped to
/// [`fvoci_model::PROPERTY_NAME_MAX_CHARS`].
pub(super) fn default_reciprocal_name(
    source_board: &Container,
    source_prop: &CardPropertyDefinition,
) -> String {
    let title = source_board.title.trim();
    if !title.is_empty() {
        return title
            .chars()
            .take(fvoci_model::PROPERTY_NAME_MAX_CHARS)
            .collect();
    }
    let name = source_prop.name.trim();
    if !name.is_empty() {
        return name
            .chars()
            .take(fvoci_model::PROPERTY_NAME_MAX_CHARS)
            .collect();
    }
    "Related".to_owned()
}

pub(super) fn ensure_reciprocal_property(
    target_props: &mut Vec<CardPropertyDefinition>,
    target_prop_id: &str,
    name: &ReciprocalName,
    (source_board_id, source_prop_id): (&str, &str),
) -> Result<(), StoreError> {
    if let Some(existing) = target_props.iter_mut().find(|p| p.id == target_prop_id) {
        if existing.property_type != PropertyType::Relation {
            return Err(refusal(
                "updatedCardProperties",
                "pairedPropertyId targets a non-relation property on the paired board",
            ));
        }
        let paired_elsewhere = existing
            .paired_board_id
            .as_deref()
            .is_some_and(|b| b != source_board_id)
            || existing
                .paired_property_id
                .as_deref()
                .is_some_and(|p| p != source_prop_id);
        if paired_elsewhere {
            return Err(refusal(
                "updatedCardProperties",
                "pairedPropertyId is already paired with another property",
            ));
        }
        existing.paired_board_id = Some(source_board_id.to_owned());
        existing.paired_property_id = Some(source_prop_id.to_owned());
        if let ReciprocalName::Asked(asked) = name {
            existing.name.clone_from(asked);
        }
    } else {
        target_props.push(CardPropertyDefinition {
            paired_board_id: Some(source_board_id.to_owned()),
            paired_property_id: Some(source_prop_id.to_owned()),
            ..CardPropertyDefinition::new(target_prop_id, name.as_str(), PropertyType::Relation)
        });
    }
    Ok(())
}
