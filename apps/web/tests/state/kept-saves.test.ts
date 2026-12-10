/**
 * The saves kept unsaved after the server did not read them (`KeptSaves`): the
 * page asks before it is left only while one is kept, and "Save again" sends
 * each, telling one that fails.
 */
import { describe, expect, it, vi } from 'vitest';

import { KeptSaves } from '$lib/state/kept-saves.svelte.ts';

/** Whether leaving `page` now asks first: its `beforeunload` is cancelled. */
function asks(page: EventTarget): boolean {
  const leaving = new Event('beforeunload', { cancelable: true });
  page.dispatchEvent(leaving);
  return leaving.defaultPrevented;
}

describe('the saves kept unsaved', () => {
  it('ask before the page is left only while one is kept', () => {
    const page = new EventTarget();
    const kept = new KeptSaves(() => undefined, page);
    expect(asks(page)).toBe(false);
    kept.keep('a', () => Promise.resolve());
    kept.keep('b', () => Promise.resolve());
    expect([asks(page), kept.count]).toEqual([true, 2]);
    kept.saved('a');
    expect([asks(page), kept.count]).toEqual([true, 1]);
    kept.saved('b');
    expect([asks(page), kept.count]).toEqual([false, 0]);
    kept.saved('b');
    kept.keep('c', () => Promise.resolve());
    expect(asks(page)).toBe(true);
    kept.saved('c');
    expect(asks(page)).toBe(false);
  });

  it('neither ask for nor send one whose card or day is gone', async () => {
    const page = new EventTarget();
    const kept = new KeptSaves(() => undefined, page);
    let there = true;
    const again = vi.fn(() => Promise.resolve());
    kept.keep('a', again, () => there);
    expect([asks(page), kept.asks]).toEqual([true, true]);
    there = false;
    expect([asks(page), kept.asks]).toEqual([false, false]);
    await kept.saveAgain();
    expect([again.mock.calls.length, kept.count]).toEqual([0, 0]);
  });

  it('are each sent again, and one that fails is told', async () => {
    const report = vi.fn();
    const kept = new KeptSaves(report, new EventTarget());
    const sent: string[] = [];
    kept.keep('a', () => {
      sent.push('a');
      kept.saved('a');
      return Promise.resolve();
    });
    kept.keep('b', () => Promise.reject(new Error('refused')));
    await kept.saveAgain();
    expect(sent).toEqual(['a']);
    expect(report).toHaveBeenCalledTimes(1);
    expect(kept.count).toBe(1);
  });
});
