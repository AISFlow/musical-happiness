/**
 * The computed values of an open board's formulas and rollups
 * (`Backend.computed`), kept where cells read them (`computed.svelte.ts`).
 *
 * No change message carries a computed value, and a rollup depends on other
 * cards, the board's definition and time entries: so every change of the
 * board or its cards, and every resync, is a reason to read them all again, a
 * moment later, once for a burst of changes. A reading overtaken by a later
 * one is dropped, so that what is kept is never older than what is shown.
 * While nothing holds the values (`retain`), or the board is parked, nothing
 * is read and nothing is kept.
 */
import { forgetComputed, keepComputed } from '../logic/computed.svelte.ts';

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

export class ComputedValues {
  readonly #workspace: Workspace;
  readonly #boardId: string;
  /** The cards whose values are kept: consulted, never shown. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- bookkeeping, never shown
  readonly #known = new Set<string>();
  #holders = 0;
  #reading = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #stopWatching: (() => void) | undefined;
  #stopTime: (() => void) | undefined;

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
    void this.#read();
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
