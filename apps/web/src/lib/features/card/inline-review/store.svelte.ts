/**
 * Reactive Svelte 5 state store for one block's inline comment threads.
 *
 * The latest load wins: an older load's answer is dropped (`#loads`), and a load that
 * a write of this store finished during is read again (`#writes`), as its answer may
 * not hold the write. Each write puts its answer into the list at once.
 */
import type {
  InlineCommentMessage,
  InlineCommentsApi,
  InlineCommentThread,
  NewInlineCommentThreadRequest,
} from '$lib/state/inline-comments-types.ts';

export type ReviewRailPresentation = 'docked' | 'drawer' | 'sheet';
export type ReviewRailTab = 'open' | 'resolved' | 'suggestions';

export class InlineCommentsStore {
  threads = $state.raw<InlineCommentThread[]>([]);
  /** Whether a load was answered: until then no thread is known to be gone. */
  answered = $state(false);
  loading = $state(false);
  failed = $state(false);
  busy = $state(false);
  error = $state<string | undefined>(undefined);

  readonly #workspaceId: string;
  readonly #blockId: string;
  readonly #loadApi: () => Promise<InlineCommentsApi>;
  /** Goes up with each load: only the latest load's answer is taken. */
  #loads = 0;
  /** Goes up with each write this store finished. */
  #writes = 0;
  #disposed = false;

  constructor(workspaceId: string, blockId: string, loadApi: () => Promise<InlineCommentsApi>) {
    this.#workspaceId = workspaceId;
    this.#blockId = blockId;
    this.#loadApi = loadApi;
  }

  readonly openThreads = $derived(this.threads.filter((thread) => thread.status === 'open'));
  readonly resolvedThreads = $derived(
    this.threads.filter((thread) => thread.status === 'resolved'),
  );

  #isDisposed(): boolean {
    return this.#disposed;
  }

  dispose(): void {
    this.#disposed = true;
    this.#loads += 1;
  }

  /** Reads the block's threads; `loading` holds until the latest load is answered. */
  async load(): Promise<void> {
    const load = ++this.#loads;
    const writes = this.#writes;
    this.loading = true;
    this.failed = false;
    try {
      const api = await this.#loadApi();
      const loaded = await api.list(this.#workspaceId, this.#blockId, 'all');
      if (this.#isDisposed() || load !== this.#loads) return;
      if (writes !== this.#writes) {
        // A write finished meanwhile, which the answer may not hold: read again.
        void this.load();
        return;
      }
      this.threads = loaded;
      this.answered = true;
    } catch {
      if (this.#isDisposed() || load !== this.#loads) return;
      this.failed = true;
    } finally {
      if (!this.#isDisposed() && load === this.#loads) {
        this.loading = false;
      }
    }
  }

  async createThread(
    request: NewInlineCommentThreadRequest,
  ): Promise<InlineCommentThread | undefined> {
    if (this.#isDisposed()) return undefined;
    this.busy = true;
    this.error = undefined;
    try {
      const api = await this.#loadApi();
      const created = await api.createThread(this.#workspaceId, this.#blockId, request);
      if (this.#isDisposed()) return undefined;
      this.#writes += 1;
      this.threads = [...this.threads, created];
      return created;
    } catch {
      if (!this.#isDisposed()) this.error = 'create_failed';
      return undefined;
    } finally {
      if (!this.#isDisposed()) this.busy = false;
    }
  }

  async addReply(
    threadId: string,
    body: string,
    mentions?: string[],
  ): Promise<InlineCommentMessage | undefined> {
    if (this.#isDisposed()) return undefined;
    this.busy = true;
    this.error = undefined;
    try {
      const api = await this.#loadApi();
      const added = await api.addMessage(this.#workspaceId, this.#blockId, threadId, {
        body,
        ...(mentions && mentions.length > 0 ? { mentions } : {}),
      });
      if (this.#isDisposed()) return undefined;
      this.#writes += 1;
      this.threads = this.threads.map((thread) =>
        thread.id === threadId
          ? { ...thread, updatedAt: added.createdAt, messages: [...thread.messages, added] }
          : thread,
      );
      return added;
    } catch {
      if (!this.#isDisposed()) this.error = 'reply_failed';
      return undefined;
    } finally {
      if (!this.#isDisposed()) this.busy = false;
    }
  }

  async editMessage(
    threadId: string,
    messageId: string,
    body: string,
    mentions?: string[],
  ): Promise<InlineCommentMessage | undefined> {
    if (this.#isDisposed()) return undefined;
    this.busy = true;
    this.error = undefined;
    try {
      const api = await this.#loadApi();
      const updated = await api.patchMessage(
        this.#workspaceId,
        this.#blockId,
        threadId,
        messageId,
        {
          body,
          ...(mentions && mentions.length > 0 ? { mentions } : {}),
        },
      );
      if (this.#isDisposed()) return undefined;
      this.#writes += 1;
      this.threads = this.threads.map((thread) =>
        thread.id === threadId
          ? {
              ...thread,
              updatedAt: updated.editedAt ?? thread.updatedAt,
              messages: thread.messages.map((msg) => (msg.id === messageId ? updated : msg)),
            }
          : thread,
      );
      return updated;
    } catch {
      if (!this.#isDisposed()) this.error = 'edit_failed';
      return undefined;
    } finally {
      if (!this.#isDisposed()) this.busy = false;
    }
  }

  async deleteMessage(threadId: string, messageId: string): Promise<boolean> {
    if (this.#isDisposed()) return false;
    this.busy = true;
    this.error = undefined;
    try {
      const api = await this.#loadApi();
      await api.deleteMessage(this.#workspaceId, this.#blockId, threadId, messageId);
      if (this.#isDisposed()) return false;
      this.#writes += 1;
      this.threads = this.threads
        .map((thread) =>
          thread.id === threadId
            ? { ...thread, messages: thread.messages.filter((msg) => msg.id !== messageId) }
            : thread,
        )
        .filter((thread) => thread.messages.length > 0);
      return true;
    } catch {
      if (!this.#isDisposed()) this.error = 'delete_failed';
      return false;
    } finally {
      if (!this.#isDisposed()) this.busy = false;
    }
  }

  async resolve(threadId: string): Promise<InlineCommentThread | undefined> {
    if (this.#isDisposed()) return undefined;
    this.busy = true;
    this.error = undefined;
    try {
      const api = await this.#loadApi();
      const updated = await api.resolveThread(this.#workspaceId, this.#blockId, threadId);
      if (this.#isDisposed()) return undefined;
      this.#writes += 1;
      this.threads = this.threads.map((thread) => (thread.id === threadId ? updated : thread));
      return updated;
    } catch {
      if (!this.#isDisposed()) this.error = 'resolve_failed';
      return undefined;
    } finally {
      if (!this.#isDisposed()) this.busy = false;
    }
  }

  async reopen(threadId: string): Promise<InlineCommentThread | undefined> {
    if (this.#isDisposed()) return undefined;
    this.busy = true;
    this.error = undefined;
    try {
      const api = await this.#loadApi();
      const updated = await api.reopenThread(this.#workspaceId, this.#blockId, threadId);
      if (this.#isDisposed()) return undefined;
      this.#writes += 1;
      this.threads = this.threads.map((thread) => (thread.id === threadId ? updated : thread));
      return updated;
    } catch {
      if (!this.#isDisposed()) this.error = 'reopen_failed';
      return undefined;
    } finally {
      if (!this.#isDisposed()) this.busy = false;
    }
  }
}
