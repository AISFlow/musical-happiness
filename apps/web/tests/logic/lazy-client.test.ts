/** A lazily fetched client: loaded once and kept, and asked for again after a failed load. */
import { describe, expect, it } from 'vitest';

import { lazyClient } from '$lib/api/lazy-client.ts';

describe('a lazily fetched client', () => {
  it('is loaded once and kept, and loaded again only after a failure', async () => {
    let loads = 0;
    let failing = true;
    const client = lazyClient(() => {
      loads += 1;
      return failing ? Promise.reject(new Error('chunk')) : Promise.resolve({ loads });
    });
    await expect(client()).rejects.toThrow('chunk');
    failing = false;
    const first = await client();
    expect(await client()).toBe(first);
    expect(loads).toBe(2);
  });
});
