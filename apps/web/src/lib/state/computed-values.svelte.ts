/**
 * The computed values of an open board's formulas and rollups
 * (`Backend.computed`), kept where cells read them (`computed.svelte.ts`).
 *
 * No change message carries a computed value, and a rollup depends on other
 * cards, the board's definition and time entries: so every change of the
 * board or its cards, and every resync, is a reason to read them all again, a
 * moment later, once for a burst of changes. So is a change of a board whose
 * cards a rollup gathers by a relation, of its cards, or of who reads it: such
 * boards are watched as the board's definition names them. A reading overtaken
 * by a later one is dropped, so that what is kept is never older than what is
 * shown. While nothing holds the values (`retain`), or the board is parked,
 * nothing is read or watched and nothing is kept.
 */
import { untrack } from 'svelte';

import { forgetComputed, keepComputed } from '../logic/computed.svelte.ts';

import type { Container, PropertyTemplate } from '../logic/wire.ts';

import type { Change } from './changes.ts';
import { timeTracker } from './time.svelte.ts';
import type { Workspace } from './workspace.svelte.ts';

/** How long after a change the values are read again: one reading for a burst of changes. */
export const COMPUTED_REREAD_MS = 300;

const REREAD_ON: ReadonlySet<Change['kind']> = new Set([
  'container',
  'blocks',
  'blocksDeleted',
  'resync',
]);

/** Of a linked board, whether the reader reads it as well: all it gives comes and goes with that. */
const REREAD_ON_LINKED: ReadonlySet<Change['kind']> = new Set([
  ...REREAD_ON,
  'containerDeleted',
  'members',
  'workspaceRole',
]);

/** The boards other than `ownId` whose cards the rollups among `properties`, its own, gather. */
function linkedBoards(properties: readonly PropertyTemplate[], ownId: string): Set<string> {
  const relations = new Set(
    properties.flatMap(({ rollup }) =>
      rollup?.source === 'relation' ? [rollup.relationPropertyId] : [],
    ),
  );
  return new Set(
    properties.flatMap(({ id, pairedBoardId }) =>
      relations.has(id) && pairedBoardId && pairedBoardId !== ownId ? [pairedBoardId] : [],
    ),
  );
}

export class ComputedValues {
  readonly #workspace: Workspace;
  readonly #boardId: string;
  /** The cards whose values are kept: consulted, never shown. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- bookkeeping, never shown
  readonly #known = new Set<string>();
  /** The linked boards watched, each as the list of boards had it: none, where it is not read. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- bookkeeping, never shown
  readonly #linked = new Map<string, { listed: Container | undefined; stop: () => void }>();
  #holders = 0;
  #reading = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #stopWatching: (() => void) | undefined;
  #stopTime: (() => void) | undefined;
  #stopFollowing: (() => void) | undefined;

  constructor(workspace: Workspace, boardId: string) {
    this.#workspace = workspace;
    this.#boardId = boardId;
  }

  /** Reads the values and keeps them current until every holder has let go. */
  retain(): () => void {
    this.#holders += 1;
    if (this.#holders === 1) this.#start();
    let held = true;
    return () => {
      if (!held) return;
      held = false;
      this.#holders -= 1;
      if (this.#holders === 0) this.pause();
    };
  }

  /** Reads the values again a moment from now, as after a change. */
  reread(): void {
    if (!this.#stopWatching) return;
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      this.#timer = undefined;
      void this.#read();
    }, COMPUTED_REREAD_MS);
  }

  /** Stops reading and forgets the values, the holders kept: the board was parked or closed. */
  pause(): void {
    this.#reading += 1;
    clearTimeout(this.#timer);
    this.#timer = undefined;
    this.#stopWatching?.();
    this.#stopWatching = undefined;
    this.#stopTime?.();
    this.#stopTime = undefined;
    this.#stopFollowing?.();
    this.#stopFollowing = undefined;
    for (const { stop } of this.#linked.values()) stop();
    this.#linked.clear();
    forgetComputed(this.#known);
  }

  /** Reads and watches again for the holders there are: the board is open again. */
  resume(): void {
    if (this.#holders > 0 && !this.#stopWatching) this.#start();
  }

  #start(): void {
    this.#stopWatching = this.#workspace.backend.watchContainer(this.#boardId, (change) => {
      if (REREAD_ON.has(change.kind)) this.reread();
    });
    this.#stopTime = timeTracker(this.#workspace)?.onChange(() => {
      this.reread();
    });
    untrack(() => this.#watchLinked());
    this.#stopFollowing = $effect.root(() => {
      $effect(() => {
        if (this.#watchLinked()) this.reread();
      });
    });
    void this.#read();
  }

  /**
   * Watches the boards the definition links now, and no other: whether one came to
   * them, or to or from the boards its reader reads, or was defined anew. The definition
   * is that of the open board, as a template is in no list, or else the listed one.
   */
  #watchLinked(): boolean {
    const { backend, board: open, containers } = this.#workspace;
    const listed = (id: string) => containers.find((container) => container.id === id);
    const own = (open?.boardId === this.#boardId ? open.board : undefined) ?? listed(this.#boardId);
    const linked = linkedBoards(own?.cardProperties ?? [], this.#boardId);
    for (const [id, { stop }] of this.#linked) {
      if (linked.has(id)) continue;
      stop();
      this.#linked.delete(id);
    }
    let changed = false;
    for (const id of linked) {
      const [watched, now] = [this.#linked.get(id), listed(id)];
      if (watched && watched.listed === now) continue;
      changed = true;
      const stop =
        watched?.stop ??
        backend.watchContainer(id, (change) => {
          if (REREAD_ON_LINKED.has(change.kind)) this.reread();
        });
      this.#linked.set(id, { listed: now, stop });
    }
    return changed;
  }

  async #read(): Promise<void> {
    this.#reading += 1;
    const reading = this.#reading;
    const make = this.#workspace.backend.computed;
    const workspaceId = this.#workspace.info?.id;
    if (!make || !workspaceId) return;
    try {
      const cards = await (await make()).values(workspaceId, this.#boardId);
      if (reading === this.#reading) keepComputed(cards, this.#known);
    } catch (error) {
      // A session or workspace that ended is left; otherwise the values are kept as they
      // were, and the next change reads them again.
      this.#workspace.ends(error, true);
    }
  }
}
