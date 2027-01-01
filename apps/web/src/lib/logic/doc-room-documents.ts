/**
 * The two documents of a room (`doc-room.ts`): the one held, with what of the
 * reader's is in it that the server has not, and the one on its way from the
 * server. Whenever the one held is let go of with such changes, that is said
 * (`discarded`).
 */

import { SYNC_STEP_1, SYNC_STEP_2 } from './doc-frame.ts';
import type { RoomEffect, RoomFrame } from './doc-room-types.ts';

export class HeldDocument {
  /** The epoch of the document held. */
  epoch: number | undefined;
  /** A whole document of the epoch held is merged into it; otherwise it takes its place. */
  keep = true;
  /** Why the document held is not kept. */
  why = '';
  /** Changes of the reader are in it that the server did not answer for. */
  pending = false;
  /** Read only, it was changed here (the editor's own repair): it is not the server's any more. */
  tainted = false;

  /** It is not kept, for `why`: the next whole document takes its place. */
  giveWay(why: string): void {
    this.keep = false;
    this.why = why;
  }

  /** The server's document of this epoch is in it, or is it. */
  received(epoch: number): void {
    this.epoch = epoch;
    this.keep = true;
    this.why = '';
  }

  /** What of the reader's goes with the document, for `why`. */
  lose(why: string): RoomEffect[] {
    const lost = this.pending;
    this.pending = false;
    this.tainted = false;
    return lost ? [{ type: 'discarded', why }] : [];
  }

  /** Lets go of it, for `why`, with no other to take its place. */
  drop(why: string): RoomEffect[] {
    if (this.epoch === undefined) return [];
    const lost = this.lose(why);
    this.epoch = undefined;
    this.keep = true;
    return [...lost, { type: 'drop' }];
  }
}

/** What came of a document on its way: the whole, or with `theirs` what the one held lacks. */
export interface ArrivedDocument {
  update: Uint8Array;
  /** The server's state vector, sent before what the document held lacks. */
  theirs: Uint8Array | undefined;
}

export class IncomingDocument {
  /**
   * The next frames of the room are the document of this epoch: the whole, or
   * the server's state vector and what the one held lacks.
   */
  epoch: number | undefined;
  #theirs: Uint8Array | undefined;

  /** Another is on its way, or none. */
  expect(epoch: number | undefined): void {
    this.epoch = epoch;
    this.#theirs = undefined;
  }

  /** Takes a frame while a document is on its way: what came of it, once it is all here. */
  take({ epoch, sync, payload }: RoomFrame): ArrivedDocument | undefined {
    // Of the document before: the new one comes in the first frames of its epoch.
    if (epoch !== this.epoch) return undefined;
    // The server's state vector first: what follows is what the document held lacks.
    if (sync === SYNC_STEP_1) this.#theirs = payload;
    if (sync !== SYNC_STEP_2) return undefined;
    const theirs = this.#theirs;
    this.expect(undefined);
    return { update: payload, theirs };
  }
}
