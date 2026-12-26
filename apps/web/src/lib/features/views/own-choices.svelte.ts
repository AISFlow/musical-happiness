/**
 * What a reader chose for one part of a view (a column of a table or of a
 * board) for themselves alone: the view itself is not changed, and nothing of
 * it goes to the server.
 *
 * Remembered on the device for each reader, view and part (lib/state/view-looks.ts),
 * a key a part, so that two tabs choosing for two columns keep both; a reader
 * without an account keeps it for the visit.
 */
import { SvelteMap } from 'svelte/reactivity';

import { readStored } from '$lib/device-storage.ts';
import { keepLook, lookKey } from '$lib/state/view-looks.ts';

export class OwnChoices {
  readonly #what: string;
  /** What was chosen on this page, by reader, view and part; undefined for a choice taken back. */
  readonly #chosen = new SvelteMap<string, string | undefined>();

  /** `what`: the name of the choice among a reader's ways of looking at a view. */
  constructor(what: string) {
    this.#what = what;
  }

  get(reader: string | undefined, viewId: string, partId: string): string | undefined {
    const part = `${viewId}:${partId}`;
    const slot = `${reader ?? ''}:${part}`;
    if (this.#chosen.has(slot)) return this.#chosen.get(slot);
    return (reader && readStored(lookKey(reader, this.#what, part))) || undefined;
  }

  /** Chooses `value`, or takes the choice back (undefined). */
  set(reader: string | undefined, viewId: string, partId: string, value: string | undefined): void {
    const part = `${viewId}:${partId}`;
    this.#chosen.set(`${reader ?? ''}:${part}`, value);
    // Storage off or full, no reader, or another signed in here since: kept for the visit.
    keepLook(reader, this.#what, part, value ?? null);
  }
}
