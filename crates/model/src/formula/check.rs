//! The types of a formula, checked before it is stored, so that its operators and
//! functions only ever meet the values they take (empty ones aside).

use super::parse::{Node, NodeKind};
use super::{FormulaError, FormulaErrorKind, FormulaType, Function};

/// The type `node` comes to, given the type of each reference.
///
/// # Errors
///
/// Returns [`FormulaErrorKind::TypeMismatch`] at the first operand of a type its
/// operator or function does not take.
pub(super) fn type_of(
    node: &Node,
    references: &[FormulaType],
) -> Result<FormulaType, FormulaError> {
    let of = |child: &Node| type_of(child, references);
    match &node.kind {
        NodeKind::Number(_) => Ok(FormulaType::Number),
        NodeKind::Text(_) => Ok(FormulaType::Text),
        NodeKind::Bool(_) => Ok(FormulaType::Bool),
        NodeKind::Property(index) => references
            .get(*index)
            .copied()
            .ok_or_else(|| FormulaError::at(FormulaErrorKind::UnknownProperty, node.at)),
        NodeKind::Negate(operand) => {
            want(operand, of(operand)?, FormulaType::Number)?;
            Ok(FormulaType::Number)
        }
        NodeKind::Not(operand) => {
            want(operand, of(operand)?, FormulaType::Bool)?;
            Ok(FormulaType::Bool)
        }
        NodeKind::Sum(first, rest) => {
            want(first, of(first)?, FormulaType::Number)?;
            for (_, operand) in rest {
                want(operand, of(operand)?, FormulaType::Number)?;
            }
            Ok(FormulaType::Number)
        }
        NodeKind::Product(first, rest) => {
            want(first, of(first)?, FormulaType::Number)?;
            for (_, operand) in rest {
                want(operand, of(operand)?, FormulaType::Number)?;
            }
            Ok(FormulaType::Number)
        }
        NodeKind::Compare(operator, left, right) => {
            let left_type = of(left)?;
            want(right, of(right)?, left_type)?;
            if operator.orders() && left_type == FormulaType::Bool {
                return Err(FormulaError::mismatch(node.at, FormulaType::Bool, None));
            }
            Ok(FormulaType::Bool)
        }
        NodeKind::And(operands) | NodeKind::Or(operands) => {
            for operand in operands {
                want(operand, of(operand)?, FormulaType::Bool)?;
            }
            Ok(FormulaType::Bool)
        }
        NodeKind::Call(function, arguments) => call(node, *function, arguments, references),
    }
}

fn call(
    node: &Node,
    function: Function,
    arguments: &[Node],
    references: &[FormulaType],
) -> Result<FormulaType, FormulaError> {
    let of = |index: usize| -> Result<(FormulaType, &Node), FormulaError> {
        let argument = arguments.get(index).unwrap_or(node);
        Ok((type_of(argument, references)?, argument))
    };
    let argument = |index: usize, wanted: FormulaType| -> Result<(), FormulaError> {
        let (found, at) = of(index)?;
        want(at, found, wanted)
    };
    match function {
        Function::If => {
            argument(0, FormulaType::Bool)?;
            let (then_type, _) = of(1)?;
            argument(2, then_type)?;
            Ok(then_type)
        }
        Function::Round => {
            argument(0, FormulaType::Number)?;
            if arguments.len() > 1 {
                argument(1, FormulaType::Number)?;
            }
            Ok(FormulaType::Number)
        }
        Function::Abs => {
            argument(0, FormulaType::Number)?;
            Ok(FormulaType::Number)
        }
        Function::Min | Function::Max => {
            let (first, at) = of(0)?;
            if !matches!(first, FormulaType::Number | FormulaType::Date) {
                return Err(FormulaError::mismatch(at.at, first, None));
            }
            for index in 1..arguments.len() {
                argument(index, first)?;
            }
            Ok(first)
        }
        Function::Concat => {
            for index in 0..arguments.len() {
                of(index)?;
            }
            Ok(FormulaType::Text)
        }
        Function::Len => {
            argument(0, FormulaType::Text)?;
            Ok(FormulaType::Number)
        }
        Function::Contains => {
            argument(0, FormulaType::Text)?;
            argument(1, FormulaType::Text)?;
            Ok(FormulaType::Bool)
        }
        Function::DaysBetween => {
            argument(0, FormulaType::Date)?;
            argument(1, FormulaType::Date)?;
            Ok(FormulaType::Number)
        }
        Function::DaysUntil => {
            argument(0, FormulaType::Date)?;
            Ok(FormulaType::Number)
        }
        Function::IsOverdue => {
            argument(0, FormulaType::Date)?;
            Ok(FormulaType::Bool)
        }
        Function::Empty => {
            of(0)?;
            Ok(FormulaType::Bool)
        }
    }
}

/// Whether `node`, of the type `found`, is of the type `wanted` its place takes.
fn want(node: &Node, found: FormulaType, wanted: FormulaType) -> Result<(), FormulaError> {
    if found == wanted {
        return Ok(());
    }
    Err(FormulaError::mismatch(node.at, found, Some(wanted)))
}
