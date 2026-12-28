/**
 * How many highlights an article has, by which the list is narrowed: whatever order the
 * server answers in, and whichever article is open by then, a change made here is counted.
 */
import { describe, expect, it, vi } from 'vitest';

import { ReaderStore } from '$lib/features/reader/reader-store.svelte.ts';
import type { ReaderApi, ReaderHighlight, ReaderItem } from '$lib/state/reader-types.ts';

import { highlight } from './article-fixtures.ts';
import { item } from './reader-fixtures.ts';

const PASSAGE = { start: 0, end: 4, text: 'Body' };

/** A server of the articles `a`, with one highlight, and `b`; a kind held is answered by `letGo`. */
async function openStore() {
  const [old, made] = [highlight('old', 'Body', 0), highlight('made', 'Body', 0)];
  const kept = new Map<string, ReaderHighlight[]>([
    ['a', [old]],
    ['b', []],
  ]);
  const rowOf = (id: string, change: Partial<ReaderItem> = {}) =>
    item(id, { highlightCount: kept.get(id)?.length ?? 0, ...change });
  const held = new Map<string, (() => void)[]>();
  /** Answers with what is so as it is asked, once `kind` is held no longer. */
  const answer = <T>(kind: string, value: T): Promise<T> => {
    const waiting = held.get(kind);
    if (!waiting) return Promise.resolve(value);
    return new Promise((resolve) => {
      waiting.push(() => {
        resolve(value);
      });
    });
  };
  const change = (next: ReaderHighlight[]) => kept.set('a', next);
  const api = {
    feeds: () => Promise.reject(new Error('none')),
    items: () => answer('list', { items: [rowOf('a'), rowOf('b')], nextCursor: null }),
    item: (_ws: string, id: string) =>
      answer('item', {
        item: rowOf(id),
        contentMarkdown: 'Body',
        highlights: kept.get(id) ?? [],
      }),
    patchItem: (_ws: string, id: string, of: Partial<ReaderItem>) => answer('patch', rowOf(id, of)),
    highlight: () => {
      change([old, made]);
      return answer('highlight', made);
    },
    deleteHighlight: () => {
      change([]);
      return answer('delete', undefined);
    },
  } as unknown as ReaderApi;
  const store = new ReaderStore('ws', () => Promise.resolve(api));
  await store.list();
  await store.show('a');
  return {
    store,
    old,
    hold: (kind: string) => held.set(kind, []),
    letGo: async (kind: string) => {
      const waiting = await vi.waitFor(() => {
        const some = held.get(kind) ?? [];
        expect(some, `${kind} was asked for`).not.toHaveLength(0);
        return some;
      });
      held.delete(kind);
      for (const go of waiting) go();
      await new Promise((resolve) => setTimeout(resolve, 0));
    },
    /** Waits until `kind` is asked for. */
    asked: (kind: string) =>
      vi.waitFor(() => {
        expect(held.get(kind)).not.toHaveLength(0);
      }),
    counts: () => store.items.map(({ highlightCount }) => highlightCount),
  };
}

describe('how many highlights an article has', () => {
  it('follows one made and one taken away', async () => {
    const { store, old, counts } = await openStore();
    expect(counts()).toEqual([1, 0]);
    await store.highlighting.add(PASSAGE, '', 'yellow');
    expect(counts()).toEqual([2, 0]);
    expect(store.open?.item.highlightCount).toBe(2);
    await store.highlighting.remove(old);
    expect(counts()).toEqual([1, 0]);
    expect(store.open?.highlights.map(({ id }) => id)).toEqual(['made']);
  });

  it.each([
    ['made', 'highlight', 2],
    ['taken away', 'delete', 0],
  ])('counts one %s though another article is open by then', async (_name, kind, count) => {
    const { store, old, hold, letGo, asked, counts } = await openStore();
    hold(kind);
    const done =
      kind === 'delete'
        ? store.highlighting.remove(old)
        : store.highlighting.add(PASSAGE, '', 'yellow');
    await asked(kind);
    await store.show('b');
    await letGo(kind);
    await done;
    expect(counts()).toEqual([count, 0]);
    expect(store.open?.item).toMatchObject({ id: 'b', highlightCount: 0 });
    expect(store.open?.highlights).toEqual([]);
  });

  it.each([
    ['the mark was asked for first and answered last', ['highlight', 'patch']],
    ['the mark was asked for first and answered first', ['patch', 'highlight']],
  ])('stands where %s', async (_name, order) => {
    const { store, hold, letGo, asked, counts } = await openStore();
    hold('patch');
    hold('highlight');
    const marked = store.change(item('a', { highlightCount: 1 }), { isRead: true });
    await asked('patch');
    const made = store.highlighting.add(PASSAGE, '', 'yellow');
    await asked('highlight');
    for (const kind of order) await letGo(kind);
    await Promise.all([marked, made]);
    expect(counts()).toEqual([2, 0]);
    expect(store.open?.item).toMatchObject({ isRead: true, highlightCount: 2 });
  });

  it('is not what a list asked for before says, nor is the article itself', async () => {
    const { store, hold, letGo, asked, counts } = await openStore();
    hold('list');
    hold('item');
    const listed = store.list();
    const read = store.show('a', true);
    await asked('list');
    await asked('item');
    await store.highlighting.add(PASSAGE, '', 'yellow');
    await letGo('list');
    await letGo('item');
    await Promise.all([listed, read]);
    expect(counts()).toEqual([2, 0]);
    expect(store.open?.item.highlightCount).toBe(2);
    expect(store.open?.highlights.map(({ id }) => id)).toEqual(['old', 'made']);
  });

  it('is what a list asked for after it says, not a mark answered in between', async () => {
    const { store, hold, letGo, asked, counts } = await openStore();
    hold('patch');
    hold('list');
    const marked = store.change(item('a', { highlightCount: 1 }), { isRead: true });
    await asked('patch');
    await store.highlighting.add(PASSAGE, '', 'yellow');
    const listed = store.list();
    await asked('list');
    await letGo('patch');
    await letGo('list');
    await Promise.all([marked, listed]);
    expect(counts()).toEqual([2, 0]);
  });
});
