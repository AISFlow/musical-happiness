//! OpenAPI schema presence definitions for inline comment threads and messages.

use super::super::Members;

/// Inline comment thread and message schemas.
pub(super) const INLINE_COMMENTS: &[(&str, Members)] = &[
    ("InlineCommentStatus", Members::AsWritten),
    (
        "InlineCommentMessage",
        Members::AllBut(&["authorId", "editedAt"]),
    ),
    (
        "InlineCommentThread",
        Members::AllBut(&["createdBy", "resolvedBy", "resolvedAt"]),
    ),
    ("NewInlineCommentThread", Members::Only(&["body"])),
    ("NewInlineCommentMessage", Members::Only(&["body"])),
    ("InlineCommentMessagePatch", Members::Only(&["body"])),
];
