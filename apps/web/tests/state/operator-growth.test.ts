/**
 * The Growth tab's lists: a Refresh while a next page is read leaves paging to the
 * fresh read, and an entry erased while a read was under way does not come back with it.
 */
import { describe, expect, it } from 'vitest';

import type { OperatorAdminApi, WaitlistEntry, WaitlistPage } from '$lib/state/backend.ts';
import { OperatorGrowthStore } from '$lib/state/operator-growth.svelte.ts';

const entry = (id: string): WaitlistEntry => ({
  id,
  email: `${id}@example.test`,
  note: '',
  language: 'ko',
  pipaConsentedAt: 1,
  createdAt: 1,
});

/** A waitlist whose reads answer only when told, in the order they were asked. */
function heldWaitlist() {
  const asked: { before: string | undefined; answer: (page: WaitlistPage) => void }[] = [];
  const api = {
    listWaitlist: (query?: { before?: string }) =>
      new Promise<WaitlistPage>((answer) => {
        asked.push({ before: query?.before, answer });
      }),
    eraseWaitlistEntry: () => Promise.resolve(),
  } as unknown as OperatorAdminApi;
  const store = new OperatorGrowthStore(api, {
    intercept: () => false,
    changed: () => Promise.resolve(),
  });
  return { store, asked };
}

describe('the Growth tab', () => {
  it('pages on after a Refresh that came while a next page was read', async () => {
    const { store, asked } = heldWaitlist();
    const first = store.load();
    asked[0]?.answer({ entries: [entry('a')], total: 3, nextBefore: 'a' });
    await first;
    const stale = store.loadMoreWaitlist();
    expect(store.waitlistLoadingMore).toBe(true);
    const fresh = store.load();
    asked[2]?.answer({ entries: [entry('a')], total: 3, nextBefore: 'a' });
    await fresh;
    asked[1]?.answer({ entries: [entry('b')], total: 3, nextBefore: null });
    await stale;

    expect(store.waitlistLoadingMore).toBe(false);
    const next = store.loadMoreWaitlist();
    expect(asked.map((each) => each.before)).toEqual([undefined, 'a', undefined, 'a']);
    asked[3]?.answer({ entries: [entry('b')], total: 3, nextBefore: null });
    expect(await next).toBe(true);
    expect(store.waitlistEntries.map((each) => each.id)).toEqual(['a', 'b']);
  });

  it('does not bring back an entry erased while a read was under way', async () => {
    const { store, asked } = heldWaitlist();
    const first = store.load();
    asked[0]?.answer({ entries: [entry('a'), entry('b')], total: 2, nextBefore: null });
    await first;
    const reading = store.load();
    await store.eraseWaitlistEntry('a', 'asked to be forgotten');
    asked[1]?.answer({ entries: [entry('a'), entry('b')], total: 2, nextBefore: null });
    await reading;
    expect(store.waitlistEntries.map((each) => each.id)).toEqual(['b']);
  });
});
