/**
 * The saves kept unsaved after the server did not read them (`KeptSaves`): the
 * page asks before it is left only while one is kept; each is sent again by
 * itself for five minutes from its refusal on the monotonic clock, the sends
 * included, and only as the account it was refused under; then the shell's
 * line tells it, and "Save again" sends them one after another.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { BackendError } from '$lib/state/backend.ts';
import { KeptSaves, type Keeper } from '$lib/state/kept-saves.svelte.ts';

/** Whether leaving `page` now asks first: its `beforeunload` is cancelled. */
function asks(page: EventTarget): boolean {
  const leaving = new Event('beforeunload', { cancelable: true });
  page.dispatchEvent(leaving);
  return leaving.defaultPrevented;
}

const BUSY = new BackendError(429, { reason: 'large_bodies_busy' });

/** A keeper whose sends do nothing: it stays kept until `saved`. */
function keeper(again: Keeper['again'] = () => Promise.resolve()): Keeper {
  return { again, there: () => true };
}

beforeEach(() => {
  vi.useFakeTimers({ now: 0 });
});

afterEach(() => {
  vi.useRealTimers();
});

/** The monotonic clock the saves are timed by: the faked time, which the timers move. */
const clock = (): number => Date.now();

/** Lets `ms` pass. */
async function pass(ms: number): Promise<void> {
  await vi.advanceTimersByTimeAsync(ms);
}

/** Saves kept on the test's clock, with no page and the account `account` gives. */
function keptSaves(account: () => string | undefined = () => 'ann', report = vi.fn()): KeptSaves {
  return new KeptSaves(report, { page: undefined, now: clock, account });
}

describe('the saves kept unsaved', () => {
  it('ask before the page is left only while one is kept', () => {
    const page = new EventTarget();
    const kept = new KeptSaves(() => undefined, { page, now: clock });
    expect(asks(page)).toBe(false);
    kept.keep('a', keeper(), BUSY);
    kept.keep('b', keeper(), BUSY);
    expect([asks(page), kept.keys.size]).toEqual([true, 2]);
    kept.saved('a');
    expect([asks(page), kept.keys.size]).toEqual([true, 1]);
    kept.saved('b');
    expect([asks(page), kept.keys.size]).toEqual([false, 0]);
    kept.saved('b');
    kept.keep('c', keeper(), BUSY);
    expect(asks(page)).toBe(true);
    kept.saved('c');
    expect(asks(page)).toBe(false);
  });

  it('neither ask for nor send one whose card or day is gone', async () => {
    const page = new EventTarget();
    const kept = new KeptSaves(() => undefined, { page, now: clock });
    let there = true;
    const again = vi.fn(() => Promise.resolve());
    kept.keep('a', { again, there: () => there }, BUSY);
    expect([asks(page), kept.asks]).toEqual([true, true]);
    there = false;
    expect([asks(page), kept.asks]).toEqual([false, false]);
    await kept.saveAgain();
    expect([again.mock.calls.length, kept.keys.size]).toEqual([0, 0]);
  });
});

describe('a save kept unsaved, sent again by itself', () => {
  it('is sent for five minutes from its refusal, the sends included, then told', async () => {
    const kept = keptSaves();
    const sent: number[] = [];
    // Each send takes twenty seconds before the server refuses it again.
    const again = (): Promise<void> => {
      sent.push(clock());
      vi.setSystemTime(clock() + 20_000);
      kept.keep('a', keeper(again), BUSY);
      return Promise.resolve();
    };
    kept.keep('a', keeper(again), BUSY);
    expect(kept.told).toBeUndefined();
    await pass(5 * 60 * 1000);
    expect(sent.length).toBeGreaterThan(1);
    expect(sent.every((at) => at < 5 * 60 * 1000)).toBe(true);
    expect(kept.told).toBe(BUSY);
    const told = sent.length;
    await pass(10 * 60 * 1000);
    expect([sent.length, kept.keys.size]).toEqual([told, 1]);
  });

  it('is no longer told once it is refused anew and sent by itself again', async () => {
    const kept = keptSaves();
    const other = new BackendError(412, { reason: 'another_account' });
    kept.keep('a', keeper(), other);
    expect(kept.told).toBe(other);
    kept.keep('a', keeper(), BUSY);
    expect([kept.told, kept.keys.size]).toEqual([undefined, 1]);
  });

  it('is sent as the account it was refused under', async () => {
    const kept = keptSaves();
    const again = vi.fn((_as: string | undefined) => Promise.resolve());
    kept.keep('a', keeper(again), BUSY);
    await pass(2_000);
    expect(again.mock.calls.map(([as]) => as)).toEqual(['ann']);
  });

  it('is not sent once the page is signed in as another account, and is told', async () => {
    let account = 'ann';
    const kept = keptSaves(() => account);
    const again = vi.fn(() => Promise.resolve());
    kept.keep('a', keeper(again), BUSY);
    account = 'bob';
    await pass(60_000);
    await kept.saveAgain();
    expect(again).not.toHaveBeenCalled();
    expect([kept.keys.size, kept.told]).toEqual([1, BUSY]);
  });

  it('stops at once when the server refuses it as another account’s', async () => {
    const kept = keptSaves();
    const other = new BackendError(412, { reason: 'another_account' });
    const again = vi.fn((): Promise<void> => {
      kept.keep('a', keeper(again), other);
      return Promise.resolve();
    });
    kept.keep('a', keeper(again), BUSY);
    await pass(3 * 60 * 1000);
    expect(again).toHaveBeenCalledTimes(1);
    expect([kept.keys.size, kept.told]).toEqual([1, other]);
  });
});

describe('"Save again"', () => {
  it('sends the kept saves one after another', async () => {
    const kept = keptSaves();
    const order: string[] = [];
    let finish = (): void => undefined;
    const first = (): Promise<void> =>
      new Promise<void>((resolve) => {
        order.push('a sent');
        finish = () => {
          order.push('a stored');
          kept.saved('a');
          resolve();
        };
      });
    kept.keep('a', keeper(first), BUSY);
    const second = (): Promise<void> => {
      order.push('b sent');
      kept.saved('b');
      return Promise.resolve();
    };
    kept.keep('b', keeper(second), BUSY);
    const saving = kept.saveAgain();
    await Promise.resolve();
    expect(order).toEqual(['a sent']);
    finish();
    await saving;
    expect(order).toEqual(['a sent', 'a stored', 'b sent']);
  });

  it('tells a send refused for another reason, keeps it, and sends it no more by itself', async () => {
    const report = vi.fn();
    const kept = keptSaves(() => 'ann', report);
    const tooLarge = new BackendError(413, { reason: 'body_too_large' });
    const again = vi.fn(() => Promise.reject(tooLarge));
    kept.keep('a', keeper(again), BUSY);
    await kept.saveAgain();
    await pass(5 * 60 * 1000);
    expect(report).toHaveBeenCalledWith(tooLarge);
    expect([again.mock.calls.length, kept.keys.size, kept.told]).toEqual([1, 1, BUSY]);
  });
});
