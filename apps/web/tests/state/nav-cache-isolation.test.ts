/**
 * Navigation caches: strict security, isolation & invalidation on 401/403/404,
 * role change, member removal, org leaving, SSO/password lock, logout and
 * account switch. What the caches show and keep is in `nav-cache.test.ts`.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { BackendError, type ChangeListener } from '$lib/state/backend.ts';
import { BoardCache } from '$lib/state/board-cache.ts';
import { WikiCache } from '$lib/state/wiki-cache.ts';
import { WikiStore } from '$lib/state/wiki.svelte.ts';
import { WorkspaceCache } from '$lib/state/workspace-cache.ts';
import { leaveOrganization } from '$lib/state/workspace-entry.ts';
import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';

import { held, holdNext } from '../support/held.ts';
import { boardOpened, settle, setup } from './support.ts';
import {
  closers,
  track,
  TWO,
  inOrg,
  ORG_A,
  ORG_B,
  organizations,
  multiWorkspaceSetup,
  twoBoards,
  entersAfresh,
  signsInAs,
  changeListed,
} from './nav-cache.support.ts';

afterEach(() => {
  while (closers.length > 0) closers.pop()?.();
});

describe('strict security, isolation and cache invalidation', () => {
  it('clears all caches immediately on 401 before load() and keeps User B isolated', async () => {
    const made = multiWorkspaceSetup([TWO]);
    const { workspace, first, boardsSpy } = made;
    await workspace.load();
    const b1 = workspace.containers[0];
    if (!b1) throw new Error('expected board');
    const store1 = await boardOpened(workspace, b1.id);
    const close1 = vi.spyOn(store1, 'close');
    workspace.rememberWikiPage('wiki-1', 'page-1');
    expect(workspace.rememberedWikiPage('wiki-1')).toBe('page-1');
    await workspace.enter(TWO.id);

    // 401 session expired wipes ALL caches and closes parked boards BEFORE load() runs.
    workspace.report('save', new BackendError(401, { detail: 'expired' }));
    expect(workspace.status).toBe('signedOut');
    expect(close1).toHaveBeenCalled();

    // Verify User A's cached sidebar and wiki page were already evicted by 401 (without calling load).
    workspace.workspaces = [first, TWO];
    const preLoadGate = holdNext(boardsSpy);
    const preLoadEnter = workspace.enter(first.id);
    expect(workspace.entered).toBe('loading');
    expect(workspace.containers).toEqual([]);
    expect(workspace.rememberedWikiPage('wiki-1')).toBeUndefined();
    preLoadGate.answer([]);
    await preLoadEnter;
    expect(workspace.rememberedWikiPage('wiki-1')).toBeUndefined();

    // Another user signs in on the same Workspace instance: zero cached data from User A!
    signsInAs('user-b', made);
    const gate = holdNext(boardsSpy);
    const loadingB = workspace.load(first.id);
    await vi.waitFor(() => {
      expect(workspace.entered).toBe('loading');
    });
    expect(workspace.containers).toEqual([]);
    expect(workspace.rememberedWikiPage('wiki-1')).toBeUndefined();
    gate.answer([]);
    await loadingB;
  });

  it('evicts cached workspace, boards and wiki pages immediately when 403/404 arrives on return or resync', async () => {
    const made = multiWorkspaceSetup([TWO]);
    const { workspace, backend, world, first, boardsSpy } = made;
    await workspace.load();
    const b1 = workspace.containers[0];
    if (!b1) throw new Error('expected board');
    const store1 = await boardOpened(workspace, b1.id);
    const close1 = vi.spyOn(store1, 'close');
    workspace.rememberWikiPage('wiki-1', 'page-1');
    await workspace.enter(TWO.id);

    // Return to `first`, but background revalidation gets 403 (removed from workspace).
    boardsSpy.mockRejectedValueOnce(new BackendError(403));
    await workspace.enter(first.id);
    expect(workspace.entered).toBe('missing');
    expect(workspace.containers).toEqual([]);
    expect(close1).toHaveBeenCalled();
    expect(workspace.rememberedWikiPage('wiki-1')).toBeUndefined();

    // Normal (non-`again`) return from TWO -> first must be a cache miss (no stale snapshot shown).
    await workspace.enter(TWO.id);
    await entersAfresh(made, first.id);

    // Also on resync (#refresh) getting 403 while inside a workspace: evict and mark missing.
    await workspace.enter(TWO.id);
    boardsSpy.mockRejectedValueOnce(new BackendError(403));
    world.tellUsers([backend.userId], { kind: 'resync' });
    await vi.waitFor(() => {
      expect(workspace.entered).toBe('missing');
    });
  });

  it('evicts cached board and clears its content immediately when refresh returns 403 or 404', async () => {
    const { workspace, backend } = multiWorkspaceSetup([]);
    await workspace.load();
    const [b1, b2] = twoBoards(workspace);

    const store1 = await boardOpened(workspace, b1.id);
    expect(store1.cards.length).toBeGreaterThan(0);
    await workspace.openBoard(b2.id);

    // Revoked access (403 on private board) when resuming b1.
    vi.spyOn(backend, 'views').mockRejectedValueOnce(new BackendError(403));
    const resumed = await boardOpened(workspace, b1.id);
    expect(resumed).toBe(store1);
    expect(resumed.status).toBe('failed');
    expect(resumed.cards).toEqual([]);
    expect(resumed.views).toEqual([]);
    expect(resumed.members).toEqual([]);

    // Next openBoard creates a fresh store (b1 was evicted from cache).
    const fresh = await boardOpened(workspace, b1.id);
    expect(fresh).not.toBe(store1);
    expect(fresh.status).toBe('ready');
  });

  it('evicts org caches on SSO requirement, leaving an organization, and OrgAdmin role/workspace changes', async () => {
    const made = multiWorkspaceSetup([ORG_A, ORG_B]);
    const { workspace } = made;
    await workspace.load(ORG_A.id);
    workspace.rememberWikiPage('wiki-a', 'page-a');
    await workspace.enter(ORG_B.id);

    // Forced SSO for org-a evicts org-a's cached sidebar and wiki memory immediately.
    workspace.report('load', new BackendError(401, { reason: 'sso_required', orgId: 'org-a' }));
    expect(workspace.workspaces.find((w) => w.id === ORG_A.id)?.ssoRequired).toBe(true);

    // Re-open org-a after SSO -> must be a cache miss (not stale pre-SSO snapshot).
    changeListed(workspace, ORG_A.id, { ssoRequired: false });
    await entersAfresh(made, ORG_A.id);
    expect(workspace.rememberedWikiPage('wiki-a')).toBeUndefined();

    // Leaving org-a evicts org-a's cached snapshot directly (even if org-a is re-listed).
    await workspace.enter(ORG_B.id);
    await leaveOrganization(workspace, () => Promise.resolve(), 'org-a');
    workspace.workspaces = [...workspace.workspaces, ORG_A];
    await entersAfresh(made, ORG_A.id);

    // OrgAdmin.leaveWorkspace evicts org-b; normal enter (without `again`) must be a cache miss.
    await workspace.enter(ORG_B.id);
    const admin = new OrgAdmin(organizations('org-b'), 'org-b', workspace);
    await admin.leaveWorkspace(ORG_B.id);
    await workspace.enter(ORG_A.id);
    await entersAfresh(made, ORG_B.id);

    // Direct cache classes strictly enforce single-user isolation.
    const wsCache = new WorkspaceCache(2);
    wsCache.set({
      userId: 'u1',
      workspaceId: 'w1',
      users: [],
      workspaceUsers: [],
      containers: [],
      categories: [],
    });
    expect(wsCache.get('u2', 'w1')).toBeUndefined();
    expect(wsCache.size).toBe(0);

    const closed = vi.fn();
    const boardCache = new BoardCache(2);
    boardCache.track('u1', 'w1', {
      boardId: 'b1',
      status: 'ready',
      missing: false,
      joinable: false,
      role: 'admin',
      evicted: false,
      isClosed: () => false,
      markEvicted: () => undefined,
      close: closed,
    });
    expect(boardCache.take('u2', 'w1', 'b1')).toBeUndefined();
    expect(closed).toHaveBeenCalledOnce();
    expect(boardCache.size).toBe(0);

    const wikiCache = new WikiCache(2);
    wikiCache.set('u1', 'w1', 'k1', 'p1');
    expect(wikiCache.get('u2', 'w1', 'k1')).toBeUndefined();
    expect(wikiCache.size).toBe(0);
  });

  it('evicts all sibling workspaces of an org on OrgAdmin.setRole()', async () => {
    const orgA2 = inOrg('ws-a2', 'org-a');
    const made = multiWorkspaceSetup([ORG_A, orgA2, ORG_B]);
    const { workspace } = made;
    await workspace.load(ORG_A.id);
    await workspace.enter(orgA2.id);
    await workspace.enter(ORG_B.id);

    const admin = new OrgAdmin(organizations('org-a'), 'org-a', workspace);
    await admin.setRole('user-1', 'member');

    // Both org-a workspaces were evicted -> normal enters hit 'loading'.
    await entersAfresh(made, ORG_A.id);
    await entersAfresh(made, orgA2.id);
  });

  it('evicts cached workspace on evictWorkspace and discards an in-flight #refresh()', async () => {
    const made = multiWorkspaceSetup([TWO]);
    const { workspace, backend, world, first, boardsSpy, categoriesSpy } = made;
    await workspace.load();
    await workspace.enter(TWO.id);

    // Evict `first` while parked (e.g. after removing a member or downgrading a role).
    workspace.evictWorkspace(first.id);
    await entersAfresh(made, first.id);

    // Now trigger an in-flight #refresh() on active `first` and evict mid-flight.
    const initialContainers = workspace.containers;
    const initialCategories = workspace.categories;
    const boardsGate = held<Awaited<ReturnType<typeof backend.boards>>>();
    const catsGate = held<Awaited<ReturnType<typeof backend.categories>>>();
    boardsSpy.mockReturnValueOnce(boardsGate.promise);
    categoriesSpy.mockReturnValueOnce(catsGate.promise);
    world.tellUsers([backend.userId], { kind: 'resync' });
    await settle();

    workspace.evictWorkspace(first.id);
    boardsGate.answer([
      {
        id: 'stale-board',
        workspaceId: first.id,
        title: 'Stale',
        visibility: 'open',
        module: 'boards',
        createdAt: 1,
        updatedAt: 1,
      } as never,
    ]);
    catsGate.answer([{ id: 'stale-cat', name: 'Stale', containerIds: [] } as never]);
    await settle();

    // In-flight pre-eviction #refresh() was discarded and did NOT re-cache `first`.
    expect(workspace.containers).toBe(initialContainers);
    expect(workspace.categories).toBe(initialCategories);
    await workspace.enter(TWO.id);
    await entersAfresh(made, first.id);
  });

  it('does not re-cache the active workspace on leave after pruneWorkspaces sees it removed or locked', async () => {
    const made = multiWorkspaceSetup([TWO]);
    const { workspace, first } = made;
    await workspace.load(first.id);
    changeListed(workspace, first.id, { ssoRequired: true });
    workspace.pruneWorkspaces();

    await workspace.enter(TWO.id);
    changeListed(workspace, first.id, { ssoRequired: false });
    await entersAfresh(made, first.id);
  });

  it('signs out and clears caches when WikiStore or PageStore encounters 401', async () => {
    const made = setup();
    await made.workspace.load();
    const wiki = await made.backend.wiki.createWiki(made.world.workspace.id, {
      title: 'Docs',
      visibility: 'private',
    });
    const page = await made.backend.wiki.createPage(wiki.id, { title: 'P1' });
    const store = track(new WikiStore(made.workspace, wiki.id));
    await store.load();
    const shown = store.showPage(page.id);
    await settle();
    expect(shown?.status).toBe('ready');

    // 401 on page refresh signs out and wipes caches.
    vi.spyOn(made.backend.wiki, 'page').mockRejectedValueOnce(new BackendError(401));
    await shown?.refresh();
    expect(made.workspace.status).toBe('signedOut');
    expect(made.workspace.rememberedWikiPage(wiki.id)).toBeUndefined();
    store.close();
  });

  it('updates board cache immediately when reader is removed via WS members change', async () => {
    const { workspace, backend } = multiWorkspaceSetup([]);
    const listeners = new Map<string, ChangeListener>();
    const realWatch = backend.watchContainer.bind(backend);
    vi.spyOn(backend, 'watchContainer').mockImplementation((id, listener) => {
      listeners.set(id, listener);
      return realWatch(id, listener);
    });
    await workspace.load();
    const [b1, b2] = twoBoards(workspace);
    const store1 = await boardOpened(workspace, b1.id);
    const close1 = vi.spyOn(store1, 'close');
    // Reader removed from members via WS -> board is evicted and not re-cached on switch.
    listeners.get(b1.id)?.({ kind: 'members', containerId: b1.id, members: [] });
    expect(store1.role).toBe('');
    expect(store1.canEdit).toBe(false);
    await workspace.openBoard(b2.id);
    expect(close1).toHaveBeenCalledOnce();
    const reopened = await boardOpened(workspace, b1.id);
    expect(reopened).not.toBe(store1);
  });

  it('does not poison WorkspaceCache with User A data when User B signs in on the same Workspace', async () => {
    const made = multiWorkspaceSetup([TWO]);
    const { workspace, first } = made;
    await workspace.load(first.id);
    expect(workspace.containers.length).toBeGreaterThan(0);

    // Session expires while User A is actively inside `first` (with private boards loaded).
    workspace.report('save', new BackendError(401, { detail: 'expired' }));
    expect(workspace.status).toBe('signedOut');
    expect(workspace.containers).toEqual([]);
    expect(workspace.info).toBeUndefined();

    // User B signs in at TWO, then navigates to `first`: MUST NOT see User A's cached boards!
    signsInAs('user-b', made);
    await workspace.load(TWO.id);

    await entersAfresh(made, first.id);
  });

  it('does not re-cache an evicted active workspace or board on leave, and avoids zombie boards on evictOrg', async () => {
    const made = multiWorkspaceSetup([ORG_A, ORG_B]);
    const { workspace, first } = made;
    await workspace.load(first.id);
    const [b1, b2] = twoBoards(workspace);
    const store1 = await boardOpened(workspace, b1.id);

    // Evict currently active workspace -> switching away must NOT re-cache `first` or `store1`.
    workspace.evictWorkspace(first.id);
    expect(store1.isClosed()).toBe(false);
    expect(store1.evicted).toBe(true);
    await workspace.openBoard(b2.id);
    expect(store1.isClosed()).toBe(true);

    await workspace.enter(ORG_A.id);
    await entersAfresh(made, first.id);

    // OrgAdmin hitting 401 sso_required evicts org-a caches and marks workspace ssoRequired.
    await workspace.enter(ORG_A.id);
    await workspace.enter(ORG_B.id);
    const ssoError = new BackendError(401, { reason: 'sso_required', orgId: 'org-a' });
    const refused = () => Promise.reject(ssoError);
    const ssoOrgApi = organizations('org-a', {
      organization: refused,
      workspaces: refused,
      members: refused,
      records: refused,
    });
    const admin = new OrgAdmin(ssoOrgApi, 'org-a', workspace);
    await admin.load();
    expect(admin.status).toBe('sso');
    // org-a's cached sidebar was evicted so returning must fetch fresh rather than serving stale cache.
    await entersAfresh(made, ORG_A.id);
  });

  it('evicts the failing parked board (not the active board) on an in-flight 403 write', async () => {
    const { workspace, backend } = multiWorkspaceSetup([]);
    await workspace.load();
    const [b1, b2] = twoBoards(workspace);
    const store1 = await boardOpened(workspace, b1.id);
    const close1 = vi.spyOn(store1, 'close');

    const failWrite = holdNext(vi.spyOn(backend, 'patchContainer'));
    const writing = store1.changeBoard((cur) => ({ ...cur, title: 'Refused' }));
    const store2 = await boardOpened(workspace, b2.id);

    failWrite.refuse(new BackendError(403));
    await writing;
    expect(close1).toHaveBeenCalled();
    expect(store2.isClosed()).toBe(false);
    expect(await workspace.openBoard(b1.id)).not.toBe(store1);
  });

  it('marks confirmed speculative wiki page gone if absent from pages(), and allows early title edits', async () => {
    const made = setup();
    await made.workspace.load();
    const wiki = await made.backend.wiki.createWiki(made.world.workspace.id, {
      title: 'Docs',
      visibility: 'private',
    });
    const p1 = await made.backend.wiki.createPage(wiki.id, { title: 'Keep' });
    const p2 = await made.backend.wiki.createPage(wiki.id, { title: 'Soon Gone' });

    // Early title edit before pages() resolves updates meta and survives a pre-rename pages() snapshot.
    const realPages = made.backend.wiki.pages.bind(made.backend.wiki);
    const preRenamePages = await realPages(wiki.id);
    const pagesGate1 = holdNext(vi.spyOn(made.backend.wiki, 'pages'));
    const store1 = track(new WikiStore(made.workspace, wiki.id));
    const load1 = store1.load({ pageId: p1.id, speculative: false });
    await vi.waitFor(() => {
      expect(store1.status).toBe('ready');
      expect(store1.openPage?.status).toBe('ready');
    });
    await store1.changePage(p1.id, { title: 'Renamed Early' });
    expect(store1.openPage?.meta?.title).toBe('Renamed Early');
    pagesGate1.answer(preRenamePages);
    await load1;
    expect(store1.page(p1.id)?.title).toBe('Renamed Early');
    store1.close();

    // Speculative page confirmed before pages() finishes, then absent from pages() -> marked removed.
    const pagesGate2 = holdNext(vi.spyOn(made.backend.wiki, 'pages'));
    const store2 = track(new WikiStore(made.workspace, wiki.id));
    const load2 = store2.load({ pageId: p2.id, speculative: true });
    await vi.waitFor(() => {
      expect(store2.openPage?.status).toBe('ready');
    });
    // Simulate URL confirmation calling showPage(p2.id) non-speculatively before pages() resolves.
    store2.showPage(p2.id);
    expect(store2.speculativePageId).toBeUndefined();
    await made.backend.wiki.deletePage(wiki.id, p2.id);
    pagesGate2.answer(await realPages(wiki.id));
    await load2;
    expect(store2.openPage?.missing).toBe(true);
    expect(store2.openPage?.removed).toEqual({ by: 'others', title: 'Soon Gone' });
    expect(made.workspace.rememberedWikiPage(wiki.id)).toBeUndefined();
    store2.close();
    made.workspace.close();
  });
});
