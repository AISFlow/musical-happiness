/** The plan of a day while two tabs change it: neither writes over what the other has just kept. */
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';

import { DayPlan, putIn, type PlanChange } from '$lib/features/today/day-plan.svelte.ts';
import { calendarDate } from '$lib/logic/dates.ts';
import {
  blockKey,
  freeStart,
  MAX_BLOCKS,
  placeBlock,
  removeBlock,
  type TimeBlock,
} from '$lib/logic/today-time-blocks.ts';

import { browserLocks } from '../ui/today/support.ts';
import { settle } from './support.ts';

const PLACE = { userId: 'u', workspaceId: 'w', date: calendarDate(2026, 12, 27) };
const KEY = 'fvoci:day-plan:u:w:2026-12-27';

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

describe('changes made in turn', () => {
  /** Adds at the first free half hour from nine on, once it is this tab's turn. */
  const addInTurn = (plan: DayPlan, refId: string): Promise<PlanChange> =>
    plan.changeInTurn(
      putIn({ kind: 'card', refId, durationMin: 30 }, (blocks) => freeStart(blocks, 30, 540)),
    );
  const full = (): never => {
    throw new DOMException('full', 'QuotaExceededError');
  };

  it.each([
    ['the browser has locks', () => browserLocks()],
    ['it has none, as over HTTP', () => undefined],
    [
      'it refuses them, as with its storage blocked',
      () => browserLocks().request.mockRejectedValue(new DOMException('no', 'SecurityError')),
    ],
  ])('keep what two tabs add at once where %s, in the order asked for', async (_, prepare) => {
    prepare();
    const [here, there] = [new DayPlan(PLACE), new DayPlan(PLACE)];
    const asked = ['a', 'b', 'c', 'd'].map((id, at) => addInTurn(at % 2 ? there : here, id));
    expect(await Promise.all(asked)).toEqual(['kept', 'kept', 'kept', 'kept']);
    const starts = new DayPlan(PLACE).blocks.map(({ refId, startMin }) => [refId, startMin]);
    expect(starts).toEqual([
      ['a', 540],
      ['b', 570],
      ['c', 600],
      ['d', 630],
    ]);
  });

  it('wait for the tab whose turn it is, and are made to what that one has kept', async () => {
    const letGo = browserLocks().hold(KEY);
    const here = new DayPlan(PLACE);
    const edit = vi.fn((blocks: readonly TimeBlock[]) => placeBlock(blocks, block('email', 600)));
    const made = here.changeInTurn(edit);
    await settle();
    expect(edit).not.toHaveBeenCalled();
    add(new DayPlan(PLACE), 'paper', 540);
    await letGo();
    expect(await made).toBe('kept');
    expect(edit).toHaveBeenCalledOnce();
    expect(kept()).toEqual(['paper', 'email']);
  });

  it('hold their turn until the other tabs can read what was kept, and no longer for nothing', async () => {
    const { request } = browserLocks();
    // Each tab reads a copy of the storage that is some milliseconds behind, as Safari's is.
    let copy: string | null = null;
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => copy);
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation((_key, text) => {
      setTimeout(() => (copy = text), 10);
    });
    const [here, there] = [new DayPlan(PLACE), new DayPlan(PLACE)];
    await Promise.all([addInTurn(here, 'paper'), addInTurn(there, 'email')]);
    expect(planned(there)).toEqual(['paper', 'email']);
    await request.mock.results.at(-1)?.value;
    vi.useFakeTimers();
    onTestFinished(() => void vi.useRealTimers());
    expect(await here.changeInTurn((blocks) => blocks)).toBe('same');
    expect(vi.getTimerCount()).toBe(0);
  });

  it.each([
    ['is full', () => vi.spyOn(Storage.prototype, 'setItem').mockImplementation(full)],
    ['lets nothing be read', () => vi.spyOn(Storage.prototype, 'getItem').mockImplementation(full)],
  ])('are not made where the browser %s, and are once it is not', async (_, prepare) => {
    const here = new DayPlan(PLACE);
    expect(await addInTurn(here, 'paper')).toBe('kept');
    const before = here.blocks;
    const refusing = prepare();
    expect(await addInTurn(here, 'email')).toBe('refused');
    expect([here.blocks, here.kept]).toEqual([before, true]);
    refusing.mockRestore();
    expect(kept()).toEqual(['paper']);
    expect(await addInTurn(here, 'email')).toBe('kept');
    expect(kept()).toEqual(['paper', 'email']);
  });

  it.each([
    ['with locks', () => browserLocks()],
    ['with none', () => undefined],
  ])('fail once and alone %s: the next one is made', async (_, prepare) => {
    prepare();
    const here = new DayPlan(PLACE);
    const bug = vi.fn(() => {
      throw new Error('a bug');
    });
    const broken = here.changeInTurn(bug);
    const next = addInTurn(here, 'paper');
    await expect(broken).rejects.toThrow('a bug');
    expect(bug).toHaveBeenCalledOnce();
    expect([await next, kept()]).toEqual(['kept', ['paper']]);
  });
});
