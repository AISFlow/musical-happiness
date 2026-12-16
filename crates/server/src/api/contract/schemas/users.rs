//! User account, settings, and session bootstrap schemas for the OpenAPI contract document.

use super::Members;

/// Signed-in user, profile, workspace/organization membership, settings, and bootstrap schemas.
pub(in crate::api::contract) const USERS: &[(&str, Members)] = &[
    ("User", Members::AllBut(&["deletedAt"])),
    (
        "Me",
        Members::AllBut(&[
            "pendingEmail",
            "termsVersion",
            "termsAcceptedAt",
            "privacyVersion",
            "privacyAcceptedAt",
            "ageConfirmedAt",
            "processingSuspendedAt",
        ]),
    ),
    ("UserBootstrap", Members::All),
    ("UserSettings", Members::AsWritten),
    ("UserOrganization", Members::All),
    (
        "UserWorkspace",
        Members::AllBut(&["secretAccountingEnabled"]),
    ),
];
