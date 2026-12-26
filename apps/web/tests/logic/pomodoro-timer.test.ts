/**
 * The focus timer: what each press makes of it, a stretch that ends by itself
 * however late anybody looks, what the time log is owed and what it is
 * offered, and the timer read back from the browser.
 */
import { describe, expect, it } from 'vitest';

import { blockOf, entryRequestOf, pastEntryOf } from '$lib/logic/pomodoro-log.ts';
import { focusText, readFocus } from '$lib/logic/pomodoro-stored.ts';
import {
  aimAt,
  FIRST_FOCUS,
  focusOn,
  lengthOf,
  MAX_RECORDS,
  milestonePassed,
  pause,
  remainingOf,
  reset,
  settled,
  skip,
  spentOf,
  start,
  withEntry,
  withLengths,
  withoutClosing,
  withoutRecord,
  withTracks,
  type FocusState,
} from '$lib/logic/pomodoro-timer.ts';
import type { FocusTarget } from '$lib/logic/today-plan-items.ts';

const T0 = 1_790_000_000_000;
const MIN = 60_000;
const CARD: FocusTarget = { kind: 'card', workspaceId: 'w', containerId: 'b', refId: 'c1' };
const OTHER: FocusTarget = { ...CARD, refId: 'c2' };

/** A focus set going at `now` that runs the time entry `id`. */
const tracked = (state: FocusState, id: string, now: number, leadMs = 0): FocusState =>
  withEntry(start(state, now), { id, leadMs });

describe('a stretch', () => {
  it('counts only while it runs', () => {
    const running = start(FIRST_FOCUS, T0);
    expect(remainingOf(running, T0 + 10 * MIN)).toBe(15 * MIN);
    const paused = pause(running, T0 + 10 * MIN);
    expect(remainingOf(paused, T0 + 60 * MIN)).toBe(15 * MIN);
    const again = start(paused, T0 + 60 * MIN);
    expect(spentOf(again, T0 + 65 * MIN)).toBe(15 * MIN);
  });

  it('says how much is left at five minutes and at one, once each', () => {
    const running = start(FIRST_FOCUS, T0);
    expect(milestonePassed(running, 5 * MIN + 1, 5 * MIN)).toBe(5);
    expect(milestonePassed(running, 5 * MIN, 5 * MIN - 1000)).toBeUndefined();
    expect(milestonePassed(running, 20 * MIN, 30_000)).toBe(1);
    expect(milestonePassed(running, MIN + 1, 0)).toBeUndefined();
    const short = start({ ...FIRST_FOCUS, phase: 'short' }, T0);
    expect(milestonePassed(short, 5 * MIN + 1, 5 * MIN - 1)).toBeUndefined();
  });

  it('counts nothing for a clock set back', () => {
    expect(spentOf(start(FIRST_FOCUS, T0), T0 - 5 * MIN)).toBe(0);
  });

  it('ends when its time was up, however late anybody looks, the same in every tab', () => {
    const running = start(FIRST_FOCUS, T0);
    expect(settled(running, T0 + 25 * MIN - 1)).toBe(running);
    const soon = settled(running, T0 + 25 * MIN);
    const late = settled(running, T0 + 600 * MIN);
    expect(late).toEqual(soon);
    expect(soon).toMatchObject({
      phase: 'short',
      status: 'idle',
      focusesDone: 1,
      ended: { phase: 'focus', at: T0 + 25 * MIN },
    });
    expect(settled(soon, T0 + 900 * MIN)).toBe(soon);
  });

  it('gives a long break after the fourth focus, and then starts over', () => {
    let state = FIRST_FOCUS;
    let now = T0;
    const phases: string[] = [];
    for (let turn = 0; turn < 9; turn += 1) {
      phases.push(state.phase);
      state = start(state, now);
      now += lengthOf(state);
      state = settled(state, now);
    }
    expect(phases).toEqual([
      'focus',
      'short',
      'focus',
      'short',
      'focus',
      'short',
      'focus',
      'long',
      'focus',
    ]);
  });

  it('does not count a focus that was skipped, and skips a break to a focus', () => {
    const skipped = skip(start(FIRST_FOCUS, T0), T0 + 5 * MIN);
    expect(skipped).toMatchObject({ phase: 'short', status: 'idle', focusesDone: 0 });
    expect(skip(skipped, T0 + 6 * MIN).phase).toBe('focus');
  });

  it('takes other lengths only between stretches, and only ones that make sense', () => {
    const lengths = { focusMin: 50, shortMin: 10, longMin: 20 };
    expect(lengthOf(withLengths(FIRST_FOCUS, lengths))).toBe(50 * MIN);
    const running = start(FIRST_FOCUS, T0);
    expect(withLengths(running, lengths)).toBe(running);
    expect(withLengths(FIRST_FOCUS, { focusMin: 0, shortMin: 2.4, longMin: 9999 }).lengths).toEqual(
      { focusMin: 1, shortMin: 2, longMin: 180 },
    );
  });
});

describe('focus without a time entry', () => {
  const aimed = aimAt(FIRST_FOCUS, CARD, T0);

  it('is offered to the time log once it is over: its focused time, pauses left out', () => {
    const paused = pause(start(aimed, T0), T0 + 10 * MIN);
    const done = settled(start(paused, T0 + 60 * MIN), T0 + 80 * MIN);
    expect(done.records).toEqual([{ endedAt: T0 + 75 * MIN, ms: 25 * MIN, target: CARD }]);
    expect(done.closing).toEqual([]);
    expect(withoutRecord(done, T0 + 75 * MIN).records).toEqual([]);
  });

  it('is offered when it is left after a minute, and not before', () => {
    expect(reset(start(aimed, T0), T0 + 7 * MIN).records).toMatchObject([{ ms: 7 * MIN }]);
    expect(reset(start(aimed, T0), T0 + 30_000).records).toEqual([]);
    expect(skip(start(aimed, T0), T0 + 7 * MIN).records).toHaveLength(1);
  });

  it('offers no break', () => {
    const onBreak = start({ ...aimed, phase: 'short' }, T0);
    expect(settled(onBreak, T0 + 10 * MIN).records).toEqual([]);
  });

  it('keeps the newest of more than it holds', () => {
    let state = aimed;
    for (let turn = 0; turn < MAX_RECORDS + 3; turn += 1) {
      state = reset(start(state, T0 + turn * 10 * MIN), T0 + turn * 10 * MIN + 2 * MIN);
    }
    expect(state.records).toHaveLength(MAX_RECORDS);
    expect(state.records[0]?.endedAt).toBe(T0 + 32 * MIN);
  });

  it('leaves what it was on when the reader takes up another thing', () => {
    const moved = focusOn(start(aimed, T0), OTHER, T0 + 9 * MIN);
    expect(moved).toMatchObject({ status: 'running', target: OTHER, spentMs: 0 });
    expect(moved.records).toMatchObject([{ ms: 9 * MIN, target: CARD }]);
  });

  it('goes on with a focus already on the same thing, and ends a break for one', () => {
    const running = start(aimed, T0);
    expect(focusOn(running, CARD, T0 + MIN)).toBe(running);
    const fromBreak = focusOn(start({ ...aimed, phase: 'short' }, T0), CARD, T0 + MIN);
    expect(fromBreak).toMatchObject({ phase: 'focus', status: 'running', runningSince: T0 + MIN });
  });
});

describe('focus with a time entry', () => {
  const aimed = withTracks(aimAt(FIRST_FOCUS, CARD, T0), true);

  it('owes the entry its end at each pause, and is offered nothing twice', () => {
    const paused = pause(tracked(aimed, 'e1', T0), T0 + 10 * MIN);
    expect(paused).toMatchObject({
      entry: null,
      closing: [{ entryId: 'e1', ms: 10 * MIN, workspaceId: 'w' }],
    });
    const done = settled(tracked(paused, 'e2', T0 + 20 * MIN), T0 + 90 * MIN);
    expect(done.closing).toEqual([
      { entryId: 'e1', ms: 10 * MIN, workspaceId: 'w' },
      { entryId: 'e2', ms: 15 * MIN, workspaceId: 'w' },
    ]);
    expect(done.records).toEqual([]);
    expect(withoutClosing(done, 'e1').closing).toHaveLength(1);
  });

  it('counts what an entry had run before the focus took it over', () => {
    const done = settled(tracked(aimed, 'e1', T0, 30 * MIN), T0 + 25 * MIN);
    expect(done.closing).toEqual([{ entryId: 'e1', ms: 55 * MIN, workspaceId: 'w' }]);
  });

  it('offers what ran while no entry could be started', () => {
    const paused = pause(start(aimed, T0), T0 + 10 * MIN);
    const done = settled(tracked(paused, 'e1', T0 + 10 * MIN), T0 + 25 * MIN);
    expect(done.closing).toEqual([{ entryId: 'e1', ms: 15 * MIN, workspaceId: 'w' }]);
    expect(done.records).toMatchObject([{ ms: 10 * MIN }]);
  });

  it('takes no entry that comes once the focus is no longer running', () => {
    const paused = pause(start(aimed, T0), T0 + MIN);
    expect(withEntry(paused, { id: 'late', leadMs: 0 })).toBe(paused);
  });
});

describe('the time log', () => {
  it('names a card, a unit and a course, and a routine in its note', () => {
    expect(entryRequestOf(CARD, 'x')).toEqual({
      workspaceId: 'w',
      containerId: 'b',
      blockId: 'c1',
      kind: 'work',
    });
    expect(entryRequestOf({ ...CARD, kind: 'unit' }, 'x').kind).toBe('study');
    expect(entryRequestOf({ ...CARD, kind: 'meeting' }, 'x')).toEqual({
      workspaceId: 'w',
      containerId: 'b',
      kind: 'lecture',
    });
    const routine = { ...CARD, kind: 'routine', containerId: '' } as const;
    expect(entryRequestOf(routine, ' Stretch ')).toEqual({
      workspaceId: 'w',
      kind: 'other',
      note: 'Stretch',
    });
    expect(entryRequestOf(routine, '')).toEqual({ workspaceId: 'w', kind: 'other' });
    expect(entryRequestOf(null, '')).toEqual({ kind: 'other' });
    expect([CARD, routine, null].map(blockOf)).toEqual(['c1', undefined, undefined]);
  });

  it('writes a record as the time up to when it ended', () => {
    const record = { endedAt: T0, ms: 25 * MIN, target: CARD };
    expect(pastEntryOf(record, '')).toMatchObject({ startedAt: T0 - 25 * MIN, endedAt: T0 });
  });
});

describe('the timer read back', () => {
  it('is the timer that was kept, still running', () => {
    const state = tracked(withTracks(aimAt(FIRST_FOCUS, CARD, T0), true), 'e1', T0);
    const done = settled(start(aimAt(FIRST_FOCUS, OTHER, T0), T0), T0 + 25 * MIN);
    for (const one of [state, pause(state, T0 + MIN), done]) {
      expect(readFocus(JSON.parse(focusText(one)))).toEqual(one);
    }
  });

  it.each([undefined, null, 'x', [], {}, { phase: 'nap' }])('starts over for %j', (kept) => {
    expect(readFocus(kept)).toEqual(FIRST_FOCUS);
  });

  it('starts over in the parts that are not as they should be', () => {
    const read = readFocus({
      phase: 'focus',
      status: 'running',
      runningSince: 'yesterday',
      spentMs: -4,
      lengths: { focusMin: 1e9, shortMin: 5, longMin: 15 },
      focusesDone: 99,
      target: { kind: 'diary', workspaceId: 'w', containerId: 'd', refId: 'x' },
      closing: [{ entryId: 'e1', ms: 5 }, { entryId: 3, ms: 5 }, null],
      records: 'none',
      ended: { phase: 'focus' },
    });
    expect(read).toEqual({
      ...FIRST_FOCUS,
      focusesDone: 4,
      closing: [{ entryId: 'e1', ms: 5, workspaceId: null }],
    });
  });
});
