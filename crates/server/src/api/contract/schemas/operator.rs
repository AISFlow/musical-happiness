//! The schemas of the operator's console (`/api/v1/operator/...`): the people it finds and
//! suspends, its audit log, and the secret modules it switches for an organization.

use super::Members;

/// The operator's schemas, as [`super::SCHEMAS`] lists the others.
pub(in crate::api::contract) const OPERATOR: &[(&str, Members)] = &[
    (
        "OperatorUserSearchRequest",
        Members::Only(&["query", "reason"]),
    ),
    ("OperatorUserOrganization", Members::All),
    (
        "OperatorUserSummary",
        Members::AllBut(&[
            "emailVerifiedAt",
            "deletedAt",
            "deleteAfter",
            "processingSuspendedAt",
            "processingSuspendedReason",
            "termsVersion",
            "privacyVersion",
        ]),
    ),
    ("OperatorUserSearchResponse", Members::All),
    (
        "OperatorSuspensionRequest",
        Members::Only(&["suspended", "reason"]),
    ),
    (
        "OperatorSuspensionResult",
        Members::AllBut(&["processingSuspendedAt", "processingSuspendedReason"]),
    ),
    (
        "OperatorAuditEntry",
        Members::AllBut(&[
            "actorUserId",
            "subjectUserId",
            "targetOrgId",
            "inspectedAt",
            "inspectedBy",
        ]),
    ),
    ("OperatorAuditPage", Members::AllBut(&["nextBefore"])),
    ("OperatorAuditInspectRequest", Members::Only(&["upToId"])),
    ("OperatorAuditInspectResult", Members::All),
    ("OperatorSecretModulesRequest", Members::All),
    ("OperatorSecretModules", Members::All),
    ("PendingOrgDeletion", Members::AllBut(&["requestedBy"])),
    ("PendingOrgDeletionPage", Members::AllBut(&["nextCursor"])),
];
