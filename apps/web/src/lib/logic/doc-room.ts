/**
 * One room of a card's body edited together, as its client sees it: a state
 * machine with no input or output of its own (`contracts/websocket.md`,
 * section 6). It is told what happens (`take`) and answers what is to be
 * done (`RoomEffect`); whoever runs it owns the connection, the timers and
 * the Y document, of which this knows only bytes.
 *
 * The phases:
 *
 * - `offline`: no connection. A document held is kept, to go on from.
 * - `joining`: asked to be let in, no document held yet.
 * - `joined`: in the room, with the document; `mode` says whether it may write.
 * - `receiving`: a document is held and another whole one is on its way
 *   (let in again, or the server made the document anew). Nothing is sent.
 * - `out`: not in the room, with the server's reason. Some reasons are tried
 *   again after a wait; `not_found` is not.
 *
 * The document is received again in four cases. `docReset`: a new `epoch`
 * is another document (the one held is dropped), the same is merged.
 * `docNack`: the refused change is in the reader's document alone, so the
 * room is joined once more and the document dropped for the server's (a
 * change the server only could not take just now is kept and offered
 * again). `docLeft`, and a connection that came back: joined again, saying
 * which document is held, and one of the same `epoch` goes on: the server
 * sends its state vector and what the reader lacks, or the whole, and what
 * it lacks of the reader's goes to it.
 *
 * The documents and the changes on their way are parts of their own
 * (`doc-room-documents.ts`, `doc-room-outgoing.ts`).
 */

import { SYNC_STEP_2, SYNC_UPDATE } from './doc-frame.ts';
import {
  ANSWER_WAIT,
  FINAL,
  FLUSH_WAIT,
  PACE,
  PACE_WAIT,
  RESET_WAIT,
  RETRY_WAITS,
  ROOM_LIMITS,
  type RoomLimits,
} from './doc-room-waits.ts';
import { HeldDocument, IncomingDocument, type ArrivedDocument } from './doc-room-documents.ts';
import { OutgoingChanges } from './doc-room-outgoing.ts';
import type {
  DocMode,
  RoomEffect,
  RoomEvent,
  RoomFrame,
  RoomMessage,
  RoomPhase,
  RoomStatus,
  RoomTimer,
} from './doc-room-types.ts';

export type * from './doc-room-types.ts';
export {
  FLUSH_WAIT,
  PACE_WAIT,
  RESET_WAIT,
  ROOM_LIMITS,
  type RoomLimits,
} from './doc-room-waits.ts';

export class DocRoom {
  readonly #held = new HeldDocument();
  readonly #incoming = new IncomingDocument();
  readonly #outgoing: OutgoingChanges;
  #up = false;
  #phase: RoomPhase = 'offline';
  #mode: DocMode = 'read';
  #reason: string | undefined;
  /** The room's number on this connection, while it has one. */
  #doc: number | undefined;
  /** A refusal as out of step waits for its `docReset`. */
  #waiting = false;
  #tries = 0;
  #retrying = false;
  /** A `joinDoc` is on its way: another is not sent until it is answered. */
  #joinSent = false;
  #effects: RoomEffect[] = [];

  constructor(merge: (updates: Uint8Array[]) => Uint8Array, limits: RoomLimits = ROOM_LIMITS) {
    this.#outgoing = new OutgoingChanges(merge, limits);
  }

  get status(): RoomStatus {
    return {
      phase: this.#phase,
      mode: this.#mode,
      reason: this.#reason,
      held: this.#held.epoch !== undefined,
      writable: this.#phase === 'joined' && this.#mode === 'write' && !this.#waiting,
      pending: this.#held.pending,
      retrying: this.#retrying,
    };
  }

  /** What happened; answers what is to be done, in order. */
  take(event: RoomEvent): RoomEffect[] {
    const before = this.status;
    this.#effects = [];
    switch (event.type) {
      case 'up':
        this.#up = true;
        // Out for good stays out; anything else is joined anew on the new connection.
        if (!this.#outForGood()) this.#join();
        break;
      case 'down':
        this.#up = false;
        this.#answered();
        this.#leaveRoom();
        this.#cancel('retry');
        this.#retrying = false;
        if (!this.#outForGood()) this.#phase = 'offline';
        break;
      case 'message':
        this.#message(event.message);
        break;
      case 'frame':
        this.#frame(event.frame);
        break;
      case 'carets': {
        const { doc, epoch, update } = event.carets;
        // Of the document held, in the room this is in; not while another document is on its way.
        if (doc === this.#doc && epoch === this.#held.epoch && this.#incoming.epoch === undefined) {
          this.#effects.push({ type: 'carets', update });
        }
        break;
      }
      case 'caret':
        this.#tell(event.update);
        break;
      case 'local':
        this.#local(event.update);
        break;
      case 'missing':
        this.#missing(event.update);
        break;
      case 'timer':
        this.#timer(event.timer);
        break;
      case 'retry':
        this.#tries = 0;
        this.#timer('retry');
        break;
      case 'settle':
        this.#flush(true);
        break;
    }
    const after = this.status;
    const keys = Object.keys(after) as (keyof RoomStatus)[];
    if (keys.some((key) => after[key] !== before[key])) this.#effects.push({ type: 'changed' });
    return this.#effects;
  }

  #outForGood(): boolean {
    return this.#phase === 'out' && FINAL.has(this.#reason ?? '');
  }

  #cancel(timer: RoomTimer): void {
    this.#effects.push({ type: 'cancel', timer });
  }

  /** Asks to be let in. The number held, if any, stays the room's until the answer. */
  #join(): void {
    if (!this.#up || this.#joinSent) return;
    this.#cancel('retry');
    this.#retrying = false;
    this.#incoming.expect(undefined);
    this.#phase = this.#held.epoch === undefined ? 'joining' : 'receiving';
    this.#joinSent = true;
    // A document held and kept is named: the server sends what it lacks, not the whole.
    const held = this.#held.keep ? this.#held.epoch : undefined;
    this.#effects.push({ type: 'join', held });
    this.#effects.push({ type: 'timer', timer: 'answer', wait: ANSWER_WAIT });
  }

  /** The join on its way was answered, or will not be. */
  #answered(): void {
    this.#joinSent = false;
    this.#cancel('answer');
  }

  /** The reader's caret goes to the room when they write in it: who reads shows none. */
  #tell(update: Uint8Array): void {
    const doc = this.#doc;
    const epoch = this.#held.epoch;
    if (this.#phase !== 'joined' || this.#mode !== 'write') return;
    if (doc === undefined || epoch === undefined) return;
    this.#effects.push({ type: 'tell', carets: { doc, epoch, update } });
  }

  /** Forgets the room's number and what waited to go to it: none of it will be answered. */
  #leaveRoom(): void {
    if (this.#doc !== undefined) this.#effects.push({ type: 'unseen' });
    this.#doc = undefined;
    this.#incoming.expect(undefined);
    this.#waiting = false;
    this.#cancel('reset');
    this.#outgoing.forget();
    this.#cancel('flush');
  }

  #unqueue(): void {
    this.#outgoing.giveUp();
    this.#cancel('flush');
  }

  /** Joins again for the server's document, dropping the one held: what it had of the reader's is lost for `why`. */
  #rejoin(why: string): void {
    this.#leaveRoom();
    this.#held.giveWay(why);
    if (this.#up) this.#join();
  }

  /** Not in the room, for `reason`: for good, until the next try, or for the pace of the frames. */
  #out(reason: string): void {
    if (PACE.has(reason)) {
      this.#paced();
      return;
    }
    this.#leaveRoom();
    this.#phase = 'out';
    this.#reason = reason;
    if (FINAL.has(reason)) {
      this.#cancel('retry');
      this.#retrying = false;
      this.#effects.push(...this.#held.drop(reason));
      return;
    }
    const wait = RETRY_WAITS[Math.min(this.#tries, RETRY_WAITS.length - 1)] ?? 30_000;
    this.#tries += 1;
    this.#retrying = true;
    this.#effects.push({ type: 'timer', timer: 'retry', wait });
  }

  #message(message: RoomMessage): void {
    if (message.type === 'docJoined') {
      this.#answered();
      this.#leaveRoom();
      this.#doc = message.doc;
      this.#mode = message.mode;
      this.#incoming.expect(message.epoch);
      this.#tries = 0;
      // Nothing is written until the whole document has come.
      if (this.#held.epoch !== undefined) this.#phase = 'receiving';
      return;
    }
    if (message.type === 'docRefused') {
      this.#answered();
      // Still held: an answer to the try of a room that is out, or to joining again.
      this.#out(message.reason);
      return;
    }
    // Of a room this is no longer in, or never was.
    if (message.doc !== this.#doc) return;
    switch (message.type) {
      case 'docAck':
      case 'docNack':
        if (this.#answersDropped(message.epoch)) return;
        // Answered: whatever is given up next does not wait for this answer.
        this.#outgoing.answered();
        if (message.type === 'docNack') this.#refused(message.reason);
        else this.#settled();
        break;
      case 'docModeChanged':
        if (message.mode === 'write' && this.#mode === 'read' && this.#held.tainted) {
          this.#mode = 'write';
          this.#rejoin('');
        } else if (message.mode === 'read' && this.#outgoing.waiting) {
          // What was gathered and not sent cannot go any more: it is the reader's document alone.
          this.#mode = 'read';
          this.#rejoin('document_read_only');
        } else this.#mode = message.mode;
        break;
      case 'docReset':
        this.#cancel('reset');
        this.#incoming.expect(message.epoch);
        if (message.epoch !== this.#held.epoch) {
          // What is still to be answered is of the old epoch, and is told apart by it.
          this.#outgoing.forget();
          this.#cancel('flush');
          this.#held.giveWay('document_reset');
          this.#waiting = false;
          this.#phase = 'receiving';
        }
        break;
      case 'docLeft':
        this.#out(message.reason);
        break;
    }
  }

  /**
   * Whether an answer of the server is about changes already given up: of
   * another document than the one held, of the one held while another is on
   * its way (`docReset` to a new `epoch`), or while a refusal waits for its
   * `docReset`.
   */
  #answersDropped(epoch: number): boolean {
    // Of another document: told apart by its epoch alone.
    if (epoch !== this.#held.epoch) return true;
    if (this.#outgoing.takeStale() || this.#waiting) return true;
    return this.#incoming.epoch !== undefined && this.#incoming.epoch !== this.#held.epoch;
  }

  /** Put out, or kept out, for the pace of the frames: joined again after a pause, as it was left. */
  #paced(): void {
    this.#leaveRoom();
    this.#phase = this.#held.epoch === undefined ? 'joining' : 'receiving';
    this.#effects.push({ type: 'timer', timer: 'retry', wait: PACE_WAIT });
  }

  /** The server did not take a change: it is in the document held and nowhere else. */
  #refused(reason: string): void {
    if (reason === 'update_out_of_step') {
      // The document may just have been made anew: its `docReset` is on its way.
      this.#unqueue();
      this.#waiting = true;
      this.#effects.push({ type: 'timer', timer: 'reset', wait: RESET_WAIT });
    } else if (reason === 'document_unavailable') {
      // Nothing is wrong with the change: it is offered again once let in.
      this.#paced();
    } else {
      if (reason === 'document_read_only') this.#mode = 'read';
      this.#rejoin(reason);
    }
  }

  #frame(frame: RoomFrame): void {
    if (frame.doc !== this.#doc) return;
    if (this.#incoming.epoch !== undefined) {
      const arrived = this.#incoming.take(frame);
      if (arrived) this.#whole(arrived, frame.epoch);
      return;
    }
    if (frame.epoch !== this.#held.epoch) return;
    if (frame.sync === SYNC_STEP_2 || frame.sync === SYNC_UPDATE) {
      this.#effects.push({ type: 'apply', update: frame.payload });
    }
  }

  #whole({ update, theirs }: ArrivedDocument, epoch: number): void {
    const resumed = this.#waiting;
    this.#waiting = false;
    if (theirs && !(this.#held.epoch === epoch && this.#held.keep)) {
      // What a document no longer kept lacks is no document: the whole is asked for.
      this.#rejoin(this.#held.why);
      return;
    }
    if (this.#held.epoch === epoch && this.#held.keep) {
      this.#effects.push({ type: 'apply', update });
      // The same document: what the server lacks of the reader's changes goes to it again,
      // by its state vector if it sent one, else by the whole it sent.
      if (this.#held.pending && (this.#phase !== 'joined' || resumed)) {
        this.#unqueue();
        this.#effects.push(theirs ? { type: 'answer', theirs } : { type: 'offer', have: update });
      }
    } else {
      this.#effects.push(...this.#held.lose(this.#held.why || 'document_reset'));
      this.#unqueue();
      this.#effects.push({ type: 'fresh', update });
    }
    this.#held.received(epoch);
    this.#reason = undefined;
    this.#phase = 'joined';
  }

  #missing(update: Uint8Array | undefined): void {
    if (this.#phase !== 'joined' || this.#waiting) return;
    if (update === undefined) {
      this.#settled();
      return;
    }
    // Let in to read only since: the changes cannot go, and the document is not the server's.
    if (this.#mode === 'read') this.#rejoin('document_read_only');
    else this.#queue(update);
  }

  #local(update: Uint8Array): void {
    if (this.#held.epoch === undefined) return;
    if (this.#phase === 'joined' && !this.#waiting) {
      if (this.#mode === 'write') this.#queue(update);
      else this.#held.tainted = true;
      return;
    }
    // Written while nothing can be sent: it goes with the rest when the room is joined again.
    this.#held.pending = true;
  }

  #queue(update: Uint8Array): void {
    const first = !this.#outgoing.waiting;
    this.#outgoing.add(update);
    this.#held.pending = true;
    if (first) this.#effects.push({ type: 'timer', timer: 'flush', wait: FLUSH_WAIT });
  }

  #settled(): void {
    if (this.#phase !== 'joined' || this.#waiting) return;
    if (this.#outgoing.done) this.#held.pending = false;
  }

  #timer(timer: RoomTimer): void {
    if (timer === 'flush') this.#flush(false);
    else if (timer === 'reset') {
      if (this.#waiting) this.#rejoin('update_out_of_step');
    } else if (timer === 'answer') {
      if (this.#joinSent) {
        this.#answered();
        this.#out('document_unavailable');
      }
    } else if (this.#doc === undefined && this.#phase !== 'joined') this.#join();
  }

  /** Puts what was gathered into frames and sends the next one; with `all`, every one. */
  #flush(all: boolean): void {
    const doc = this.#doc;
    const epoch = this.#held.epoch;
    if (this.#phase !== 'joined' || this.#mode !== 'write' || this.#waiting) return;
    if (doc === undefined || epoch === undefined) return;
    const { payloads, tooLarge } = this.#outgoing.take(all);
    for (const payload of payloads) {
      this.#effects.push({ type: 'send', frame: { doc, epoch, sync: SYNC_UPDATE, payload } });
    }
    // One change larger than the server takes cannot stay in the document.
    if (tooLarge) this.#rejoin('update_too_large');
    else if (this.#outgoing.waiting) {
      this.#effects.push({ type: 'timer', timer: 'flush', wait: FLUSH_WAIT });
    }
  }
}
