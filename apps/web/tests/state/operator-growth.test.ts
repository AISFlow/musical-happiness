/**
 * The Growth tab's lists: a Refresh while a next page is read leaves paging to the
 * fresh read, and an entry erased while a read was under way does not come back with it,
 * in the list or in its total, which is the server's, read after the erasure.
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

/** Lets every answer given so far land. */
const settled = () => new Promise((done) => setTimeout(done, 0));

/** A waitlist whose reads answer only when told, in the order they were asked. */
function heldWaitlist() {
  const asked: {
    before: string | undefined;
    limit: number | undefined;
    answer: (page: WaitlistPage) => void;
  }[] = [];
  const api = {
    listWaitlist: (query?: { before?: string; limit?: number }) =>
      new Promise<WaitlistPage>((answer) => {
        asked.push({ before: query?.before, limit: query?.limit, answer });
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
    expect(store.waitlistTotal).toBe(1);
  });

  it('counts no entry erased while a next page was read, though it was listed on another', async () => {
    const { store, asked } = heldWaitlist();
    const first = store.load();
    asked[0]?.answer({ entries: [entry('a'), entry('b')], total: 4, nextBefore: 'b' });
    await first;
    const next = store.loadMoreWaitlist();
    await store.eraseWaitlistEntry('a', 'asked to be forgotten');
    expect(store.waitlistTotal).toBe(3);
    asked[1]?.answer({ entries: [entry('c'), entry('d')], total: 4, nextBefore: null });
    await next;
    expect(store.waitlistEntries.map((each) => each.id)).toEqual(['b', 'c', 'd']);
    expect(store.waitlistTotal).toBe(3);
  });

  it('takes the total of a read begun after an erasure as it is', async () => {
    const { store, asked } = heldWaitlist();
    const first = store.load();
    asked[0]?.answer({ entries: [entry('a'), entry('b')], total: 2, nextBefore: null });
    await first;
    await store.eraseWaitlistEntry('a', 'asked to be forgotten');
    const fresh = store.load();
    asked.at(-1)?.answer({ entries: [entry('b'), entry('e')], total: 2, nextBefore: null });
    await fresh;
    expect(store.waitlistTotal).toBe(2);
  });

  it('shows the total the server counted after an erasure, whenever a read out across it counted', async () => {
    const { store, asked } = heldWaitlist();
    const first = store.load();
    asked[0]?.answer({ entries: [entry('a'), entry('b')], total: 100, nextBefore: 'b' });
    await first;
    const reading = store.load();
    await store.eraseWaitlistEntry('a', 'asked to be forgotten');
    // The read's count ran after the erasure had committed: it counts the entry no more.
    asked[1]?.answer({ entries: [entry('b'), entry('c')], total: 99, nextBefore: 'c' });
    await reading;
    const again = asked.find((each, index) => index > 1 && each.limit === 1);
    again?.answer({ entries: [entry('b')], total: 99, nextBefore: 'b' });
    await settled();
    expect(store.waitlistTotal).toBe(99);
  });
});
