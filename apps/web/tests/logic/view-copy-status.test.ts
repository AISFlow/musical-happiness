/** What is said of a copy (logic/view-copy-status.svelte.ts): how it ended, for a while, and only the last one. */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { CopyStatus } from '$lib/logic/view-copy-status.svelte.ts';

const words = { copied: 'copied', refused: 'refused' };

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

describe('what is said of a copy', () => {
  it('is that it was copied or refused, until it was long enough to read', async () => {
    const status = new CopyStatus();
    await status.follow(Promise.resolve(), words);
    expect(status.said).toBe('copied');
    vi.advanceTimersByTime(3999);
    expect(status.said).toBe('copied');
    vi.advanceTimersByTime(1);
    expect(status.said).toBe('');

    await status.follow(Promise.reject(new Error('no clipboard')), words);
    expect(status.said).toBe('refused');
  });

  it('is of the copy asked for last, however late an earlier one ends', async () => {
    const status = new CopyStatus();
    let fail: (reason: Error) => void = () => undefined;
    const slow = new Promise<void>((_, reject) => {
      fail = reject;
    });
    const first = status.follow(slow, words);
    await status.follow(Promise.resolve(), { copied: 'second', refused: '' });
    fail(new Error('late'));
    await first;
    expect(status.said).toBe('second');
  });

  it('is nothing once what shows it is gone', async () => {
    const status = new CopyStatus();
    const copying = status.follow(Promise.resolve(), words);
    status.stop();
    await copying;
    expect(status.said).toBe('');
    expect(vi.getTimerCount()).toBe(0);
  });
});
