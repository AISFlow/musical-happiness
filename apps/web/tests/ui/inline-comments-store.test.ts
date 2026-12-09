/**
 * The list of a block's threads stays the block's as others write (`inlineThreadsChanged`)
 * and as this reader writes while it is still being read.
 */
import { describe, expect, it } from 'vitest';

import { InlineCommentsStore } from '$lib/features/card/inline-review/store.svelte.ts';
import type { Change } from '$lib/state/changes.ts';
import type { InlineCommentsApi, InlineCommentThread } from '$lib/state/inline-comments-types.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';

const BLOCK = '01930000-0000-7000-8000-00000000b099';

/**
 * A list whose first answer, of what was held when it was asked, comes only when
 * `answer` is called; later ones come at once.
 */
function slowFirstList(api: InlineCommentsApi): { api: InlineCommentsApi; answer: () => void } {
  let release: (() => void) | undefined;
  let asked = 0;
  const list: InlineCommentsApi['list'] = (workspaceId, blockId, status) => {
    const held = api.list(workspaceId, blockId, status);
    asked += 1;
    if (asked > 1) return held;
    return new Promise<InlineCommentThread[]>((resolve, reject) => {
      release = () => {
        held.then(resolve, reject);
      };
    });
  };
  // The memory API keeps its state in private fields: every other call goes to it.
  const wrapped = new Proxy(api, {
    get: (target, name) => {
      if (name === 'list') return list;
      const value: unknown = Reflect.get(target, name, target);
      return typeof value === 'function' ? value.bind(target) : value;
    },
  });
  return { api: wrapped, answer: () => release?.() };
}

async function world() {
  const { world: seeded, readerId } = seedWorld([]);
  const backend = new MemoryBackend(seeded, readerId);
  const [workspace] = await backend.workspaces();
  if (!workspace) throw new Error('a seeded workspace');
  const api = await backend.inlineComments?.();
  if (!api) throw new Error('inline comments in memory');
  return { backend, workspaceId: workspace.id, api };
}

describe('InlineCommentsStore', () => {
  it('keeps what it wrote while its first load was out, and stops loading', async () => {
    const { workspaceId, api } = await world();
    const earlier = await api.createThread(workspaceId, BLOCK, { anchorQuote: 'a', body: 'one' });
    const { api: slow, answer } = slowFirstList(api);
    const store = new InlineCommentsStore(workspaceId, BLOCK, () => Promise.resolve(slow));
    const loading = store.load();
    await Promise.resolve();
    const written = await store.createThread({ anchorQuote: 'b', body: 'two' });
    answer();
    await loading;
    await expect.poll(() => store.loading).toBe(false);
    await expect
      .poll(() => store.threads.map((thread) => thread.id).sort())
      .toEqual([earlier.id, written?.id].sort());
  });

  it('tells the readers of the block when its threads change elsewhere', async () => {
    const { backend, workspaceId, api } = await world();
    const { board } = await backend.createBoard(
      workspaceId,
      { title: 'Reviewed' },
      firstKanban([], 'Board'),
    );
    const card = await backend.createCard(board.id, { title: 'Spec' });
    const told: Change[] = [];
    const stop = backend.watchContainer(board.id, (change) => told.push(change));
    const store = new InlineCommentsStore(workspaceId, card.id, () => Promise.resolve(api));
    await store.load();
    expect(store.threads).toEqual([]);
    await api.createThread(workspaceId, card.id, { anchorQuote: 'q', body: 'from elsewhere' });
    expect(told).toContainEqual({ kind: 'inlineThreads', containerId: board.id, blockId: card.id });
    await store.load();
    expect(store.threads.map((thread) => thread.messages[0]?.body)).toEqual(['from elsewhere']);
    stop();
  });
});
