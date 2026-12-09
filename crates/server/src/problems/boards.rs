//! The descriptions of the reasons of a board's computed properties (formulas and
//! rollups).

use crate::error::Reason;

/// The descriptions of the reasons of a board's formulas and rollups.
pub(super) fn describe_boards(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::InvalidFormula => {
            "Status 400, storing a board's card properties: the formula of a `formula` \
             property cannot be read, names a property that is not there (or a name two \
             properties have), reads a property of people, files or relations, or mixes \
             types; or is longer than 1000 characters, nested deeper than 16 or made of more \
             than 128 parts. Nothing was stored. `previewBoardFormula` tells what is wrong \
             and the character it is at."
        }
        Reason::InvalidRollup => {
            "Status 400, storing a board's card properties: a `rollup` property gathers \
             what its aggregate does not (an aggregate of the other source, a property \
             named or left out against what the aggregate reads, or one of a type it does \
             not gather). Nothing was stored."
        }
        Reason::ComputedCycle => {
            "Status 400, storing a board's card properties: formulas and rollups would read \
             each other in a circle, which no value comes out of. Nothing was stored; the \
             detail names the properties of the circle."
        }
        _ => return None,
    })
}
