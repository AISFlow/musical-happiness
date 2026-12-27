//! The properties of a board whose values the server computes for every card: formulas
//! ([`crate::formula`]) and rollups ([`RollupSettings`]), planned once per board
//! ([`ComputedPlan`]) in an order where each comes after every property it reads.
//!
//! The plan is made whenever a board is stored, so a board whose computed properties
//! read each other in a circle, name what is not there, or mix types is refused then;
//! and again whenever its cards are read with their computed values
//! ([`ComputedPlan::evaluate`]).

mod board;
mod linked;
mod preview;
mod rollup;

use std::collections::{HashMap, HashSet};

use crate::card_property::{CardPropertyDefinition, CardPropertyError, PropertyType};
use crate::formula::{self, Formula, FormulaErrorKind, FormulaType};

pub use board::{
    BoardCards, BoardComputed, BoardSource, COMPUTED_TEXT_BYTES, CardSource, ComputedCard,
};
use linked::Links;
pub use linked::{LINKED_CARDS_MAX, LinkedBoard, LinkedBoards, linked_card_ids, rolled_up_boards};
pub use preview::{FORMULA_PREVIEW_CARDS, FormulaPreview, FormulaPreviewRequest};
use rollup::RollupRead;
pub use rollup::{RollupAggregate, RollupSettings, RollupSource};

/// The most computed properties (formulas and rollups combined) a board may define,
/// keeping per-board evaluation work and payload size bounded.
pub const MAX_COMPUTED_PROPERTIES: usize = 50;

/// What the server computes for a board, in the order it computes it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ComputedPlan {
    steps: Vec<Step>,
    /// The type each computed property comes to, by its identifier.
    types: HashMap<String, FormulaType>,
    /// The rollups that are the least or the greatest of linked cards: a number, as their
    /// type says, or a date, as the property of the linked cards is when they are read. A
    /// formula reads them as the one of the two its operands take.
    bounds_of_linked: HashSet<String>,
}

/// One computed property of the plan.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    Formula {
        id: String,
        formula: Formula,
    },
    Rollup {
        id: String,
        settings: RollupSettings,
    },
}

impl Step {
    fn id(&self) -> &str {
        match self {
            Self::Formula { id, .. } | Self::Rollup { id, .. } => id,
        }
    }

    /// The linked cards it gathers from, if it is a rollup of such.
    fn links<'b>(&self, board: &BoardCards<'b>) -> Option<Links<'b>> {
        match self {
            Self::Rollup { settings, .. } if settings.source == RollupSource::Relation => {
                Some(Links::of(settings, board))
            }
            Self::Rollup { .. } | Self::Formula { .. } => None,
        }
    }
}

/// A computed property as read before its plan is made: what it reads.
struct Pending<'d> {
    definition: &'d CardPropertyDefinition,
    /// The identifiers of the properties it reads, in the order the formula names them.
    reads: Vec<String>,
    parsed: Option<formula::ParsedFormula>,
}

impl ComputedPlan {
    /// The plan of the board whose card properties are `definitions`: every formula read
    /// and checked, every rollup checked, in an order where each property comes after
    /// what it reads.
    ///
    /// # Errors
    ///
    /// Returns [`CardPropertyError::InvalidFormula`] for a formula that cannot be read,
    /// names a property that is not there (or a name two have), reads one a formula does
    /// not read, or mixes types; [`CardPropertyError::InvalidRollup`] for a rollup of
    /// what it cannot gather, or by a relation the board does not have (which property of
    /// linked cards it reads is not asked: theirs is another board, and one it is not
    /// there on comes to nothing); [`CardPropertyError::ComputedCycle`] where computed
    /// properties read each other in a circle; and
    /// [`CardPropertyError::TooManyComputedProperties`] past [`MAX_COMPUTED_PROPERTIES`].
    pub fn of(definitions: &[CardPropertyDefinition]) -> Result<Self, CardPropertyError> {
        let computed_count = definitions
            .iter()
            .filter(|definition| definition.property_type.is_computed())
            .count();
        if computed_count > MAX_COMPUTED_PROPERTIES {
            return Err(CardPropertyError::TooManyComputedProperties {
                limit: MAX_COMPUTED_PROPERTIES,
            });
        }
        let mut pending = Vec::with_capacity(computed_count);
        for definition in definitions {
            if let Some(read) = Self::pending(definitions, definition)? {
                pending.push(read);
            }
        }
        let order = Self::order(&pending)?;
        let mut plan = Self::default();
        for index in order {
            let Pending {
                definition, parsed, ..
            } = &pending[index];
            plan.plan_one(definitions, definition, parsed.clone())?;
        }
        Ok(plan)
    }

    /// Whether the board computes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// The type a computed property of the plan comes to.
    #[must_use]
    pub fn type_of(&self, id: &str) -> Option<FormulaType> {
        self.types.get(id).copied()
    }

    /// What a computed property reads, by identifier; `None` for any other.
    fn pending<'d>(
        definitions: &'d [CardPropertyDefinition],
        definition: &'d CardPropertyDefinition,
    ) -> Result<Option<Pending<'d>>, CardPropertyError> {
        match definition.property_type {
            PropertyType::Formula => {
                let Some(text) = definition
                    .formula
                    .as_deref()
                    .filter(|text| !text.trim().is_empty())
                else {
                    return Ok(Some(Pending {
                        definition,
                        reads: Vec::new(),
                        parsed: None,
                    }));
                };
                let parsed = formula::parse_references(text).map_err(|error| {
                    CardPropertyError::InvalidFormula {
                        id: definition.id.clone(),
                        error,
                    }
                })?;
                // A name that resolves to nothing is told of, with its place, when the
                // formula is checked.
                let reads = parsed
                    .references()
                    .iter()
                    .filter_map(|name| resolve(definitions, name).ok())
                    .map(|found| found.id.clone())
                    .collect();
                Ok(Some(Pending {
                    definition,
                    reads,
                    parsed: Some(parsed),
                }))
            }
            PropertyType::Rollup => Ok(Some(Pending {
                definition,
                // The property of linked cards is one of their board, not of this one.
                reads: definition
                    .rollup
                    .as_ref()
                    .filter(|settings| settings.source != RollupSource::Relation)
                    .and_then(|settings| settings.property_id.clone())
                    .into_iter()
                    .collect(),
                parsed: None,
            })),
            _ => Ok(None),
        }
    }

    /// The order the computed properties are planned in: each after those it reads.
    fn order(pending: &[Pending<'_>]) -> Result<Vec<usize>, CardPropertyError> {
        let index: HashMap<&str, usize> = pending
            .iter()
            .enumerate()
            .map(|(at, read)| (read.definition.id.as_str(), at))
            .collect();
        // 0: not seen, 1: on the path being walked, 2: planned.
        let mut state = vec![0_u8; pending.len()];
        let mut order = Vec::with_capacity(pending.len());
        for start in 0..pending.len() {
            if state[start] != 0 {
                continue;
            }
            // A walk of its own stack: as deep as the board has computed properties.
            let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
            state[start] = 1;
            while let Some((at, next)) = stack.pop() {
                let reads = &pending[at].reads;
                if let Some(read) = reads.get(next) {
                    stack.push((at, next + 1));
                    let Some(&target) = index.get(read.as_str()) else {
                        continue;
                    };
                    match state[target] {
                        0 => {
                            state[target] = 1;
                            stack.push((target, 0));
                        }
                        1 => {
                            let mut ids: Vec<String> = stack
                                .iter()
                                .map(|(on, _)| pending[*on].definition.id.clone())
                                .skip_while(|id| *id != pending[target].definition.id)
                                .collect();
                            ids.push(pending[target].definition.id.clone());
                            return Err(CardPropertyError::ComputedCycle { ids });
                        }
                        _ => {}
                    }
                } else {
                    state[at] = 2;
                    order.push(at);
                }
            }
        }
        Ok(order)
    }

    fn plan_one(
        &mut self,
        definitions: &[CardPropertyDefinition],
        definition: &CardPropertyDefinition,
        parsed: Option<formula::ParsedFormula>,
    ) -> Result<(), CardPropertyError> {
        let id = definition.id.clone();
        match definition.property_type {
            PropertyType::Formula => {
                let Some(parsed) = parsed else {
                    self.types.insert(id, FormulaType::Text);
                    return Ok(());
                };
                let check = |bound_of_linked: FormulaType| {
                    parsed.clone().check(|name| {
                        let found = resolve(definitions, name)?;
                        if found.id == definition.id {
                            return Err(FormulaErrorKind::Cycle);
                        }
                        if self.bounds_of_linked.contains(&found.id) {
                            return Ok((found.id.clone(), bound_of_linked));
                        }
                        let value_type = self
                            .read_type(found)
                            .ok_or(FormulaErrorKind::UnsupportedProperty)?;
                        Ok((found.id.clone(), value_type))
                    })
                };
                let formula = match check(FormulaType::Number) {
                    Err(error) if error.kind == FormulaErrorKind::TypeMismatch => {
                        check(FormulaType::Date).or(Err(error))
                    }
                    checked => checked,
                }
                .map_err(|error| CardPropertyError::InvalidFormula {
                    id: id.clone(),
                    error,
                })?;
                self.types.insert(id.clone(), formula.value_type());
                self.steps.push(Step::Formula { id, formula });
            }
            PropertyType::Rollup => {
                let Some(settings) = definition.rollup.clone() else {
                    self.types.insert(id, FormulaType::Number);
                    return Ok(());
                };
                let read = match settings.property_id.as_deref() {
                    None => RollupRead::Nothing,
                    Some(_) if settings.source == RollupSource::Relation => RollupRead::Linked,
                    Some(read) => definitions
                        .iter()
                        .find(|other| other.id == read)
                        .and_then(|other| self.read_type(other))
                        .map_or(RollupRead::Unreadable, RollupRead::Of),
                };
                let value_type = settings
                    .check_relation(definitions)
                    .and_then(|()| settings.value_type(read))
                    .map_err(|reason| CardPropertyError::InvalidRollup {
                        id: id.clone(),
                        reason,
                    })?;
                if settings.bounds_linked_cards() {
                    self.bounds_of_linked.insert(id.clone());
                }
                self.types.insert(id.clone(), value_type);
                self.steps.push(Step::Rollup { id, settings });
            }
            _ => {}
        }
        Ok(())
    }

    /// The type a formula or a rollup reads a property as; `None` for a kind neither
    /// reads (people, files, relations), whose values would name what the reader may
    /// not be shown.
    fn read_type(&self, definition: &CardPropertyDefinition) -> Option<FormulaType> {
        match definition.property_type {
            PropertyType::Number => Some(FormulaType::Number),
            PropertyType::Checkbox => Some(FormulaType::Bool),
            PropertyType::Date | PropertyType::CreatedTime | PropertyType::UpdatedTime => {
                Some(FormulaType::Date)
            }
            PropertyType::Text
            | PropertyType::Url
            | PropertyType::Email
            | PropertyType::Phone
            | PropertyType::Select
            | PropertyType::MultiSelect => Some(FormulaType::Text),
            PropertyType::Formula | PropertyType::Rollup => self.type_of(&definition.id),
            PropertyType::Person
            | PropertyType::MultiPerson
            | PropertyType::CreatedBy
            | PropertyType::UpdatedBy
            | PropertyType::File
            | PropertyType::Relation => None,
        }
    }
}

/// The zone of a time-zone setting: the zone it names, or UTC for none (`auto` with no
/// device to tell, or a name the bundled database does not know).
#[must_use]
pub fn zone_of(setting: &crate::TimeZone) -> jiff::tz::TimeZone {
    setting
        .name()
        .and_then(|name| jiff::tz::TimeZoneDatabase::bundled().get(name).ok())
        .unwrap_or(jiff::tz::TimeZone::UTC)
}

/// The property a formula names `name`: the one property of that name, or else the one
/// of that identifier.
fn resolve<'d>(
    definitions: &'d [CardPropertyDefinition],
    name: &str,
) -> Result<&'d CardPropertyDefinition, FormulaErrorKind> {
    let mut named = definitions
        .iter()
        .filter(|definition| definition.name == name);
    match (named.next(), named.next()) {
        (Some(found), None) => Ok(found),
        (Some(_), Some(_)) => Err(FormulaErrorKind::AmbiguousProperty),
        (None, _) => definitions
            .iter()
            .find(|definition| definition.id == name)
            .ok_or(FormulaErrorKind::UnknownProperty),
    }
}

#[cfg(test)]
mod tests;
