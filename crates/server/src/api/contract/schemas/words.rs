//! The closed sets of words of the contract document, which say their words themselves.

use super::Members;

/// The closed sets of words of the document, as [`super::SCHEMAS`] lists the other
/// schemas: a set that is not listed in either fails [`crate::api::contract::document`].
pub(in crate::api::contract) const WORDS: &[(&str, Members)] = &[
    ("AssignmentStrategy", Members::AsWritten),
    ("AutomationPause", Members::AsWritten),
    ("AutomationRunOutcome", Members::AsWritten),
    ("AutomationRunReason", Members::AsWritten),
    ("CreatedFrom", Members::AsWritten),
    ("DryRunVerdict", Members::AsWritten),
    ("BlockType", Members::AsWritten),
    ("CardOpen", Members::AsWritten),
    ("DeletionProof", Members::AsWritten),
    ("CategoryType", Members::AsWritten),
    ("ContainerKind", Members::AsWritten),
    ("ContainerRole", Members::AsWritten),
    ("ContainerVisibility", Members::AsWritten),
    ("Credential", Members::AsWritten),
    ("Density", Members::AsWritten),
    ("HourCycle", Members::AsWritten),
    ("LinkedKind", Members::AsWritten),
    ("GraphNodeKind", Members::AsWritten),
    ("GraphContainerKind", Members::AsWritten),
    ("GraphEdgeKind", Members::AsWritten),
    ("RelationKind", Members::AsWritten),
    ("MinimumRole", Members::AsWritten),
    ("NameShown", Members::AsWritten),
    ("PropertyColor", Members::AsWritten),
    ("PropertyType", Members::AsWritten),
    ("ColumnTarget", Members::AsWritten),
    ("SpreadsheetEncoding", Members::AsWritten),
    ("SpreadsheetFormat", Members::AsWritten),
    ("SpreadsheetWarningCode", Members::AsWritten),
    ("Theme", Members::AsWritten),
    ("Title", Members::AsWritten),
    ("WeekStart", Members::AsWritten),
    ("Capability", Members::AsWritten),
    ("Tier", Members::AsWritten),
];
