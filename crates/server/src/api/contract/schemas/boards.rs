//! The schemas of what a board computes (formulas and rollups, deadlines that end in a
//! time zone of their own), for the OpenAPI contract document.

use super::Members;

/// The schemas of a board's properties and its computed values.
pub(in crate::api::contract) const BOARDS: &[(&str, Members)] = &[
    (
        "CardPropertyDefinition",
        Members::AllBut(&["formula", "rollup", "deadlineTzMode"]),
    ),
    ("PropertyOption", Members::All),
    ("DeadlineTzMode", Members::AsWritten),
    ("RollupSettings", Members::AllBut(&["propertyId"])),
    ("RollupSource", Members::AsWritten),
    ("RollupAggregate", Members::AsWritten),
    ("BoardComputed", Members::All),
    ("ComputedValue", Members::AsWritten),
    ("ComputedDate", Members::All),
    ("DateMark", Members::AsWritten),
    ("FormulaFault", Members::AsWritten),
    ("FormulaType", Members::AsWritten),
    ("FormulaError", Members::All),
    ("FormulaErrorKind", Members::AsWritten),
    ("FormulaPreview", Members::AllBut(&["valueType", "error"])),
    ("FormulaPreviewRequest", Members::Only(&["formula"])),
];
