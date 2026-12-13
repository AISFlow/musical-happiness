/**
 * Lazy in-memory implementation of inline text-range comment threads for Vitest
 * UI tests and offline demos.
 */
import { createId } from '../../logic/wire.ts';
import { BackendError } from '../backend.ts';
import type {
  InlineCommentMessage,
  InlineCommentMessagePatchRequest,
  InlineCommentsApi,
  InlineCommentStatusFilter,
  InlineCommentThread,
  NewInlineCommentMessageRequest,
  NewInlineCommentThreadRequest,
} from '../inline-comments-types.ts';

import { memoryInlineCommentRights } from './container-access.ts';
import type { World } from './world.ts';

const threadsByWorld = new WeakMap<World, Map<string, InlineCommentThread[]>>();

function blockThreads(world: World, blockId: string): InlineCommentThread[] {
  let byBlock = threadsByWorld.get(world);
  if (!byBlock) {
    byBlock = new Map();
    threadsByWorld.set(world, byBlock);
  }
  let list = byBlock.get(blockId);
  if (!list) {
    list = [];
    byBlock.set(blockId, list);
  }
  return list;
}

export class MemoryInlineComments implements InlineCommentsApi {
  readonly #world: World;
  readonly #userId: string;

  constructor(world: World, userId: string) {
    this.#world = world;
    this.#userId = userId;
  }

  /** Tells the readers of the block's container that its threads changed, as the server does. */
  #told<T>(blockId: string, done: T): Promise<T> {
    const containerId = this.#world.blocks.get(blockId)?.containerId;
    if (containerId) {
      this.#world.tellReaders(containerId, { kind: 'inlineThreads', containerId, blockId });
    }
    return Promise.resolve(done);
  }

  #withRights(thread: InlineCommentThread): InlineCommentThread {
    const cloned = structuredClone(thread);
    cloned.messages = cloned.messages.map((message) => ({
      ...message,
      ...memoryInlineCommentRights(this.#world, this.#userId, cloned.containerId, message.authorId),
    }));
    return cloned;
  }

  #messageWithRights(containerId: string, message: InlineCommentMessage): InlineCommentMessage {
    return {
      ...structuredClone(message),
      ...memoryInlineCommentRights(this.#world, this.#userId, containerId, message.authorId),
    };
  }

  list(
    _workspaceId: string,
    blockId: string,
    status: InlineCommentStatusFilter = 'all',
  ): Promise<InlineCommentThread[]> {
    const found = blockThreads(this.#world, blockId).filter(
      (thread) => status === 'all' || thread.status === status,
    );
    return Promise.resolve(found.map((thread) => this.#withRights(thread)));
  }

  createThread(
    workspaceId: string,
    blockId: string,
    request: NewInlineCommentThreadRequest,
  ): Promise<InlineCommentThread> {
    const body = request.body.trim();
    if (body === '' || body.length > 4000) {
      return Promise.reject(new BackendError(400, { detail: 'invalid inline comment body' }));
    }
    const anchorQuote = (request.anchorQuote ?? '').trim();
    if (anchorQuote.length > 500) {
      return Promise.reject(new BackendError(400, { detail: 'anchor quote too long' }));
    }
    const list = blockThreads(this.#world, blockId);
    if (list.length >= 300) {
      return Promise.reject(new BackendError(400, { detail: 'too many threads on block' }));
    }
    const now = Date.now();
    const threadId = createId('block');
    const message: InlineCommentMessage = {
      id: createId('block'),
      threadId,
      authorId: this.#userId,
      body,
      canEdit: true,
      canDelete: true,
      editedAt: null,
      createdAt: now,
    };
    const thread: InlineCommentThread = {
      id: threadId,
      workspaceId,
      containerId: this.#world.blocks.get(blockId)?.containerId ?? workspaceId,
      blockId,
      anchorQuote,
      status: 'open',
      createdBy: this.#userId,
      resolvedBy: null,
      resolvedAt: null,
      createdAt: now,
      updatedAt: now,
      messages: [message],
    };
    list.push(thread);
    // No shared document here to mark the text in, as the server does.
    if (request.anchor)
      return this.#told(blockId, { ...this.#withRights(thread), anchored: false });
    return this.#told(blockId, this.#withRights(thread));
  }

  addMessage(
    _workspaceId: string,
    blockId: string,
    threadId: string,
    request: NewInlineCommentMessageRequest,
  ): Promise<InlineCommentMessage> {
    const body = request.body.trim();
    if (body === '' || body.length > 4000) {
      return Promise.reject(new BackendError(400, { detail: 'invalid inline comment body' }));
    }
    const thread = blockThreads(this.#world, blockId).find((t) => t.id === threadId);
    if (!thread) return Promise.reject(new BackendError(404, { detail: 'thread not found' }));
    if (thread.messages.length >= 100) {
      return Promise.reject(new BackendError(400, { detail: 'too many messages in thread' }));
    }
    const now = Date.now();
    const message: InlineCommentMessage = {
      id: createId('block'),
      threadId,
      authorId: this.#userId,
      body,
      canEdit: true,
      canDelete: true,
      editedAt: null,
      createdAt: now,
    };
    thread.messages.push(message);
    thread.updatedAt = now;
    return this.#told(blockId, this.#messageWithRights(thread.containerId, message));
  }

  patchMessage(
    _workspaceId: string,
    blockId: string,
    threadId: string,
    messageId: string,
    request: InlineCommentMessagePatchRequest,
  ): Promise<InlineCommentMessage> {
    const body = request.body.trim();
    if (body === '' || body.length > 4000) {
      return Promise.reject(new BackendError(400, { detail: 'invalid inline comment body' }));
    }
    const thread = blockThreads(this.#world, blockId).find((t) => t.id === threadId);
    const message = thread?.messages.find((m) => m.id === messageId);
    if (!thread || !message) {
      return Promise.reject(new BackendError(404, { detail: 'message not found' }));
    }
    if (message.authorId !== this.#userId) {
      return Promise.reject(new BackendError(403, { detail: 'only the author can edit' }));
    }
    const now = Date.now();
    message.body = body;
    message.editedAt = now;
    thread.updatedAt = now;
    return this.#told(blockId, this.#messageWithRights(thread.containerId, message));
  }

  deleteMessage(
    _workspaceId: string,
    blockId: string,
    threadId: string,
    messageId: string,
  ): Promise<void> {
    const list = blockThreads(this.#world, blockId);
    const idx = list.findIndex((t) => t.id === threadId);
    const thread = idx >= 0 ? list[idx] : undefined;
    if (!thread) return Promise.reject(new BackendError(404, { detail: 'thread not found' }));
    const msgIdx = thread.messages.findIndex((m) => m.id === messageId);
    if (msgIdx < 0) return Promise.reject(new BackendError(404, { detail: 'message not found' }));
    thread.messages.splice(msgIdx, 1);
    if (thread.messages.length === 0) {
      list.splice(idx, 1);
    } else {
      thread.updatedAt = Date.now();
    }
    return this.#told(blockId, undefined);
  }

  resolveThread(
    _workspaceId: string,
    blockId: string,
    threadId: string,
  ): Promise<InlineCommentThread> {
    const thread = blockThreads(this.#world, blockId).find((t) => t.id === threadId);
    if (!thread) return Promise.reject(new BackendError(404, { detail: 'thread not found' }));
    const now = Date.now();
    thread.status = 'resolved';
    thread.resolvedBy = this.#userId;
    thread.resolvedAt = now;
    thread.updatedAt = now;
    return this.#told(blockId, this.#withRights(thread));
  }

  reopenThread(
    _workspaceId: string,
    blockId: string,
    threadId: string,
  ): Promise<InlineCommentThread> {
    const thread = blockThreads(this.#world, blockId).find((t) => t.id === threadId);
    if (!thread) return Promise.reject(new BackendError(404, { detail: 'thread not found' }));
    const now = Date.now();
    thread.status = 'open';
    thread.resolvedBy = null;
    thread.resolvedAt = null;
    thread.updatedAt = now;
    return this.#told(blockId, this.#withRights(thread));
  }
}
