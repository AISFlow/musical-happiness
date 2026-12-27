//! Formulas of board properties: a small typed language the server evaluates for every
//! card, so that a table, a board, the insights, the MCP tools and a CSV export read one
//! value.
//!
//! A formula reads the card's other properties (`prop("Budget")`), numbers, texts in
//! double quotes, `true` and `false`; it computes with `+ - * / %`, compares with
//! `== != < <= > >=`, joins with `and`, `or`, `not` (or `&& || !`), and calls `if`,
//! `coalesce`, `round`, `floor`, `ceil`, `abs`, `min`, `max`, `concat`, `len`, `lower`,
//! `upper`, `trim`, `replace`, `contains`, `daysBetween`, `daysUntil`, `isOverdue`,
//! `dateAdd`, `formatDate` and `empty`. Nothing runs but the tree read from the text:
//! there is no evaluation of code, the text is at most [`FORMULA_MAX_CHARS`] characters,
//! the tree at most [`FORMULA_MAX_NODES`] nodes and [`FORMULA_MAX_DEPTH`] levels, and a
//! text it makes at most [`FORMULA_MAX_TEXT_CHARS`] characters.
//!
//! A formula is checked when its board is stored: each name it reads is one property of
//! the board, of a kind a formula reads, and the operands of each operator and function
//! are of the types it takes ([`FormulaType`]). What is empty stays empty through most
//! of it ([`FormulaValue::Empty`]); what cannot be computed for a card is a
//! [`FormulaFault`] for that card alone.

mod check;
mod eval;
mod functions;
mod lex;
mod parse;
mod value;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub(crate) use check::ReadType;
pub use eval::Clock;
pub(crate) use eval::{Bound, extreme};
pub use value::{
    ComputedDate, ComputedValue, DateMark, DatePoint, FormulaFault, FormulaValue, format_number,
};

use parse::{Node, NodeKind};

/// The most characters the text of a formula has.
pub const FORMULA_MAX_CHARS: usize = 1000;

/// The most levels a formula nests: parentheses, calls, `not` and a minus sign.
pub const FORMULA_MAX_DEPTH: usize = 16;

/// The most nodes the tree of a formula has: values, names, operators and calls.
pub const FORMULA_MAX_NODES: usize = 128;

/// The most characters a text a formula makes has.
pub const FORMULA_MAX_TEXT_CHARS: usize = 10_000;

/// The type of what a formula, or a property it reads, comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum FormulaType {
    /// A number.
    Number,
    /// A text.
    Text,
    /// True or false.
    Bool,
    /// A day or a moment.
    Date,
}

/// What is wrong with a formula, as its editor shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum FormulaErrorKind {
    /// The text is longer than [`FORMULA_MAX_CHARS`] characters.
    TooLong,
    /// The words make no formula.
    Syntax,
    /// It nests deeper than [`FORMULA_MAX_DEPTH`] levels.
    TooDeep,
    /// It has more than [`FORMULA_MAX_NODES`] nodes.
    TooManyNodes,
    /// It calls a function there is none of.
    UnknownFunction,
    /// It calls a function with another number of arguments than it takes.
    Arity,
    /// `prop` names no property of the board.
    UnknownProperty,
    /// `prop` names a name two properties of the board have.
    AmbiguousProperty,
    /// `prop` names a property of a kind a formula does not read (people, files,
    /// relations), or the formula itself.
    UnsupportedProperty,
    /// An operand is not of the type its operator or function takes.
    TypeMismatch,
    /// The formula reads, through the properties it names, its own value.
    Cycle,
}

impl FormulaErrorKind {
    /// The wire code of this error kind, in camelCase.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TooLong => "tooLong",
            Self::Syntax => "syntax",
            Self::TooDeep => "tooDeep",
            Self::TooManyNodes => "tooManyNodes",
            Self::UnknownFunction => "unknownFunction",
            Self::Arity => "arity",
            Self::UnknownProperty => "unknownProperty",
            Self::AmbiguousProperty => "ambiguousProperty",
            Self::UnsupportedProperty => "unsupportedProperty",
            Self::TypeMismatch => "typeMismatch",
            Self::Cycle => "cycle",
        }
    }
}

impl std::fmt::Display for FormulaErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a formula is refused: what and where (the character it starts at, counted from
/// 0), and for a type mismatch the types met. A client words it by `kind`; nothing of it
/// is prose.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[error("{kind} at character {at}")]
pub struct FormulaError {
    /// What is wrong.
    pub kind: FormulaErrorKind,
    /// The character it is at, counted from 0.
    pub at: usize,
    /// For `typeMismatch`: the type the place takes, where it takes one type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub expected: Option<FormulaType>,
    /// For `typeMismatch`: the type the operand there comes to; left out where it is a
    /// number or a date and not known which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub found: Option<FormulaType>,
}

impl FormulaError {
    pub(crate) const fn at(kind: FormulaErrorKind, at: usize) -> Self {
        Self {
            kind,
            at,
            expected: None,
            found: None,
        }
    }

    /// A [`FormulaErrorKind::TypeMismatch`] at `at`: an operand of the type `found`, if
    /// it is known which, where the type `expected` is taken, if one type is.
    pub(crate) const fn mismatch(
        at: usize,
        found: Option<FormulaType>,
        expected: Option<FormulaType>,
    ) -> Self {
        Self {
            kind: FormulaErrorKind::TypeMismatch,
            at,
            expected,
            found,
        }
    }
}

/// The functions a formula calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Function {
    /// `if(condition, then, else)`: both branches of one type.
    If,
    /// `round(number)`, `round(number, decimals)` with up to ten decimals.
    Round,
    /// `abs(number)`.
    Abs,
    /// `min(a, …)` of numbers or of dates, the empty ones left out.
    Min,
    /// `max(a, …)` of numbers or of dates, the empty ones left out.
    Max,
    /// `concat(a, …)`: the texts of any values, one after the other, a moment in UTC
    /// ([`FormulaValue::to_text`]).
    Concat,
    /// `len(text)`: its characters.
    Len,
    /// `contains(text, part)`.
    Contains,
    /// `daysBetween(from, to)`: the days from one date to the other in the reader's
    /// time zone, negative when `to` is before.
    DaysBetween,
    /// `daysUntil(date)`: the days from today to the date.
    DaysUntil,
    /// `isOverdue(date)`: whether the date is past (a day before today, a moment
    /// before now).
    IsOverdue,
    /// `empty(value)`: whether it is nothing.
    Empty,
    /// `coalesce(value, instead)`: the value, or where it is nothing the other, both of
    /// one type.
    Coalesce,
    /// `floor(number)`: the whole number at or below it.
    Floor,
    /// `ceil(number)`: the whole number at or above it.
    Ceil,
    /// `lower(text)`.
    Lower,
    /// `upper(text)`.
    Upper,
    /// `trim(text)`: without the white space around it.
    Trim,
    /// `replace(text, from, to)`: every `from` in the text made `to`.
    Replace,
    /// `dateAdd(date, amount, unit)`: the date that many `"days"`, `"weeks"` or
    /// `"months"` later, or earlier for an amount below zero.
    DateAdd,
    /// `formatDate(date)`: its day in the reader's time zone, as `YYYY-MM-DD`.
    FormatDate,
}

impl Function {
    /// The function a name calls.
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "if" => Self::If,
            "round" => Self::Round,
            "abs" => Self::Abs,
            "min" => Self::Min,
            "max" => Self::Max,
            "concat" => Self::Concat,
            "len" => Self::Len,
            "contains" => Self::Contains,
            "daysBetween" => Self::DaysBetween,
            "daysUntil" => Self::DaysUntil,
            "isOverdue" => Self::IsOverdue,
            "empty" => Self::Empty,
            "coalesce" => Self::Coalesce,
            "floor" => Self::Floor,
            "ceil" => Self::Ceil,
            "lower" => Self::Lower,
            "upper" => Self::Upper,
            "trim" => Self::Trim,
            "replace" => Self::Replace,
            "dateAdd" => Self::DateAdd,
            "formatDate" => Self::FormatDate,
            _ => return None,
        })
    }

    /// Whether it takes `count` arguments.
    const fn takes(self, count: usize) -> bool {
        match self {
            Self::If | Self::Replace | Self::DateAdd => count == 3,
            Self::Round => matches!(count, 1 | 2),
            Self::Abs
            | Self::Floor
            | Self::Ceil
            | Self::Len
            | Self::Lower
            | Self::Upper
            | Self::Trim
            | Self::DaysUntil
            | Self::IsOverdue
            | Self::FormatDate
            | Self::Empty => count == 1,
            Self::Contains | Self::DaysBetween | Self::Coalesce => count == 2,
            Self::Min | Self::Max | Self::Concat => count >= 1,
        }
    }
}

/// A formula read and checked: its tree, the property each `prop` names, and the type
/// it comes to.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    root: Node,
    /// The property each reference names, by its identifier, in the order of the
    /// references.
    properties: Vec<String>,
    comes_to: ReadType,
}

/// A formula read without its names looked up ([`parse_references`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedFormula {
    parsed: parse::Parsed,
}

impl ParsedFormula {
    /// The names its `prop(…)` calls give, each once, in the order they are first
    /// written.
    #[must_use]
    pub fn references(&self) -> &[String] {
        &self.parsed.references
    }

    /// Where the first `prop` naming the reference `index` is: the character its
    /// node starts at.
    fn reference_at(&self, index: usize) -> usize {
        first_reference(&self.parsed.root, index).unwrap_or(0)
    }

    /// Checks the types of the formula given the property and what is known of the type
    /// each of its references comes to (`resolve`, by the name written), and gives the
    /// checked formula.
    ///
    /// # Errors
    ///
    /// Returns the error `resolve` gives for a reference, at the first `prop` of it,
    /// and [`FormulaErrorKind::TypeMismatch`] for an operand of a type its operator or
    /// function does not take.
    pub(crate) fn check(
        self,
        mut resolve: impl FnMut(&str) -> Result<(String, ReadType), FormulaErrorKind>,
    ) -> Result<Formula, FormulaError> {
        let mut properties = Vec::with_capacity(self.parsed.references.len());
        let mut types = Vec::with_capacity(self.parsed.references.len());
        for (index, name) in self.parsed.references.iter().enumerate() {
            let (id, read) =
                resolve(name).map_err(|kind| FormulaError::at(kind, self.reference_at(index)))?;
            properties.push(id);
            types.push(read);
        }
        let comes_to = check::type_of(&self.parsed.root, &types)?;
        Ok(Formula {
            root: self.parsed.root,
            properties,
            comes_to,
        })
    }
}

/// Reads a formula, without looking up what it names.
///
/// # Errors
///
/// Returns [`FormulaErrorKind::TooLong`] past [`FORMULA_MAX_CHARS`] characters, and
/// what reading its words and its tree refuses.
pub fn parse_references(text: &str) -> Result<ParsedFormula, FormulaError> {
    let length = text.chars().count();
    if length > FORMULA_MAX_CHARS {
        return Err(FormulaError::at(
            FormulaErrorKind::TooLong,
            FORMULA_MAX_CHARS,
        ));
    }
    let tokens = lex::tokens(text)?;
    let parsed = parse::parse(&tokens, length)?;
    Ok(ParsedFormula { parsed })
}

impl Formula {
    /// The type it comes to, as a client is told it: a number for what comes to one or to
    /// a date, by the linked cards it reads.
    #[must_use]
    pub const fn value_type(&self) -> FormulaType {
        self.comes_to.told()
    }

    /// The type it comes to, as another property reads it.
    pub(crate) const fn read_type(&self) -> ReadType {
        self.comes_to
    }

    /// The identifiers of the properties it reads, in the order [`Self::evaluate`] takes
    /// their values.
    #[must_use]
    pub fn properties(&self) -> &[String] {
        &self.properties
    }

    /// What it comes to for a card whose properties it reads have `values`, in the
    /// order of [`Self::properties`] (a value left out is empty). What is not of the type
    /// it was checked to come to is [`FormulaFault::WrongType`], so that whatever reads it
    /// is given what it was checked with.
    #[must_use]
    pub fn evaluate(&self, values: &[FormulaValue], clock: Clock<'_>) -> FormulaValue {
        let value = eval::evaluate(&self.root, values, clock);
        if self.comes_to.holds(&value) {
            value
        } else {
            FormulaValue::Fault(FormulaFault::WrongType)
        }
    }
}

/// Renames in the text of a formula every `prop("from")` to `prop("to")` of `renames`
/// (`(from, to)` pairs, the first of a `from` counting), all at once: each reference is
/// read against the names as they were before any rename, so that renaming `A` to `B`
/// and `B` to `C` together, or swapping two names, renames each reference once. Keeps
/// everything else as it was written; `None` when the text names no `from` or cannot be
/// read.
#[must_use]
pub fn rename_references(text: &str, renames: &[(String, String)]) -> Option<String> {
    let tokens = lex::tokens(text).ok()?;
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut changed = false;
    for window in tokens.windows(3) {
        let [call, open, named] = window else {
            continue;
        };
        let is_prop = matches!(&call.token, lex::Token::Name(name) if name == "prop");
        let lex::Token::Text(name) = &named.token else {
            continue;
        };
        let to = renames
            .iter()
            .find_map(|(from, to)| (from == name).then_some(to));
        if let Some(to) = to
            && is_prop
            && open.token == lex::Token::Open
        {
            out.extend(&chars[copied..named.at]);
            out.push_str(&quote(to));
            copied = named.at + named.len;
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    out.extend(&chars[copied..]);
    Some(out)
}

/// A name as a formula writes it: in double quotes, a quote and a backslash in it
/// after a backslash.
#[must_use]
pub fn quote(name: &str) -> String {
    let mut quoted = String::with_capacity(name.len() + 2);
    quoted.push('"');
    for character in name.chars() {
        if matches!(character, '"' | '\\') {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// The character the first node of the reference `index` starts at.
fn first_reference(node: &Node, index: usize) -> Option<usize> {
    match &node.kind {
        NodeKind::Property(found) => (*found == index).then_some(node.at),
        NodeKind::Number(_) | NodeKind::Text(_) | NodeKind::Bool(_) => None,
        NodeKind::Negate(child) | NodeKind::Not(child) => first_reference(child, index),
        NodeKind::Sum(first, rest) => first_reference(first, index).or_else(|| {
            rest.iter()
                .find_map(|(_, node)| first_reference(node, index))
        }),
        NodeKind::Product(first, rest) => first_reference(first, index).or_else(|| {
            rest.iter()
                .find_map(|(_, node)| first_reference(node, index))
        }),
        NodeKind::Compare(_, left, right) => {
            first_reference(left, index).or_else(|| first_reference(right, index))
        }
        NodeKind::And(nodes) | NodeKind::Or(nodes) | NodeKind::Call(_, nodes) => {
            nodes.iter().find_map(|node| first_reference(node, index))
        }
    }
}

#[cfg(test)]
mod tests;
