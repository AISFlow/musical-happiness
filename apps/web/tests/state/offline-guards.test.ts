/** What lets go of the copies, and of the browser's database, when it has to (`Offline`, `openVault`). */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { openVault, OPENED_WITHIN_MS } from '$lib/offline/vault.ts';
import { Offline, type ChangeWaiting, type OfflineVault } from '$lib/state/offline.svelte.ts';
import { PageStore } from '$lib/state/page.svelte.ts';
import { WikiStore } from '$lib/state/wiki.svelte.ts';
// The room's module, asked for while a test waits, would be loaded in the test's own time.
import '$lib/state/memory/rooms.ts';
import { BackendError } from '$lib/state/problems.ts';
import type { WorkspaceInfo } from '$lib/state/workspace-types.ts';

import { deckOf, flashcard } from './offline-fixtures.ts';
import { settle, setup } from './support.ts';

/** How the browser's database is opened, and let go of. */
const db = vi.hoisted(() => ({ open: vi.fn(), close: vi.fn() }));
vi.mock('idb', () => ({ openDB: db.open }));

const team: WorkspaceInfo = { id: 'team', title: 'Team', orgId: 'o', kind: 'shared' };
const change = { kind: 'fsrs_review', workspaceId: 'team', cardId: 'c' } as ChangeWaiting;
/** What was done to the storage, in order. */
let log: string[];
/** Answers the deletion asked for last. */
let deleted: (() => void) | undefined;

beforeEach(() => {
  [log, deleted] = [[], undefined];
  db.close.mockReset();
  db.open.mockReset().mockResolvedValue({ close: db.close });
  vi.stubGlobal('indexedDB', {
    deleteDatabase() {
      log.push('delete');
      const request: { onsuccess?: () => void; onblocked?: () => void } = {};
      queueMicrotask(() => request.onblocked?.());
      deleted = () => request.onsuccess?.();
      return request;
    },
  });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** The copies of a page over a storage that notes what is done to it. */
function kept(prune: () => ChangeWaiting[] | undefined = () => []) {
  const open = vi.fn((ownerId: string, _closed: () => void) => {
    log.push(`open ${ownerId}`);
    const close = () => log.push(`close ${ownerId}`);
    return Promise.resolve({ prune, waiting: () => [change], close } as unknown as OfflineVault);
  });
  return { offline: new Offline(open), open };
}

describe('the database', () => {
  it('is let go of once another tab deletes it, and so is what the page has of it', async () => {
    const closed = vi.fn();
    await openVault('ada', closed, vi.fn());
    (db.open.mock.lastCall?.[2] as { blocking: () => void }).blocking();
    expect([db.close.mock.calls.length, closed.mock.calls.length]).toEqual([1, 1]);
    const { offline, open } = kept();
    await offline.session('ada', [team]);
    offline.copies.set('p', 1);
    open.mock.lastCall?.[1]();
    expect([offline.copies.size, offline.waiting]).toEqual([0, []]);
  });

  it('is done without where it does not open in time, and let go of if it opens after', async () => {
    vi.useFakeTimers();
    let open: ((database: unknown) => void) | undefined;
    db.open.mockReturnValue(new Promise((resolve) => (open = resolve)));
    const opening = openVault('ada', vi.fn(), vi.fn());
    await vi.advanceTimersByTimeAsync(OPENED_WITHIN_MS);
    const [vault, deck] = [await opening, deckOf([flashcard('c')])];
    const place = { kind: 'fsrsDecks', workspaceId: 'team', ids: [] } as const;
    await vault.keep(place, deck);
    expect((await vault.copy(place))?.value).toEqual(deck);
    open?.({ close: db.close });
    await vi.advanceTimersByTimeAsync(0);
    expect(db.close).toHaveBeenCalledOnce();
  });

  it('is closed, then deleted, and only then opened for another; a tab that holds it holds nobody up', async () => {
    vi.useFakeTimers();
    const { offline } = kept();
    await offline.session('ada', [team]);
    const bob = offline.session('bob', [team]);
    await vi.advanceTimersByTimeAsync(1900);
    expect(log).toEqual(['open ada', 'close ada', 'delete']);
    deleted?.();
    await bob;
    expect(log.at(-1)).toBe('open bob');
    // Signed out while the wipe for the next is still on: nothing is opened for them.
    const both = Promise.all([offline.session('eve', [team]), offline.wipe()]);
    await vi.advanceTimersByTimeAsync(2000);
    await both;
    expect(log).not.toContain('open eve');
  });
});

describe('what the reader has no more', () => {
  it.each([
    ['goes, and its changes are told', () => [change], []],
    ['takes all with it where the storage does not let go of it', () => undefined, ['delete']],
  ])('%s', async (_, prune, wiped) => {
    const { offline } = kept(prune);
    void offline.session('ada', [team]);
    await settle();
    expect(offline.refused).toEqual([change]);
    expect(log.filter((line) => line === 'delete')).toEqual(wiped);
  });

  it('is told by the session: containers, workspaces, a list read again, and its end', async () => {
    const { backend, workspace } = setup();
    const offline = new Offline(vi.fn());
    const forget = vi.spyOn(offline, 'forgetContainers').mockReturnValue();
    const leave = vi.spyOn(offline, 'leave').mockReturnValue();
    const session = vi.spyOn(offline, 'session').mockResolvedValue();
    const wipe = vi.spyOn(offline, 'wipe').mockResolvedValue();
    Object.assign(backend, { offline });
    await workspace.load();
    const [id, board] = [workspace.info?.id ?? '', workspace.containers[0]?.id ?? ''];
    expect(session).toHaveBeenLastCalledWith(workspace.me?.id, workspace.workspaces);
    const gone = (one: string, of: string) => forget.mock.lastCall?.[0](one, of);
    expect([gone(board, id), gone('x', id), gone('x', 'other')]).toEqual([false, true, false]);
    workspace.evictContainer(board);
    expect([gone(board, id), gone('x', id)]).toEqual([true, false]);
    await workspace.enter('gone');
    expect(leave).toHaveBeenLastCalledWith(['gone']);
    const listed = [team, { ...team, id: 'locked', ssoRequired: true }];
    vi.spyOn(backend, 'workspaces').mockResolvedValue(listed);
    await workspace.reloadWorkspaces();
    expect(session).toHaveBeenLastCalledWith(workspace.me?.id, listed);
    workspace.ends(new BackendError(401, { reason: 'sso_required', orgId: 'o' }));
    expect(leave).toHaveBeenLastCalledWith(['team', 'locked']);
    expect(wipe).not.toHaveBeenCalled();
    workspace.ends(new BackendError(401));
    expect(wipe).toHaveBeenCalledOnce();
  });
});

it('a page shown from its copy is one no more once its room is joined, or nothing newer is told', async () => {
  const { backend, workspace } = setup();
  const offline = new Offline(() => Promise.reject(new Error('no storage')));
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
  Object.assign(backend, { offline });
  await workspace.load();
  const place = [workspace.info?.id ?? '', { title: 'Book', visibility: 'private' }] as const;
  const wiki = await backend.wiki.createWiki(...place);
  const { body: _, ...node } = await backend.wiki.createPage(wiki.id, { title: 'Top' });
  const { id } = node;
  const page = new PageStore(new WikiStore(workspace, wiki.id), id);
  await page.load();
  const read = vi.spyOn(backend.wiki, 'page');
  await page.refresh();
  expect(read).toHaveBeenLastCalledWith(wiki.id, id, true);
  for (const live of [page.pageChanged.bind(page, node), page.openBody.bind(page)]) {
    offline.copies.set(id, 1);
    live();
    await expect.poll(() => offline.copies.size).toBe(0);
  }
  page.close();
});
