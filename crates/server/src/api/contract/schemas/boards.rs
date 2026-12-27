//! The schemas of what a board computes (formulas and rollups, deadlines that end in a
//! time zone of their own), of the intake forms that send it cards, and of the office
//! hours booked onto it, for the OpenAPI contract document.

use super::Members;

/// The schemas of a board's properties, its computed values, its forms and its booking
/// pages.
pub(in crate::api::contract) const BOARDS: &[(&str, Members)] = &[
    (
        "CardPropertyDefinition",
        Members::AllBut(&[
            "formula",
            "rollup",
            "deadlineTzMode",
            "pairedBoardId",
            "pairedPropertyId",
        ]),
    ),
    ("PropertyOption", Members::All),
    ("DeadlineTzMode", Members::AsWritten),
    (
        "TodayCardItem",
        Members::AllBut(&["cardNumber", "dueAtMillis", "deadlineTzMode", "recurrence"]),
    ),
    (
        "RollupSettings",
        Members::AllBut(&["propertyId", "relationPropertyId"]),
    ),
    ("RollupSource", Members::AsWritten),
    ("RollupAggregate", Members::AsWritten),
    ("BoardComputed", Members::All),
    ("ComputedValue", Members::AsWritten),
    ("ComputedDate", Members::All),
    ("DateMark", Members::AsWritten),
    ("FormulaFault", Members::AsWritten),
    ("FormulaType", Members::AsWritten),
    ("FormulaError", Members::AllBut(&["expected", "found"])),
    ("FormulaErrorKind", Members::AsWritten),
    ("FormulaPreview", Members::AllBut(&["valueType", "error"])),
    ("FormulaPreviewRequest", Members::Only(&["formula"])),
    ("BoardForm", Members::All),
    ("BoardFormSettings", Members::AllBut(&["randomAssignment"])),
    (
        "FormField",
        Members::AllBut(&["showWhen", "conditions", "conditionMode"]),
    ),
    ("FieldCondition", Members::AllBut(&["operator"])),
    ("ConditionOperator", Members::AsWritten),
    ("ConditionMode", Members::AsWritten),
    ("RandomAssignment", Members::AllBut(&["strategy"])),
    ("PublicBoardForm", Members::AllBut(&["consentDigest"])),
    (
        "PublicFormField",
        Members::AllBut(&["showWhen", "conditions", "conditionMode"]),
    ),
    ("FormSubmitted", Members::All),
    ("FormConsentRecord", Members::AllBut(&["formId"])),
    (
        "BookingWindow",
        Members::AllBut(&[
            "bufferBeforeMinutes",
            "bufferAfterMinutes",
            "maxBookingsPerDay",
        ]),
    ),
    (
        "BookingPageSettings",
        Members::Only(&[
            "title",
            "timeZone",
            "windows",
            "slotMinutes",
            "daysAhead",
            "enabled",
        ]),
    ),
    ("BookingPage", Members::All),
    ("BookingPagePatch", Members::Only(&[])),
    ("BookingStatus", Members::AsWritten),
    ("BookedSlot", Members::All),
    ("OpenSlot", Members::All),
    ("PublicBookingPage", Members::All),
    (
        "BookingClaim",
        Members::Only(&["slotStart", "name", "email"]),
    ),
    ("BookingClaimed", Members::All),
];
