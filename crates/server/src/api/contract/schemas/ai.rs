//! Schema member-presence table for workspace AI Q&A, board AI property autofill, and an
//! organization's embeddings.

use super::Members;

/// Schemas for the organization AI assistant, workspace Q&A, and board property autofill.
pub(super) const AI: &[(&str, Members)] = &[
    (
        "OrgAiSettingsView",
        Members::AllBut(&["baseUrl", "opencodePlan", "opencodeApproval"]),
    ),
    ("AiProvider", Members::AsWritten),
    ("OpencodePlan", Members::AsWritten),
    (
        "OpencodeApprovalRecord",
        Members::AllBut(&["expiresOn", "recordedBy"]),
    ),
    ("OperatorOpencodeApproval", Members::AllBut(&["approval"])),
    (
        "OperatorOpencodeApprovalRequest",
        Members::Only(&["reference", "approvedOn", "reason"]),
    ),
    ("AiStatus", Members::All),
    ("AiAssistResult", Members::All),
    ("AiUsage", Members::All),
    (
        "AiAssistRequest",
        Members::Only(&["containerId", "blockId", "action"]),
    ),
    ("AiAction", Members::AsWritten),
    ("AiDrafts", Members::AsWritten),
    ("AiActionItem", Members::All),
    ("AiFlashcardDraft", Members::All),
    ("WorkspaceAiKind", Members::AsWritten),
    ("WorkspaceAiAskRequest", Members::Only(&["question"])),
    ("WorkspaceAiCitation", Members::All),
    ("WorkspaceAiPaperCitation", Members::All),
    ("WorkspaceAiAskResult", Members::All),
    ("BoardAiAutofillPreset", Members::AsWritten),
    (
        "BoardAiAutofillRequest",
        Members::Only(&["cardIds", "propertyId", "preset"]),
    ),
    ("BoardAiAutofillStatus", Members::AsWritten),
    ("BoardAiAutofillValue", Members::AsWritten),
    ("BoardAiAutofillItem", Members::AllBut(&["reason"])),
    ("BoardAiAutofillResult", Members::All),
    (
        "OrgEmbeddingsView",
        Members::AllBut(&[
            "endpoint",
            "whyNone",
            "activeModel",
            "pausedUntil",
            "pauseReason",
        ]),
    ),
    ("OrgEmbeddingsChange", Members::Only(&["provider"])),
    ("OrgEmbeddingsTestResult", Members::AllBut(&["model"])),
    ("EmbeddingsServing", Members::AsWritten),
    ("Provider", Members::AsWritten),
    ("EmbeddingsProgress", Members::All),
];
