/**
 * A copy of a view (logic/view-copy-status.svelte.ts): the one asked for last is what the
 * clipboard keeps, and how it ended is said for a while.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { CopyStatus } from '$lib/logic/view-copy-status.svelte.ts';

const words = { copied: 'copied', refused: 'refused' };
/** Takes no text but what arrives, as the browser's clipboard does. */
let clipboard = '';
const write = async (text: Promise<string>): Promise<void> => {
  clipboard = await text;
};
const refuse = (): Promise<void> => Promise.reject(new Error('no clipboard'));

function later(): { text: Promise<string>; arrives: (text: string) => void } {
  let arrives: (text: string) => void = () => undefined;
  const text = new Promise<string>((resolve) => {
    arrives = resolve;
  });
  return { text, arrives };
}

beforeEach(() => {
  vi.useFakeTimers();
  clipboard = '';
});
afterEach(() => {
  vi.useRealTimers();
});

describe('what is said of a copy', () => {
  it('is that it was copied or refused, until it was long enough to read', async () => {
    const status = new CopyStatus();
    await status.copy(Promise.resolve('a'), write, words);
    expect([clipboard, status.said]).toEqual(['a', 'copied']);
    vi.advanceTimersByTime(3999);
    expect(status.said).toBe('copied');
    vi.advanceTimersByTime(1);
    expect(status.said).toBe('');

    await status.copy(Promise.resolve('b'), refuse, words);
    expect(status.said).toBe('refused');
  });

  it('is of the copy asked for last, of whichever control, whose text stays on the clipboard', async () => {
    const [header, bar] = [new CopyStatus(), new CopyStatus()];
    const slow = later();
    const first = header.copy(slow.text, write, words);
    await bar.copy(Promise.resolve('newer'), write, words);
    slow.arrives('older');
    await first;
    expect(clipboard).toBe('newer');
    expect([header.said, bar.said]).toEqual(['', 'copied']);
  });

  it('is nothing once what shows it is gone', async () => {
    const status = new CopyStatus();
    const copying = status.copy(Promise.resolve('a'), write, words);
    status.stop();
    await copying;
    expect(clipboard).toBe('a');
    expect(status.said).toBe('');
    expect(vi.getTimerCount()).toBe(0);
  });
});
