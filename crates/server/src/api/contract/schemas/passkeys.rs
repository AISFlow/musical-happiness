//! The schemas of passkeys, of stepping a session up, and of an organization's deletion,
//! as [`super::SCHEMAS`] lists the others.

use super::Members;

/// The schemas of passkeys, step-ups and an organization's deletion.
pub(in crate::api::contract) const PASSKEYS: &[(&str, Members)] = &[
    ("Passkey", Members::AllBut(&["lastUsedAt"])),
    ("PasskeyCreationOptions", Members::All),
    ("PasskeyRequestOptions", Members::All),
    ("PasskeyRelyingParty", Members::All),
    ("PasskeyUser", Members::All),
    ("PasskeyAlgorithm", Members::All),
    ("PasskeyDescriptor", Members::All),
    ("PasskeyAuthenticatorSelection", Members::All),
    ("StepUpState", Members::AllBut(&["steppedUpAt", "method"])),
    ("StepUpMethod", Members::AsWritten),
    ("OrgDeletion", Members::AllBut(&["scheduled", "refusal"])),
    ("ScheduledOrgDeletion", Members::AllBut(&["requestedBy"])),
    ("OrgDeletionRefusal", Members::AsWritten),
    ("OrgPasskeyPolicy", Members::All),
    // What the server takes.
    ("NewPasskey", Members::Only(&["label", "credential"])),
    (
        "PasskeyRegistration",
        Members::Only(&["id", "rawId", "type", "response"]),
    ),
    (
        "PasskeyAttestationResponse",
        Members::Only(&["clientDataJSON", "attestationObject"]),
    ),
    (
        "PasskeyAssertion",
        Members::Only(&["id", "rawId", "type", "response"]),
    ),
    (
        "PasskeyAssertionResponse",
        Members::Only(&["clientDataJSON", "authenticatorData", "signature"]),
    ),
    ("PasskeyRename", Members::Only(&["label"])),
    (
        "ScheduleOrgDeletionRequest",
        Members::Only(&["organizationName"]),
    ),
    ("OrgPasskeyPolicyChange", Members::Only(&["required"])),
];
