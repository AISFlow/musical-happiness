//! The operations under `/w/{workspaceId}` that answer a block of a board, a wiki or a
//! course: reactions to it and inline comment threads on its text.

pub(super) const BLOCK_ROUTES: &str = "
    PUT /containers/{containerId}/blocks/{blockId}/reactions/{emoji} addReaction
    DELETE /containers/{containerId}/blocks/{blockId}/reactions/{emoji} removeReaction
    GET /blocks/{blockId}/inline-threads listInlineCommentThreads
    POST /blocks/{blockId}/inline-threads createInlineCommentThread
    POST /blocks/{blockId}/inline-threads/{threadId}/messages createInlineCommentMessage
    PATCH /blocks/{blockId}/inline-threads/{threadId}/messages/{messageId} patchInlineCommentMessage
    DELETE /blocks/{blockId}/inline-threads/{threadId}/messages/{messageId} deleteInlineCommentMessage
    POST /blocks/{blockId}/inline-threads/{threadId}/resolve resolveInlineCommentThread
    POST /blocks/{blockId}/inline-threads/{threadId}/reopen reopenInlineCommentThread
";
