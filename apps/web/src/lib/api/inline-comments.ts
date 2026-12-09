/**
 * Lazy server HTTP client for `/api/v1/w/{workspaceId}/blocks/{blockId}/inline-threads/*`.
 * Loaded on demand (`ServerRequests.inlineComments`) so pre-auth, board, and wiki
 * entry chunks carry zero bytes of inline-review client code.
 */
import type {
  InlineCommentMessage,
  InlineCommentMessagePatchRequest,
  InlineCommentsApi,
  InlineCommentStatusFilter,
  InlineCommentThread,
  NewInlineCommentMessageRequest,
  NewInlineCommentThreadRequest,
} from '../state/inline-comments-types.ts';

import type { Schemas } from './convert.ts';
import type { Http, RequestOptions } from './http.ts';
import { underWorkspace, type WorkspacePath } from './requests.ts';

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
type All<T extends readonly true[]> = T;

export type InlineCommentTypesAgree = All<
  [
    Same<InlineCommentMessage, Schemas['InlineCommentMessage']>,
    Same<InlineCommentThread, Schemas['InlineCommentThread']>,
    Same<NewInlineCommentThreadRequest, Schemas['NewInlineCommentThread']>,
    Same<NewInlineCommentMessageRequest, Schemas['NewInlineCommentMessage']>,
    Same<InlineCommentMessagePatchRequest, Schemas['InlineCommentMessagePatch']>,
  ]
>;

export class ServerInlineComments implements InlineCommentsApi {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  #ask<T>(
    workspaceId: string,
    path: WorkspacePath,
    params: Record<string, string>,
    options?: RequestOptions,
  ): Promise<T> {
    return this.#http.request<T>(underWorkspace(path), { workspaceId, ...params }, options);
  }

  list(
    workspaceId: string,
    blockId: string,
    status: InlineCommentStatusFilter = 'all',
  ): Promise<InlineCommentThread[]> {
    return this.#ask<Schemas['InlineCommentThread'][]>(
      workspaceId,
      '/blocks/{blockId}/inline-threads',
      { blockId },
      { query: { status } },
    );
  }

  createThread(
    workspaceId: string,
    blockId: string,
    request: NewInlineCommentThreadRequest,
  ): Promise<InlineCommentThread> {
    const body: Schemas['NewInlineCommentThread'] = request;
    return this.#ask<Schemas['InlineCommentThread']>(
      workspaceId,
      '/blocks/{blockId}/inline-threads',
      { blockId },
      { method: 'POST', json: body },
    );
  }

  addMessage(
    workspaceId: string,
    blockId: string,
    threadId: string,
    request: NewInlineCommentMessageRequest,
  ): Promise<InlineCommentMessage> {
    const body: Schemas['NewInlineCommentMessage'] = request;
    return this.#ask<Schemas['InlineCommentMessage']>(
      workspaceId,
      '/blocks/{blockId}/inline-threads/{threadId}/messages',
      { blockId, threadId },
      { method: 'POST', json: body },
    );
  }

  patchMessage(
    workspaceId: string,
    blockId: string,
    threadId: string,
    messageId: string,
    request: InlineCommentMessagePatchRequest,
  ): Promise<InlineCommentMessage> {
    const body: Schemas['InlineCommentMessagePatch'] = request;
    return this.#ask<Schemas['InlineCommentMessage']>(
      workspaceId,
      '/blocks/{blockId}/inline-threads/{threadId}/messages/{messageId}',
      { blockId, threadId, messageId },
      { method: 'PATCH', json: body },
    );
  }

  async deleteMessage(
    workspaceId: string,
    blockId: string,
    threadId: string,
    messageId: string,
  ): Promise<void> {
    await this.#ask<undefined>(
      workspaceId,
      '/blocks/{blockId}/inline-threads/{threadId}/messages/{messageId}',
      { blockId, threadId, messageId },
      { method: 'DELETE' },
    );
  }

  resolveThread(
    workspaceId: string,
    blockId: string,
    threadId: string,
  ): Promise<InlineCommentThread> {
    return this.#ask<Schemas['InlineCommentThread']>(
      workspaceId,
      '/blocks/{blockId}/inline-threads/{threadId}/resolve',
      { blockId, threadId },
      { method: 'POST', json: {} },
    );
  }

  reopenThread(
    workspaceId: string,
    blockId: string,
    threadId: string,
  ): Promise<InlineCommentThread> {
    return this.#ask<Schemas['InlineCommentThread']>(
      workspaceId,
      '/blocks/{blockId}/inline-threads/{threadId}/reopen',
      { blockId, threadId },
      { method: 'POST', json: {} },
    );
  }
}
