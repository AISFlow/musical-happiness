//! The schemas of a workspace's accounting data module (`/w/{workspaceId}/accounting-data/...`).

use super::Members;

/// The accounting data module's schemas, as [`super::SCHEMAS`] lists the others. What the
/// service answers is passed on as it is (`AccountingDocument`, an object).
pub(in crate::api::contract) const ACCOUNTING: &[(&str, Members)] = &[
    (
        "AccountingDataStatus",
        Members::AllBut(&["health", "release"]),
    ),
    ("AccountingDocument", Members::AsWritten),
    ("AccountingSpec", Members::Only(&["variables"])),
    ("AccountingExtraction", Members::Only(&[])),
    (
        "AccountingPreviewRequest",
        Members::Only(&["extraction", "limit"]),
    ),
    ("AccountingExportFormat", Members::AsWritten),
    (
        "AccountingExportRequest",
        Members::Only(&["extraction", "format", "fileName", "containerId"]),
    ),
    ("AccountingExport", Members::AllBut(&["rows"])),
    ("AccountingLineageRequest", Members::Only(&[])),
];
