/**
 * The articles being sent on, kept apart from the dialog that sends them. Closed while a page
 * is being made, the dialog opened again shows that one and sends no second; what came of it
 * stays until the reader has seen it.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { SentPlace } from './reader-place.ts';
import type { SendKind } from './reader-send.ts';

/** What is sent, and the name of where it goes. */
export interface Sending {
  readonly kind: SendKind;
  readonly into: string;
}

type Outcome =
  | { readonly state: 'going' }
  | { readonly state: 'made'; readonly place: SentPlace }
  | { readonly state: 'refused'; readonly problem: string };

export type Send = Sending & Outcome & { readonly seen?: boolean };

export class ReaderSends {
  readonly #of = new SvelteMap<string, Send>();

  of(itemId: string): Send | undefined {
    return this.#of.get(itemId);
  }

  /**
   * Sends an article by `write`, unless it is being sent already; what came of it. `said` is
   * what to say of a refusal, or nothing where the session is over.
   */
  async run(
    itemId: string,
    sending: Sending,
    write: () => Promise<SentPlace>,
    said: (error: unknown) => string | undefined,
  ): Promise<Send | undefined> {
    if (this.of(itemId)?.state === 'going') return undefined;
    this.#of.set(itemId, { ...sending, state: 'going' });
    let send: Send;
    try {
      send = { ...sending, state: 'made', place: await write() };
    } catch (error) {
      const problem = said(error);
      if (problem === undefined) {
        this.#of.delete(itemId);
        return undefined;
      }
      send = { ...sending, state: 'refused', problem };
    }
    this.#of.set(itemId, send);
    return send;
  }

  /** The dialog was closed: what had come of it by then was seen in it. */
  closed(itemId: string): void {
    const send = this.of(itemId);
    if (send && send.state !== 'going') this.#of.set(itemId, { ...send, seen: true });
  }

  /** Forgets what came of it; one on its way stays. */
  forget(itemId: string): void {
    if (this.of(itemId)?.state !== 'going') this.#of.delete(itemId);
  }
}
