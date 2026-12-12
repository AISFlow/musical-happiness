//! Formulas of board properties: a small typed language the server evaluates for every
//! card, so that a table, a board, the insights, the MCP tools and a CSV export read one
//! value.
//!
//! A formula reads the card's other properties (`prop("Budget")`), numbers, texts in
//! double quotes, `true` and `false`; it computes with `+ - * / %`, compares with
//! `== != < <= > >=`, joins with `and`, `or`, `not` (or `&& || !`), and calls `if`,
//! `round`, `abs`, `min`, `max`, `concat`, `len`, `contains`, `daysBetween`, `daysUntil`,
//! `isOverdue` and `empty`. Nothing runs but the tree read from the text: there is no
//! evaluation of code, the text is at most [`FORMULA_MAX_CHARS`] characters, the tree at
//! most [`FORMULA_MAX_NODES`] nodes and [`FORMULA_MAX_DEPTH`] levels, and a text it makes
//! at most [`FORMULA_MAX_TEXT_CHARS`] characters.
//!
//! A formula is checked when its board is stored: each name it reads is one property of
//! the board, of a kind a formula reads, and the operands of each operator and function
//! are of the types it takes ([`FormulaType`]). What is empty stays empty through most
//! of it ([`FormulaValue::Empty`]); what cannot be computed for a card is a
//! [`FormulaFault`] for that card alone.

mod check;
mod eval;
mod lex;
mod parse;
mod value;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use eval::Clock;
pub(crate) use eval::{Bound, day_start_millis};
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

impl FormulaType {
    /// The word for it in the words of an error.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Text => "text",
            Self::Bool => "boolean",
            Self::Date => "date",
        }
    }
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

/// Why a formula is refused: what, where (the character it starts at, counted from 0),
/// and in English words.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[error("{detail} (at character {at})")]
pub struct FormulaError {
    /// What is wrong.
    pub kind: FormulaErrorKind,
    /// The character it is at, counted from 0.
    pub at: usize,
    /// What is wrong, in English.
    pub detail: String,
}

impl FormulaError {
    pub(crate) fn at(kind: FormulaErrorKind, at: usize, detail: impl Into<String>) -> Self {
        Self {
            kind,
            at,
            detail: detail.into(),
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
            _ => return None,
        })
    }

    /// Whether it takes `count` arguments.
    const fn takes(self, count: usize) -> bool {
        match self {
            Self::If => count == 3,
            Self::Round => matches!(count, 1 | 2),
            Self::Abs | Self::Len | Self::DaysUntil | Self::IsOverdue | Self::Empty => count == 1,
            Self::Contains | Self::DaysBetween => count == 2,
            Self::Min | Self::Max | Self::Concat => count >= 1,
        }
    }

    const fn arity_words(self) -> &'static str {
        match self {
            Self::If => "three arguments",
            Self::Round => "one or two arguments",
            Self::Abs | Self::Len | Self::DaysUntil | Self::IsOverdue | Self::Empty => {
                "one argument"
            }
            Self::Contains | Self::DaysBetween => "two arguments",
            Self::Min | Self::Max | Self::Concat => "one argument or more",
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
    value_type: FormulaType,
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

    /// Checks the types of the formula given the property and the type each of its
    /// references comes to (`resolve`, by the name written), and gives the checked
    /// formula.
    ///
    /// # Errors
    ///
    /// Returns the error `resolve` gives for a reference, at the first `prop` of it,
    /// and [`FormulaErrorKind::TypeMismatch`] for an operand of a type its operator or
    /// function does not take.
    pub fn check(
        self,
        mut resolve: impl FnMut(&str) -> Result<(String, FormulaType), FormulaErrorKind>,
    ) -> Result<Formula, FormulaError> {
        let mut properties = Vec::with_capacity(self.parsed.references.len());
        let mut types = Vec::with_capacity(self.parsed.references.len());
        for (index, name) in self.parsed.references.iter().enumerate() {
            let (id, value_type) = resolve(name).map_err(|kind| {
                FormulaError::at(kind, self.reference_at(index), reference_words(kind, name))
            })?;
            properties.push(id);
            types.push(value_type);
        }
        let value_type = check::type_of(&self.parsed.root, &types)?;
        Ok(Formula {
            root: self.parsed.root,
            properties,
            value_type,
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
            format!("a formula has at most {FORMULA_MAX_CHARS} characters"),
        ));
    }
    let tokens = lex::tokens(text)?;
    let parsed = parse::parse(&tokens, length)?;
    Ok(ParsedFormula { parsed })
}

impl Formula {
    /// The type it comes to.
    #[must_use]
    pub const fn value_type(&self) -> FormulaType {
        self.value_type
    }

    /// The identifiers of the properties it reads, in the order [`Self::evaluate`] takes
    /// their values.
    #[must_use]
    pub fn properties(&self) -> &[String] {
        &self.properties
    }

    /// What it comes to for a card whose properties it reads have `values`, in the
    /// order of [`Self::properties`] (a value left out is empty).
    #[must_use]
    pub fn evaluate(&self, values: &[FormulaValue], clock: Clock<'_>) -> FormulaValue {
        eval::evaluate(&self.root, values, clock)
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

fn reference_words(kind: FormulaErrorKind, name: &str) -> String {
    let shown = crate::refusal::shown_name(name);
    match kind {
        FormulaErrorKind::UnknownProperty => format!("the board has no property {shown:?}"),
        FormulaErrorKind::AmbiguousProperty => {
            format!("two properties of the board are named {shown:?}: rename one")
        }
        FormulaErrorKind::Cycle => format!("{shown:?} reads this formula's own value"),
        _ => format!("a formula does not read the property {shown:?}"),
    }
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
