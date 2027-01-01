/**
 * The reader's changes on their way to the server, from being written until
 * they are answered, as a room keeps them (`doc-room.ts`): gathered, packed
 * into frames, sent, and counted until the server's answer.
 */

import { packFitting } from './doc-frame.ts';
import type { RoomLimits } from './doc-room-waits.ts';

export class OutgoingChanges {
  readonly #merge: (updates: Uint8Array[]) => Uint8Array;
  readonly #limits: RoomLimits;
  /** Changes not yet put into a frame, frames not yet sent, frames not yet answered. */
  #buffer: Uint8Array[] = [];
  #outbox: Uint8Array[] = [];
  #unacked = 0;
  /** Answers still to come for frames given up while the room's number stayed: they are about nothing now. */
  #stale = 0;

  constructor(merge: (updates: Uint8Array[]) => Uint8Array, limits: RoomLimits) {
    this.#merge = merge;
    this.#limits = limits;
  }

  /** Whether some of them were not sent yet. */
  get waiting(): boolean {
    return this.#buffer.length + this.#outbox.length > 0;
  }

  /** Whether all of them were sent, and answered. */
  get done(): boolean {
    return !this.waiting && this.#unacked === 0;
  }

  add(update: Uint8Array): void {
    this.#buffer.push(update);
  }

  /**
   * Gives up what was not sent and what was not answered. In the same room, the
   * answers to what was sent still come: they are not about what is sent next.
   */
  giveUp(): void {
    this.#buffer = [];
    this.#outbox = [];
    this.#stale += this.#unacked;
    this.#unacked = 0;
  }

  /** Gives up everything where no answer to it comes, or one that is told apart by itself. */
  forget(): void {
    this.giveUp();
    this.#stale = 0;
  }

  /** Takes an answer that is about what was given up, if one is still to come. */
  takeStale(): boolean {
    if (this.#stale === 0) return false;
    this.#stale -= 1;
    return true;
  }

  /** The server answered a frame. */
  answered(): void {
    this.#unacked = Math.max(0, this.#unacked - 1);
  }

  /**
   * Puts what was gathered into frames and takes the next to send; with `all`,
   * every one. One change larger than the server takes cannot be sent
   * (`tooLarge`): all that was written before it goes first.
   */
  take(all: boolean): { payloads: Uint8Array[]; tooLarge: boolean } {
    const { payloads, tooLarge } = packFitting(this.#buffer, this.#limits.updateBytes, this.#merge);
    this.#buffer = [];
    this.#outbox.push(...payloads);
    const next = this.#outbox.splice(0, all || tooLarge ? this.#outbox.length : 1);
    this.#unacked += next.length;
    return { payloads: next, tooLarge };
  }
}
