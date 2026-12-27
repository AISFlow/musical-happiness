//! The types of a formula, checked before it is stored, so that its operators and
//! functions only ever meet the values they take, empty ones aside, and aside what is
//! known to be a number or a date and not which ([`ReadType::NumberOrDate`]).

use super::parse::{Node, NodeKind};
use super::{FormulaError, FormulaErrorKind, FormulaType, FormulaValue, Function};

/// The type of what a formula reads or comes to, as far as it is known before a card is
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadType {
    /// This one.
    Known(FormulaType),
    /// A number or a date: the least or the greatest of linked cards, by the property of
    /// theirs it reads, and what is made of such alone.
    NumberOrDate,
}

impl From<FormulaType> for ReadType {
    fn from(known: FormulaType) -> Self {
        Self::Known(known)
    }
}

impl ReadType {
    /// The type a client is told: a number for what may be either.
    pub(crate) const fn told(self) -> FormulaType {
        match self {
            Self::Known(known) => known,
            Self::NumberOrDate => FormulaType::Number,
        }
    }

    /// Whether `value` is of this type, or is nothing or a fault, which any may be.
    pub(crate) const fn holds(self, value: &FormulaValue) -> bool {
        match value {
            FormulaValue::Empty | FormulaValue::Fault(_) => true,
            FormulaValue::Number(_) => {
                matches!(self, Self::Known(FormulaType::Number) | Self::NumberOrDate)
            }
            FormulaValue::Date(_) => {
                matches!(self, Self::Known(FormulaType::Date) | Self::NumberOrDate)
            }
            FormulaValue::Text(_) => matches!(self, Self::Known(FormulaType::Text)),
            FormulaValue::Bool(_) => matches!(self, Self::Known(FormulaType::Bool)),
        }
    }
}

/// What is known of a node while its formula is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// Its type.
    Type(FormulaType),
    /// It is of the type the reference of this place is of.
    Like(usize),
}

/// What is known of the references of one formula. Each that is a number or a date
/// becomes the one its first use takes, with those it is compared or joined with; those
/// no use tells apart stay either.
struct Checker {
    /// By reference: its type, or the reference it is like, which is itself for one that
    /// may still be either.
    references: Vec<Found>,
}

/// The type `root` comes to, given what each reference is known to be.
///
/// # Errors
///
/// Returns [`FormulaErrorKind::TypeMismatch`] at the first operand of a type its
/// operator or function does not take, or of another than the same reference was taken
/// as before.
pub(super) fn type_of(root: &Node, references: &[ReadType]) -> Result<ReadType, FormulaError> {
    let known = references.iter().enumerate().map(|(at, read)| match read {
        ReadType::Known(known) => Found::Type(*known),
        ReadType::NumberOrDate => Found::Like(at),
    });
    let mut checker = Checker {
        references: known.collect(),
    };
    let found = checker.type_of(root)?;
    Ok(match checker.settled(found) {
        Found::Type(known) => ReadType::Known(known),
        Found::Like(_) => ReadType::NumberOrDate,
    })
}

impl Checker {
    /// What is known of `found` now: its type, or the reference that stands for all
    /// those like it.
    fn settled(&self, mut found: Found) -> Found {
        while let Found::Like(at) = found {
            match self.references.get(at) {
                Some(next) if *next != found => found = *next,
                _ => break,
            }
        }
        found
    }

    fn type_of(&mut self, node: &Node) -> Result<Found, FormulaError> {
        match &node.kind {
            NodeKind::Number(_) => Ok(Found::Type(FormulaType::Number)),
            NodeKind::Text(_) => Ok(Found::Type(FormulaType::Text)),
            NodeKind::Bool(_) => Ok(Found::Type(FormulaType::Bool)),
            NodeKind::Property(index) if *index < self.references.len() => Ok(Found::Like(*index)),
            NodeKind::Property(_) => {
                Err(FormulaError::at(FormulaErrorKind::UnknownProperty, node.at))
            }
            NodeKind::Negate(operand) => self.all([&**operand], FormulaType::Number),
            NodeKind::Not(operand) => self.all([&**operand], FormulaType::Bool),
            NodeKind::Sum(first, rest) => {
                self.all([&**first], FormulaType::Number)?;
                self.all(rest.iter().map(|(_, operand)| operand), FormulaType::Number)
            }
            NodeKind::Product(first, rest) => {
                self.all([&**first], FormulaType::Number)?;
                self.all(rest.iter().map(|(_, operand)| operand), FormulaType::Number)
            }
            NodeKind::Compare(operator, left, right) => {
                let of_left = self.type_of(left)?;
                self.want(right, of_left)?;
                if operator.orders() && self.settled(of_left) == Found::Type(FormulaType::Bool) {
                    return Err(FormulaError::mismatch(
                        node.at,
                        Some(FormulaType::Bool),
                        None,
                    ));
                }
                Ok(Found::Type(FormulaType::Bool))
            }
            NodeKind::And(operands) | NodeKind::Or(operands) => {
                self.all(operands, FormulaType::Bool)
            }
            NodeKind::Call(function, arguments) => self.call(node, *function, arguments),
        }
    }

    fn call(
        &mut self,
        node: &Node,
        function: Function,
        arguments: &[Node],
    ) -> Result<Found, FormulaError> {
        use FormulaType::{Bool, Date, Number, Text};
        let argument = |index: usize| arguments.get(index).unwrap_or(node);
        // A function whose arguments are of the types `wanted`, in their order.
        let mut fixed = |wanted: &[FormulaType], gives: FormulaType| {
            for (argument, wanted) in arguments.iter().zip(wanted) {
                self.want(argument, Found::Type(*wanted))?;
            }
            Ok(Found::Type(gives))
        };
        match function {
            Function::If => {
                self.want(argument(0), Found::Type(Bool))?;
                let then = self.type_of(argument(1))?;
                self.want(argument(2), then)
            }
            Function::Coalesce => {
                let first = self.type_of(argument(0))?;
                self.want(argument(1), first)
            }
            Function::Min | Function::Max => {
                let first = self.type_of(argument(0))?;
                if let Found::Type(other @ (Text | Bool)) = self.settled(first) {
                    return Err(FormulaError::mismatch(argument(0).at, Some(other), None));
                }
                for other in arguments.iter().skip(1) {
                    self.want(other, first)?;
                }
                Ok(first)
            }
            Function::Concat | Function::Empty => {
                for any in arguments {
                    self.type_of(any)?;
                }
                Ok(Found::Type(if function == Function::Empty {
                    Bool
                } else {
                    Text
                }))
            }
            Function::Round => fixed(&[Number; 2], Number),
            Function::Abs | Function::Floor | Function::Ceil => fixed(&[Number], Number),
            Function::Len => fixed(&[Text], Number),
            Function::Lower | Function::Upper | Function::Trim => fixed(&[Text], Text),
            Function::Replace => fixed(&[Text; 3], Text),
            Function::Contains => fixed(&[Text; 2], Bool),
            Function::DaysBetween => fixed(&[Date; 2], Number),
            Function::DaysUntil => fixed(&[Date], Number),
            Function::IsOverdue => fixed(&[Date], Bool),
            Function::DateAdd => fixed(&[Date, Number, Text], Date),
            Function::FormatDate => fixed(&[Date], Text),
        }
    }

    /// Checks that each of `operands` is of the type `wanted`, which is what they give.
    fn all<'n>(
        &mut self,
        operands: impl IntoIterator<Item = &'n Node>,
        wanted: FormulaType,
    ) -> Result<Found, FormulaError> {
        for operand in operands {
            self.want(operand, Found::Type(wanted))?;
        }
        Ok(Found::Type(wanted))
    }

    /// Checks that `node` is of the type `wanted` its place takes. Where one of the two
    /// may still be a number or a date, it is what the other is from here on.
    fn want(&mut self, node: &Node, wanted: Found) -> Result<Found, FormulaError> {
        use FormulaType::{Date, Number};
        let found = self.type_of(node)?;
        let (found, wanted) = (self.settled(found), self.settled(wanted));
        match (found, wanted) {
            _ if found == wanted => {}
            (Found::Like(at), Found::Like(_) | Found::Type(Number | Date)) => {
                self.references[at] = wanted;
            }
            (Found::Type(Number | Date), Found::Like(at)) => self.references[at] = found,
            _ => {
                let known = |of: Found| match of {
                    Found::Type(known) => Some(known),
                    Found::Like(_) => None,
                };
                return Err(FormulaError::mismatch(node.at, known(found), known(wanted)));
            }
        }
        Ok(wanted)
    }
}
