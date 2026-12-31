/** The plan of a day while two tabs change it: neither writes over what the other has just kept. */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { DayPlan } from '$lib/features/today/day-plan.svelte.ts';
import { calendarDate } from '$lib/logic/dates.ts';
import {
  blockKey,
  freeStart,
  MAX_BLOCKS,
  placeBlock,
  removeBlock,
  type TimeBlock,
} from '$lib/logic/today-time-blocks.ts';

const PLACE = { userId: 'u', workspaceId: 'w', date: calendarDate(2026, 12, 27) };

const block = (refId: string, startMin: number): TimeBlock => ({
  kind: 'card',
  refId,
  startMin,
  durationMin: 30,
});
const add = (plan: DayPlan, refId: string, startMin: number): void => {
  plan.change((blocks) => placeBlock(blocks, block(refId, startMin)));
};
/** Adds at the first free half hour from nine on, as the screens do. */
const addNext = (plan: DayPlan, refId: string): number | undefined =>
  plan.add({ kind: 'card', refId, durationMin: 30 }, (blocks) => freeStart(blocks, 30, 540));
const planned = (plan: DayPlan): string[] => plan.blocks.map((one) => one.refId);
/** What a tab opened now would show. */
const kept = (): string[] => planned(new DayPlan(PLACE));

beforeEach(() => {
  localStorage.clear();
});
afterEach(() => {
  vi.restoreAllMocks();
});

it('adds to what another tab has just kept, before the browser tells of it', () => {
  const [here, there] = [new DayPlan(PLACE), new DayPlan(PLACE)];
  add(there, 'paper', 540);
  add(here, 'email', 600);
  expect(planned(here)).toEqual(['paper', 'email']);
  expect(kept()).toEqual(['paper', 'email']);
});

it('brings back nothing that another tab has just taken off, to the last of it', () => {
  const here = new DayPlan(PLACE);
  add(here, 'paper', 540);
  new DayPlan(PLACE).change((blocks) => removeBlock(blocks, blockKey(block('paper', 540))));
  expect(kept()).toEqual([]);
  add(here, 'email', 600);
  expect(kept()).toEqual(['email']);
});

it('writes nothing where the edit changes nothing', () => {
  const here = new DayPlan(PLACE);
  add(here, 'paper', 540);
  const written = vi.spyOn(Storage.prototype, 'setItem');
  const before = here.blocks;
  here.change((blocks) => blocks);
  expect(here.blocks).toBe(before);
  expect(written).not.toHaveBeenCalled();
});

it.each([
  ['the plan', () => vi.spyOn(Storage.prototype, 'getItem')],
  ['the storage itself', () => vi.spyOn(globalThis, 'localStorage', 'get')],
])('goes on from the plan it shows where %s cannot be read any more', (_what, spied) => {
  const here = new DayPlan(PLACE);
  add(here, 'paper', 540);
  spied().mockImplementation(() => {
    throw new DOMException('blocked', 'SecurityError');
  });
  add(here, 'email', 600);
  expect(planned(here)).toEqual(['paper', 'email']);
  // What could not be read is not written over, and the screen says that the plan is not kept.
  expect(here.kept).toBe(false);
  vi.restoreAllMocks();
  expect(kept()).toEqual(['paper']);
});

it('takes nothing out of the browser to learn that another tab has emptied the plan', () => {
  const here = new DayPlan(PLACE);
  add(here, 'paper', 540);
  new DayPlan(PLACE).change((blocks) => removeBlock(blocks, blockKey(block('paper', 540))));
  const taken = vi.spyOn(Storage.prototype, 'removeItem');
  let seen: readonly TimeBlock[] | undefined;
  here.change((blocks) => (seen = blocks));
  expect(seen).toEqual([]);
  expect(taken).not.toHaveBeenCalled();
});

it('writes over nothing it was told of by an edit that came to nothing', () => {
  const [here, there] = [new DayPlan(PLACE), new DayPlan(PLACE)];
  add(there, 'paper', 540);
  here.change((blocks) => blocks);
  add(here, 'email', 600);
  expect(kept()).toEqual(['paper', 'email']);
});

it.each([
  [2, true, ['there-0', 'there-1', 'email']],
  // One that goes on changing the plan is not written over.
  [99, false, ['there-0', 'there-1', 'there-2', 'there-3', 'there-4']],
])('takes in what another tab keeps as an edit is made, %i times over', (times, isKept, there) => {
  const here = new DayPlan(PLACE);
  let tries = 0;
  here.change((blocks) => {
    if (tries < times) add(new DayPlan(PLACE), `there-${String(tries)}`, 540);
    tries += 1;
    return placeBlock(blocks, block('email', 600));
  });
  expect([here.kept, kept()]).toEqual([isKept, there]);
});

describe('a thing added at the next free time', () => {
  it('goes after what another tab has just put there', () => {
    const [here, there] = [new DayPlan(PLACE), new DayPlan(PLACE)];
    expect([addNext(there, 'paper'), addNext(here, 'email')]).toEqual([540, 570]);
    expect(kept()).toEqual(['paper', 'email']);
  });

  it('is said not to be in the plan where another tab has just filled the day', () => {
    const [here, there] = [new DayPlan(PLACE), new DayPlan(PLACE)];
    there.change((blocks) =>
      Array.from({ length: MAX_BLOCKS }, (_, at) => block(`card-${String(at)}`, 360)).reduce(
        placeBlock,
        blocks,
      ),
    );
    const written = vi.spyOn(Storage.prototype, 'setItem');
    expect(addNext(here, 'email')).toBeUndefined();
    // The day that refused it is the one shown, and showing it writes nothing.
    expect(planned(here)).toEqual(planned(there));
    expect(written).not.toHaveBeenCalled();
    expect(kept()).toHaveLength(MAX_BLOCKS);
    // What was refused was learned too: the next change is made to that plan, and kept.
    here.change((blocks) => removeBlock(blocks, blockKey(block('card-0', 360))));
    expect([here.kept, kept().length]).toEqual([true, MAX_BLOCKS - 1]);
  });
});

describe('a plan the browser had no room for', () => {
  /** A page whose `paper` was not kept; `full` says whether the browser is still full. */
  function unkept() {
    const here = new DayPlan(PLACE);
    const browser = { full: true };
    const write = localStorage.setItem.bind(localStorage);
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation((...what) => {
      if (browser.full) throw new DOMException('full', 'QuotaExceededError');
      write(...what);
    });
    add(here, 'paper', 540);
    expect([here.kept, kept()]).toEqual([false, []]);
    return { here, browser };
  }

  it('is kept with the next change once there is room again', () => {
    const { here, browser } = unkept();
    browser.full = false;
    add(here, 'report', 660);
    expect(here.kept).toBe(true);
    expect(kept()).toEqual(['paper', 'report']);
  });

  it.each([true, false])('leaves be what another tab keeps since (full again: %s)', (again) => {
    const { here, browser } = unkept();
    browser.full = false;
    add(new DayPlan(PLACE), 'email', 600);
    browser.full = again;
    add(here, 'report', 660);
    expect(here.kept).toBe(false);
    expect(planned(here)).toEqual(['paper', 'report']);
    expect(kept()).toEqual(['email']);
  });
});
