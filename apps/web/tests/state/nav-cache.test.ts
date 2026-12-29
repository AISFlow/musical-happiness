/**
 * Navigation caches (nav-speed t2):
 * - Bounded LRU workspace sidebar cache with stale-while-revalidate & WS dedup
 * - Wiki fast first-page open without waiting for the full page list + fallback
 * - Bounded LRU `BoardStore` cache (cap 2) with zero leaked listeners/rooms/timers
 * Their security, isolation & invalidation is in `nav-cache-isolation.test.ts`.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { BackendError, type WorkspaceInfo, type BodyDoc } from '$lib/state/backend.ts';
import { whileHere } from '$lib/state/here.ts';
import { WikiStore } from '$lib/state/wiki.svelte.ts';

import { held, holdNext } from '../support/held.ts';
import { boardOpened, settle, setup, SMALL, text } from './support.ts';
import {
  closers,
  track,
  TWO,
  multiWorkspaceSetup,
  twoBoards,
  entersAfresh,
} from './nav-cache.support.ts';

afterEach(() => {
  while (closers.length > 0) closers.pop()?.();
});

describe('workspace sidebar cache (stale-while-revalidate + LRU)', () => {
  it('shows cached sidebar immediately on return and merges fresh data in the background', async () => {
    const { workspace, backend, first, boardsSpy } = multiWorkspaceSetup([TWO]);
    await workspace.load();
    const initialIds = workspace.containers.map((one) => one.id);
    expect(initialIds.length).toBeGreaterThan(0);

    await workspace.enter(TWO.id);
    expect(workspace.info?.id).toBe(TWO.id);
    expect(workspace.containers).toEqual([]);

    // Make a new board in `first` while the reader is in `TWO`.
    const added = await backend.createBoard(
      first.id,
      { title: 'Added While Away', cardProperties: [] },
      { title: 'Board', fields: { viewType: 'board' } as never },
    );

    // Hold the background revalidation so we can inspect synchronous frame-0 state.
    const gate = held<Awaited<ReturnType<typeof backend.boards>>>();
    const realBoards = backend.boards.bind(backend);
    boardsSpy.mockImplementationOnce((id) => (id === first.id ? gate.promise : realBoards(id)));

    const entering = workspace.enter(first.id);
    // Synchronously ready with cached data (zero loading state!).
    expect(workspace.entered).toBe('ready');
    expect(workspace.info?.id).toBe(first.id);
    expect(workspace.containers.map((one) => one.id)).toEqual(initialIds);

    // Complete background revalidation: fresh board merges in.
    const fresh = await backend.boards(first.id);
    expect(fresh.map((one) => one.id)).toContain(added.board.id);
    gate.answer(fresh);
    await entering;
    expect(workspace.containers.map((one) => one.id)).toContain(added.board.id);
  });

  it('evicts the least-recently-used workspace snapshot when the cap is exceeded', async () => {
    const THREE: WorkspaceInfo = { id: 'ws-3', title: 'Three' };
    const made = multiWorkspaceSetup([TWO, THREE], { workspaces: 2 });
    const { workspace, first, boardsSpy } = made;
    await workspace.load(); // caches first
    await workspace.enter(TWO.id); // caches TWO -> [first, TWO]
    await workspace.enter(THREE.id); // caches THREE -> evicts first -> [TWO, THREE]

    // Returning to TWO is a cache hit (synchronously ready).
    const hitGate = holdNext(boardsSpy);
    const enterWs2 = workspace.enter(TWO.id);
    expect(workspace.entered).toBe('ready');
    hitGate.answer([]);
    await enterWs2;

    // Returning to evicted `first` is a cache miss (starts in 'loading').
    await entersAfresh(made, first.id);
    expect(workspace.entered).toBe('ready');
  });

  it('keeps stale cached sidebar on transient 500 during background revalidation', async () => {
    const { workspace, first, boardsSpy } = multiWorkspaceSetup([TWO]);
    await workspace.load();
    const expectedCount = workspace.containers.length;
    await workspace.enter(TWO.id);

    boardsSpy.mockRejectedValueOnce(new BackendError(500));
    await workspace.enter(first.id);
    expect(workspace.entered).toBe('ready');
    expect(workspace.containers).toHaveLength(expectedCount);
  });

  it('coalesces resync while enter is in flight and runs one follow-up refresh after enter finishes', async () => {
    const { workspace, backend, world, first, boardsSpy } = multiWorkspaceSetup([]);
    await workspace.load();
    boardsSpy.mockClear();

    const gate = holdNext(boardsSpy);
    const reentering = workspace.enter(first.id, true);
    world.tellUsers([backend.userId], { kind: 'resync' });
    world.tellUsers([backend.userId], { kind: 'resync' });
    await settle();
    expect(boardsSpy).toHaveBeenCalledTimes(1);

    const followUp = holdNext(boardsSpy);
    gate.answer([]);
    await reentering;
    await vi.waitFor(() => {
      expect(boardsSpy).toHaveBeenCalledTimes(2);
    });
    followUp.answer([]);
    await settle();
  });

  it('preserves user updates received in-flight during cached workspace revalidation', async () => {
    const { workspace, backend, world, first, usersSpy } = multiWorkspaceSetup([TWO]);
    await workspace.load();
    const initialUser = workspace.users[0];
    if (!initialUser) throw new Error('expected workspace user');
    await workspace.enter(TWO.id);

    const staleUsers = [{ ...initialUser, username: 'stale-copy' }];
    const updatedUser = { ...initialUser, username: 'live-updated' };
    const usersGate = holdNext(usersSpy);
    vi.spyOn(backend, 'usersById').mockResolvedValueOnce([updatedUser]);

    const entering = workspace.enter(first.id);
    expect(workspace.entered).toBe('ready');
    // Live user update arrives while cached revalidation is still in flight.
    world.tellUsers([backend.userId], { kind: 'user', userId: initialUser.id });
    await vi.waitFor(() => {
      expect(workspace.user(initialUser.id)?.username).toBe('live-updated');
    });

    usersGate.answer(staleUsers);
    await entering;
    expect(workspace.user(initialUser.id)?.username).toBe('live-updated');
    expect(workspace.workspaceUsers.find((u) => u.id === initialUser.id)?.username).toBe(
      'live-updated',
    );
  });
});

describe('wiki fast first-page open and fallback', () => {
  async function setupWiki() {
    const made = setup();
    await made.workspace.load();
    const wiki = await made.backend.wiki.createWiki(made.world.workspace.id, {
      title: 'Docs',
      visibility: 'private',
    });
    const p1 = await made.backend.wiki.createPage(wiki.id, { title: 'First Page' });
    await made.backend.wiki.patchPage(wiki.id, p1.id, {
      body: text('First body'),
      readAt: p1.updatedAt,
    });
    const p2 = await made.backend.wiki.createPage(wiki.id, { title: 'Second Page' });
    await made.backend.wiki.patchPage(wiki.id, p2.id, {
      body: text('Second body'),
      readAt: p2.updatedAt,
    });
    return { ...made, wiki, p1, p2 };
  }

  it('requests and displays the remembered last page before the full page list finishes', async () => {
    const { workspace, backend, wiki, p2 } = await setupWiki();

    // First visit opens p2 and remembers it.
    const firstVisit = track(new WikiStore(workspace, wiki.id));
    await firstVisit.load();
    firstVisit.showPage(p2.id);
    await settle();
    expect(workspace.rememberedWikiPage(wiki.id)).toBe(p2.id);
    firstVisit.close();

    // Second visit: hold the full page list while page(p2) responds immediately.
    const allPages = await backend.wiki.pages(wiki.id);
    const pagesGate = holdNext(vi.spyOn(backend.wiki, 'pages'));

    const secondVisit = track(new WikiStore(workspace, wiki.id));
    const remembered = workspace.rememberedWikiPage(wiki.id);
    const loading = secondVisit.load({ pageId: remembered, speculative: true });
    await vi.waitFor(() => {
      expect(secondVisit.status).toBe('ready');
      expect(secondVisit.openPage?.status).toBe('ready');
    });

    // Page content and metadata are ready BEFORE the full page list resolves!
    expect(secondVisit.pagesReady).toBe(false);
    expect(secondVisit.pages).toEqual([]);
    expect(secondVisit.openPage?.pageId).toBe(p2.id);
    expect(secondVisit.openPage?.meta?.title).toBe('Second Page');
    expect(secondVisit.openPage?.body).toEqual(text('Second body'));

    pagesGate.answer(allPages);
    await loading;
    expect(secondVisit.pagesReady).toBe(true);
    expect(secondVisit.pages).toHaveLength(2);
  });

  it('falls back cleanly when the remembered page was deleted (404) before the list arrives', async () => {
    const { workspace, backend, wiki, p1, p2 } = await setupWiki();
    workspace.rememberWikiPage(wiki.id, p2.id);
    await backend.wiki.deletePage(wiki.id, p2.id);

    const remaining = await backend.wiki.pages(wiki.id);
    const pagesGate = holdNext(vi.spyOn(backend.wiki, 'pages'));

    const store = track(new WikiStore(workspace, wiki.id));
    const loading = store.load({ pageId: p2.id, speculative: true });

    await vi.waitFor(() => {
      expect(store.speculativePageId).toBeUndefined();
      expect(store.openPage).toBeUndefined();
    });
    // Forgotten from cache and no NotFound flash while waiting for the list.
    expect(workspace.rememberedWikiPage(wiki.id)).toBeUndefined();

    pagesGate.answer(remaining);
    await loading;
    expect(store.pagesReady).toBe(true);
    expect(store.pages.map((page) => page.id)).toEqual([p1.id]);
  });

  it('cancels speculative page if the list resolves first without it', async () => {
    const { workspace, backend, wiki, p1, p2 } = await setupWiki();
    workspace.rememberWikiPage(wiki.id, p2.id);
    await backend.wiki.deletePage(wiki.id, p2.id);

    holdNext(vi.spyOn(backend.wiki, 'page'));

    const store = track(new WikiStore(workspace, wiki.id));
    await store.load({ pageId: p2.id, speculative: true });
    expect(store.pagesReady).toBe(true);
    expect(store.speculativePageId).toBeUndefined();
    expect(store.openPage).toBeUndefined();
    expect(workspace.rememberedWikiPage(wiki.id)).toBeUndefined();
    expect(store.pages.map((page) => page.id)).toEqual([p1.id]);
  });

  it('closes speculative page and evicts wiki cache when wiki access is refused (403)', async () => {
    const { workspace, backend, wiki, p1 } = await setupWiki();
    workspace.rememberWikiPage(wiki.id, p1.id);
    vi.spyOn(backend.wiki, 'pages').mockRejectedValueOnce(new BackendError(403));

    const store = track(new WikiStore(workspace, wiki.id));
    await store.load({ pageId: p1.id, speculative: true });
    expect(store.missing).toBe(true);
    expect(store.status).toBe('failed');
    expect(store.openPage).toBeUndefined();
    expect(workspace.rememberedWikiPage(wiki.id)).toBeUndefined();
  });
});

describe('recent BoardStore cache (cap 2, instant resume, zero leaks)', () => {
  it('resumes cached BoardStore immediately on board<->board and board<->wiki round-trips without leaking listeners or rooms', async () => {
    const made = setup([SMALL, { ...SMALL, key: 'small-2' }, { ...SMALL, key: 'small-3' }]);
    const { workspace, backend } = made;
    let activeWatchers = 0;
    const realWatch = backend.watchContainer.bind(backend);
    vi.spyOn(backend, 'watchContainer').mockImplementation((id, listener) => {
      activeWatchers += 1;
      const stop = realWatch(id, listener);
      return () => {
        activeWatchers -= 1;
        stop();
      };
    });

    const closedRooms: string[] = [];
    backend.openDoc = (_ws, _board, cardId): BodyDoc => ({
      state: {
        status: 'joining',
        doc: undefined,
        carets: undefined,
        composing: () => undefined,
        readsFirst: () => () => undefined,
        mode: 'write',
        reason: undefined,
        writable: false,
        pending: false,
        retrying: false,
      },
      close: () => {
        closedRooms.push(cardId);
      },
      retry: () => undefined,
      settle: () => Promise.resolve(),
    });

    await workspace.load();
    const [b1, b2] = twoBoards(workspace);

    const store1 = await boardOpened(workspace, b1.id);
    expect(activeWatchers).toBe(1);
    const card = store1.cards[0];
    if (!card) throw new Error('expected card');
    await store1.showCard(card.id);
    expect(store1.openCard).toBeDefined();

    // Switch b1 -> b2: b1 parks (unsubscribes WS, closes openCard + doc room).
    const store2 = await boardOpened(workspace, b2.id);
    expect(activeWatchers).toBe(1);
    expect(store1.openCard).toBeUndefined();
    expect(closedRooms).toEqual([card.id]);

    // Edit b1 while parked; parked store does NOT receive live updates while away.
    const renamed = await backend.patchCard(b1.id, card.id, { title: 'Updated While Parked' });
    await settle();
    expect(store1.card(card.id)?.title).not.toBe(renamed.title);

    // Return b2 -> b1: synchronously sets cached store1 (ready!), then refreshes in background.
    const cardsGate = held<Awaited<ReturnType<typeof backend.cards>>>();
    const realCards = backend.cards.bind(backend);
    vi.spyOn(backend, 'cards').mockImplementationOnce((id) =>
      id === b1.id ? cardsGate.promise : realCards(id),
    );
    const reopening = workspace.openBoard(b1.id);
    expect(workspace.board).toBe(store1);
    expect(store1.status).toBe('ready');
    expect(store1.revalidating).toBe(true);
    expect(activeWatchers).toBe(1);

    cardsGate.answer(await realCards(b1.id));
    expect(await reopening).toBe(store1);
    expect(store1.revalidating).toBe(false);
    expect(store1.card(card.id)?.title).toBe('Updated While Parked');

    // Board -> Wiki (`closeBoard`) -> Board: parks with 0 watchers, then resumes instantly.
    workspace.closeBoard();
    expect(workspace.board).toBeUndefined();
    expect(activeWatchers).toBe(0);

    const resumed = await boardOpened(workspace, b1.id);
    expect(resumed).toBe(store1);
    expect(activeWatchers).toBe(1);
    expect(store2.status).toBe('ready');

    workspace.close();
    expect(activeWatchers).toBe(0);
  });

  it('evicts and closes the oldest BoardStore when exceeding the cap of 2', async () => {
    const { workspace } = multiWorkspaceSetup([]);
    await workspace.load();
    const [b1, b2, b3] = workspace.containers;
    if (!b1 || !b2 || !b3) throw new Error('expected 3 boards');

    const store1 = await boardOpened(workspace, b1.id);
    const close1 = vi.spyOn(store1, 'close');
    const store2 = await boardOpened(workspace, b2.id);
    expect(close1).not.toHaveBeenCalled();

    // Opening b3 exceeds cap of 2 -> evicts and closes b1.
    await workspace.openBoard(b3.id);
    expect(close1).toHaveBeenCalledOnce();

    // b2 is still cached, b1 is a fresh store.
    expect(await workspace.openBoard(b2.id)).toBe(store2);
    expect(await workspace.openBoard(b1.id)).not.toBe(store1);
  });

  it('preserves whileHere isolation across cached board round-trips (b1 -> b2 -> b1)', async () => {
    const { workspace, backend } = multiWorkspaceSetup([]);
    await workspace.load();
    const [b1, b2] = twoBoards(workspace);

    const store1 = await boardOpened(workspace, b1.id);
    const gate = held<Awaited<ReturnType<typeof backend.createCard>>>();
    const realCreate = backend.createCard.bind(backend);
    vi.spyOn(backend, 'createCard').mockReturnValueOnce(gate.promise);
    const creating = whileHere(store1, () => store1.createCard({ title: 'Stale' }));

    await workspace.openBoard(b2.id);
    const returned = await boardOpened(workspace, b1.id);
    expect(returned).toBe(store1);
    expect(workspace.board).toBe(store1);

    // Release the card creation only AFTER returning to the same store1 instance.
    gate.answer(await realCreate(b1.id, { title: 'Stale' }));
    expect(await creating).toBeUndefined();
  });
});
