/** What the screens say and do of the copies and changes kept on the browser (`Backend.offline`). */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ReaderProgress from '$lib/features/reader/ReaderProgress.svelte';
import { ReaderStore } from '$lib/features/reader/reader-store.svelte.ts';
import ReaderScreen from '$lib/features/reader/ReaderScreen.svelte';
import FsrsDeckPanel from '$lib/features/fsrs/FsrsDeckPanel.svelte';
import { Offline, type ChangeWaiting } from '$lib/state/offline.svelte.ts';
import { BackendError } from '$lib/state/problems.ts';
import type { ReaderApi } from '$lib/state/reader-types.ts';
import { TripNoteStore } from '$lib/state/trip-note.svelte.ts';
import { TripStore } from '$lib/state/trip.svelte.ts';
import { WikiStore } from '$lib/state/wiki.svelte.ts';

import OfflineStatus from '../../src/app/OfflineStatus.svelte';
import type { Router } from '../../src/app/router.svelte.ts';
import { setup } from '../state/support.ts';

import { item } from './reader/reader-fixtures.ts';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const review = (workspaceId: string, cardId: string) =>
  ({ kind: 'fsrs_review', workspaceId, cardId, rating: 3 }) as ChangeWaiting;

/** A workspace whose backend keeps copies, though nothing is stored. */
function kept() {
  const { backend, workspace } = setup();
  const offline = new Offline(vi.fn(() => new Promise<never>(() => undefined)));
  Object.assign(backend, { offline });
  return { backend, workspace, offline, send: vi.spyOn(offline, 'send') };
}

describe('the status of the shell', () => {
  const at = (route: object) => ({ route }) as unknown as Router;

  it('says of the pages in sight alone that they are copies, and from when', async () => {
    const { workspace, offline } = kept();
    const router = at({ kind: 'wiki', workspaceId: 'w', wikiId: 'k', pageId: 'p' });
    const wiki = new WikiStore(workspace, 'k');
    workspace.activateContainer(wiki);
    const on = (day: number) => new Date(new Date().getFullYear(), 2, day, 15, 30).getTime();
    const says = () => screen.queryByTestId('offline-cached-notice')?.textContent.trim();
    const { rerender } = render(OfflineStatus, { workspace, router });
    for (const [copies, inSight, day] of [
      [{}, undefined, undefined],
      [{ p: on(4) }, undefined, '04'],
      // As tabs, the page not shown says nothing, whether it is the only copy or the older one.
      [{ p: on(4) }, ['beside'], undefined],
      [{ p: on(4), beside: on(6) }, ['beside'], '06'],
      [{ p: on(4), beside: on(6) }, ['p'], '04'],
      // Side by side, the older of the two.
      [{ beside: on(6) }, ['p', 'beside'], '06'],
      [{ p: on(4), beside: on(6) }, ['p', 'beside'], '04'],
    ] as const) {
      offline.copies.clear();
      for (const [id, saved] of Object.entries(copies)) offline.copies.set(id, saved);
      wiki.pagesInSight = inSight;
      const notice = day && `Offline copy (saved at 3:30 PM, March ${day})`;
      await expect.poll(says, { message: JSON.stringify([copies, inSight]) }).toBe(notice);
    }
    await rerender({ router: at({ kind: 'trip', workspaceId: 'w', tripId: 't' }) });
    expect(says()).toBeUndefined();
  });

  it('says of the note open in a trip that it is a copy, though the trip is not', async () => {
    const { backend, workspace, offline } = kept();
    const trip = new TripStore(backend, 'w', 't');
    const note = new TripNoteStore(trip, workspace, 'n');
    workspace.activateContainer(trip);
    offline.copies.set('n', 1);
    render(OfflineStatus, { workspace, router: at({ kind: 'trip', tripId: 't' }) });
    expect(screen.queryByTestId('offline-cached-notice')).toBeNull();
    void note.load();
    await screen.findByTestId('offline-cached-notice');
    note.close();
    await expect.poll(() => screen.queryByTestId('offline-cached-notice')).toBeNull();
  });

  it('says how many changes were given up, until that is read', async () => {
    const { workspace, offline } = kept();
    render(OfflineStatus, { workspace, router: at({ kind: 'home' }) });
    offline.refused = [review('w', 'a'), review('w', 'b')];
    expect(await screen.findByTestId('offline-refused')).toHaveTextContent(/^2 changes/);
    await fireEvent.click(screen.getByRole('button'));
    expect(screen.queryByTestId('offline-refused')).toBeNull();
  });

  it('has what waits sent once the workspaces are there, back online, and at the window', async () => {
    const { workspace, send } = kept();
    render(OfflineStatus, { workspace, router: at({ kind: 'home' }) });
    expect(send).not.toHaveBeenCalled();
    await workspace.load();
    await expect.poll(() => send).toHaveBeenCalledTimes(1);
    await fireEvent(window, new Event('online'));
    await fireEvent(window, new Event('focus'));
    expect(send.mock.calls.map(([, back]) => back)).toEqual([false, true, false]);
  });
});

describe('the flashcards', () => {
  it('count the reviews of the workspace that wait, and are read again once they are sent', async () => {
    const { backend, workspace, offline } = kept();
    const workspaceId = (await backend.workspaces())[0]?.id ?? '';
    const list = vi.spyOn(await backend.fsrs(), 'listCards');
    const onChanged = vi.fn();
    render(FsrsDeckPanel, { workspace, workspaceId, onJumpSource: vi.fn(), onChanged });
    await expect.poll(() => list).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('fsrs-offline-waiting')).toBeNull();
    offline.waiting = [review(workspaceId, 'a'), review(workspaceId, 'b'), review('other', 'c')];
    expect(await screen.findByTestId('fsrs-offline-waiting')).toHaveTextContent(/^2 reviews/);
    [offline.waiting, offline.synced] = [[], 1];
    await expect.poll(() => list).toHaveBeenCalledTimes(2);
    expect(screen.queryByTestId('fsrs-offline-waiting')).toBeNull();
    expect(onChanged).toHaveBeenCalledOnce();
  });
});

describe('the reader', () => {
  it('reads the list and the open article again once the connection is back, and leaves it unread', async () => {
    const detail = { item: item('a'), contentMarkdown: 'Text.', highlights: [] };
    const list = { items: [detail.item], nextCursor: null };
    const api = {
      feeds: () => Promise.resolve({ feeds: [], counts: {} }),
      items: vi.fn(() => Promise.resolve(list)),
      item: vi.fn(() => Promise.resolve(detail)),
      patchItem: vi.fn(() => Promise.resolve(detail.item)),
    };
    const reader = () => Promise.resolve(api as unknown as ReaderApi);
    const props = { reader, workspaceId: 'ws', itemId: 'a', hrefOf: () => '/', onOpen: vi.fn() };
    const { rerender } = render(ReaderScreen, { ...props, synced: 0 });
    await screen.findByTestId('reader-article');
    const before = api.items.mock.calls.length;
    // Marked unread meanwhile, and the server told of it as the connection came back.
    api.item.mockResolvedValue({ ...detail, item: item('a', { isRead: false }) });
    await rerender({ ...props, synced: 1 });
    await expect.poll(() => api.item).toHaveBeenCalledTimes(2);
    expect(api.items.mock.calls.length).toBe(before + 1);
    expect(api.patchItem).not.toHaveBeenCalled();
  });

  const storeOf = (api: object) => new ReaderStore('ws', () => Promise.resolve(api as ReaderApi));

  it.each([
    [503, 'a'],
    [404, undefined],
  ] as const)('read again and answered %i, has open: %s', async (status, open) => {
    const read = vi.fn().mockRejectedValue(new BackendError(status));
    const store = storeOf({ item: read.mockResolvedValueOnce({ item: item('a') }) });
    await store.show('a');
    await store.show('a', true);
    expect(read).toHaveBeenLastCalledWith('ws', 'a', expect.anything(), true);
    expect(store.open?.item.id).toBe(open);
  });

  it('says nothing of the counts it cannot read after a change that was taken', async () => {
    const feeds = vi.fn(() => Promise.reject(new BackendError(0)));
    const store = storeOf({ feeds, patchItem: () => Promise.resolve(item('a')) });
    expect(await store.change(item('a'), { isRead: true })).toBeDefined();
    await expect.poll(() => feeds).toHaveBeenCalledOnce();
    await Promise.resolve();
    expect(store.notice).toBe('');
  });

  it('opens an article where it was left, and tells where it is left', async () => {
    vi.useFakeTimers();
    // The pane shows 400 of a text that ends at 1400, wherever it is scrolled to.
    document.body.innerHTML =
      '<div class=reader-pane><div class=reader-article><p></p></div></div>';
    const [pane, target, body] = document.body.querySelectorAll<HTMLElement>('div, p');
    if (!pane || !target || !body) throw new Error('no article');
    Object.defineProperty(pane, 'clientHeight', { value: 400 });
    const bounds = () => ({ bottom: 1400 - pane.scrollTop }) as DOMRect;
    vi.spyOn(body, 'getBoundingClientRect').mockImplementation(bounds);
    const onRead = vi.fn();
    const props = { body, resume: () => Promise.resolve(0.5), onRead };
    const { unmount } = render(ReaderProgress, { target, props });
    await vi.advanceTimersByTimeAsync(0);
    expect(pane.scrollTop).toBe(500);
    for (const place of [600, 700, 800]) {
      pane.scrollTop = place;
      pane.dispatchEvent(new Event('scroll'));
    }
    await vi.advanceTimersByTimeAsync(1000);
    expect(onRead.mock.calls).toEqual([[0.8]]);
    pane.scrollTop = 900;
    pane.dispatchEvent(new Event('scroll'));
    unmount();
    expect(onRead).toHaveBeenLastCalledWith(0.9);
    pane.remove();
  });
});
