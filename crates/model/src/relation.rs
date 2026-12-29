//! Card relations: a card property of the `type` `relation` whose value names other
//! cards of the same board, with a dependency kind and lag in calendar days.
//!
//! A value is `null` or a list of [`RelationLink`] objects
//! (`{"card": "<cardId>", "kind": "fs" | "ss" | "ff" | "sf", "lagDays": <i32>}`),
//! each naming a distinct other card, never the card itself, at most
//! [`RELATION_LIMIT`] of them. When omitted in a request, `kind` defaults to `"fs"` and
//! `lagDays` defaults to `0`; stored values always include all three fields normalized.
//! What this module checks needs nothing but the value; whether each identifier is a
//! card of the board is the store's to ask
//! ([`RelationProblem::NotACard`], [`RelationProblem::CardNotFound`]).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::BuildHasher;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::card_property::{CardPropertyDefinition, PropertyType};
use crate::{JsonMapMut, PropertyValue, RelationItem};

/// The most cards one relation value names.
pub const RELATION_LIMIT: usize = 50;

/// Minimum allowed lag in whole calendar days (`-10` years).
pub const RELATION_LAG_MIN: i32 = -3650;

/// Maximum allowed lag in whole calendar days (`+10` years).
pub const RELATION_LAG_MAX: i32 = 3650;

/// Dependency kind between a predecessor card and a successor card.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum RelationKind {
    /// Finish-to-start (default): successor starts after predecessor finishes.
    #[default]
    Fs,
    /// Start-to-start: successor starts after predecessor starts.
    Ss,
    /// Finish-to-finish: successor finishes after predecessor finishes.
    Ff,
    /// Start-to-finish: successor finishes after predecessor starts.
    Sf,
}

impl RelationKind {
    /// Wire string representation of this relation kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fs => "fs",
            Self::Ss => "ss",
            Self::Ff => "ff",
            Self::Sf => "sf",
        }
    }
}

impl fmt::Display for RelationKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a string names no known [`RelationKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("relation kind must be one of \"fs\", \"ss\", \"ff\" or \"sf\"")]
pub struct ParseRelationKindError(());

impl FromStr for RelationKind {
    type Err = ParseRelationKindError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "fs" => Ok(Self::Fs),
            "ss" => Ok(Self::Ss),
            "ff" => Ok(Self::Ff),
            "sf" => Ok(Self::Sf),
            _ => Err(ParseRelationKindError(())),
        }
    }
}

/// One entry in a card relation property value. Requests may omit `kind` (defaults to
/// `fs`) or `lagDays` (defaults to `0`); stored values always carry all three fields.
// Construct validated instances from JSON via `parse_relation_link`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RelationLink {
    /// Identifier of the related card on the same board.
    pub card: String,
    /// Dependency kind (`fs`, `ss`, `ff`, `sf`).
    pub kind: RelationKind,
    /// Lag in whole calendar days (`-3650..=3650`).
    #[schema(minimum = -3650, maximum = 3650)]
    pub lag_days: i32,
}

impl RelationLink {
    /// Creates a finish-to-start link with zero lag days.
    #[must_use]
    pub fn new(card: impl Into<String>) -> Self {
        Self {
            card: card.into(),
            kind: RelationKind::Fs,
            lag_days: 0,
        }
    }

    /// Serializes the link to its canonical 3-field JSON object (`card`, `kind`, `lagDays`).
    #[must_use]
    pub fn to_value(&self) -> PropertyValue {
        PropertyValue(serde_json::json!({
            "card": self.card,
            "kind": self.kind.as_str(),
            "lagDays": self.lag_days,
        }))
    }
}

/// Why a single JSON element is not a valid [`RelationLink`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RelationLinkError {
    /// The item is not a JSON object.
    #[error("a relation link must be an object with card, and optional kind and lagDays")]
    NotAnObject,
    /// The object contains an unrecognized field.
    #[error("unknown field in a relation link")]
    UnknownField {
        /// The unexpected field name.
        field: String,
    },
    /// The `card` field is missing, not a string, or empty.
    #[error("card must be a non-empty string")]
    MissingOrInvalidCard,
    /// The `kind` field is not one of `"fs"`, `"ss"`, `"ff"`, or `"sf"`.
    #[error("kind must be one of \"fs\", \"ss\", \"ff\" or \"sf\"")]
    InvalidKind,
    /// The `lagDays` field is not a whole integer in `RELATION_LAG_MIN..=RELATION_LAG_MAX`.
    #[error("lagDays must be an integer between {RELATION_LAG_MIN} and {RELATION_LAG_MAX}")]
    InvalidLagDays,
}

/// Validates and normalizes one item of a relation value as a [`RelationLink`].
///
/// Rejects non-objects (including legacy string card IDs), unknown fields, empty `card`,
/// unknown or non-string `kind`, and non-integer or out-of-range `lagDays`.
///
/// # Errors
///
/// Returns the [`RelationLinkError`] describing the first violation.
pub fn parse_relation_link<'v>(
    item: impl Into<RelationItem<'v>>,
) -> Result<RelationLink, RelationLinkError> {
    let Some(map) = item.into().0.as_object() else {
        return Err(RelationLinkError::NotAnObject);
    };
    for key in map.keys() {
        if !matches!(key.as_str(), "card" | "kind" | "lagDays") {
            return Err(RelationLinkError::UnknownField { field: key.clone() });
        }
    }
    let card = match map.get("card").and_then(Value::as_str) {
        None | Some("") => return Err(RelationLinkError::MissingOrInvalidCard),
        Some(card) => card,
    };
    let kind = match map.get("kind") {
        None => RelationKind::Fs,
        Some(Value::String(raw)) => raw
            .parse::<RelationKind>()
            .map_err(|_| RelationLinkError::InvalidKind)?,
        Some(_) => return Err(RelationLinkError::InvalidKind),
    };
    let lag_days = match map.get("lagDays") {
        None => 0,
        Some(Value::Number(number)) => {
            let Some(lag) = number.as_i64().and_then(|raw| i32::try_from(raw).ok()) else {
                return Err(RelationLinkError::InvalidLagDays);
            };
            if !(RELATION_LAG_MIN..=RELATION_LAG_MAX).contains(&lag) {
                return Err(RelationLinkError::InvalidLagDays);
            }
            lag
        }
        Some(_) => return Err(RelationLinkError::InvalidLagDays),
    };
    Ok(RelationLink {
        card: card.to_owned(),
        kind,
        lag_days,
    })
}

/// Extracts the `card` identifier string from a stored relation link JSON object, if present.
#[must_use]
pub fn relation_link_card<'v>(item: impl Into<RelationItem<'v>>) -> Option<&'v str> {
    item.into().0.as_object()?.get("card")?.as_str()
}

/// Converts a slice of [`RelationLink`] values into a normalized JSON array.
#[must_use]
pub fn relation_links_to_value(links: &[RelationLink]) -> PropertyValue {
    PropertyValue(links.iter().map(|link| link.to_value().0).collect())
}

/// What is wrong with a relation value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationProblem {
    /// The value is neither `null` nor a list of valid relation link objects.
    NotAList,
    /// The value names the card it is the value of.
    ToItself,
    /// The value names a card twice (even with different kinds or lag).
    Repeated,
    /// The value names more than [`RELATION_LIMIT`] cards, and one the value it replaces
    /// did not name.
    TooMany,
    /// The value names a block of the board that is no card.
    NotACard,
    /// The value names no card of the board, in the trash or out of it: there is none
    /// of that identifier, or it is another board's. The two are not told apart.
    CardNotFound,
    /// Adding or updating the relation on a Gantt dependency property would close a
    /// directed cycle (`A -> ... -> A`) among live cards on the board.
    Cycle,
}

/// A relation value that is refused, with the property it is the value of.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{}", message(.property, *.problem))]
pub struct RelationError {
    /// The identifier of the property.
    pub property: String,
    /// What is wrong with the value.
    pub problem: RelationProblem,
}

fn message(property: &str, problem: RelationProblem) -> String {
    match problem {
        RelationProblem::NotAList => format!(
            "the value of card relation {property:?} must be a list of relation links or null"
        ),
        RelationProblem::ToItself => format!("card relation {property:?} names the card itself"),
        RelationProblem::Repeated => format!("card relation {property:?} names a card twice"),
        RelationProblem::TooMany => {
            format!("card relation {property:?} names more than {RELATION_LIMIT} cards")
        }
        RelationProblem::NotACard => {
            format!("card relation {property:?} names a block of the board that is no card")
        }
        RelationProblem::CardNotFound => {
            format!("card relation {property:?} names a card that is not on the board")
        }
        RelationProblem::Cycle => {
            format!("card relation {property:?} would create a dependency cycle")
        }
    }
}

impl RelationError {
    /// The refusal of the value of `property`.
    #[must_use]
    pub fn new(property: &str, problem: RelationProblem) -> Self {
        Self {
            property: property.to_owned(),
            problem,
        }
    }
}

/// The identifiers of the relation properties among a board's definitions.
#[must_use]
pub fn relation_property_ids(definitions: &[CardPropertyDefinition]) -> HashSet<&str> {
    definitions
        .iter()
        .filter(|definition| {
            !definition.id.is_empty() && definition.property_type == PropertyType::Relation
        })
        .map(|definition| definition.id.as_str())
        .collect()
}

/// Checks a relation value of the card `card_id` that a write gives it, and returns the
/// normalized links it names (`None` for `null`). `had` is what card identifiers the
/// value it replaces named: a value over [`RELATION_LIMIT`], stored before the rules,
/// may be written again with any of its cards left out or in another order, and is
/// refused once it names one it did not.
///
/// # Errors
///
/// Returns the [`RelationError`] of the first rule the value breaks: not `null` or a
/// list of valid relation link objects, more than [`RELATION_LIMIT`] links with one
/// `had` lacks, the card itself, or a card named twice (regardless of kind).
pub fn check_relation_value<S: BuildHasher>(
    card_id: &str,
    property: &str,
    value: &PropertyValue,
    had: &HashSet<&str, S>,
) -> Result<Option<Vec<RelationLink>>, RelationError> {
    let refuse = |problem| Err(RelationError::new(property, problem));
    let items = match &value.0 {
        Value::Null => return Ok(None),
        Value::Array(items) => items,
        Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_) => {
            return refuse(RelationProblem::NotAList);
        }
    };
    let mut links = Vec::with_capacity(items.len());
    for item in items {
        let Ok(link) = parse_relation_link(item) else {
            return refuse(RelationProblem::NotAList);
        };
        links.push(link);
    }
    if links.len() > RELATION_LIMIT && links.iter().any(|link| !had.contains(link.card.as_str())) {
        return refuse(RelationProblem::TooMany);
    }
    if links.iter().any(|link| link.card == card_id) {
        return refuse(RelationProblem::ToItself);
    }
    let mut seen = HashSet::with_capacity(links.len());
    if !links.iter().all(|link| seen.insert(link.card.as_str())) {
        return refuse(RelationProblem::Repeated);
    }
    Ok(Some(links))
}

/// Makes the relation values of a card that is copied ones a write takes: a value that
/// is no list becomes `null`, and of a list what is no valid [`RelationLink`], the card
/// itself, and what names a card a second time go, while valid links are normalized
/// preserving `kind` and `lagDays`. For copies of stored cards, whose values may be
/// older than the rules or than a change of the definitions. Which of the cards named
/// are there, and so what is left of [`RELATION_LIMIT`], is for the copy to settle.
pub fn tidy_copied_relations<'v>(
    values: impl Into<JsonMapMut<'v>>,
    card_id: &str,
    definitions: &[CardPropertyDefinition],
) {
    let relations = relation_property_ids(definitions);
    for (id, value) in values.into().0 {
        if !relations.contains(id.as_str()) {
            continue;
        }
        let Value::Array(items) = value else {
            if !value.is_null() {
                *value = Value::Null;
            }
            continue;
        };
        let mut seen = HashSet::with_capacity(items.len());
        let mut cleaned = Vec::with_capacity(items.len());
        for item in items.iter() {
            if let Ok(link) = parse_relation_link(item)
                && link.card != card_id
                && seen.insert(link.card.clone())
            {
                cleaned.push(link.to_value().0);
            }
        }
        *items = cleaned;
    }
}

/// The card relation properties of boards, by board identifier: whose values name
/// cards that get new identifiers along with them ([`crate::renew_block_ids`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelationProperties {
    by_board: HashMap<String, HashSet<String>>,
}

impl RelationProperties {
    /// No board has relation properties.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The relation properties among one board's definitions.
    #[must_use]
    pub fn of_board(board_id: &str, definitions: &[CardPropertyDefinition]) -> Self {
        let mut properties = Self::new();
        properties.add_board(board_id, definitions);
        properties
    }

    /// Adds the relation properties among a board's definitions.
    pub fn add_board(&mut self, board_id: &str, definitions: &[CardPropertyDefinition]) {
        let ids: HashSet<String> = relation_property_ids(definitions)
            .into_iter()
            .map(str::to_owned)
            .collect();
        if !ids.is_empty() {
            self.by_board.insert(board_id.to_owned(), ids);
        }
    }

    /// The relation properties of a board, if it has any.
    pub(crate) fn of(&self, board_id: &str) -> Option<&HashSet<String>> {
        self.by_board.get(board_id)
    }
}

/// Returns whether setting `card_id`'s predecessors in a Gantt dependency relation to
/// `predecessors` closes a directed cycle (`predecessor -> ... -> card_id`) given the
/// board's full predecessor map (`card -> predecessors`, after applying the write).
///
/// Only newly introduced or modified edges from `card_id` are tested: if `card_id` is
/// reachable forward from `card_id` (equivalently, `card_id` is an ancestor of one of its
/// `predecessors`), a cycle is closed.
#[must_use]
pub fn closes_relation_cycle<S: BuildHasher>(
    predecessors_by_card: &HashMap<String, Vec<String>, S>,
    card_id: &str,
    predecessors: &[String],
) -> bool {
    let mut visited: HashSet<&str> = HashSet::new();
    let mut stack: Vec<&str> = predecessors.iter().map(String::as_str).collect();
    while let Some(current) = stack.pop() {
        if current == card_id {
            return true;
        }
        if !visited.insert(current) {
            continue;
        }
        if let Some(before) = predecessors_by_card.get(current) {
            for next in before {
                stack.push(next.as_str());
            }
        }
    }
    false
}

#[cfg(test)]
mod tests;
