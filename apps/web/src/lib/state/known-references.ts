/**
 * What is known of the blocks the references name (`ReferenceTitles`), by
 * `${workspaceId}/${id}`, and since when. An answer that was asked for before a
 * change was heard, before its container was taken away or before the workspace
 * was left says nothing any more: each question takes a stamp (`stamp`), and
 * its answer is held against it (`answer`).
 */
import { SvelteMap, SvelteSet } from 'svelte/reactivity';

import type { LinkedBlock } from './references.ts';

export interface ReadStamp {
  readonly session: number;
  readonly workspaceEpoch: number;
  readonly asked: number;
}

export class KnownReferences {
  readonly #titles = new SvelteMap<string, LinkedBlock | null>();
  /** What is being asked, with the answer it waits for. */
  readonly pending = new Map<string, Promise<void>>();
  /** What could not be asked and waits to be asked again. */
  readonly unanswered = new SvelteSet<string>();
  readonly #workspaceEpochs = new Map<string, number>();
  readonly #stampedWorkspaces = new Set<string>();
  readonly #containerEvictedAt = new Map<string, number>();
  readonly #changedAt = new Map<string, number>();
  #session = 0;
  #ticks = 0;

  get session(): number {
    return this.#session;
  }

  epochOf(workspaceId: string): number {
    return this.#workspaceEpochs.get(workspaceId) ?? 0;
  }

  /** Something is asked of the workspace: it has to be left (`leave`) when it goes. */
  enter(workspaceId: string): void {
    if (workspaceId) this.#stampedWorkspaces.add(workspaceId);
  }

  stamp(wsId: string, session = this.#session, epoch = this.epochOf(wsId)): ReadStamp {
    this.enter(wsId);
    return { session, workspaceEpoch: epoch, asked: this.#tick() };
  }

  isValid(workspaceId: string, session: number, workspaceEpoch: number): boolean {
    return session === this.#session && workspaceEpoch === this.epochOf(workspaceId);
  }

  /** A new moment, after everything heard so far. */
  #tick(): number {
    return ++this.#ticks;
  }

  has(key: string): boolean {
    return this.#titles.has(key);
  }

  get(key: string): LinkedBlock | null | undefined {
    return this.#titles.get(key);
  }

  /** Whether the key is known or being asked: what is heard of it is kept. */
  held(key: string): boolean {
    return this.#titles.has(key) || this.pending.has(key);
  }

  /** The identifiers known in the workspace that `wanted` picks. */
  idsIn(workspaceId: string, wanted: (linked: LinkedBlock | null) => boolean): string[] {
    const prefix = `${workspaceId}/`;
    return [...this.#titles]
      .filter(([key, linked]) => key.startsWith(prefix) && wanted(linked))
      .map(([key]) => key.slice(prefix.length));
  }

  /** The workspaces something was asked of, or is known of. */
  workspaces(): string[] {
    const keys = [...this.#titles.keys(), ...this.pending.keys(), ...this.unanswered];
    return [...this.#stampedWorkspaces, ...keys.map((key) => key.slice(0, key.indexOf('/')))];
  }

  learn(workspaceId: string, blocks: readonly LinkedBlock[], stamp: ReadStamp): void {
    for (const linked of blocks) this.answer(workspaceId, linked.id, linked, stamp);
  }

  /** Holds what was answered for `stamp`, unless evicted or superseded by a newer change. */
  answer(workspaceId: string, id: string, linked: LinkedBlock | null, stamp: ReadStamp): void {
    if (!this.isValid(workspaceId, stamp.session, stamp.workspaceEpoch)) return;
    const key = `${workspaceId}/${id}`;
    if ((this.#changedAt.get(key) ?? 0) > stamp.asked) return;
    const evicted = linked ? (this.#containerEvictedAt.get(linked.containerId) ?? 0) : 0;
    this.unanswered.delete(key);
    this.#titles.set(key, evicted > stamp.asked ? null : linked);
  }

  /** Holds what a change says of a key that is `held`. */
  hear(key: string, linked: LinkedBlock): void {
    if (!this.held(key)) return;
    this.#changedAt.set(key, this.#tick());
    this.#titles.set(key, linked);
  }

  /** A change took away what the key names. */
  unsee(key: string): void {
    this.unanswered.delete(key);
    if (!this.held(key) || this.#titles.get(key) === null) return;
    this.#changedAt.set(key, this.#tick());
    this.#titles.set(key, null);
  }

  /** The container is gone for the reader, and with it all that is known to be in it. */
  loseContainer(containerId: string): void {
    const tick = this.#tick();
    this.#containerEvictedAt.set(containerId, tick);
    for (const [key, linked] of [...this.#titles]) {
      if (linked?.containerId === containerId) {
        this.#changedAt.set(key, tick);
        this.unanswered.delete(key);
        this.#titles.set(key, null);
      }
    }
  }

  /** The workspace is gone for the reader: nothing of it is known, and no answer on its way counts. */
  leave(workspaceId: string): void {
    this.#workspaceEpochs.set(workspaceId, this.epochOf(workspaceId) + 1);
    this.#stampedWorkspaces.delete(workspaceId);
    const prefix = `${workspaceId}/`;
    for (const col of [this.pending, this.#titles, this.#changedAt, this.unanswered]) {
      for (const key of [...col.keys()]) if (key.startsWith(prefix)) col.delete(key);
    }
  }

  /** The session is over: nothing is known, and no answer on its way counts. */
  clear(): void {
    this.#session += 1;
    this.#ticks += 1;
    const cols = [this.#workspaceEpochs, this.#stampedWorkspaces, this.#containerEvictedAt];
    for (const col of [...cols, this.pending, this.#titles, this.#changedAt, this.unanswered]) {
      col.clear();
    }
  }
}
