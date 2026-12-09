/**
 * A client fetched as its own chunk: one fetch for every caller, and another
 * after one that failed, so a lost connection does not lose the feature.
 */
import { describe, expect, it, vi } from 'vitest';

import { lazyClient } from '$lib/api/lazy-client.ts';

describe('a lazily fetched client', () => {
  it('fetches once for every caller, and again only after a fetch that failed', async () => {
    const load = vi
      .fn<() => Promise<{ name: string }>>()
      .mockRejectedValueOnce(new Error('chunk gone'))
      .mockResolvedValue({ name: 'routines' });
    const client = lazyClient(load, (module) => ({ module }));

    await expect(client()).rejects.toThrow('chunk gone');
    const [first, second] = await Promise.all([client(), client()]);
    expect(first).toBe(second);
    expect(first.module.name).toBe('routines');
    expect(await client()).toBe(first);
    expect(load).toHaveBeenCalledTimes(2);
  });
});
