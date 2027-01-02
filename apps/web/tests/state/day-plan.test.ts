/** The plan of a day while two tabs change it: neither writes over what the other has just kept. */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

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

import { signedInHere, VIEW_READER } from '$lib/state/view-looks.ts';

import { forgetTodayKept, forgetUnscoped } from '../../src/app/last-workspace.ts';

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
/** An edit that adds at the first free half hour from nine on. */
const adding = (refId: string) =>
  putIn({ kind: 'card', refId, durationMin: 30 }, (blocks) => freeStart(blocks, 30, 540));
const failing = (error: Error) => (): never => {
  throw error;
};
const planned = (plan: DayPlan): string[] => plan.blocks.map((one) => one.refId);
/** What a tab opened now would show. */
const kept = (): string[] => planned(new DayPlan(PLACE));

beforeEach(() => {
  localStorage.clear();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each([
  ['adds to what another tab has just kept, before the browser tells of it', false],
  ['writes over nothing it was told of by an edit that came to nothing', true],
])('%s', (_, isTold) => {
  const [here, there] = [new DayPlan(PLACE), new DayPlan(PLACE)];
  add(there, 'paper', 540);
  if (isTold) here.change((blocks) => blocks);
  add(here, 'email', 600);
  expect(planned(here)).toEqual(['paper', 'email']);
  expect(kept()).toEqual(['paper', 'email']);
});

it('brings back nothing that another tab has just taken off, to the last of it', () => {
  const here = new DayPlan(PLACE);
  add(here, 'paper', 540);
  new DayPlan(PLACE).change((blocks) => removeBlock(blocks, blockKey(block('paper', 540))));
  expect(localStorage.getItem(KEY)).toBeNull();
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
  spied().mockImplementation(failing(new DOMException('blocked', 'SecurityError')));
  add(here, 'email', 600);
  expect(planned(here)).toEqual(['paper', 'email']);
  // What could not be read is not written over, and the screen says that the plan is not kept.
  expect(here.kept).toBe(false);
  vi.restoreAllMocks();
  expect(kept()).toEqual(['paper']);
});

it('writes over no plan that could not be read as this one was opened', () => {
  add(new DayPlan(PLACE), 'paper', 540);
  const read = vi.spyOn(Storage.prototype, 'getItem');
  read.mockImplementation(failing(new DOMException('blocked', 'SecurityError')));
  const here = new DayPlan(PLACE);
  add(here, 'email', 600);
  expect([planned(here), here.kept]).toEqual([['email'], false]);
  read.mockRestore();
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

it('is said not to be in the plan where another tab has just filled the day', () => {
  const [here, there] = [new DayPlan(PLACE), new DayPlan(PLACE)];
  for (let at = 0; at < MAX_BLOCKS; at += 1) add(there, `card-${String(at)}`, 360);
  const written = vi.spyOn(Storage.prototype, 'setItem');
  expect(here.change(adding('email'))).toBe(false);
  // The day that refused it is the one shown, and showing it writes nothing.
  expect(planned(here)).toEqual(planned(there));
  expect(written).not.toHaveBeenCalled();
  expect(kept()).toHaveLength(MAX_BLOCKS);
  // What was refused was learned too: the next change is made to that plan, and kept.
  here.change((blocks) => removeBlock(blocks, blockKey(block('card-0', 360))));
  expect([here.kept, kept().length]).toEqual([true, MAX_BLOCKS - 1]);
});

it.each([
  ['is kept with the next change once there is room again', false, false, ['paper', 'report']],
  ['leaves be what another tab keeps since (full again: true)', true, true, ['email']],
  ['leaves be what another tab keeps since (full again: false)', true, false, ['email']],
])('a plan the browser had no room for %s', (_, isOtherKept, isFullAgain, there) => {
  const here = new DayPlan(PLACE);
  let isFull = true;
  const write = localStorage.setItem.bind(localStorage);
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation((...what) => {
    if (isFull) throw new DOMException('full', 'QuotaExceededError');
    write(...what);
  });
  add(here, 'paper', 540);
  expect([here.kept, kept()]).toEqual([false, []]);
  isFull = false;
  if (isOtherKept) add(new DayPlan(PLACE), 'email', 600);
  isFull = isFullAgain;
  add(here, 'report', 660);
  expect(here.kept).toBe(!isOtherKept);
  expect(planned(here)).toEqual(['paper', 'report']);
  expect(kept()).toEqual(there);
});

describe('changes made in turn', () => {
  /** Adds at the first free half hour from nine on, once it is this tab's turn. */
  const addInTurn = (plan: DayPlan, refId: string): Promise<PlanChange> =>
    plan.changeInTurn(adding(refId));
  /** The plan in a tab of its own, which has none of this page's memory of its turns. */
  const inNewTab = async (): Promise<DayPlan> => {
    vi.resetModules();
    const tab = await import('$lib/features/today/day-plan.svelte.ts');
    return new tab.DayPlan(PLACE);
  };
  /** Adds in turn, which is waited for so long, and no less. */
  const waited = async (plan: DayPlan, refId: string, wait: number): Promise<void> => {
    const made = addInTurn(plan, refId);
    await vi.advanceTimersByTimeAsync(wait - 1);
    const isEarly = planned(plan).includes(refId);
    await vi.advanceTimersByTimeAsync(1);
    expect([isEarly, await made]).toEqual([false, 'kept']);
  };
  /** This tab and another, by the test's clock, while one more has the turn: `query` tells of it. */
  const withTurnHeld = async (query: unknown) => {
    const { hold, request } = browserLocks();
    Object.assign(navigator.locks, { query });
    const letGo = await hold(KEY);
    const [here, there] = [await inNewTab(), await inNewTab()];
    vi.useFakeTimers();
    return { hold, request, letGo, here, there };
  };
  const full = failing(new DOMException('full', 'QuotaExceededError'));
  /** From here on each tab reads a copy of the storage that is 90 ms behind, as Safari's is. */
  const fallBehind = (): void => {
    let copy = localStorage.getItem(KEY);
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation((key) => (key === KEY ? copy : null));
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation((_key, text) => {
      setTimeout(() => (copy = text), 90);
    });
  };

  it.each([
    ['the browser has locks', () => browserLocks()],
    ['it has none, as over HTTP', () => undefined],
    [
      'it has but the name of them',
      () => (browserLocks(), void Object.assign(navigator.locks, { request: undefined })),
    ],
    [
      'it refuses them, as with its storage blocked',
      () => browserLocks().request.mockRejectedValue(new DOMException('no', 'SecurityError')),
    ],
  ])('keep what two tabs add at once where %s, each at a time of its own', async (_, prepare) => {
    prepare();
    const [here, there] = [await inNewTab(), await inNewTab()];
    const asked = ['a', 'b', 'c', 'd'].map((id, at) => addInTurn(at % 2 ? there : here, id));
    expect(await Promise.all(asked)).toEqual(['kept', 'kept', 'kept', 'kept']);
    const { blocks } = new DayPlan(PLACE);
    expect(blocks.map(({ startMin }) => startMin)).toEqual([540, 570, 600, 630]);
    expect(blocks.map(({ refId }) => refId).sort()).toEqual(['a', 'b', 'c', 'd']);
  });

  it('wait for the tab whose turn it is, and are made in one turn to what that one has kept', async () => {
    const { hold, request } = browserLocks();
    const letGo = await hold(KEY);
    const here = new DayPlan(PLACE);
    const edit = vi.fn((blocks: readonly TimeBlock[]) => placeBlock(blocks, block('email', 600)));
    const made = [here.changeInTurn(edit), addInTurn(here, 'call')];
    await settle();
    expect(edit).not.toHaveBeenCalled();
    add(new DayPlan(PLACE), 'paper', 540);
    await letGo();
    expect(await Promise.all(made)).toEqual(['kept', 'kept']);
    expect(edit).toHaveBeenCalledOnce();
    expect(kept()).toEqual(['paper', 'call', 'email']);
    expect(request).toHaveBeenCalledTimes(2);
  });

  it('hold their turn until the other tabs can read what was kept, and no longer for nothing', async () => {
    const { request } = browserLocks();
    fallBehind();
    const [here, there] = [await inNewTab(), await inNewTab()];
    await Promise.all([addInTurn(here, 'paper'), addInTurn(there, 'email')]);
    expect(planned(there)).toEqual(['paper', 'email']);
    await request.mock.results.at(-1)?.value;
    vi.useFakeTimers();
    expect(await here.changeInTurn((blocks) => blocks)).toBe('same');
    expect(vi.getTimerCount()).toBe(0);
  });

  it('go on with the turn this page has, as long again after each that is kept', async () => {
    const { request } = browserLocks();
    vi.useFakeTimers();
    const here = new DayPlan(PLACE);
    expect(await addInTurn(here, 'paper')).toBe('kept');
    const otherTab = vi.fn();
    void request(KEY, {}, otherTab);
    await vi.advanceTimersByTimeAsync(150);
    // At once, and not after the other tab, which would read what was there before it.
    expect(await addInTurn(new DayPlan(PLACE), 'email')).toBe('kept');
    expect(kept()).toEqual(['paper', 'email']);
    await vi.advanceTimersByTimeAsync(150);
    expect(otherTab).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(50);
    expect(otherTab).toHaveBeenCalledOnce();
  });

  it.each([
    ['tells nothing of', undefined],
    ['refuses to tell of', () => Promise.reject(new DOMException('no', 'SecurityError'))],
    ['has no name for', () => Promise.resolve({ held: [{ name: KEY }] })],
    ['names', () => Promise.resolve({ held: [{ name: KEY, clientId: 'one' }] })],
  ])(
    'wait five seconds for a tab that hangs, then but shortly until it goes on: one the browser %s',
    async (_, query) => {
      const { hold, letGo, here, there } = await withTurnHeld(query);
      await waited(here, 'paper', 5000);
      for (const refId of ['email', 'call']) await waited(here, refId, 400);
      await hold(KEY.replace(':w:', ':other:'));
      const Plan = here.constructor as typeof DayPlan;
      await waited(new Plan({ ...PLACE, workspaceId: 'other' }), 'note', 5000);
      // It goes on, and has a turn of many writes next, which are seen here 90 ms later.
      fallBehind();
      void letGo();
      const made = [addInTurn(there, 'a'), addInTurn(here, 'post')];
      for (const refId of ['b', 'c', 'd', 'e']) {
        await vi.advanceTimersByTimeAsync(100);
        made.push(addInTurn(there, refId));
      }
      await vi.advanceTimersByTimeAsync(500);
      expect(new Set(await Promise.all(made))).toEqual(new Set(['kept']));
      expect(kept()).toEqual(['paper', 'email', 'call', 'a', 'b', 'c', 'd', 'e', 'post']);
    },
  );

  it.each([
    ['as the wait was all but over', 4900, 'first', []],
    ['after a wait that no tab was named for', 4900, undefined, []],
    ['after one that hung', 5100, 'first', ['post']],
  ])('wait in full for a tab whose turn began %s', async (_, goesOn, first, next) => {
    let clientId = first;
    const query = () => Promise.resolve({ held: clientId ? [{ name: KEY, clientId }] : [] });
    const { request, letGo, here, there } = await withTurnHeld(query);
    const theirs = ['a', 'b', 'c', 'd', 'e'];
    void request(KEY, {}, async () => {
      clientId = 'next';
      for (const [at, refId] of theirs.entries()) {
        add(there, refId, 600 + 30 * at);
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
    });
    const made = [addInTurn(here, 'paper')];
    await vi.advanceTimersByTimeAsync(goesOn);
    fallBehind();
    void letGo();
    for (const refId of next) made.push(addInTurn(here, refId));
    await vi.advanceTimersByTimeAsync(800);
    expect(new Set(await Promise.all(made))).toEqual(new Set(['kept']));
    expect(kept().sort()).toEqual([...theirs, 'paper', ...next]);
  });

  it('wait in full where the browser says that no tab has the turn, one that hung before or not', async () => {
    let held: object[] = [];
    const { request, letGo, here } = await withTurnHeld(() => Promise.resolve({ held }));
    await waited(here, 'paper', 5000);
    held = [{ name: KEY, clientId: 'hangs' }];
    await waited(here, 'email', 5000);
    void request(KEY, {}, () => new Promise((resolve) => setTimeout(resolve, 1000)));
    held = [];
    void letGo();
    await waited(here, 'call', 1000);
    await vi.advanceTimersByTimeAsync(200);
  });

  it('are waited for no more once their turn has come as the browser was asked who has it', async () => {
    const lock = { name: KEY, clientId: 'first' };
    const { letGo, here } = await withTurnHeld(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
      return { held: [{ ...lock }] };
    });
    const made = addInTurn(here, 'paper');
    await vi.advanceTimersByTimeAsync(5010);
    lock.clientId = 'here';
    void letGo();
    await vi.advanceTimersByTimeAsync(300);
    expect([await made, vi.getTimerCount()]).toEqual(['kept', 0]);
  });

  it('are seen by the plan that is open in this page, which the browser tells nothing of them', async () => {
    const shown = new DayPlan(PLACE);
    const stop = shown.follow();
    await addInTurn(new DayPlan(PLACE), 'paper');
    await addInTurn(new DayPlan({ ...PLACE, workspaceId: 'other' }), 'email');
    expect(planned(shown)).toEqual(['paper']);
    stop();
    await addInTurn(new DayPlan(PLACE), 'call');
    expect(planned(shown)).toEqual(['paper']);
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
    const bug = vi.fn(failing(new Error('a bug')));
    const broken = here.changeInTurn(bug);
    const next = addInTurn(here, 'paper');
    await expect(broken).rejects.toThrow('a bug');
    expect(bug).toHaveBeenCalledOnce();
    expect([await next, kept()]).toEqual(['kept', ['paper']]);
  });
});

it.each([undefined, 'somebody else'])(
  'writes nothing for a reader who has signed out (signed in since: %s)',
  async (next) => {
    // Of a reader of their own: the page remembers who has left.
    const place = { ...PLACE, userId: 'left' };
    const key = KEY.replace(':u:', ':left:');
    /** What a page notes as it starts, of who the server says is signed in (`signedInHere`). */
    const signIn = (id: string): void => {
      localStorage.setItem(VIEW_READER, id);
    };
    /** In whichever tab it is. */
    const signOut = (): void => {
      forgetUnscoped();
      forgetTodayKept();
      if (next) signIn(next);
    };
    signIn('left');
    const here = new DayPlan(place);
    add(here, 'paper', 540);
    const letGo = await browserLocks().hold(key);
    const edit = vi.fn(adding('email'));
    const made = [here.changeInTurn(edit), here.planNext(block('call', 0), 'UTC')];
    await settle();
    signOut();
    await letGo();
    // Nor by a plan opened since, as at midnight in a tab that has not heard of it.
    made.push(new DayPlan(place).changeInTurn(edit));
    expect(await Promise.all(made)).toEqual(Array(3).fill('refused'));
    expect([edit.mock.calls, localStorage.getItem(key)]).toEqual([[], null]);
    // The plan is theirs again once they are back, but for one signed out of as it is written.
    signIn('left');
    expect(await here.changeInTurn(edit)).toBe('kept');
    edit.mockImplementation((blocks) => (signOut(), adding('call')(blocks)));
    expect(await here.changeInTurn(edit)).toBe('refused');
    expect(localStorage.getItem(key)).toBeNull();
  },
);

it('writes nothing for a reader who signed out before this page opened a plan', async () => {
  signedInHere({ id: 'gone' });
  forgetUnscoped();
  const late = new DayPlan({ ...PLACE, userId: 'gone' });
  expect([await late.changeInTurn(adding('email')), localStorage.length]).toEqual(['refused', 0]);
});

it('writes for a reader who signs in here after they left in another tab, until they do so again', async () => {
  vi.resetModules(); // the browser tells the page loaded last
  const looks = await import('$lib/state/view-looks.ts');
  const today = await import('$lib/features/today/day-plan.svelte.ts');
  const leaves = (): void => {
    localStorage.clear();
    const told = { key: VIEW_READER, oldValue: 'back', newValue: null, storageArea: localStorage };
    window.dispatchEvent(new StorageEvent('storage', told));
  };
  leaves();
  looks.signingInHere();
  looks.signedInHere({ id: 'back' });
  expect(looks.keepLook('back', 'sidebar-folds', 'w', '1')).toBe(true);
  const plan = new today.DayPlan({ ...PLACE, userId: 'back' });
  expect(await plan.changeInTurn(adding('email'))).toBe('kept');
  leaves();
  expect([await plan.changeInTurn(adding('call')), localStorage.length]).toEqual(['refused', 0]);
});

describe('a thing planned for the next free time as another tab is at the plan', () => {
  const at = (hour: number, minute: number, second = 0, day = 27): number =>
    Date.UTC(2026, 11, day, hour, minute, second);
  const passTo = (time: number) => (): void => void vi.setSystemTime(time);

  it.each([
    ['goes after the quarter that has gone by', passTo(at(12, 16, 1)), { at: at(12, 30) }],
    ['goes nowhere on a day that has ended', passTo(at(0, 1, 0, 28)), 'no-room'],
    [
      'stays where that one has put it',
      () => {
        add(new DayPlan(PLACE), 'call', 15 * 60);
      },
      { at: at(15, 0) },
    ],
  ])('%s', async (_, meanwhile, came) => {
    vi.useFakeTimers({ toFake: ['Date'], now: at(12, 15) });
    const letGo = await browserLocks().hold(KEY);
    const made = new DayPlan(PLACE).planNext(block('call', 0), 'UTC');
    await settle();
    meanwhile();
    await letGo();
    expect(await made).toEqual(came);
    expect(kept()).toEqual(came === 'no-room' ? [] : ['call']);
  });
});
