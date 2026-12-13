//! Errors raised when validating card property definitions or per-card values.

use thiserror::Error;

use super::PropertyType;
use crate::date_value::DateValueError;
use crate::formula::FormulaError;
use crate::relation::RelationLinkError;

/// Reasons card property data is rejected before it is stored.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CardPropertyError {
    /// The properties of a block are not a JSON object.
    #[error("card properties must be an object of property values")]
    ValuesNotObject,
    /// A property value is neither a string, nor a list of strings, nor a date value,
    /// nor a list of relation links, nor `null`.
    #[error(
        "a card property value must be a string, a list of strings, a date value or a list of relation links"
    )]
    InvalidValue {
        /// The identifier of the property.
        id: String,
    },
    /// A property value is an object that is no date value.
    #[error("a card property date value is refused: {reason}")]
    InvalidDateValue {
        /// The identifier of the property.
        id: String,
        /// What is wrong with it.
        reason: DateValueError,
    },
    /// A property value is a list containing an invalid relation link object.
    #[error("a card property relation link is refused: {reason}")]
    InvalidRelationLink {
        /// The identifier of the property.
        id: String,
        /// What is wrong with it.
        reason: RelationLinkError,
    },
    /// The value of a date property is not a date value.
    #[error("a date property value must be a date value or null")]
    NotADateValue {
        /// The identifier of the property.
        id: String,
    },
    /// A date value is the value of a property that is no date.
    #[error("a non-date property cannot hold a date value")]
    DateValueOfOtherProperty {
        /// The identifier of the property.
        id: String,
    },
    /// A list of relation links is the value of a property that is no card relation.
    #[error("a non-relation property cannot hold a list of relation links")]
    RelationValueOfOtherProperty {
        /// The identifier of the property.
        id: String,
    },
    /// A property definition has no `id`, or one that is empty.
    #[error("card property definition {position} needs a non-empty string as id")]
    MissingId {
        /// Which definition of the list it is, counted from 1.
        position: usize,
    },
    /// Two property definitions have the same `id`.
    #[error("two card property definitions have the id {id:?}")]
    DuplicateId {
        /// The identifier that is there twice.
        id: String,
    },
    /// An option of a property definition has an empty `id`.
    #[error("option {position} of card property {id:?} needs a non-empty string as id")]
    MissingOptionId {
        /// The identifier of the property definition.
        id: String,
        /// Which option of the definition it is, counted from 1.
        position: usize,
    },
    /// Two options of a property definition share the same `id`.
    #[error("two options of card property {id:?} have the id {option_id:?}")]
    DuplicateOptionId {
        /// The identifier of the property definition.
        id: String,
        /// The option identifier that is there twice.
        option_id: String,
    },
    /// A definition has a member its kind has none of (`formula`, `rollup`,
    /// `deadlineTzMode`).
    #[error("card property {id:?} is a {kind}, which has no {member}")]
    MemberOfAnotherKind {
        /// The identifier of the property.
        id: String,
        /// Its kind.
        kind: PropertyType,
        /// The member it has no business with.
        member: &'static str,
    },
    /// The formula of a property is refused: it cannot be read, names what is not
    /// there, reads what a formula does not, or mixes types.
    #[error("the formula of card property {id:?} is refused: {error}")]
    InvalidFormula {
        /// The identifier of the property.
        id: String,
        /// What is wrong, and where.
        error: FormulaError,
    },
    /// The rollup of a property gathers what it cannot.
    #[error("the rollup of card property {id:?} is refused: {reason}")]
    InvalidRollup {
        /// The identifier of the property.
        id: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// Computed properties read each other's values in a circle.
    #[error("card properties {ids:?} read each other's values in a circle")]
    ComputedCycle {
        /// The properties of the circle, the first again at its end.
        ids: Vec<String>,
    },
    /// A board defines more computed properties (formulas and rollups combined) than one
    /// board may hold.
    #[error("a board may have at most {limit} computed properties")]
    TooManyComputedProperties {
        /// The maximum number of computed properties allowed on one board.
        limit: usize,
    },
    /// A card is given a value of a property the server computes.
    #[error("a computed card property is written by the server")]
    ComputedValue {
        /// The identifier of the property.
        id: String,
    },
    /// The value of a typed property (`number`, `email`, `url`, `checkbox`, `select`,
    /// `multiSelect`, `person`, `multiPerson`) does not match that property's rules.
    #[error("a card property value must be {expected}")]
    InvalidTypedValue {
        /// The identifier of the property.
        id: String,
        /// Expected format description.
        expected: &'static str,
    },
    /// A property definition's `name` exceeds [`super::PROPERTY_NAME_MAX_CHARS`].
    #[error("card property {id:?} name is at most {limit} characters")]
    NameTooLong {
        /// The identifier of the property definition.
        id: String,
        /// Zero-based index of the definition in `cardProperties` / `updatedCardProperties`.
        index: usize,
        /// The maximum number of characters allowed.
        limit: usize,
    },
    /// A reciprocal `pairedPropertyNames` entry exceeds [`super::PROPERTY_NAME_MAX_CHARS`].
    #[error("paired property {id:?} name is at most {limit} characters")]
    PairedNameTooLong {
        /// The source property identifier key in `pairedPropertyNames`.
        id: String,
        /// The maximum number of characters allowed.
        limit: usize,
    },
    /// Relation pairing metadata (`pairedBoardId`, `pairedPropertyId`) is invalid.
    #[error("card property {id:?} relation pairing is invalid: {detail}")]
    InvalidRelationPairing {
        /// The identifier of the property definition.
        id: String,
        /// Explanation of what is invalid.
        detail: &'static str,
    },
}
