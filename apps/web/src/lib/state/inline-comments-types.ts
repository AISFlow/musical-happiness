/**
 * Pure TypeScript types for anchored inline text-range comment threads (0 B at runtime).
 */

export type InlineCommentStatus = 'open' | 'resolved';

export type InlineCommentStatusFilter = 'open' | 'resolved' | 'all';

export interface InlineCommentMessage {
  id: string;
  threadId: string;
  authorId?: string | null;
  body: string;
  canEdit: boolean;
  canDelete: boolean;
  editedAt?: number | null;
  createdAt: number;
}

export interface InlineCommentThread {
  id: string;
  workspaceId: string;
  containerId: string;
  blockId: string;
  anchorQuote: string;
  status: InlineCommentStatus;
  createdBy?: string | null;
  resolvedBy?: string | null;
  resolvedAt?: number | null;
  createdAt: number;
  updatedAt: number;
  messages: InlineCommentMessage[];
  /** On a thread made with an `anchor`: whether the server marked its text. */
  anchored?: boolean | null;
}

export interface NewInlineCommentThreadRequest {
  anchorQuote?: string;
  body: string;
  mentions?: string[];
  /** Where the text is, for the server to mark: given by who may comment and not write. */
  anchor?: { start: string; end: string } | null;
}

export interface NewInlineCommentMessageRequest {
  body: string;
  mentions?: string[];
}

export interface InlineCommentMessagePatchRequest {
  body: string;
  mentions?: string[];
}

export interface InlineCommentsApi {
  list(
    workspaceId: string,
    blockId: string,
    status?: InlineCommentStatusFilter,
  ): Promise<InlineCommentThread[]>;
  createThread(
    workspaceId: string,
    blockId: string,
    request: NewInlineCommentThreadRequest,
  ): Promise<InlineCommentThread>;
  addMessage(
    workspaceId: string,
    blockId: string,
    threadId: string,
    request: NewInlineCommentMessageRequest,
  ): Promise<InlineCommentMessage>;
  patchMessage(
    workspaceId: string,
    blockId: string,
    threadId: string,
    messageId: string,
    request: InlineCommentMessagePatchRequest,
  ): Promise<InlineCommentMessage>;
  deleteMessage(
    workspaceId: string,
    blockId: string,
    threadId: string,
    messageId: string,
  ): Promise<void>;
  resolveThread(
    workspaceId: string,
    blockId: string,
    threadId: string,
  ): Promise<InlineCommentThread>;
  reopenThread(
    workspaceId: string,
    blockId: string,
    threadId: string,
  ): Promise<InlineCommentThread>;
}

export interface InlineCommentsOfBackend {
  readonly inlineComments?: () => Promise<InlineCommentsApi>;
}
