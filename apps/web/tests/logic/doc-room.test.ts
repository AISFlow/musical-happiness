/**
 * One room of a body as its client sees it (`logic/doc-room.ts`): what it
 * answers to each thing the server says, the four times the document is
 * received again, and how changes are gathered into frames.
 */
import { describe, expect, it } from 'vitest';
import * as Y from 'yjs';

import {
  DocRoom,
  FLUSH_WAIT,
  PACE_WAIT,
  RESET_WAIT,
  type RoomEffect,
  type RoomEvent,
  type RoomFrame,
} from '$lib/logic/doc-room.ts';

const WHOLE = new Uint8Array([0, 0]);
const STEP_1 = 0;
const STEP_2 = 1;
const UPDATE = 2;

/** An update of `size` bytes of text, made on a document of its own. */
function update(size = 10): Uint8Array {
  const doc = new Y.Doc();
  doc.getText('t').insert(0, 'x'.repeat(size));
  return Y.encodeStateAsUpdate(doc);
}

class Harness {
  readonly room = new DocRoom((updates) => Y.mergeUpdates(updates), { updateBytes: 1024 });
  effects: RoomEffect[] = [];

  take(event: RoomEvent): RoomEffect[] {
    this.effects = this.room.take(event);
    return this.effects;
  }

  of<T extends RoomEffect['type']>(type: T): Extract<RoomEffect, { type: T }>[] {
    return this.effects.filter(
      (effect): effect is Extract<RoomEffect, { type: T }> => effect.type === type,
    );
  }

  sent(): RoomFrame[] {
    return this.of('send').map((effect) => effect.frame);
  }

  /** The server refuses a change sent to room `doc`, of epoch 7, for a reason. */
  nack(reason: string, doc = 1): RoomEffect[] {
    return this.take({ type: 'message', message: { type: 'docNack', doc, epoch: 7, reason } });
  }

  /** A frame of the server about room `doc` of `epoch`. */
  frame(doc: number, epoch: number, sync: number, payload = WHOLE): RoomEffect[] {
    return this.take({ type: 'frame', frame: { doc, epoch, sync, payload } });
  }

  /** The server lets the reader in as room `doc` of `epoch`: the whole document is yet to come. */
  admitted(doc: number, epoch = 7, mode: 'write' | 'read' = 'write'): void {
    this.take({ type: 'message', message: { type: 'docJoined', doc, epoch, mode } });
  }

  /** Let in as room `doc` of `epoch`, and the whole document received. */
  rejoined(doc: number, epoch = 7, mode: 'write' | 'read' = 'write'): void {
    this.admitted(doc, epoch, mode);
    this.frame(doc, epoch, STEP_2);
  }

  /** Up, joined as room `doc` of `epoch`, and the whole document received. */
  joined(doc = 1, epoch = 7, mode: 'write' | 'read' = 'write'): void {
    this.take({ type: 'up' });
    this.rejoined(doc, epoch, mode);
  }

  /** A local change, gathered and sent. */
  write(payload = update()): RoomFrame[] {
    this.take({ type: 'local', update: payload });
    this.take({ type: 'timer', timer: 'flush' });
    return this.sent();
  }
}

/** A reader let in as room `doc` of `epoch`, who holds the whole document. */
function joinedRoom(doc?: number, epoch?: number, mode?: 'write' | 'read'): Harness {
  const room = new Harness();
  room.joined(doc, epoch, mode);
  return room;
}

/** One whose connection dropped and is back, a change written meanwhile: not let in again yet. */
function backWithChange(): Harness {
  const room = joinedRoom();
  room.take({ type: 'down' });
  room.write();
  room.take({ type: 'up' });
  return room;
}

describe('joining', () => {
  it('asks once the connection is there, and holds the server whole document first', () => {
    const room = new Harness();
    expect(room.take({ type: 'local', update: update() })).toEqual([]);
    expect(room.take({ type: 'up' }).map((effect) => effect.type)).toEqual([
      'cancel',
      'join',
      'timer',
      'changed',
    ]);
    expect(room.room.status.phase).toBe('joining');
    room.admitted(4, 2);
    expect(room.room.status.writable).toBe(false);
    // A frame of another room, then an update before the whole document: dropped.
    expect(room.frame(5, 2, STEP_2)).toEqual([]);
    expect(room.frame(4, 2, UPDATE)).toEqual([]);
    room.frame(4, 2, STEP_2);
    expect(room.of('fresh')).toEqual([{ type: 'fresh', update: WHOLE }]);
    expect(room.room.status).toMatchObject({
      phase: 'joined',
      mode: 'write',
      writable: true,
      held: true,
    });
  });

  it('is read only when let in to read, and a change made then is never sent', () => {
    const room = joinedRoom(1, 1, 'read');
    expect(room.room.status.writable).toBe(false);
    expect(room.write()).toEqual([]);
    expect(room.room.status.pending).toBe(false);
  });

  it('is refused for good when the card is not there for the reader, and its document let go', () => {
    const room = joinedRoom();
    room.take({ type: 'message', message: { type: 'docLeft', doc: 1, reason: 'not_found' } });
    expect(room.room.status).toMatchObject({
      phase: 'out',
      reason: 'not_found',
      retrying: false,
      held: false,
    });
    expect(room.of('drop')).toHaveLength(1);
  });

  it('tries again, later each time, what is refused for now', () => {
    const room = new Harness();
    room.take({ type: 'up' });
    const waits: number[] = [];
    for (let attempt = 0; attempt < 3; attempt += 1) {
      room.take({ type: 'message', message: { type: 'docRefused', reason: 'document_full' } });
      const timer = room.of('timer')[0];
      waits.push(timer?.wait ?? 0);
      expect(room.room.status).toMatchObject({ phase: 'out', retrying: true });
      expect(
        room.take({ type: 'timer', timer: 'retry' }).some((effect) => effect.type === 'join'),
      ).toBe(true);
    }
    expect(waits).toEqual([1000, 2000, 5000]);
  });
});

describe('the frames of a room', () => {
  it('drops those of an old epoch and of a room not known', () => {
    const room = joinedRoom(1, 7);
    expect(room.frame(1, 6, UPDATE)).toEqual([]);
    expect(room.frame(2, 7, UPDATE)).toEqual([]);
    expect(room.frame(1, 7, UPDATE)).toEqual([{ type: 'apply', update: WHOLE }]);
    // Answers of a room left: dropped.
    expect(room.nack('update_refused', 2)).toEqual([]);
  });
});

describe('gathering changes', () => {
  it('sends the changes of one wait as one frame, and the next frame after a pause', () => {
    const room = joinedRoom();
    const first = room.take({ type: 'local', update: update(3) });
    expect(first).toContainEqual({ type: 'timer', timer: 'flush', wait: FLUSH_WAIT });
    expect(room.take({ type: 'local', update: update(4) })).toEqual([]);
    room.take({ type: 'timer', timer: 'flush' });
    expect(room.sent()).toHaveLength(1);
    expect(room.room.status.pending).toBe(true);
    room.take({ type: 'message', message: { type: 'docAck', doc: 1, epoch: 7 } });
    expect(room.room.status.pending).toBe(false);
  });

  it('cuts what is over the limit into frames under it, sent one a wait', () => {
    const room = joinedRoom();
    for (let index = 0; index < 6; index += 1) room.take({ type: 'local', update: update(300) });
    room.take({ type: 'timer', timer: 'flush' });
    const frames = [...room.sent()];
    expect(frames).toHaveLength(1);
    expect(room.of('timer')).toEqual([{ type: 'timer', timer: 'flush', wait: FLUSH_WAIT }]);
    while (room.of('timer').length > 0) {
      room.take({ type: 'timer', timer: 'flush' });
      frames.push(...room.sent());
    }
    expect(frames.length).toBeGreaterThan(1);
    for (const frame of frames) expect(frame.payload.length).toBeLessThanOrEqual(1024);
  });

  it('cannot keep one change larger than the server takes: the document is received again and the loss said', () => {
    const room = joinedRoom();
    room.take({ type: 'local', update: update(2000) });
    room.take({ type: 'timer', timer: 'flush' });
    expect(room.sent()).toEqual([]);
    expect(room.of('join')).toHaveLength(1);
    room.rejoined(2);
    expect(room.of('discarded')).toEqual([{ type: 'discarded', why: 'update_too_large' }]);
    expect(room.of('fresh')).toHaveLength(1);
  });

  it('sends everything waiting at once when told to settle', () => {
    const room = joinedRoom();
    for (let index = 0; index < 6; index += 1) room.take({ type: 'local', update: update(300) });
    room.take({ type: 'settle' });
    expect(room.sent().length).toBeGreaterThan(1);
  });
});

describe('receiving the document again', () => {
  it('docReset of a new epoch: the document is another, and changes not taken are said lost', () => {
    const room = joinedRoom(1, 7);
    room.write();
    room.take({ type: 'message', message: { type: 'docReset', doc: 1, epoch: 8 } });
    expect(room.room.status).toMatchObject({ phase: 'receiving', writable: false });
    // The late answer of the change sent in epoch 7 is about the document dropped.
    expect(room.nack('update_refused')).toEqual([]);
    expect(room.frame(1, 7, UPDATE)).toEqual([]);
    room.frame(1, 8, STEP_2);
    expect(room.of('discarded')).toEqual([{ type: 'discarded', why: 'document_reset' }]);
    expect(room.of('fresh')).toHaveLength(1);
    expect(room.room.status).toMatchObject({ phase: 'joined', pending: false, writable: true });
  });

  it('docReset of the same epoch: the whole is merged into the document held, nothing lost', () => {
    const room = joinedRoom(1, 7);
    room.write();
    room.take({ type: 'message', message: { type: 'docReset', doc: 1, epoch: 7 } });
    room.frame(1, 7, STEP_2);
    expect(room.effects.map((effect) => effect.type)).toEqual(['apply']);
    room.take({ type: 'message', message: { type: 'docAck', doc: 1, epoch: 7 } });
    expect(room.room.status.pending).toBe(false);
  });

  it('docNack: joins once more, drops the document for the server, and says the change is lost', () => {
    const room = joinedRoom(1, 7);
    room.write();
    room.write();
    room.nack('update_refused');
    expect(room.of('join')).toHaveLength(1);
    // The second change's answer comes for a room left: nothing more.
    expect(room.nack('update_refused')).toEqual([]);
    room.rejoined(2);
    expect(room.of('discarded')).toEqual([{ type: 'discarded', why: 'update_refused' }]);
    expect(room.of('fresh')).toHaveLength(1);
  });

  it('docNack out of step: waits for the docReset that explains it, then joins if none came', () => {
    const room = joinedRoom(1, 7);
    room.write();
    room.nack('update_out_of_step');
    expect(room.of('timer')).toEqual([{ type: 'timer', timer: 'reset', wait: RESET_WAIT }]);
    expect(room.room.status.writable).toBe(false);
    room.take({ type: 'timer', timer: 'reset' });
    expect(room.of('join')).toHaveLength(1);
  });

  it('docNack document unavailable: the change is kept and offered again once let in', () => {
    const room = joinedRoom(1, 7);
    room.write();
    room.nack('document_unavailable');
    expect(room.of('timer')).toEqual([{ type: 'timer', timer: 'retry', wait: PACE_WAIT }]);
    room.take({ type: 'timer', timer: 'retry' });
    room.rejoined(2);
    expect(room.of('discarded')).toEqual([]);
    expect(room.of('offer')).toEqual([{ type: 'offer', have: WHOLE }]);
    room.take({ type: 'missing', update: update() });
    room.take({ type: 'timer', timer: 'flush' });
    expect(room.sent()).toHaveLength(1);
  });

  it.each([['too_many_frames'], ['connection_too_slow']])(
    'docLeft for %s: joins again after a pause, going on with the document held',
    (reason) => {
      const room = joinedRoom(1, 7);
      room.take({ type: 'message', message: { type: 'docLeft', doc: 1, reason } });
      expect(room.room.status.phase).toBe('receiving');
      expect(room.of('timer')).toEqual([{ type: 'timer', timer: 'retry', wait: PACE_WAIT }]);
      room.take({ type: 'timer', timer: 'retry' });
      room.rejoined(2);
      expect(room.effects.map((effect) => effect.type)).toEqual(['apply', 'changed']);
    },
  );

  it.each([['document_unavailable'], ['too_many_documents'], ['internal']])(
    'docLeft for %s: out, and tried again by itself',
    (reason) => {
      const room = joinedRoom(1, 7);
      room.take({ type: 'message', message: { type: 'docLeft', doc: 1, reason } });
      expect(room.room.status).toMatchObject({ phase: 'out', reason, retrying: true, held: true });
      room.take({ type: 'timer', timer: 'retry' });
      expect(room.of('join')).toHaveLength(1);
    },
  );

  it('a dropped connection: read only until it is back, then joined again', () => {
    const room = joinedRoom(1, 7);
    room.take({ type: 'down' });
    expect(room.room.status).toMatchObject({ phase: 'offline', writable: false, held: true });
    // Nothing can be sent while there is no connection.
    expect(room.write()).toEqual([]);
    room.take({ type: 'up' });
    expect(room.of('join')).toHaveLength(1);
    room.rejoined(2);
    // The document held goes on; what was written meanwhile is offered.
    expect(room.of('offer')).toHaveLength(1);
  });

  it('a connection that came back names the document held, and answers the state vector of the server with what it lacks', () => {
    const theirs = new Uint8Array([1, 9, 3]);
    const room = joinedRoom(1, 7);
    room.take({ type: 'down' });
    room.write();
    // The join says which document is held: the server may send what it lacks, not the whole.
    expect(room.take({ type: 'up' })).toContainEqual({ type: 'join', held: 7 });
    room.admitted(2);
    // The server's state vector first: nothing is done with it yet.
    room.frame(2, 7, STEP_1, theirs);
    expect(room.effects).toEqual([]);
    expect(room.room.status.phase).toBe('receiving');
    room.frame(2, 7, STEP_2);
    expect(room.of('apply')).toEqual([{ type: 'apply', update: WHOLE }]);
    expect(room.of('answer')).toEqual([{ type: 'answer', theirs }]);
    expect(room.of('offer')).toEqual([]);
    // What the server lacks goes to it as a change, and is answered.
    const lacked = update();
    room.take({ type: 'missing', update: lacked });
    room.take({ type: 'timer', timer: 'flush' });
    expect(room.sent()).toEqual([{ doc: 2, epoch: 7, sync: UPDATE, payload: lacked }]);
    expect(room.room.status.pending).toBe(true);
    room.take({ type: 'message', message: { type: 'docAck', doc: 2, epoch: 7 } });
    expect(room.room.status.pending).toBe(false);

    // Nothing written meanwhile: the state vector is not answered.
    room.take({ type: 'down' });
    room.take({ type: 'up' });
    room.admitted(3);
    room.frame(3, 7, STEP_1, theirs);
    room.frame(3, 7, STEP_2);
    expect(room.of('answer')).toEqual([]);
    expect(room.room.status).toMatchObject({ phase: 'joined', writable: true, pending: false });
  });

  it('forgets the state vector of the server when the connection drops, or the document is sent anew, before what follows it', () => {
    const theirs = new Uint8Array([1, 9, 3]);
    const back = (room: Harness, doc: number): void => {
      room.take({ type: 'down' });
      room.take({ type: 'up' });
      room.admitted(doc);
    };
    // Dropped between the two: the next room's whole is answered by the whole, not by a
    // state vector of the room before.
    const room = backWithChange();
    room.admitted(2);
    room.frame(2, 7, STEP_1, theirs);
    back(room, 3);
    room.frame(3, 7, STEP_2);
    expect(room.of('answer')).toEqual([]);
    expect(room.of('offer')).toEqual([{ type: 'offer', have: WHOLE }]);

    // The document made anew between the two: the whole of the new one, and the loss said.
    const reset = backWithChange();
    reset.admitted(2);
    reset.frame(2, 7, STEP_1, theirs);
    reset.take({ type: 'message', message: { type: 'docReset', doc: 2, epoch: 8 } });
    reset.frame(2, 8, STEP_2);
    expect(reset.of('fresh')).toHaveLength(1);
    expect(reset.of('answer')).toEqual([]);
    expect(reset.of('discarded')).toEqual([{ type: 'discarded', why: 'document_reset' }]);
  });

  it('let in to read after being away with changes: the whole says whether the server lacks them', () => {
    // The server sends who reads the whole, though they named their document.
    const room = backWithChange();
    room.rejoined(2, 7, 'read');
    expect(room.of('offer')).toEqual([{ type: 'offer', have: WHOLE }]);
    // The server had them all (only its answer was lost): nothing is said lost.
    const had = room.take({ type: 'missing', update: undefined });
    expect(had.some((effect) => effect.type === 'discarded')).toBe(false);
    expect(room.room.status).toMatchObject({ phase: 'joined', mode: 'read', pending: false });

    // The server lacks some: they cannot go any more, and that is said.
    const lacks = backWithChange();
    lacks.rejoined(2, 7, 'read');
    lacks.take({ type: 'missing', update: update() });
    expect(lacks.of('join')).toEqual([{ type: 'join', held: undefined }]);
  });

  it('names no document when the one held is to be dropped, and takes a state vector of another epoch for nothing', () => {
    const room = joinedRoom(1, 7);
    room.write();
    // A change refused: the document is the reader's alone, and is not named.
    const refused = room.nack('update_refused');
    expect(refused).toContainEqual({ type: 'join', held: undefined });
    // Holding none, none is named.
    expect(new Harness().take({ type: 'up' })).toContainEqual({ type: 'join', held: undefined });

    // Made anew meanwhile: a state vector of the new epoch is no word about the one held.
    const away = backWithChange();
    away.admitted(2, 9);
    away.frame(2, 9, STEP_1, new Uint8Array([0]));
    // What follows a state vector is a difference, and one for another document than the one
    // held is no document: it is not taken for the whole, which is asked for, naming nothing.
    away.frame(2, 9, STEP_2);
    expect(away.of('fresh')).toEqual([]);
    expect(away.of('answer')).toEqual([]);
    expect(away.of('join')).toEqual([{ type: 'join', held: undefined }]);
    away.rejoined(3, 9);
    expect(away.of('fresh')).toHaveLength(1);
    expect(away.of('discarded')).toHaveLength(1);

    // The same for a document given up after it was named (a change too large to send, found
    // while an older join's answer was still on its way): the difference is not the document.
    const gave = backWithChange();
    gave.admitted(2);
    gave.frame(2, 7, STEP_1, new Uint8Array([0]));
    gave.frame(2, 7, STEP_2);
    // What the server lacks is larger than it takes: the document is given up, joined anew.
    gave.take({ type: 'missing', update: update(2000) });
    expect(gave.take({ type: 'timer', timer: 'flush' })).toContainEqual({
      type: 'join',
      held: undefined,
    });
    // The answer of a join that named the document comes first: not taken for the whole.
    gave.admitted(3);
    gave.frame(3, 7, STEP_1, new Uint8Array([0]));
    gave.frame(3, 7, STEP_2);
    expect(gave.of('fresh')).toEqual([]);
    expect(gave.of('apply')).toEqual([]);
    expect(gave.room.status.phase).not.toBe('joined');
  });

  it('a dropped connection with the document made anew meanwhile: the change written is said lost', () => {
    const room = joinedRoom(1, 7);
    room.write();
    room.take({ type: 'down' });
    room.take({ type: 'up' });
    room.rejoined(2, 9);
    expect(room.of('discarded')).toEqual([{ type: 'discarded', why: 'document_reset' }]);
    expect(room.of('fresh')).toHaveLength(1);
  });
});

describe('the way of writing', () => {
  it('docModeChanged read stops the sending; a change made meanwhile is the document no longer being the server, joined again on write', () => {
    const room = joinedRoom(1, 7);
    room.take({ type: 'message', message: { type: 'docModeChanged', doc: 1, mode: 'read' } });
    expect(room.room.status.writable).toBe(false);
    room.take({ type: 'local', update: update() });
    room.take({ type: 'message', message: { type: 'docModeChanged', doc: 1, mode: 'write' } });
    expect(room.of('join')).toHaveLength(1);
  });

  it('a change refused as read only turns the room to reading and receives the document again', () => {
    const room = joinedRoom(1, 7);
    room.write();
    room.nack('document_read_only');
    expect(room.room.status.mode).toBe('read');
    expect(room.of('join')).toHaveLength(1);
  });
});

describe('answers that come late, and joins that cross', () => {
  it('a change gathered when the room turns to reading is said lost, and the document received again', () => {
    const room = joinedRoom(1, 7);
    room.take({ type: 'local', update: update() });
    room.take({ type: 'message', message: { type: 'docModeChanged', doc: 1, mode: 'read' } });
    expect(room.of('join')).toHaveLength(1);
    room.rejoined(2, 7, 'read');
    expect(room.of('discarded')).toEqual([{ type: 'discarded', why: 'document_read_only' }]);
    expect(room.room.status).toMatchObject({ mode: 'read', pending: false, writable: false });
  });

  it('asks to be let in once while a join is on its way, and takes a join with no answer as refused for now', () => {
    const room = new Harness();
    room.take({ type: 'up' });
    expect(room.take({ type: 'retry' }).some((effect) => effect.type === 'join')).toBe(false);
    room.take({ type: 'timer', timer: 'answer' });
    expect(room.room.status).toMatchObject({
      phase: 'out',
      reason: 'document_unavailable',
      retrying: true,
    });
    expect(room.take({ type: 'retry' }).some((effect) => effect.type === 'join')).toBe(true);
  });

  it('sends what was written before a change too large, then receives the document again', () => {
    const room = joinedRoom(1, 7);
    room.take({ type: 'local', update: update(10) });
    room.take({ type: 'local', update: update(2000) });
    room.take({ type: 'timer', timer: 'flush' });
    expect(room.sent()).toHaveLength(1);
    expect(room.of('join')).toHaveLength(1);
  });

  it('does not count the late answer of a change given up as the answer of the one sent after it', () => {
    const room = joinedRoom(1, 7);
    room.take({ type: 'local', update: update() });
    room.take({ type: 'settle' });
    room.take({ type: 'local', update: update() });
    room.take({ type: 'settle' });
    room.nack('update_out_of_step');
    room.take({ type: 'message', message: { type: 'docReset', doc: 1, epoch: 7 } });
    room.frame(1, 7, STEP_2);
    expect(room.of('offer')).toHaveLength(1);
    room.take({ type: 'missing', update: update() });
    room.take({ type: 'settle' });
    expect(room.sent()).toHaveLength(1);
    // The answer of the second change, sent before the refusal, comes now.
    room.take({ type: 'message', message: { type: 'docAck', doc: 1, epoch: 7 } });
    expect(room.room.status.pending).toBe(true);
    room.take({ type: 'message', message: { type: 'docAck', doc: 1, epoch: 7 } });
    expect(room.room.status.pending).toBe(false);
  });

  it('offers nothing when the document held has nothing the server lacks', () => {
    const room = joinedRoom(1, 7);
    room.write();
    room.take({ type: 'down' });
    room.take({ type: 'up' });
    room.rejoined(2);
    expect(room.of('offer')).toHaveLength(1);
    room.take({ type: 'missing', update: undefined });
    expect(room.room.status.pending).toBe(false);
    room.take({ type: 'timer', timer: 'flush' });
    expect(room.sent()).toEqual([]);
  });

  it('stays out after not_found when the connection comes back', () => {
    const room = joinedRoom(1, 7);
    room.take({ type: 'message', message: { type: 'docLeft', doc: 1, reason: 'not_found' } });
    room.take({ type: 'down' });
    expect(room.take({ type: 'up' }).some((effect) => effect.type === 'join')).toBe(false);
  });
});

describe('the carets of a room', () => {
  const CARET = new Uint8Array([1, 7, 1, 4, 110, 117, 108, 108]);

  it("takes in the others' of the document held, in the room it is in", () => {
    const room = joinedRoom(4, 7);
    room.take({ type: 'carets', carets: { doc: 4, epoch: 7, update: CARET } });
    expect(room.of('carets')).toEqual([{ type: 'carets', update: CARET }]);
    // Of another room, and of another making of the document.
    room.take({ type: 'carets', carets: { doc: 5, epoch: 7, update: CARET } });
    expect(room.of('carets')).toEqual([]);
    room.take({ type: 'carets', carets: { doc: 4, epoch: 6, update: CARET } });
    expect(room.of('carets')).toEqual([]);
    // While another document is on its way.
    room.take({ type: 'message', message: { type: 'docReset', doc: 4, epoch: 8 } });
    room.take({ type: 'carets', carets: { doc: 4, epoch: 7, update: CARET } });
    room.take({ type: 'carets', carets: { doc: 4, epoch: 8, update: CARET } });
    expect(room.of('carets')).toEqual([]);
  });

  it("tells the reader's own while they write in the room, and never while they only read", () => {
    const room = new Harness();
    // Not in a room yet.
    room.take({ type: 'caret', update: CARET });
    expect(room.of('tell')).toEqual([]);
    room.joined(4, 7);
    room.take({ type: 'caret', update: CARET });
    expect(room.of('tell')).toEqual([
      { type: 'tell', carets: { doc: 4, epoch: 7, update: CARET } },
    ]);
    room.take({ type: 'message', message: { type: 'docModeChanged', doc: 4, mode: 'read' } });
    room.take({ type: 'caret', update: CARET });
    expect(room.of('tell')).toEqual([]);
    const reader = joinedRoom(1, 7, 'read');
    reader.take({ type: 'caret', update: CARET });
    expect(reader.of('tell')).toEqual([]);
    // What a reader is told of the others they take in.
    reader.take({ type: 'carets', carets: { doc: 1, epoch: 7, update: CARET } });
    expect(reader.of('carets')).toHaveLength(1);
  });

  it("lets go of the others' when the room is left: put out, joined again, the connection gone", () => {
    const room = joinedRoom(4, 7);
    room.take({ type: 'message', message: { type: 'docLeft', doc: 4, reason: 'not_found' } });
    expect(room.of('unseen')).toHaveLength(1);
    const dropped = joinedRoom(4, 7);
    dropped.take({ type: 'down' });
    expect(dropped.of('unseen')).toHaveLength(1);
    // Not in a room: nothing to let go of.
    dropped.take({ type: 'down' });
    expect(dropped.of('unseen')).toEqual([]);
    dropped.take({ type: 'caret', update: CARET });
    expect(dropped.of('tell')).toEqual([]);
  });
});
