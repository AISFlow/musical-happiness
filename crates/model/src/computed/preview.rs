//! What a formula would come to on a board before it is stored ([`BoardSource::preview`]),
//! for an editor that shows it as it is written.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{BoardSource, ComputedPlan};
use crate::card_property::{CardPropertyDefinition, CardPropertyError, PropertyType};
use crate::formula::{Clock, ComputedValue, FormulaError, FormulaErrorKind, FormulaType};

/// How many cards a preview shows the formula's value of: the board's oldest.
pub const FORMULA_PREVIEW_CARDS: usize = 20;

/// The identifier a formula that is not yet a property of the board is previewed as.
const PREVIEWED: &str = "formula-preview";

/// A formula to preview on a board: the text, and the property it would be the formula
/// of (left out for a property that is not there yet).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FormulaPreviewRequest {
    /// The formula property whose formula it would be; left out for a new property.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub property_id: Option<String>,
    /// The formula, as it is written.
    pub formula: String,
}

/// What a formula comes to on a board: its type and its value on the board's oldest
/// cards ([`FORMULA_PREVIEW_CARDS`] of them, those where it comes to something), or what
/// is wrong with it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FormulaPreview {
    /// The type the formula comes to; left out where it is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub value_type: Option<FormulaType>,
    /// What is wrong with it, and where; left out where nothing is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub error: Option<FormulaError>,
    /// Its value by card identifier, for the cards where it comes to something.
    pub values: BTreeMap<String, ComputedValue>,
}

impl BoardSource {
    /// What `request`'s formula would come to on the board, for a reader whose clock is
    /// `clock`.
    ///
    /// # Errors
    ///
    /// Returns [`CardPropertyError::TooManyComputedProperties`] when previewing a new
    /// formula property (`property_id` omitted) on a board already at its computed-property
    /// cap.
    pub fn preview(
        &self,
        request: &FormulaPreviewRequest,
        clock: Clock<'_>,
    ) -> Result<FormulaPreview, CardPropertyError> {
        let refused = |error: FormulaError| {
            Ok(FormulaPreview {
                error: Some(error),
                ..FormulaPreview::default()
            })
        };
        let mut definitions = self.definitions.clone();
        let id = if let Some(id) = request.property_id.as_deref() {
            let Some(definition) = definitions
                .iter_mut()
                .find(|definition| definition.id == id)
                .filter(|definition| definition.property_type == PropertyType::Formula)
            else {
                return refused(FormulaError::at(FormulaErrorKind::UnknownProperty, 0));
            };
            definition.formula = Some(request.formula.clone());
            id.to_owned()
        } else {
            definitions.push(CardPropertyDefinition {
                formula: Some(request.formula.clone()),
                ..CardPropertyDefinition::new(PREVIEWED, "", PropertyType::Formula)
            });
            PREVIEWED.to_owned()
        };
        let plan = match ComputedPlan::of(&definitions) {
            Ok(plan) => plan,
            Err(CardPropertyError::InvalidFormula { id: of, error }) if of == id => {
                return refused(error);
            }
            Err(CardPropertyError::ComputedCycle { .. }) => {
                return refused(FormulaError::at(FormulaErrorKind::Cycle, 0));
            }
            Err(error @ CardPropertyError::TooManyComputedProperties { .. }) => {
                return Err(error);
            }
            Err(_) => {
                return refused(FormulaError::at(FormulaErrorKind::UnsupportedProperty, 0));
            }
        };
        let shown = BoardSource {
            definitions,
            ..self.clone()
        };
        let mut values = BTreeMap::new();
        if let Ok(computed) = shown.evaluate(clock) {
            for card in self.cards.iter().take(FORMULA_PREVIEW_CARDS) {
                if let Some(value) = computed.cards.get(&card.id).and_then(|of| of.get(&id)) {
                    values.insert(card.id.clone(), value.clone());
                }
            }
        }
        Ok(FormulaPreview {
            value_type: plan.type_of(&id),
            error: None,
            values,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computed::MAX_COMPUTED_PROPERTIES;

    #[test]
    fn preview_returns_typed_error_when_exceeding_max_computed_properties() {
        let definitions = (0..MAX_COMPUTED_PROPERTIES)
            .map(|idx| CardPropertyDefinition {
                formula: Some("1".to_owned()),
                ..CardPropertyDefinition::new(
                    format!("f{idx}"),
                    format!("F{idx}"),
                    PropertyType::Formula,
                )
            })
            .collect();
        let source = BoardSource {
            definitions,
            ..BoardSource::default()
        };
        let request = FormulaPreviewRequest {
            formula: "1 + 1".to_owned(),
            property_id: None,
        };
        let err = source
            .preview(
                &request,
                Clock {
                    now: 0,
                    zone: &jiff::tz::TimeZone::UTC,
                },
            )
            .expect_err("must reject exceeding MAX_COMPUTED_PROPERTIES");
        assert_eq!(
            err,
            CardPropertyError::TooManyComputedProperties {
                limit: MAX_COMPUTED_PROPERTIES,
            }
        );
    }
}
