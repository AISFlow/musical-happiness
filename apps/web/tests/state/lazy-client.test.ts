/**
 * `lazyClient` (api/lazy-client.ts): the server backend's clients fetched as their own
 * chunk are loaded once, shared by callers that ask at once, and asked for again after
 * a load that failed.
 */
import { describe, expect, it, vi } from 'vitest';

import { lazyClient } from '$lib/api/lazy-client.ts';

describe('lazyClient', () => {
  it('loads once and gives every caller what it made', async () => {
    const load = vi.fn(() => Promise.resolve({ made: 1 }));
    const client = lazyClient(load);
    const [first, second] = await Promise.all([client(), client()]);
    expect(first).toBe(second);
    expect(await client()).toBe(first);
    expect(load).toHaveBeenCalledTimes(1);
  });

  it('asks again after a load that failed', async () => {
    const load = vi
      .fn<() => Promise<string>>()
      .mockRejectedValueOnce(new Error('chunk not fetched'))
      .mockResolvedValueOnce('client');
    const client = lazyClient(load);
    await expect(client()).rejects.toThrow('chunk not fetched');
    await expect(client()).resolves.toBe('client');
    await expect(client()).resolves.toBe('client');
    expect(load).toHaveBeenCalledTimes(2);
  });

  it('fetches once for every caller, and again only after a fetch that failed', async () => {
    const load = vi
      .fn<() => Promise<{ name: string }>>()
      .mockRejectedValueOnce(new Error('chunk gone'))
      .mockResolvedValue({ name: 'routines' });
    const client = lazyClient(() => load().then((module) => ({ module })));

    await expect(client()).rejects.toThrow('chunk gone');
    const [first, second] = await Promise.all([client(), client()]);
    expect(first).toBe(second);
    expect(first.module.name).toBe('routines');
    expect(await client()).toBe(first);
    expect(load).toHaveBeenCalledTimes(2);
  });
});
