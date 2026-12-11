/**
 * Reactive workspace-scoped store for Synced Blocks (`SyncedBlockView.svelte`,
 * `SyncedBlockHost.svelte`).
 *
 * Ref-counts active mounts (`acquire`/`release`), subscribes to workspace
 * `syncedBlockChanged` and `resync` events while any block is mounted, orders
 * concurrent reads with per-ID sequence guards, and sends the saves of one
 * synced block one after another, each from the version its editor's content
 * was made on (`SyncedBlockBase`): a write that came from elsewhere meanwhile is
 * met as a conflict, never written over. A cached block that nobody shows
 * hears no events, so it is read again when it is shown again.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { DocNode } from '../editor/schema.ts';

import { isBackendError, type Change } from './backend.ts';
import type { SyncedBlocks, SyncedBlockView } from './synced-block-types.ts';
import type { Workspace } from './workspace.svelte.ts';

export type SyncedBlockStatus = 'loading' | 'ready' | 'unseen' | 'deleted' | 'failed';

export interface SyncedBlockEntry {
  readonly status: SyncedBlockStatus;
  readonly view?: SyncedBlockView | undefined;
  readonly revision: number;
  readonly lastEditedBy?: string | undefined;
  readonly saving: boolean;
  readonly conflict: boolean;
  readonly error?: unknown;
}

/**
 * The version an editor's content was made on: what its saves expect, which
 * the store moves on with each of them that lands.
 */
export interface SyncedBlockBase {
  version: number;
}

export class SyncedBlocksStore {
  readonly #workspace: Workspace;
  readonly #entries = new SvelteMap<string, SyncedBlockEntry>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- ref-count & request sequencing, never rendered
  readonly #refs = new Map<string, number>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- request sequencing, never rendered
  readonly #seq = new Map<string, number>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- the save each next one waits for, never rendered
  readonly #saves = new Map<string, Promise<unknown>>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- cached blocks no event keeps fresh, never rendered
  readonly #stale = new Set<string>();
  #unwatch: (() => void) | undefined;
  #watchedWorkspaceId: string | undefined;

  constructor(workspace: Workspace) {
    this.#workspace = workspace;
  }

  /** Reactive state for `syncedBlockId` (returns a loading entry before the first fetch). */
  entry(syncedBlockId: string): SyncedBlockEntry {
    return (
      this.#entries.get(syncedBlockId) ?? {
        status: 'loading',
        revision: 0,
        saving: false,
        conflict: false,
      }
    );
  }

  /**
   * Registers an active mount of `syncedBlockId`, starting live listening and
   * loading it, or reading it again where what is cached may be stale: it was
   * shown by nobody since, it could not be seen (access may have been given
   * since), or it failed. The first mount has typed nothing yet, so it starts
   * with no conflict.
   */
  acquire(syncedBlockId: string): () => void {
    this.#syncWorkspace();
    const next = (this.#refs.get(syncedBlockId) ?? 0) + 1;
    this.#refs.set(syncedBlockId, next);
    this.#ensureWatching();
    const existing = this.#entries.get(syncedBlockId);
    if (existing?.status !== 'ready' || this.#stale.has(syncedBlockId)) {
      this.#stale.delete(syncedBlockId);
      void this.load(syncedBlockId, { force: true, clearConflict: next === 1 });
    }
    let released = false;
    return () => {
      if (released) return;
      released = true;
      const left = (this.#refs.get(syncedBlockId) ?? 1) - 1;
      if (left <= 0) {
        this.#refs.delete(syncedBlockId);
        this.#stale.add(syncedBlockId);
      } else {
        this.#refs.set(syncedBlockId, left);
      }
      if (this.#refs.size === 0) {
        this.#stopWatching();
      }
    };
  }

  /** Fetches the latest state of `syncedBlockId` from the backend, discarding stale responses. */
  async load(
    syncedBlockId: string,
    options: { force?: boolean; clearConflict?: boolean } = {},
  ): Promise<SyncedBlockView | undefined> {
    this.#syncWorkspace();
    const workspaceId = this.#workspace.info?.id;
    const api = await this.#api();
    if (!workspaceId || !api) {
      this.#setUnseen(syncedBlockId);
      return undefined;
    }

    const mine = this.#bumpSeq(syncedBlockId);
    const prev = this.#entries.get(syncedBlockId);
    if (!prev || prev.status === 'failed' || options.clearConflict) {
      this.#entries.set(syncedBlockId, {
        status: prev?.view ? 'ready' : 'loading',
        view: prev?.view,
        revision: prev?.revision ?? 0,
        lastEditedBy: prev?.lastEditedBy,
        saving: prev?.saving ?? false,
        conflict: false,
      });
    }

    try {
      const view = await api.get(workspaceId, syncedBlockId);
      if (mine !== this.#seq.get(syncedBlockId)) return undefined;
      if (this.#workspace.info?.id !== workspaceId) return undefined;
      const current = this.#entries.get(syncedBlockId);
      if (!options.force && current?.view && view.version < current.view.version) {
        return current.view;
      }
      const versionChanged = current?.view?.version !== view.version;
      const bodyChanged = versionChanged || options.clearConflict === true;
      const preservedEditor = current && !bodyChanged ? current.lastEditedBy : undefined;
      this.#entries.set(syncedBlockId, {
        status: 'ready',
        view,
        revision: (current?.revision ?? 0) + (bodyChanged ? 1 : 0),
        lastEditedBy: preservedEditor,
        saving: current?.saving ?? false,
        conflict: options.clearConflict === true ? false : (current?.conflict ?? false),
      });
      return view;
    } catch (error) {
      if (mine !== this.#seq.get(syncedBlockId)) return undefined;
      if (isBackendError(error) && (error.status === 404 || error.status === 403)) {
        this.#setUnseen(syncedBlockId);
        return undefined;
      }
      const current = this.#entries.get(syncedBlockId);
      this.#entries.set(syncedBlockId, {
        status: current?.view ? 'ready' : 'failed',
        view: current?.view,
        revision: current?.revision ?? 0,
        lastEditedBy: current?.lastEditedBy,
        saving: false,
        conflict: current?.conflict ?? false,
        error,
      });
      return undefined;
    }
  }

  /** Creates a new synced block owned by `sourceContainerId` and caches it immediately. */
  async create(
    sourceContainerId: string,
    initialBody?: DocNode,
    title?: string,
  ): Promise<SyncedBlockView | undefined> {
    this.#syncWorkspace();
    const workspaceId = this.#workspace.info?.id;
    const api = await this.#api();
    if (!workspaceId || !api) return undefined;
    try {
      const view = await api.create(workspaceId, {
        sourceContainerId,
        title,
        bodyJson: initialBody ?? null,
      });
      this.#bumpSeq(view.id);
      this.#entries.set(view.id, {
        status: 'ready',
        view,
        revision: 1,
        saving: false,
        conflict: false,
      });
      return view;
    } catch (error) {
      this.#workspace.report('save', error);
      return undefined;
    }
  }

  /**
   * Saves `bodyJson` as the body of `syncedBlockId` after the saves of it sent
   * before, expecting `base.version` as it is when this one is sent: the
   * version the editor's content was made on, which each save that lands moves
   * on. A write of elsewhere since makes it a conflict (`entry.conflict`). One sent
   * again by the view that kept it names the `account` it was written under.
   */
  save(
    syncedBlockId: string,
    bodyJson: DocNode | null,
    editorToken: string,
    base: SyncedBlockBase,
    { title, account }: { title?: string; account?: string } = {},
  ): Promise<SyncedBlockView | undefined> {
    const before = this.#saves.get(syncedBlockId) ?? Promise.resolve();
    const send = (): Promise<SyncedBlockView | undefined> =>
      this.#send(syncedBlockId, bodyJson, editorToken, base, { title, account });
    // Sent once the one before is over, however that one ended.
    const sent = before.then(send, send);
    this.#saves.set(syncedBlockId, sent);
    void sent.finally(() => {
      if (this.#saves.get(syncedBlockId) === sent) this.#saves.delete(syncedBlockId);
    });
    return sent;
  }

  async #send(
    syncedBlockId: string,
    bodyJson: DocNode | null,
    editorToken: string,
    base: SyncedBlockBase,
    { title, account }: { title?: string; account?: string },
  ): Promise<SyncedBlockView | undefined> {
    this.#syncWorkspace();
    const workspaceId = this.#workspace.info?.id;
    const api = await this.#api();
    const current = this.#entries.get(syncedBlockId);
    if (!workspaceId || !api || current?.status !== 'ready' || !current.view) return undefined;

    const mine = this.#bumpSeq(syncedBlockId);
    this.#entries.set(syncedBlockId, { ...current, saving: true, error: undefined });

    try {
      const updated = await api.update(
        workspaceId,
        syncedBlockId,
        { expectedVersion: base.version, bodyJson, ...(title !== undefined ? { title } : {}) },
        account,
      );
      base.version = updated.version;
      const latest = this.#entries.get(syncedBlockId);
      // A read sent after this save may have been answered before it landed: what
      // is newer stays.
      if (
        mine !== this.#seq.get(syncedBlockId) &&
        (latest?.view?.version ?? 0) >= updated.version
      ) {
        if (latest) this.#entries.set(syncedBlockId, { ...latest, saving: false });
        return updated;
      }
      this.#entries.set(syncedBlockId, {
        status: 'ready',
        view: updated,
        revision: (latest?.revision ?? 0) + 1,
        lastEditedBy: editorToken,
        saving: false,
        conflict: false,
      });
      return updated;
    } catch (error) {
      const latest = this.#entries.get(syncedBlockId);
      if (isBackendError(error) && error.status === 409 && error.reason === 'version_conflict') {
        this.#entries.set(syncedBlockId, {
          status: latest?.view ? 'ready' : 'failed',
          view: latest?.view,
          revision: latest?.revision ?? 0,
          lastEditedBy: latest?.lastEditedBy,
          saving: false,
          conflict: true,
          error,
        });
        return undefined;
      }
      if (isBackendError(error) && error.status === 404) {
        this.#setUnseen(syncedBlockId);
        return undefined;
      }
      this.#entries.set(syncedBlockId, {
        status: latest?.view ? 'ready' : 'failed',
        view: latest?.view,
        revision: latest?.revision ?? 0,
        lastEditedBy: latest?.lastEditedBy,
        saving: false,
        conflict: latest?.conflict ?? false,
        error,
      });
      this.#workspace.report('save', error);
      return undefined;
    }
  }

  /** Deletes a synced block and marks it deleted across mounted instances. */
  async remove(syncedBlockId: string): Promise<boolean> {
    const workspaceId = this.#workspace.info?.id;
    const api = await this.#api();
    if (!workspaceId || !api) return false;
    try {
      await api.remove(workspaceId, syncedBlockId);
      this.#markDeleted(syncedBlockId);
      return true;
    } catch (error) {
      this.#workspace.report('save', error);
      return false;
    }
  }

  async #api(): Promise<SyncedBlocks | undefined> {
    const loader = this.#workspace.backend.syncedBlocks;
    return loader ? loader() : undefined;
  }

  #bumpSeq(syncedBlockId: string): number {
    const next = (this.#seq.get(syncedBlockId) ?? 0) + 1;
    this.#seq.set(syncedBlockId, next);
    return next;
  }

  #setUnseen(syncedBlockId: string): void {
    const current = this.#entries.get(syncedBlockId);
    this.#entries.set(syncedBlockId, {
      status: 'unseen',
      revision: (current?.revision ?? 0) + 1,
      saving: false,
      conflict: false,
    });
  }

  #markDeleted(syncedBlockId: string): void {
    this.#bumpSeq(syncedBlockId);
    const current = this.#entries.get(syncedBlockId);
    this.#entries.set(syncedBlockId, {
      status: 'deleted',
      revision: (current?.revision ?? 0) + 1,
      saving: false,
      conflict: false,
    });
  }

  #syncWorkspace(): void {
    const currentWs = this.#workspace.info?.id;
    if (this.#watchedWorkspaceId === currentWs) return;
    this.#watchedWorkspaceId = currentWs;
    this.#entries.clear();
    this.#seq.clear();
    this.#stale.clear();
  }

  #ensureWatching(): void {
    if (this.#unwatch) return;
    this.#unwatch = this.#workspace.backend.watchSelf((change) => {
      this.#onChange(change);
    });
  }

  #stopWatching(): void {
    this.#unwatch?.();
    this.#unwatch = undefined;
    // Nothing is heard of them from now on.
    for (const id of this.#entries.keys()) this.#stale.add(id);
  }

  #onChange(change: Change): void {
    const workspaceId = this.#workspace.info?.id;
    if (change.kind === 'resync') {
      for (const id of this.#entries.keys()) {
        if (this.#refs.has(id)) void this.load(id, { force: true });
        else this.#stale.add(id);
      }
      return;
    }
    if (change.kind !== 'syncedBlock') return;
    if (workspaceId && change.workspaceId !== '' && change.workspaceId !== workspaceId) return;
    if (!this.#entries.has(change.syncedBlockId)) return;
    if (change.deleted) {
      this.#markDeleted(change.syncedBlockId);
      return;
    }
    // A cached block nobody shows is read again when it is shown again.
    if (!this.#refs.has(change.syncedBlockId)) {
      this.#stale.add(change.syncedBlockId);
      return;
    }
    const existing = this.#entries.get(change.syncedBlockId);
    // Avoid racing with our own in-flight save whose response carries `version + 1`
    // (or `409 version_conflict` if another writer won).
    if (existing?.saving && change.version <= (existing.view?.version ?? 0) + 1) return;
    if (!existing?.view || change.version >= existing.view.version) {
      void this.load(change.syncedBlockId, { force: true });
    }
  }
}

const byWorkspace = new WeakMap<Workspace, SyncedBlocksStore>();

/** Returns the workspace's reactive store for synced blocks. */
export function syncedBlocksStore(workspace: Workspace): SyncedBlocksStore {
  let held = byWorkspace.get(workspace);
  if (!held) {
    held = new SyncedBlocksStore(workspace);
    byWorkspace.set(workspace, held);
  }
  return held;
}
